//! Lazy async session D-Bus client for `org.hexmoss.meridian.Connect`.
//! Stays completely dormant with zero background wakes while
//! `connectivity.enabled` is false or the service is not on the bus.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    path::PathBuf,
    pin::pin,
    rc::{Rc, Weak},
};

use futures_util::StreamExt;
use meridian_config::groups;
use meridian_loop::bus::{self, Properties};
use meridian_toolkit::DropData;
use zbus::Connection;

use super::model::{
    ConnectNotice, ConnectSnapshot, PairingPrompt, TransferState, merge_incoming_transfer_ids,
    parse_paired_devices, parse_transfers,
};
use crate::config;

pub(crate) const BUS_NAME: &str = "org.hexmoss.meridian.Connect";
pub(crate) const OBJECT_PATH: &str = "/org/hexmoss/meridian/Connect";
pub(crate) const INTERFACE_NAME: &str = "org.hexmoss.meridian.Connect";
pub(crate) const CONNECT_UNIT: &str = "meridian-connect.service";
const SYSTEMD_BUS: &str = "org.freedesktop.systemd1";
const SYSTEMD_PATH: &str = "/org/freedesktop/systemd1";
const SYSTEMD_MANAGER: &str = "org.freedesktop.systemd1.Manager";

#[derive(Clone)]
pub(crate) enum ShelfCommand {
    Open(Option<String>),
    EdgeHover(Option<String>, bool),
    EdgeDragEnter(Option<String>),
    EdgeDragLeave,
    EdgeDrop(Option<String>, DropData),
}

type Follower = Rc<dyn Fn(ConnectNotice)>;
type ShelfHook = Rc<dyn Fn(ShelfCommand)>;

pub struct ConnectClient {
    snapshot: RefCell<ConnectSnapshot>,
    dismissed: RefCell<HashSet<String>>,
    seen_transfers: RefCell<HashMap<String, TransferState>>,
    transfers_seeded: Cell<bool>,
    shelf_open: Cell<bool>,
    shelf_hook: RefCell<Option<ShelfHook>>,
    followers: RefCell<Vec<(u64, Follower)>>,
    next_follower: Cell<u64>,
    watcher: RefCell<Option<meridian_loop::Task>>,
    config_watch: RefCell<Option<config::Following>>,
}

impl ConnectClient {
    pub fn follow() -> Rc<Self> {
        let initial = config::get::<groups::Connectivity>();
        let client = Rc::new(Self {
            snapshot: RefCell::new(ConnectSnapshot {
                enabled: initial.enabled,
                ..ConnectSnapshot::default()
            }),
            dismissed: RefCell::default(),
            seen_transfers: RefCell::default(),
            transfers_seeded: Cell::new(false),
            shelf_open: Cell::new(false),
            shelf_hook: RefCell::default(),
            followers: RefCell::default(),
            next_follower: Cell::new(0),
            watcher: RefCell::default(),
            config_watch: RefCell::default(),
        });
        if initial.enabled {
            client.start_watcher();
        }
        let weak = Rc::downgrade(&client);
        let config_watch = config::follow::<groups::Connectivity>(move |next| {
            if let Some(client) = weak.upgrade() {
                client.apply_enabled(next.enabled);
            }
        });
        client.config_watch.replace(Some(config_watch));
        client
    }

    #[cfg(test)]
    pub(super) fn detached(enabled: bool) -> Rc<Self> {
        Rc::new(Self {
            snapshot: RefCell::new(ConnectSnapshot {
                enabled,
                ..ConnectSnapshot::default()
            }),
            dismissed: RefCell::default(),
            seen_transfers: RefCell::default(),
            transfers_seeded: Cell::new(false),
            shelf_open: Cell::new(false),
            shelf_hook: RefCell::default(),
            followers: RefCell::default(),
            next_follower: Cell::new(0),
            watcher: RefCell::default(),
            config_watch: RefCell::default(),
        })
    }

