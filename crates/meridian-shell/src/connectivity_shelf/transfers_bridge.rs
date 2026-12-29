//! Bridges active `meridian-connect` transfers (`Running` and `PendingApproval`)
//! into the Dock Transfers applet while keeping completed and past items on the
//! Connectivity Shelf only.

use std::rc::Rc;

use meridian_locale::tr;

use super::{
    client::ConnectClient,
    model::{ConnectSnapshot, TransferInfo, TransferState, transfer_meta_line},
};
use crate::transfers::{
    InternalAction, Transfer, TransferKey, TransferState as DockTransferState, Transfers,
};

pub(crate) const INTERNAL_SENDER: &str = "internal:meridian-connect";
const CONNECT_APP_ID: &str = "org.hexmoss.meridian.Connect";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CancelDispatch {
    Deny(String),
    Cancel(String),
}

pub(crate) fn install(transfers: &Rc<Transfers>, connectivity: &Rc<ConnectClient>) -> u64 {
    let cancel_client = Rc::clone(connectivity);
    transfers.register_internal_handler(INTERNAL_SENDER, move |transfer_id, action| match action {
        InternalAction::Cancel => match route_cancel(&cancel_client.snapshot(), transfer_id) {
            Some(CancelDispatch::Deny(id)) => cancel_client.deny_transfer(id),
            Some(CancelDispatch::Cancel(id)) => cancel_client.cancel_transfer(id),
            None => {}
        },
        InternalAction::Open => cancel_client.open_shelf(None),
    });
    sync_into_dock(transfers, &connectivity.snapshot());
    let dock_transfers = Rc::clone(transfers);
    let client = Rc::clone(connectivity);
    connectivity.subscribe(move |_| {
        sync_into_dock(&dock_transfers, &client.snapshot());
    })
}

pub(crate) fn clear(transfers: &Transfers) {
    transfers.replace_internal(INTERNAL_SENDER, Vec::new());
}

pub(crate) fn sync_into_dock(transfers: &Transfers, snapshot: &ConnectSnapshot) {
    transfers.replace_internal(INTERNAL_SENDER, active_dock_transfers(snapshot));
}

pub(crate) fn active_dock_transfers(snapshot: &ConnectSnapshot) -> Vec<Transfer> {
    if !snapshot.enabled || !snapshot.available {
        return Vec::new();
    }
    snapshot
        .transfers
        .iter()
        .filter_map(to_dock_transfer)
        .collect()
}

pub(crate) fn route_cancel(
    snapshot: &ConnectSnapshot,
    transfer_id: &str,
) -> Option<CancelDispatch> {
    let transfer = snapshot
        .transfers
        .iter()
        .find(|entry| entry.id == transfer_id)?;
    match transfer.state {
        TransferState::PendingApproval => Some(CancelDispatch::Deny(transfer.id.clone())),
        TransferState::Running => Some(CancelDispatch::Cancel(transfer.id.clone())),
        TransferState::Done
        | TransferState::Declined
        | TransferState::Canceled
        | TransferState::Failed => None,
    }
}

fn to_dock_transfer(transfer: &TransferInfo) -> Option<Transfer> {
    let (state, progress, detail) = match transfer.state {
        TransferState::Running => {
            let progress = (transfer.bytes_total > 0).then(|| {
                (transfer.bytes_done as f32 / transfer.bytes_total as f32).clamp(0.0, 1.0)
            });
            let meta = transfer_meta_line(transfer);
            let detail = format_detail(&transfer.peer_name, &meta);
            (DockTransferState::Running, progress, detail)
        }
        TransferState::PendingApproval => {
            let detail = format_detail(&transfer.peer_name, &tr!("connectivity-shelf-status-ask"));
            (DockTransferState::Waiting, None, detail)
        }
        TransferState::Done
        | TransferState::Declined
        | TransferState::Canceled
        | TransferState::Failed => return None,
    };
    let title = dock_title(transfer);
    Some(Transfer {
        key: TransferKey {
            sender: INTERNAL_SENDER.to_owned(),
            id: transfer.id.clone(),
        },
        title,
        detail,
        progress,
        state,
        pausable: false,
        cancellable: true,
        can_open: true,
        app_id: Some(CONNECT_APP_ID.to_owned()),
        targets: transfer.saved_paths.clone(),
    })
}

fn dock_title(transfer: &TransferInfo) -> String {
    let title = transfer.title.trim();
    if !title.is_empty() {
        return title.to_owned();
    }
    let peer = transfer.peer_name.trim();
    if !peer.is_empty() {
        return peer.to_owned();
    }
    tr!("connectivity-shelf-title")
}

fn format_detail(peer_name: &str, status: &str) -> String {
    if peer_name.is_empty() {
        status.to_owned()
    } else if status.is_empty() {
        peer_name.to_owned()
    } else {
        format!("{peer_name} · {status}")
    }
}
