//! Bridge reporting active `meridian-connect` transfers to `meridian-shell`'s
//! Dock Transfers service (`org.hexmoss.meridian.Transfers`) and forwarding
//! `Cancel` signals back to the service.

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex, PoisonError},
};

use futures_util::StreamExt;
use zbus::{Connection, MatchRule, MessageStream, Variant};

use crate::{
    service::ServiceHandle,
    transfer::{TransferDirection, TransferRecord, TransferState},
};

const SHELL_BUS: &str = "org.hexmoss.meridian.Shell";
const TRANSFERS_PATH: &str = "/org/hexmoss/meridian/Transfers";
const TRANSFERS_INTERFACE: &str = "org.hexmoss.meridian.Transfers";
const APP_ID: &str = "org.hexmoss.meridian.Connect";
// Caps file targets attached to one D-Bus Report so large folder transfers stay compact.
const MAX_TARGETS: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveState {
    Waiting,
    Running,
}

impl ActiveState {
    fn from_transfer(state: TransferState) -> Option<Self> {
        match state {
            TransferState::PendingApproval => Some(Self::Waiting),
            TransferState::Running => Some(Self::Running),
            TransferState::Done
            | TransferState::Declined
            | TransferState::Canceled
            | TransferState::Failed => None,
        }
    }

    fn wire_name(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Running => "running",
        }
    }
}

#[derive(Debug, Default)]
struct ActiveReports {
    ids: HashSet<String>,
}

#[derive(Debug, PartialEq)]
enum BridgeAction {
    Report(HashMap<&'static str, Variant<'static>>),
    Remove,
    Skip,
}

impl ActiveReports {
    fn plan_update(&mut self, record: &TransferRecord) -> BridgeAction {
        if let Some(info) = build_active_info(record) {
            self.ids.insert(record.id.clone());
            return BridgeAction::Report(info);
        }
        if self.ids.remove(&record.id) {
            BridgeAction::Remove
        } else {
            BridgeAction::Skip
        }
    }

    fn plan_remove(&mut self, transfer_id: &str) -> bool {
        self.ids.remove(transfer_id)
    }
}

/// Reporter handle forwarding active transfer updates to `meridian-shell`.
#[derive(Clone)]
pub struct TransfersBridge {
    connection: Connection,
    active: Arc<Mutex<ActiveReports>>,
}

impl TransfersBridge {
    /// Connects the reporter on `connection` and spawns a listener for unicast
    /// `Cancel` signals from `meridian-shell`.
    pub fn start(connection: Connection, service: ServiceHandle) -> Self {
        let listen_conn = connection.clone();
        meridian_loop::spawn(async move {
            watch_cancel_signals(listen_conn, service).await;
        });
        Self {
            connection,
            active: Arc::new(Mutex::new(ActiveReports::default())),
        }
    }

    /// Reports active transfers (`PendingApproval` or `Running`) on
    /// `org.hexmoss.meridian.Transfers` and removes any tracked transfer once
    /// it enters a terminal state.
    pub fn report(&self, record: &TransferRecord) {
        let action = self
            .active
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .plan_update(record);
        match action {
            BridgeAction::Report(info) => self.send_report(record.id.clone(), info),
            BridgeAction::Remove => self.send_remove(record.id.clone()),
            BridgeAction::Skip => {}
        }
    }

    /// Removes `transfer_id` from `org.hexmoss.meridian.Transfers` if it is
    /// currently reported as active.
    pub fn remove(&self, transfer_id: &str) {
        let was_active = self
            .active
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .plan_remove(transfer_id);
        if was_active {
            self.send_remove(transfer_id.to_owned());
        }
    }

    fn send_report(&self, id: String, info: HashMap<&'static str, Variant<'static>>) {
        let connection = self.connection.clone();
        meridian_loop::spawn(async move {
            let result = connection
                .call_method(
                    Some(SHELL_BUS),
                    TRANSFERS_PATH,
                    Some(TRANSFERS_INTERFACE),
                    "Report",
                    &(id.as_str(), info),
                )
                .await;
            if let Err(error) = result {
                tracing::debug!("transfers bridge report skipped for {id}: {error}");
            }
        });
    }