    #[cfg(test)]
    pub(super) async fn sync_from(&self, connection: &Connection) {
        refresh_all(connection, self).await;
    }

    #[cfg(test)]
    pub(super) fn apply_pairing_signal(&self, session_id: String, state: &str, peer_name: String) {
        self.handle_pairing_signal(session_id, state, peer_name);
    }

    #[cfg(test)]
    pub(super) fn apply_pairing_code(&self, session_id: &str, code: String, expires_at: u64) {
        self.set_pairing_code(session_id, code, expires_at);
    }

    #[cfg(test)]
    pub(super) fn set_test_snapshot(&self, snapshot: ConnectSnapshot) {
        *self.snapshot.borrow_mut() = snapshot;
        self.notify(ConnectNotice::StateChanged);
    }

    pub(crate) fn subscribe(&self, listener: impl Fn(ConnectNotice) + 'static) -> u64 {
        let id = self.next_follower.get();
        self.next_follower.set(id + 1);
        self.followers.borrow_mut().push((id, Rc::new(listener)));
        id
    }

    pub(crate) fn unsubscribe(&self, id: u64) {
        self.followers.borrow_mut().retain(|(kept, _)| *kept != id);
    }

    pub(crate) fn register_shelf_hook(&self, hook: impl Fn(ShelfCommand) + 'static) {
        self.shelf_hook.replace(Some(Rc::new(hook)));
    }

    pub(crate) fn send_shelf_command(&self, command: ShelfCommand) {
        if let Some(hook) = self.shelf_hook.borrow().clone() {
            hook(command);
        }
    }

    pub(crate) fn open_shelf(&self, output: Option<String>) {
        self.send_shelf_command(ShelfCommand::Open(output));
    }

    pub(crate) fn edge_hover(&self, output: Option<String>, hovered: bool) {
        self.send_shelf_command(ShelfCommand::EdgeHover(output, hovered));
    }

    pub(crate) fn edge_drag_enter(&self, output: Option<String>) {
        self.send_shelf_command(ShelfCommand::EdgeDragEnter(output));
    }

    pub(crate) fn edge_drag_leave(&self) {
        self.send_shelf_command(ShelfCommand::EdgeDragLeave);
    }

    pub(crate) fn edge_drop(&self, output: Option<String>, data: DropData) {
        self.send_shelf_command(ShelfCommand::EdgeDrop(output, data));
    }

    pub(crate) fn set_shelf_open(&self, open: bool) {
        if self.shelf_open.replace(open) != open {
            self.notify(ConnectNotice::StateChanged);
        }
    }

    pub(crate) fn shelf_open(&self) -> bool {
        self.shelf_open.get()
    }

    pub(crate) fn snapshot(&self) -> ConnectSnapshot {
        self.snapshot.borrow().clone()
    }

    pub(crate) fn dismissed(&self) -> HashSet<String> {
        self.dismissed.borrow().clone()
    }

    pub(crate) fn dismiss_transfer(&self, id: &str) {
        if self.dismissed.borrow_mut().insert(id.to_owned()) {
            self.notify(ConnectNotice::StateChanged);
        }
    }

    pub(crate) fn clear_pairing_prompt(&self) {
        if self.snapshot.borrow_mut().pairing_prompt.take().is_some() {
            self.notify(ConnectNotice::StateChanged);
        }
    }

    fn can_call_bus(&self) -> bool {
        let snapshot = self.snapshot.borrow();
        snapshot.enabled && snapshot.available
    }

    pub(crate) fn send_files(&self, device_id: String, paths: Vec<PathBuf>) {
        if !self.can_call_bus() || paths.is_empty() {
            return;
        }
        let path_strings: Vec<String> = paths
            .into_iter()
            .filter_map(|path| path.to_str().map(ToOwned::to_owned))
            .collect();
        if path_strings.is_empty() {
            return;
        }
        meridian_loop::spawn(async move {
            let result = call_method::<String>("SendFiles", &(device_id, path_strings)).await;
            if let Err(error) = result {
                tracing::warn!("SendFiles failed: {error}");
            }
        });
    }

