use std::{
    collections::HashMap,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

use meridian_drives::{OpPhase, Volume};
use meridian_toolkit::Sender;

use super::MTP_KEY_PREFIX;
use crate::{
    Shell,
    dock::Message,
    mtp::MtpDevice,
    question::Asked,
    transfers::{Transfer, TransferKey, TransferState, entry_touches_mounts},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in super::super) enum DeviceOp {
    Unlocking,
    Mounting,
    WaitingForTransfers,
    Syncing,
    Locking,
    Ejecting,
}

impl DeviceOp {
    pub(super) fn keeps_mounted_look(self) -> bool {
        matches!(
            self,
            Self::WaitingForTransfers | Self::Syncing | Self::Locking | Self::Ejecting
        )
    }

    pub(super) fn from_phase(phase: OpPhase) -> Self {
        match phase {
            OpPhase::Syncing => Self::Syncing,
            OpPhase::Unmounting | OpPhase::Ejecting => Self::Ejecting,
            OpPhase::Locking => Self::Locking,
        }
    }
}

static NEXT_BUSY_TOKEN: AtomicU64 = AtomicU64::new(1);

pub(super) fn next_busy_token() -> u64 {
    NEXT_BUSY_TOKEN.fetch_add(1, Ordering::Relaxed)
}

#[derive(Clone)]
pub(in super::super) enum DeviceMessage {
    Busy(String, u64, Option<DeviceOp>),
    Phase(String, u64, DeviceOp),
    UnlockPromptClosed(String),
    BusyPromptOpened(String, Asked),
    BusyPromptClosed(String),
    QueueRemoval(PendingRequest, PendingReason),
    TransfersChanged,
}

#[derive(Debug, Default)]
pub(in super::super) struct BusyDevices {
    active: HashMap<String, (u64, DeviceOp)>,
}

impl BusyDevices {
    pub(super) fn start(&mut self, path: &str, op: DeviceOp) -> Option<u64> {
        if self.active.contains_key(path) {
            return None;
        }
        let token = next_busy_token();
        self.active.insert(path.to_owned(), (token, op));
        Some(token)
    }

    pub(super) fn apply(&mut self, path: String, token: u64, op: Option<DeviceOp>) {
        match op {
            Some(op) => {
                self.active.insert(path, (token, op));
            }
            None => {
                if self
                    .active
                    .get(&path)
                    .is_some_and(|&(active, _)| active == token)
                {
                    self.active.remove(&path);
                }
            }
        }
    }

    pub(super) fn update_phase(&mut self, path: &str, token: u64, op: DeviceOp) {
        if let Some(entry) = self.active.get_mut(path)
            && entry.0 == token
        {
            entry.1 = op;
        }
    }

    pub(super) fn prune(&mut self, volumes: &[Volume], mtp_devices: &[MtpDevice]) -> Vec<String> {
        let gone: Vec<String> = self
            .active
            .keys()
            .filter(|path| !device_path_present(path, volumes, mtp_devices))
            .cloned()
            .collect();
        for path in &gone {
            self.active.remove(path);
        }
        gone
    }

    pub(super) fn op(&self, path: &str) -> Option<DeviceOp> {
        self.active.get(path).map(|&(_, op)| op)
    }

    pub(super) fn is_busy(&self, path: &str) -> bool {
        self.active.contains_key(path)
    }
}

#[derive(Default)]
pub(in super::super) struct DevicePrompts {
    unlock: HashMap<String, Asked>,
    busy: HashMap<String, Asked>,
}

impl DevicePrompts {
    pub(super) fn has_unlock(&self, path: &str) -> bool {
        self.unlock.contains_key(path)
    }

    pub(super) fn insert_unlock(&mut self, path: String, asked: Asked) {
        if let Some(previous) = self.unlock.insert(path, asked) {
            previous.dismiss();
        }
    }

    pub(super) fn remove_unlock(&mut self, path: &str) {
        self.unlock.remove(path);
    }

    pub(super) fn insert_busy(&mut self, path: String, asked: Asked, present: bool) {
        if !present {
            asked.dismiss();
            return;
        }
        if let Some(previous) = self.busy.insert(path, asked) {
            previous.dismiss();
        }
    }

    pub(super) fn remove_busy(&mut self, path: &str) {
        self.busy.remove(path);
    }

    pub(super) fn prune(&mut self, volumes: &[Volume], mtp_devices: &[MtpDevice]) {
        let gone_unlock: Vec<String> = self
            .unlock
            .keys()
            .filter(|path| {
                !volumes.iter().any(|volume| {
                    volume.object_path.as_str() == path.as_str() && volume.is_locked()
                })
            })
            .cloned()
            .collect();
        for path in gone_unlock {
            if let Some(asked) = self.unlock.remove(&path) {
                asked.dismiss();
            }
        }
        let gone_busy: Vec<String> = self
            .busy
            .keys()
            .filter(|path| !device_path_present(path, volumes, mtp_devices))
            .cloned()
            .collect();
        for path in gone_busy {
            if let Some(asked) = self.busy.remove(&path) {
                asked.dismiss();
            }
        }
    }
}

fn device_path_present(path: &str, volumes: &[Volume], mtp_devices: &[MtpDevice]) -> bool {
    if let Some(mtp_id) = path.strip_prefix(MTP_KEY_PREFIX) {
        return mtp_devices.iter().any(|device| device.id == mtp_id);
    }
    volumes
        .iter()
        .any(|volume| volume.object_path.as_str() == path)
}

pub(in super::super) struct DeviceWatch {
    drives: u64,
    mtp: u64,
    transfers: u64,
}

impl DeviceWatch {
    pub(in super::super) fn disconnect(&self, shell: &Shell) {
        shell.drives.disconnect(self.drives);
        shell.mtp.disconnect(self.mtp);
        shell.transfers.unfollow(self.transfers);
    }
}

pub(in super::super) fn watch(shell: &Shell, sender: &Sender<Message>) -> DeviceWatch {
    let drives_sender = sender.clone();
    let drives = shell.drives.connect(move |before, now| {
        if meridian_drives::external_volumes_in(before) != meridian_drives::external_volumes_in(now)
        {
            drives_sender.send(Message::Refresh);
        }
    });
    let mtp_sender = sender.clone();
    let mtp = shell.mtp.connect(move || {
        mtp_sender.send(Message::Refresh);
    });
    let transfers_sender = sender.clone();
    let transfers = shell.transfers.follow(move || {
        transfers_sender.send(Message::Device(DeviceMessage::TransfersChanged));
    });
    DeviceWatch {
        drives,
        mtp,
        transfers,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in super::super) enum PendingReason {
    WhenFinished,
    AfterCancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BusyAction {
    Eject,
    Lock,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum PendingTarget {
    Volume {
        object_path: String,
        action: BusyAction,
    },
    Mtp {
        id: String,
    },
}

impl PendingTarget {
    pub(super) fn action(&self) -> BusyAction {
        match self {
            Self::Volume { action, .. } => *action,
            Self::Mtp { .. } => BusyAction::Eject,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in super::super) struct PendingRequest {
    pub(super) busy_path: String,
    pub(super) dock_key: String,
    pub(super) drive_name: String,
    pub(super) mounts: Vec<PathBuf>,
    pub(super) target: PendingTarget,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PendingRemoval {
    pub(super) request: PendingRequest,
    pub(super) reason: PendingReason,
    pub(super) watched: Vec<TransferKey>,
    pub(super) token: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PendingDecision {
    Wait,
    Proceed,
    AbortFailed,
    AbortCanceled,
}

#[derive(Debug, Default)]
pub(in super::super) struct PendingRemovals {
    entries: Vec<PendingRemoval>,
}

impl PendingRemovals {
    pub(super) fn insert(&mut self, pending: PendingRemoval) {
        self.entries
            .retain(|kept| kept.request.busy_path != pending.request.busy_path);
        self.entries.push(pending);
    }

    pub(super) fn prune(&mut self, volumes: &[Volume], mtp_devices: &[MtpDevice]) {
        self.entries
            .retain(|entry| device_path_present(&entry.request.busy_path, volumes, mtp_devices));
    }

    pub(super) fn take_resolved(
        &mut self,
        all: &[Transfer],
    ) -> Vec<(PendingRemoval, PendingDecision)> {
        let mut kept = Vec::with_capacity(self.entries.len());
        let mut resolved = Vec::new();
        for mut entry in std::mem::take(&mut self.entries) {
            match evaluate_pending(&mut entry, all) {
                PendingDecision::Wait => kept.push(entry),
                decision => resolved.push((entry, decision)),
            }
        }
        self.entries = kept;
        resolved
    }
}

fn evaluate_pending(pending: &mut PendingRemoval, all: &[Transfer]) -> PendingDecision {
    let mut has_active = false;
    for entry in all {
        if entry.state.is_active() && entry_touches_mounts(entry, &pending.request.mounts) {
            has_active = true;
            if !pending.watched.contains(&entry.key) {
                pending.watched.push(entry.key.clone());
            }
        }
    }
    if pending.reason == PendingReason::AfterCancel {
        return if has_active {
            PendingDecision::Wait
        } else {
            PendingDecision::Proceed
        };
    }
    let mut remaining = Vec::with_capacity(pending.watched.len());
    for key in std::mem::take(&mut pending.watched) {
        let Some(entry) = all.iter().find(|entry| entry.key == key) else {
            return PendingDecision::AbortFailed;
        };
        match entry.state {
            TransferState::Failed => return PendingDecision::AbortFailed,
            TransferState::Cancelled => return PendingDecision::AbortCanceled,
            TransferState::Done => {}
            TransferState::Running | TransferState::Waiting | TransferState::Paused => {
                remaining.push(key);
            }
        }
    }
    pending.watched = remaining;
    if has_active || !pending.watched.is_empty() {
        PendingDecision::Wait
    } else {
        PendingDecision::Proceed
    }
}