    fn send_remove(&self, id: String) {
        let connection = self.connection.clone();
        meridian_loop::spawn(async move {
            let result = connection
                .call_method(
                    Some(SHELL_BUS),
                    TRANSFERS_PATH,
                    Some(TRANSFERS_INTERFACE),
                    "Remove",
                    &(id.as_str(),),
                )
                .await;
            if let Err(error) = result {
                tracing::debug!("transfers bridge remove skipped for {id}: {error}");
            }
        });
    }
}

fn build_active_info(record: &TransferRecord) -> Option<HashMap<&'static str, Variant<'static>>> {
    let state = ActiveState::from_transfer(record.state)?;
    let mut info: HashMap<&'static str, Variant<'static>> = HashMap::new();
    let title = if record.title.trim().is_empty() {
        "Transfer".to_owned()
    } else {
        record.title.clone()
    };
    info.insert("title", Variant::from(title));
    info.insert("detail", Variant::from(format_active_detail(record, state)));
    info.insert("state", Variant::from(state.wire_name()));
    if record.bytes_total > 0 {
        let fraction = (record.bytes_done as f64 / record.bytes_total as f64).clamp(0.0, 1.0);
        info.insert("progress", Variant::from(fraction));
    }
    info.insert("pausable", Variant::from(false));
    info.insert("cancellable", Variant::from(true));
    info.insert("can-open", Variant::from(false));
    info.insert("app-id", Variant::from(APP_ID));

    let targets: Vec<String> = record
        .saved_paths
        .iter()
        .take(MAX_TARGETS)
        .filter_map(|path| path.to_str().map(ToOwned::to_owned))
        .collect();
    if !targets.is_empty() {
        info.insert("targets", Variant::from(targets));
    }
    Some(info)
}

fn format_active_detail(record: &TransferRecord, state: ActiveState) -> String {
    let verb = match record.direction {
        TransferDirection::Incoming => "From",
        TransferDirection::Outgoing => "To",
    };
    match state {
        ActiveState::Waiting => {
            format!("{verb} {} (awaiting approval)", record.peer_name)
        }
        ActiveState::Running => format!(
            "{verb} {} ({}/{})",
            record.peer_name,
            format_bytes(record.bytes_done),
            format_bytes(record.bytes_total)
        ),
    }
}

fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    let value = bytes as f64;
    if value >= GIB {
        format!("{:.1} GiB", value / GIB)
    } else if value >= MIB {
        format!("{:.1} MiB", value / MIB)
    } else if value >= KIB {
        format!("{:.1} KiB", value / KIB)
    } else {
        format!("{bytes} B")
    }
}

/// Builds the D-Bus match rule used to receive `Cancel` signals strictly from
/// `meridian-shell`.
///
/// # Errors
/// When the match rule cannot be constructed.
pub fn cancel_match_rule() -> zbus::Result<MatchRule<'static>> {
    MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(SHELL_BUS)
        .path(TRANSFERS_PATH)
        .interface(TRANSFERS_INTERFACE)
        .member("Cancel")
        .build()
}

async fn watch_cancel_signals(connection: Connection, service: ServiceHandle) {
    let Ok(rule) = cancel_match_rule() else {
        return;
    };
    let Ok(mut stream) = MessageStream::for_match_rule(rule, &connection, None).await else {
        tracing::debug!("transfers bridge could not subscribe to Cancel signals");
        return;
    };
    while let Some(message) = stream.next().await {
        let Ok(message) = message else {
            continue;
        };
        if let Ok((transfer_id,)) = message.body().deserialize::<(String,)>() {
            let _ = service.cancel_transfer(transfer_id).await;
        }
    }
}

#[cfg(test)]
mod tests;