    pub(crate) fn send_link(&self, device_id: String, url: String, text: String) {
        if !self.can_call_bus() || (url.trim().is_empty() && text.trim().is_empty()) {
            return;
        }
        meridian_loop::spawn(async move {
            let result = call_method::<String>("SendLink", &(device_id, url, text)).await;
            if let Err(error) = result {
                tracing::warn!("SendLink failed: {error}");
            }
        });
    }

    pub(crate) fn accept_transfer(&self, transfer_id: String) {
        if !self.can_call_bus() {
            return;
        }
        meridian_loop::spawn(async move {
            if let Err(error) = call_void("AcceptTransfer", &(transfer_id,)).await {
                tracing::warn!("AcceptTransfer failed: {error}");
            }
        });
    }

    pub(crate) fn deny_transfer(&self, transfer_id: String) {
        if !self.can_call_bus() {
            return;
        }
        meridian_loop::spawn(async move {
            if let Err(error) = call_void("DenyTransfer", &(transfer_id,)).await {
                tracing::warn!("DenyTransfer failed: {error}");
            }
        });
    }

    pub(crate) fn cancel_transfer(&self, transfer_id: String) {
        if !self.can_call_bus() {
            return;
        }
        meridian_loop::spawn(async move {
            if let Err(error) = call_void("CancelTransfer", &(transfer_id,)).await {
                tracing::warn!("CancelTransfer failed: {error}");
            }
        });
    }

    pub(crate) fn clear_finished_transfers(self: &Rc<Self>) {
        self.dismissed.borrow_mut().clear();
        if !self.can_call_bus() {
            self.notify(ConnectNotice::StateChanged);
            return;
        }
        let weak = Rc::downgrade(self);
        meridian_loop::spawn(async move {
            if let Err(error) = call_method::<u32>("ClearFinishedTransfers", &()).await {
                tracing::warn!("ClearFinishedTransfers failed: {error}");
                return;
            }
            if let Some(client) = weak.upgrade()
                && let Ok(connection) = bus::session().await
            {
                refresh_transfers(&connection, &client).await;
            }
        });
    }

    pub(crate) fn accept_pairing_request(self: &Rc<Self>, session_id: String) {
        if !self.can_call_bus() {
            return;
        }
        let weak = Rc::downgrade(self);
        meridian_loop::spawn(async move {
            match call_method::<(String, String, u64)>("AcceptPairingRequest", &(session_id,)).await
            {
                Ok((id, code, expires_at)) => {
                    if let Some(client) = weak.upgrade() {
                        client.set_pairing_code(&id, code, expires_at);
                    }
                }
                Err(error) => {
                    tracing::warn!("AcceptPairingRequest failed: {error}");
                }
            }
        });
    }

    pub(crate) fn cancel_pairing(self: &Rc<Self>, session_id: String) {
        self.clear_pairing_prompt();
        if !self.can_call_bus() {
            return;
        }
        meridian_loop::spawn(async move {
            if let Err(error) = call_void("CancelPairing", &(session_id,)).await {
                tracing::warn!("CancelPairing failed: {error}");
            }
        });
    }

    pub(crate) fn push_clipboard(&self, mime_type: String, payload: Vec<u8>) {
        if !self.can_call_bus() || payload.is_empty() {
            return;
        }
        meridian_loop::spawn(async move {
            if let Err(error) = call_method::<u32>("PushClipboard", &(mime_type, payload)).await {
                tracing::warn!("PushClipboard failed: {error}");
            }
        });
    }

    fn apply_enabled(self: &Rc<Self>, enabled: bool) {
        let changed = {
            let mut snapshot = self.snapshot.borrow_mut();
            if snapshot.enabled == enabled {
                return;
            }
            snapshot.enabled = enabled;
            if !enabled {
                snapshot.available = false;
                snapshot.devices.clear();
                snapshot.transfers.clear();
                snapshot.pairing_prompt = None;
            }
            true
        };
        if enabled {
            self.start_watcher();
        } else {
            self.watcher.take();
            self.dismissed.borrow_mut().clear();
            self.seen_transfers.borrow_mut().clear();
            self.transfers_seeded.set(false);
        }
        if changed {
            self.notify(ConnectNotice::StateChanged);
        }
    }

    fn start_watcher(self: &Rc<Self>) {
        if self.watcher.borrow().is_some() {
            return;
        }
        let weak = Rc::downgrade(self);
        let task = meridian_loop::Task::start(watch_daemon(weak));
        self.watcher.replace(Some(task));
    }

    fn handle_owner_lost(&self) {
        let mut snapshot = self.snapshot.borrow_mut();
        snapshot.available = false;
        snapshot.devices.clear();
        snapshot.transfers.clear();
        snapshot.pairing_prompt = None;
        drop(snapshot);
        self.seen_transfers.borrow_mut().clear();
        self.transfers_seeded.set(false);
        self.notify(ConnectNotice::StateChanged);
    }

    fn set_devices(&self, devices: Vec<super::model::PairedDeviceInfo>) {
        let mut snapshot = self.snapshot.borrow_mut();
        snapshot.available = true;
        if snapshot.devices == devices {
            return;
        }
        snapshot.devices = devices;
        drop(snapshot);
        self.notify(ConnectNotice::StateChanged);
    }

    fn set_transfers(&self, transfers: Vec<super::model::TransferInfo>) {
        let live_ids: HashSet<&str> = transfers.iter().map(|item| item.id.as_str()).collect();
        self.dismissed
            .borrow_mut()
            .retain(|id| live_ids.contains(id.as_str()));
        let initialized = self.transfers_seeded.replace(true);
        let incoming = merge_incoming_transfer_ids(
            &mut self.seen_transfers.borrow_mut(),
            &transfers,
            initialized,
        );
        let changed = {
            let mut snapshot = self.snapshot.borrow_mut();
            snapshot.available = true;
            if snapshot.transfers == transfers {
                false
            } else {
                snapshot.transfers = transfers;
                true
            }
        };
        if incoming {
            self.notify(ConnectNotice::IncomingTransfer);
        } else if changed {
            self.notify(ConnectNotice::StateChanged);
        }
    }

    fn set_locked(&self, locked: bool) {
        let mut snapshot = self.snapshot.borrow_mut();
        if snapshot.locked == locked {
            return;
        }
        snapshot.locked = locked;
        drop(snapshot);
        self.notify(ConnectNotice::StateChanged);
    }

    fn handle_pairing_signal(&self, session_id: String, state: &str, peer_name: String) {
        let mut snapshot = self.snapshot.borrow_mut();
        match state {
            "requested" => {
                snapshot.pairing_prompt = Some(PairingPrompt {
                    session_id,
                    peer_name,
                    code: None,
                    expires_at: None,
                });
                drop(snapshot);
                self.notify(ConnectNotice::IncomingPairing);
            }
            "paired" | "canceled" | "failed" => {
                let matches = snapshot
                    .pairing_prompt
                    .as_ref()
                    .is_some_and(|prompt| prompt.session_id == session_id);
                if matches {
                    snapshot.pairing_prompt = None;
                    drop(snapshot);
                    self.notify(ConnectNotice::StateChanged);
                }
            }
            _ => {}
        }
    }

    fn set_pairing_code(&self, session_id: &str, code: String, expires_at: u64) {
        let mut snapshot = self.snapshot.borrow_mut();
        if let Some(prompt) = snapshot.pairing_prompt.as_mut()
            && prompt.session_id == session_id
        {
            prompt.code = Some(code);
            prompt.expires_at = Some(expires_at);
            drop(snapshot);
            self.notify(ConnectNotice::StateChanged);
        }
    }

    fn notify(&self, notice: ConnectNotice) {
        let listeners: Vec<Follower> = self
            .followers
            .borrow()
            .iter()
            .map(|(_, listener)| Rc::clone(listener))
            .collect();
        for listener in listeners {
            listener(notice);
        }
    }
}

enum DaemonEvent {
    Owner(Option<String>),
    Signal(zbus::Message),
}

async fn watch_daemon(weak: Weak<ConnectClient>) {
    let Ok(connection) = bus::session().await else {
        tracing::debug!("connectivity client cannot reach session bus");
        return;
    };
    let Ok(owners) = bus::owners(&connection, BUS_NAME).await else {
        tracing::debug!("connectivity client cannot follow {BUS_NAME} owner");
        return;
    };
    let Ok(signals) = bus::signals(
        &connection,
        (Some(BUS_NAME), OBJECT_PATH, INTERFACE_NAME),
        None,
    )
    .await
    else {
        tracing::debug!("connectivity client cannot subscribe to {INTERFACE_NAME} signals");
        return;
    };
    let owner_events = pin!(owners.map(DaemonEvent::Owner));
    let signal_events = pin!(signals.map(DaemonEvent::Signal));
    let mut events = futures_util::stream::select(owner_events, signal_events);
    let mut owned = false;
    while let Some(event) = events.next().await {
        let Some(client) = weak.upgrade() else {
            return;
        };
        match event {
            DaemonEvent::Owner(Some(_)) => {
                owned = true;
                refresh_all(&connection, &client).await;
            }
            DaemonEvent::Owner(None) => {
                owned = false;
                client.handle_owner_lost();
            }
            DaemonEvent::Signal(message) if owned => {
                dispatch_signal(&connection, &client, &message).await;
            }
            DaemonEvent::Signal(_) => {}
        }
    }
}

async fn dispatch_signal(connection: &Connection, client: &ConnectClient, message: &zbus::Message) {
    let header = message.header();
    let member = header.member().map(zbus::names::MemberName::as_str);
    match member {
        Some("DevicesChanged" | "DiscoveryChanged") => refresh_devices(connection, client).await,
        Some("TransferUpdated") => refresh_transfers(connection, client).await,
        Some("PairingStateChanged") => {
            if let Ok((session_id, state, peer_name)) =
                message.body().deserialize::<(String, String, String)>()
            {
                client.handle_pairing_signal(session_id, &state, peer_name);
                if state == "paired" {
                    refresh_devices(connection, client).await;
                }
            }
        }
        Some("LockStateChanged") => {
            if let Ok((locked,)) = message.body().deserialize::<(bool,)>() {
                client.set_locked(locked);
            }
        }
        Some("ClipboardSynced") => {
            client.notify(ConnectNotice::StateChanged);
        }
        _ => {}
    }
}

async fn refresh_all(connection: &Connection, client: &ConnectClient) {
    refresh_locked(connection, client).await;
    refresh_devices(connection, client).await;
    refresh_transfers(connection, client).await;
}

async fn refresh_locked(connection: &Connection, client: &ConnectClient) {
    let reply = connection
        .call_method(
            Some(BUS_NAME),
            OBJECT_PATH,
            Some(bus::PROPERTIES),
            "Get",
            &(INTERFACE_NAME, "Locked"),
        )
        .await;
    if let Ok(reply) = reply
        && let Ok((value,)) = reply.body().deserialize::<(zbus::OwnedVariant,)>()
        && let Ok(locked) = bool::try_from(value)
    {
        client.set_locked(locked);
    }
}

async fn refresh_devices(connection: &Connection, client: &ConnectClient) {
    let reply = connection
        .call_method(
            Some(BUS_NAME),
            OBJECT_PATH,
            Some(INTERFACE_NAME),
            "ListPairedDevices",
            &(),
        )
        .await;
    let Ok(reply) = reply else {
        tracing::debug!("ListPairedDevices skipped while {BUS_NAME} is unavailable");
        return;
    };
    if let Ok((dicts,)) = reply.body().deserialize::<(Vec<Properties>,)>() {
        client.set_devices(parse_paired_devices(dicts));
    }
}

async fn refresh_transfers(connection: &Connection, client: &ConnectClient) {
    let reply = connection
        .call_method(
            Some(BUS_NAME),
            OBJECT_PATH,
            Some(INTERFACE_NAME),
            "ListTransfers",
            &(),
        )
        .await;
    let Ok(reply) = reply else {
        tracing::debug!("ListTransfers skipped while {BUS_NAME} is unavailable");
        return;
    };
    if let Ok((dicts,)) = reply.body().deserialize::<(Vec<Properties>,)>() {
        client.set_transfers(parse_transfers(dicts));
    }
}

async fn call_method<R>(
    method: &str,
    body: &(impl serde::Serialize + zbus::Type),
) -> zbus::Result<R>
where
    R: for<'a> serde::Deserialize<'a> + zbus::Type,
{
    let connection = bus::session().await?;
    let reply = connection
        .call_method(
            Some(BUS_NAME),
            OBJECT_PATH,
            Some(INTERFACE_NAME),
            method,
            body,
        )
        .await?;
    reply.body().deserialize()
}

async fn call_void(method: &str, body: &(impl serde::Serialize + zbus::Type)) -> zbus::Result<()> {
    let connection = bus::session().await?;
    connection
        .call_method(
            Some(BUS_NAME),
            OBJECT_PATH,
            Some(INTERFACE_NAME),
            method,
            body,
        )
        .await?;
    Ok(())
}

/// Enables and starts or stops and disables `meridian-connect.service`
/// asynchronously through the user systemd manager.
pub(crate) fn sync_service_unit(enabled: bool) {
    meridian_loop::spawn(async move {
        let Ok(connection) = bus::session().await else {
            return;
        };
        if let Err(error) = sync_service_unit_on(&connection, enabled).await
            && !is_systemd_unavailable(&error)
        {
            tracing::warn!("failed to sync {CONNECT_UNIT} (enabled={enabled}): {error}");
        }
    });
}

pub(crate) async fn sync_service_unit_on(
    connection: &Connection,
    enabled: bool,
) -> zbus::Result<()> {
    if enabled {
        call_systemd(
            connection,
            "EnableUnitFiles",
            &(vec![CONNECT_UNIT], false, false),
        )
        .await?;
        call_systemd(connection, "Reload", &()).await?;
        call_systemd(connection, "StartUnit", &(CONNECT_UNIT, "replace")).await?;
    } else {
        call_systemd(connection, "StopUnit", &(CONNECT_UNIT, "replace")).await?;
        call_systemd(connection, "DisableUnitFiles", &(vec![CONNECT_UNIT], false)).await?;
        call_systemd(connection, "Reload", &()).await?;
    }
    Ok(())
}

async fn call_systemd(
    connection: &Connection,
    method: &str,
    body: &(impl serde::Serialize + zbus::Type),
) -> zbus::Result<()> {
    connection
        .call_method(
            Some(SYSTEMD_BUS),
            SYSTEMD_PATH,
            Some(SYSTEMD_MANAGER),
            method,
            body,
        )
        .await?;
    Ok(())
}

fn is_systemd_unavailable(error: &zbus::Error) -> bool {
    if bus::error_name(error).is_some_and(|name| {
        let name = name.as_str();
        name.ends_with("ServiceUnknown")
            || name.ends_with("NameHasNoOwner")
            || name.ends_with("NoSuchUnit")
            || name.ends_with("FileNotFound")
    }) {
        return true;
    }
    bus::error_message(error).is_some_and(|text| {
        let lower = text.to_ascii_lowercase();
        lower.contains("no such file")
            || lower.contains("does not exist")
            || lower.contains("not found")
    })
}
