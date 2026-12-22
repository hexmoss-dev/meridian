//! External and removable drives in the dock before the Trash: mounted
//! volumes appear at full strength and open directly, unmounted volumes appear
//! dimmed and mount on click, and locked encrypted volumes open a passphrase
//! prompt to unlock and mount.

use std::{
    cell::Cell,
    collections::HashMap,
    path::{Path, PathBuf},
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use meridian_drives::{DriveError, LockOutcome, OpPhase, RemoveOutcome, Volume, VolumeState};
use meridian_locale::tr;
use meridian_toolkit::Sender;
use zbus::zvariant::Value;

use super::{Message, Row};
use crate::{
    Shell,
    apps::Face,
    mtp::{MtpDevice, MtpError, MtpState},
    notify,
    question::{Answer, Asked, Choice, ChoiceQuestion, Question, Typed},
    transfers::{Transfer, TransferKey, TransferState, entry_touches_mounts},
};

/// Prefix before a volume's `UDisks2` block object path in its dock item key.
pub(super) const DEVICE_KEY: &str = "device:";
const MTP_KEY_PREFIX: &str = "mtp:";
pub(super) const MTP_DEVICE_KEY: &str = "device:mtp:";
const ENCRYPTED_REMOVABLE_ICON: &str = "drive-removable-media-encrypted";
const ENCRYPTED_HARDDISK_ICON: &str = "drive-harddisk-encrypted";
const FALLBACK_LOCK_BADGE: &str = "changes-prevent-symbolic";
/// Delay before a syncing/ejecting operation posts a "Writing data" warning.
const SLOW_FLUSH_DELAY: Duration = Duration::from_secs(1);
/// Maximum transfer titles listed in the active-transfers eject prompt.
const MAX_LISTED_TRANSFERS: usize = 4;

pub(super) struct ShownDevice {
    pub face: Face,
    pub badge: Option<Face>,
    pub name: String,
    pub dimmed: bool,
    pub spinning: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DeviceOp {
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

    fn from_phase(phase: OpPhase) -> Self {
        match phase {
            OpPhase::Syncing => Self::Syncing,
            OpPhase::Unmounting | OpPhase::Ejecting => Self::Ejecting,
            OpPhase::Locking => Self::Locking,
        }
    }
}

static NEXT_BUSY_TOKEN: AtomicU64 = AtomicU64::new(1);

fn next_busy_token() -> u64 {
    NEXT_BUSY_TOKEN.fetch_add(1, Ordering::Relaxed)
}

#[derive(Clone)]
pub(super) enum DeviceMessage {
    Busy(String, u64, Option<DeviceOp>),
    Phase(String, u64, DeviceOp),
    UnlockPromptClosed(String),
    BusyPromptOpened(String, Asked),
    BusyPromptClosed(String),
    QueueRemoval(PendingRequest, PendingReason),
    TransfersChanged,
}

#[derive(Debug, Default)]
pub(super) struct BusyDevices {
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
pub(super) struct DevicePrompts {
    unlock: HashMap<String, Asked>,
    busy: HashMap<String, Asked>,
}

impl DevicePrompts {
    fn has_unlock(&self, path: &str) -> bool {
        self.unlock.contains_key(path)
    }

    fn insert_unlock(&mut self, path: String, asked: Asked) {
        if let Some(previous) = self.unlock.insert(path, asked) {
            previous.dismiss();
        }
    }

    fn remove_unlock(&mut self, path: &str) {
        self.unlock.remove(path);
    }

    fn insert_busy(&mut self, path: String, asked: Asked, present: bool) {
        if !present {
            asked.dismiss();
            return;
        }
        if let Some(previous) = self.busy.insert(path, asked) {
            previous.dismiss();
        }
    }

    fn remove_busy(&mut self, path: &str) {
        self.busy.remove(path);
    }

    fn prune(&mut self, volumes: &[Volume], mtp_devices: &[MtpDevice]) {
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

pub(super) struct DeviceWatch {
    drives: u64,
    mtp: u64,
    transfers: u64,
}

impl DeviceWatch {
    pub(super) fn disconnect(&self, shell: &Shell) {
        shell.drives.disconnect(self.drives);
        shell.mtp.disconnect(self.mtp);
        shell.transfers.unfollow(self.transfers);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PendingReason {
    WhenFinished,
    AfterCancel,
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
    fn action(&self) -> BusyAction {
        match self {
            Self::Volume { action, .. } => *action,
            Self::Mtp { .. } => BusyAction::Eject,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PendingRequest {
    busy_path: String,
    dock_key: String,
    drive_name: String,
    mounts: Vec<PathBuf>,
    target: PendingTarget,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PendingRemoval {
    request: PendingRequest,
    reason: PendingReason,
    watched: Vec<TransferKey>,
    token: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PendingDecision {
    Wait,
    Proceed,
    AbortFailed,
    AbortCanceled,
}

#[derive(Debug, Default)]
pub(super) struct PendingRemovals {
    entries: Vec<PendingRemoval>,
}

impl PendingRemovals {
    fn insert(&mut self, pending: PendingRemoval) {
        self.entries
            .retain(|kept| kept.request.busy_path != pending.request.busy_path);
        self.entries.push(pending);
    }

    fn prune(&mut self, volumes: &[Volume], mtp_devices: &[MtpDevice]) {
        self.entries
            .retain(|entry| device_path_present(&entry.request.busy_path, volumes, mtp_devices));
    }

    fn take_resolved(&mut self, all: &[Transfer]) -> Vec<(PendingRemoval, PendingDecision)> {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DeviceMenuEntry {
    Open,
    Unlock,
    Mount,
    Lock,
    Eject,
    Unmount,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BusyAction {
    Eject,
    Lock,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ClickAction {
    OpenPath(PathBuf),
    MountAndOpen,
    PromptUnlock,
    IgnoreBusy,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum UnlockEffect {
    OpenPath(PathBuf),
    RetryInline(String),
    Close,
    NotifyError { summary: String, body: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum DriveEffect {
    Notify {
        replaces: u32,
        summary: String,
        body: String,
    },
    AskForce {
        close_notice: u32,
        pids: Vec<u32>,
    },
    CloseNotice(u32),
    None,
}

fn volume_of(shell: &Shell, key: &str) -> Option<Volume> {
    shell.drives.find(key.strip_prefix(DEVICE_KEY)?)
}

fn mtp_busy_path(id: &str) -> String {
    format!("{MTP_KEY_PREFIX}{id}")
}

fn mtp_of(shell: &Shell, key: &str) -> Option<MtpDevice> {
    shell.mtp.find(key.strip_prefix(MTP_DEVICE_KEY)?)
}

fn mtp_by_busy_path(shell: &Shell, path: &str) -> Option<MtpDevice> {
    shell.mtp.find(path.strip_prefix(MTP_KEY_PREFIX)?)
}

pub(super) fn keys(shell: &Shell) -> Vec<String> {
    shell
        .drives
        .volumes()
        .into_iter()
        .map(|volume| format!("{DEVICE_KEY}{}", volume.object_path.as_str()))
        .chain(
            shell
                .mtp
                .devices()
                .into_iter()
                .map(|device| format!("{MTP_DEVICE_KEY}{}", device.id)),
        )
        .collect()
}

fn push_unique(names: &mut Vec<String>, candidate: &str) {
    if !candidate.is_empty() && !names.iter().any(|existing| existing == candidate) {
        names.push(candidate.to_owned());
    }
}

pub(super) fn drive_icon_names(volume: &Volume) -> Vec<String> {
    let mut names = Vec::with_capacity(4);
    if volume.is_locked() {
        if volume.icon != ENCRYPTED_HARDDISK_ICON {
            push_unique(&mut names, &volume.icon);
        }
        if volume.removable {
            push_unique(&mut names, ENCRYPTED_REMOVABLE_ICON);
            push_unique(&mut names, ENCRYPTED_HARDDISK_ICON);
            push_unique(&mut names, "drive-removable-media");
            push_unique(&mut names, "drive-harddisk");
        } else {
            push_unique(&mut names, ENCRYPTED_HARDDISK_ICON);
            push_unique(&mut names, "drive-harddisk");
            push_unique(&mut names, "drive-removable-media");
        }
        return names;
    }
    push_unique(&mut names, &volume.icon);
    if volume.removable {
        push_unique(&mut names, "drive-removable-media");
        push_unique(&mut names, "drive-harddisk");
    } else {
        push_unique(&mut names, "drive-harddisk");
        push_unique(&mut names, "drive-removable-media");
    }
    names
}

fn theme_has_encrypted_drive_icon(volume: &Volume) -> bool {
    let theme = meridian_icons::IconTheme::cached(&meridian_apps::theme_name());
    let primary = if volume.removable {
        ENCRYPTED_REMOVABLE_ICON
    } else {
        ENCRYPTED_HARDDISK_ICON
    };
    theme.find(primary, 48, 1).is_some() || theme.find(ENCRYPTED_HARDDISK_ICON, 48, 1).is_some()
}

fn op_display_name(name: &str, op: Option<DeviceOp>) -> String {
    match op {
        Some(DeviceOp::WaitingForTransfers) => tr!("drive-waiting-for-transfers", drive = name),
        Some(DeviceOp::Syncing) => tr!("drive-syncing", drive = name),
        Some(DeviceOp::Locking) => tr!("drive-locking", drive = name),
        Some(DeviceOp::Ejecting) => tr!("drive-ejecting", drive = name),
        Some(DeviceOp::Unlocking | DeviceOp::Mounting) | None => name.to_owned(),
    }
}

pub(super) fn shown_for_with_encrypted_icon(
    volume: &Volume,
    has_encrypted_icon: bool,
    op: Option<DeviceOp>,
) -> ShownDevice {
    let spinning = op.is_some();
    let badge = (!spinning && volume.is_locked() && !has_encrypted_icon)
        .then(|| Face::Named(FALLBACK_LOCK_BADGE.to_owned()));
    ShownDevice {
        face: Face::Themed(drive_icon_names(volume)),
        badge,
        name: op_display_name(&volume.name, op),
        dimmed: !volume.is_mounted() && !op.is_some_and(DeviceOp::keeps_mounted_look),
        spinning,
    }
}

pub(super) fn shown_for(volume: &Volume, op: Option<DeviceOp>) -> ShownDevice {
    let has_encrypted_icon = volume.is_locked() && theme_has_encrypted_drive_icon(volume);
    shown_for_with_encrypted_icon(volume, has_encrypted_icon, op)
}

fn is_generic_folder_icon(name: &str) -> bool {
    name == "folder" || name.starts_with("folder-") || name == "inode-directory"
}

pub(super) fn mtp_icon_names(icon_name: &str) -> Vec<String> {
    let mut names = Vec::with_capacity(4);
    let trimmed = icon_name.trim();
    let base = trimmed.strip_suffix("-symbolic").unwrap_or(trimmed);
    if !base.is_empty() && !is_generic_folder_icon(base) {
        push_unique(&mut names, base);
    }
    push_unique(&mut names, "phone");
    push_unique(&mut names, "multimedia-player");
    push_unique(&mut names, "drive-removable-media");
    names
}

pub(super) fn shown_for_mtp(device: &MtpDevice, op: Option<DeviceOp>) -> ShownDevice {
    ShownDevice {
        face: Face::Themed(mtp_icon_names(&device.icon_name)),
        badge: None,
        name: op_display_name(&device.name, op),
        dimmed: !device.is_mounted() && !op.is_some_and(DeviceOp::keeps_mounted_look),
        spinning: op.is_some(),
    }
}

pub(super) fn shown(shell: &Shell, key: &str, op: Option<DeviceOp>) -> Option<ShownDevice> {
    if let Some(volume) = volume_of(shell, key) {
        return Some(shown_for(&volume, op));
    }
    let device = mtp_of(shell, key)?;
    Some(shown_for_mtp(&device, op))
}

pub(super) fn menu_entries_for(volume: &Volume, has_siblings: bool) -> Vec<DeviceMenuEntry> {
    let can_eject_drive = volume.can_safely_remove() && !has_siblings;
    let unlocked_encrypted = volume.is_unlocked_encrypted();
    match volume.state {
        VolumeState::Mounted { .. } => {
            let mut items = vec![DeviceMenuEntry::Open];
            if unlocked_encrypted {
                items.push(DeviceMenuEntry::Lock);
            }
            items.push(if can_eject_drive {
                DeviceMenuEntry::Eject
            } else {
                DeviceMenuEntry::Unmount
            });
            items
        }
        VolumeState::Unmounted => {
            let mut items = vec![DeviceMenuEntry::Mount];
            if unlocked_encrypted {
                items.push(DeviceMenuEntry::Lock);
            }
            if can_eject_drive {
                items.push(DeviceMenuEntry::Eject);
            }
            items
        }
        VolumeState::Locked => {
            let mut items = vec![DeviceMenuEntry::Unlock];
            if can_eject_drive {
                items.push(DeviceMenuEntry::Eject);
            }
            items
        }
    }
}

pub(super) fn menu_entries_for_mtp(device: &MtpDevice) -> Vec<DeviceMenuEntry> {
    match device.state {
        MtpState::Mounted { .. } => vec![DeviceMenuEntry::Open, DeviceMenuEntry::Unmount],
        MtpState::Discovered => vec![DeviceMenuEntry::Mount],
    }
}

pub(super) fn menu_entries(shell: &Shell, key: &str) -> Vec<DeviceMenuEntry> {
    if let Some(volume) = volume_of(shell, key) {
        let siblings = shell.drives.has_active_siblings(&volume);
        return menu_entries_for(&volume, siblings);
    }
    let Some(device) = mtp_of(shell, key) else {
        return Vec::new();
    };
    menu_entries_for_mtp(&device)
}

pub(super) fn watch(shell: &Shell, sender: &Sender<Message>) -> DeviceWatch {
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

fn click_action_for(volume: &Volume, busy: bool) -> ClickAction {
    if busy {
        return ClickAction::IgnoreBusy;
    }
    match &volume.state {
        VolumeState::Mounted { mount_point, .. } => ClickAction::OpenPath(mount_point.clone()),
        VolumeState::Unmounted => ClickAction::MountAndOpen,
        VolumeState::Locked => ClickAction::PromptUnlock,
    }
}

fn click_action_for_mtp(device: &MtpDevice, busy: bool) -> ClickAction {
    if busy {
        return ClickAction::IgnoreBusy;
    }
    match &device.state {
        MtpState::Mounted { mount_path, .. } => ClickAction::OpenPath(mount_path.clone()),
        MtpState::Discovered => ClickAction::MountAndOpen,
    }
}

fn dispatch_mtp_click(
    device: MtpDevice,
    busy: bool,
    open_path: impl FnOnce(PathBuf),
    start_mount: impl FnOnce(MtpDevice, bool),
) -> bool {
    match click_action_for_mtp(&device, busy) {
        ClickAction::IgnoreBusy | ClickAction::PromptUnlock => false,
        ClickAction::OpenPath(mount_path) => {
            open_path(mount_path);
            true
        }
        ClickAction::MountAndOpen => {
            start_mount(device, true);
            true
        }
    }
}

fn unlock_question(volume: &Volume) -> Question {
    Question {
        heading: tr!("unlock-drive", drive = &volume.name),
        body: tr!("enter-drive-passphrase", drive = &volume.name),
        answer: tr!("unlock-3"),
        kind: Answer::Suggested,
        answer_by_default: true,
        typed: Typed::Password,
    }
}

fn unlock_effect(name: &str, outcome: Result<PathBuf, DriveError>) -> UnlockEffect {
    match outcome {
        Ok(path) => UnlockEffect::OpenPath(path),
        Err(DriveError::WrongPassphrase) => UnlockEffect::RetryInline(tr!("incorrect-passphrase")),
        Err(DriveError::Canceled) => UnlockEffect::Close,
        Err(error) => UnlockEffect::NotifyError {
            summary: tr!("drive-was-not-unlocked", drive = name),
            body: error.to_string(),
        },
    }
}

fn active_transfers_question(
    name: &str,
    action: BusyAction,
    active: &[Transfer],
) -> ChoiceQuestion {
    let lead = match action {
        BusyAction::Eject => tr!("wait-for-transfers-to-eject"),
        BusyAction::Lock => tr!("wait-for-transfers-to-lock"),
    };
    let mut lines = vec![lead];
    for entry in active.iter().take(MAX_LISTED_TRANSFERS) {
        lines.push(entry.title.clone());
    }
    if active
        .iter()
        .any(|entry| entry.state == TransferState::Paused)
    {
        lines.push(tr!("paused-transfers-warning"));
    }
    let (wait_label, cancel_label) = match action {
        BusyAction::Eject => (
            tr!("eject-when-finished"),
            tr!("cancel-transfers-and-eject"),
        ),
        BusyAction::Lock => (tr!("lock-when-finished"), tr!("cancel-transfers-and-lock")),
    };
    ChoiceQuestion {
        heading: tr!("drive-has-active-transfers", drive = name),
        body: lines.join("\n"),
        cancel: tr!("keep-copying"),
        choices: vec![
            Choice {
                label: wait_label,
                kind: Answer::Suggested,
                by_default: true,
            },
            Choice {
                label: cancel_label,
                kind: Answer::Destructive,
                by_default: false,
            },
        ],
    }
}

fn remove_effect(
    name: &str,
    outcome: Result<RemoveOutcome, DriveError>,
    forced: bool,
    slow_id: u32,
) -> DriveEffect {
    match outcome {
        Ok(RemoveOutcome::Ejected | RemoveOutcome::Unmounted) if slow_id != 0 => {
            DriveEffect::Notify {
                replaces: slow_id,
                summary: tr!("drive-safe-to-remove", drive = name),
                body: String::new(),
            }
        }
        Err(DriveError::Canceled) if slow_id != 0 => DriveEffect::CloseNotice(slow_id),
        Ok(RemoveOutcome::Ejected | RemoveOutcome::Unmounted) | Err(DriveError::Canceled) => {
            DriveEffect::None
        }
        Ok(RemoveOutcome::UnmountedSiblingsRemain) => DriveEffect::Notify {
            replaces: slow_id,
            summary: tr!("drive-unmounted-siblings-remain", drive = name),
            body: tr!("other-partitions-still-mounted"),
        },
        Err(DriveError::Busy(pids)) if !forced => DriveEffect::AskForce {
            close_notice: slow_id,
            pids,
        },
        Err(DriveError::Busy(_)) => DriveEffect::Notify {
            replaces: slow_id,
            summary: tr!("drive-was-not-taken-out", drive = name),
            body: tr!("apps-still-use-it"),
        },
        Err(error) => DriveEffect::Notify {
            replaces: slow_id,
            summary: tr!("drive-was-not-taken-out", drive = name),
            body: error.to_string(),
        },
    }
}

fn lock_effect(
    name: &str,
    outcome: Result<LockOutcome, DriveError>,
    forced: bool,
    slow_id: u32,
) -> DriveEffect {
    match outcome {
        Ok(LockOutcome::Locked) => DriveEffect::Notify {
            replaces: slow_id,
            summary: tr!("drive-locked", drive = name),
            body: String::new(),
        },
        Ok(LockOutcome::AlreadyLocked) | Err(DriveError::Canceled) if slow_id != 0 => {
            DriveEffect::CloseNotice(slow_id)
        }
        Ok(LockOutcome::AlreadyLocked) | Err(DriveError::Canceled) => DriveEffect::None,
        Err(DriveError::Busy(pids)) if !forced => DriveEffect::AskForce {
            close_notice: slow_id,
            pids,
        },
        Err(DriveError::Busy(_)) => DriveEffect::Notify {
            replaces: slow_id,
            summary: tr!("drive-was-not-locked", drive = name),
            body: tr!("apps-still-use-it"),
        },
        Err(error) => DriveEffect::Notify {
            replaces: slow_id,
            summary: tr!("drive-was-not-locked", drive = name),
            body: error.to_string(),
        },
    }
}

fn mtp_unmount_effect(
    name: &str,
    outcome: Result<(), MtpError>,
    forced: bool,
    slow_id: u32,
) -> DriveEffect {
    match outcome {
        Ok(()) if slow_id != 0 => DriveEffect::Notify {
            replaces: slow_id,
            summary: tr!("drive-safe-to-remove", drive = name),
            body: String::new(),
        },
        Ok(()) => DriveEffect::None,
        Err(MtpError::Busy(_)) if !forced => DriveEffect::AskForce {
            close_notice: slow_id,
            pids: Vec::new(),
        },
        Err(MtpError::Busy(_)) => DriveEffect::Notify {
            replaces: slow_id,
            summary: tr!("drive-was-not-taken-out", drive = name),
            body: tr!("apps-still-use-it"),
        },
        Err(error) => DriveEffect::Notify {
            replaces: slow_id,
            summary: tr!("drive-was-not-taken-out", drive = name),
            body: error.to_string(),
        },
    }
}

struct SlowFlushGuard {
    done: Rc<Cell<bool>>,
    notice_id: Rc<Cell<u32>>,
    _timer: meridian_loop::Source,
}

impl SlowFlushGuard {
    fn start(drive_name: String) -> Self {
        let done = Rc::new(Cell::new(false));
        let notice_id = Rc::new(Cell::new(0));
        let timer_done = Rc::clone(&done);
        let timer_id = Rc::clone(&notice_id);
        let timer = meridian_loop::after(SLOW_FLUSH_DELAY, move || {
            if timer_done.get() {
                return;
            }
            let summary = tr!("writing-data-to-drive", drive = &drive_name);
            let body = tr!("do-not-unplug-drive");
            let post_done = Rc::clone(&timer_done);
            let post_id = Rc::clone(&timer_id);
            meridian_loop::spawn(async move {
                let notice = notify::Notice {
                    app: &tr!("drives"),
                    replaces: 0,
                    icon: "drive-removable-media-symbolic",
                    summary: &summary,
                    body: &body,
                    actions: &[],
                    hints: HashMap::from([("transient", Value::from(true))]),
                };
                match notify::post(notice).await {
                    Ok(id) if post_done.get() => close_notice(id),
                    Ok(id) => post_id.set(id),
                    Err(error) => tracing::warn!("drive notification was not posted: {error}"),
                }
            });
        });
        Self {
            done,
            notice_id,
            _timer: timer,
        }
    }

    fn finish(self) -> u32 {
        self.done.set(true);
        self.notice_id.get()
    }
}

impl Row {
    pub(super) fn device_op(&self, key: &str) -> Option<DeviceOp> {
        let path = key.strip_prefix(DEVICE_KEY)?;
        self.busy_devices.op(path)
    }

    pub(super) fn handle_device_message(&mut self, message: DeviceMessage) {
        match message {
            DeviceMessage::Busy(path, token, op) => {
                let key = format!("{DEVICE_KEY}{path}");
                self.busy_devices.apply(path, token, op);
                self.update_item(&key);
            }
            DeviceMessage::Phase(path, token, op) => {
                let key = format!("{DEVICE_KEY}{path}");
                self.busy_devices.update_phase(&path, token, op);
                self.update_item(&key);
            }
            DeviceMessage::UnlockPromptClosed(path) => self.device_prompts.remove_unlock(&path),
            DeviceMessage::BusyPromptOpened(path, asked) => {
                let present = self.shell.drives.find(&path).is_some()
                    || mtp_by_busy_path(&self.shell, &path).is_some();
                self.device_prompts.insert_busy(path, asked, present);
            }
            DeviceMessage::BusyPromptClosed(path) => self.device_prompts.remove_busy(&path),
            DeviceMessage::QueueRemoval(request, reason) => {
                self.queue_or_run_pending(request, reason);
            }
            DeviceMessage::TransfersChanged => self.advance_pending_removals(),
        }
    }

    pub(super) fn prune_device_state(&mut self) {
        let volumes = self.shell.drives.volumes();
        let mtp_devices = self.shell.mtp.devices();
        self.device_prompts.prune(&volumes, &mtp_devices);
        self.pending_removals.prune(&volumes, &mtp_devices);
        let _ = self.busy_devices.prune(&volumes, &mtp_devices);
    }

    pub(super) fn open_device(&mut self, key: &str) {
        if let Some(volume) = volume_of(&self.shell, key) {
            let busy = self.busy_devices.is_busy(volume.object_path.as_str());
            match click_action_for(&volume, busy) {
                ClickAction::IgnoreBusy => {}
                ClickAction::OpenPath(mount_point) => {
                    self.hop(key);
                    crate::apps::open_uri(&meridian_desktop::exec::uri_of_path(&mount_point));
                }
                ClickAction::MountAndOpen => {
                    self.hop(key);
                    self.start_mount(key, volume, true);
                }
                ClickAction::PromptUnlock => {
                    self.hop(key);
                    self.unlock_device(key);
                }
            }
            return;
        }
        let Some(device) = mtp_of(&self.shell, key) else {
            return;
        };
        let busy = self.busy_devices.is_busy(&mtp_busy_path(&device.id));
        if dispatch_mtp_click(
            device,
            busy,
            |mount_path| {
                crate::apps::open_uri(&meridian_desktop::exec::uri_of_path(&mount_path));
            },
            |device, open_after| self.start_mtp_mount(key, device, open_after),
        ) {
            self.hop(key);
        }
    }

    pub(super) fn unlock_device(&mut self, key: &str) {
        let Some(volume) = volume_of(&self.shell, key) else {
            return;
        };
        if !volume.is_locked() {
            return;
        }
        let path = volume.object_path.as_str().to_owned();
        if self.busy_devices.is_busy(&path) || self.device_prompts.has_unlock(&path) {
            return;
        }
        let submit_sender = self.sender.clone();
        let left_sender = self.sender.clone();
        let submit_path = path.clone();
        let left_path = path.clone();
        let asked = unlock_question(&volume).ask_until_done(
            &self.shell.questions,
            move |passphrase, asked| {
                let volume = volume.clone();
                let sender = submit_sender.clone();
                let path = submit_path.clone();
                let token = next_busy_token();
                sender.send(Message::Device(DeviceMessage::Busy(
                    path.clone(),
                    token,
                    Some(DeviceOp::Unlocking),
                )));
                meridian_loop::spawn(async move {
                    let outcome =
                        meridian_drives::unlock_and_mount(&volume, passphrase.as_str()).await;
                    sender.send(Message::Device(DeviceMessage::Busy(
                        path.clone(),
                        token,
                        None,
                    )));
                    apply_unlock_effect(&volume.name, outcome, &asked, &sender, path);
                });
            },
            move || {
                left_sender.send(Message::Device(DeviceMessage::UnlockPromptClosed(
                    left_path,
                )));
            },
        );
        self.device_prompts.insert_unlock(path, asked);
    }

    pub(super) fn mount_device(&mut self, key: &str) {
        if let Some(volume) = volume_of(&self.shell, key) {
            self.start_mount(key, volume, false);
            return;
        }
        let Some(device) = mtp_of(&self.shell, key) else {
            return;
        };
        self.start_mtp_mount(key, device, false);
    }

    fn start_mtp_mount(&mut self, key: &str, device: MtpDevice, open_after: bool) {
        let path = mtp_busy_path(&device.id);
        let Some(token) = self.busy_devices.start(&path, DeviceOp::Mounting) else {
            return;
        };
        self.update_item(key);
        let sender = self.sender.clone();
        meridian_loop::spawn(async move {
            let result = crate::mtp::mount(&device.uri).await;
            sender.send(Message::Device(DeviceMessage::Busy(path, token, None)));
            match result {
                Ok(info) if open_after && !info.mount_path.is_empty() => {
                    crate::apps::open_uri(&meridian_desktop::exec::uri_of_path(Path::new(
                        &info.mount_path,
                    )));
                }
                Ok(_) => {}
                Err(error) => tell_notice(
                    &tr!("drive-was-not-mounted", drive = &device.name),
                    &error.to_string(),
                ),
            }
        });
    }

    fn start_mount(&mut self, key: &str, volume: Volume, open_after: bool) {
        let path = volume.object_path.as_str().to_owned();
        let Some(token) = self.busy_devices.start(&path, DeviceOp::Mounting) else {
            return;
        };
        self.update_item(key);
        let sender = self.sender.clone();
        meridian_loop::spawn(async move {
            let result = meridian_drives::mount(&volume).await;
            sender.send(Message::Device(DeviceMessage::Busy(path, token, None)));
            match result {
                Ok(mount_path) if open_after => {
                    crate::apps::open_uri(&meridian_desktop::exec::uri_of_path(&mount_path));
                }
                Ok(_) | Err(DriveError::Canceled) => {}
                Err(error) => tell_notice(
                    &tr!("drive-was-not-mounted", drive = &volume.name),
                    &error.to_string(),
                ),
            }
        });
    }

    pub(super) fn eject_device(&mut self, key: &str) {
        if let Some(volume) = volume_of(&self.shell, key) {
            let path = volume.object_path.as_str().to_owned();
            if self.busy_devices.is_busy(&path) {
                return;
            }
            if !self.prompt_if_transfers_active(
                key,
                &path,
                &volume.name,
                volume.mount_points().to_vec(),
                PendingTarget::Volume {
                    object_path: path.clone(),
                    action: BusyAction::Eject,
                },
            ) {
                self.start_volume_remove(key, volume);
            }
            return;
        }
        let Some(device) = mtp_of(&self.shell, key) else {
            return;
        };
        let path = mtp_busy_path(&device.id);
        if self.busy_devices.is_busy(&path) {
            return;
        }
        let mounts = match &device.state {
            MtpState::Mounted { mount_path, .. } => vec![mount_path.clone()],
            MtpState::Discovered => Vec::new(),
        };
        if !self.prompt_if_transfers_active(
            key,
            &path,
            &device.name,
            mounts,
            PendingTarget::Mtp {
                id: device.id.clone(),
            },
        ) {
            self.start_mtp_unmount(key, device);
        }
    }

    fn prompt_if_transfers_active(
        &mut self,
        dock_key: &str,
        busy_path: &str,
        drive_name: &str,
        mounts: Vec<PathBuf>,
        target: PendingTarget,
    ) -> bool {
        let active = self.shell.transfers.active_for_mounts(&mounts);
        if active.is_empty() {
            return false;
        }
        let request = PendingRequest {
            busy_path: busy_path.to_owned(),
            dock_key: dock_key.to_owned(),
            drive_name: drive_name.to_owned(),
            mounts,
            target,
        };
        self.prompt_active_transfers(request, &active);
        true
    }

    fn start_volume_remove(&mut self, key: &str, volume: Volume) {
        let path = volume.object_path.as_str().to_owned();
        let Some(token) = self.busy_devices.start(&path, DeviceOp::Ejecting) else {
            return;
        };
        self.update_item(key);
        let snapshot = self.shell.drives.objects_snapshot();
        let shell = Rc::downgrade(&self.shell);
        let sender = self.sender.clone();
        spawn_volume_remove(shell, sender, volume, snapshot, (path, token), false);
    }

    fn start_mtp_unmount(&mut self, key: &str, device: MtpDevice) {
        let Some(mount_id) = device.mount_id().map(str::to_owned) else {
            return;
        };
        let path = mtp_busy_path(&device.id);
        let Some(token) = self.busy_devices.start(&path, DeviceOp::Ejecting) else {
            return;
        };
        self.update_item(key);
        let shell = Rc::downgrade(&self.shell);
        let sender = self.sender.clone();
        meridian_loop::spawn(async move {
            let guard = SlowFlushGuard::start(device.name.clone());
            let outcome = crate::mtp::unmount(&mount_id, false).await;
            let slow_id = guard.finish();
            sender.send(Message::Device(DeviceMessage::Busy(path, token, None)));
            handle_mtp_unmount_outcome(
                &shell,
                &sender,
                (device, mount_id),
                outcome,
                false,
                slow_id,
            );
        });
    }

    pub(super) fn lock_device(&mut self, key: &str) {
        let Some(volume) = volume_of(&self.shell, key) else {
            return;
        };
        let path = volume.object_path.as_str().to_owned();
        if self.busy_devices.is_busy(&path) {
            return;
        }
        if !self.prompt_if_transfers_active(
            key,
            &path,
            &volume.name,
            volume.mount_points().to_vec(),
            PendingTarget::Volume {
                object_path: path.clone(),
                action: BusyAction::Lock,
            },
        ) {
            self.start_volume_lock(key, volume);
        }
    }

    fn start_volume_lock(&mut self, key: &str, volume: Volume) {
        let path = volume.object_path.as_str().to_owned();
        let Some(token) = self.busy_devices.start(&path, DeviceOp::Locking) else {
            return;
        };
        self.update_item(key);
        let shell = Rc::downgrade(&self.shell);
        let sender = self.sender.clone();
        spawn_volume_lock(shell, sender, volume, path, token, false);
    }

    fn prompt_active_transfers(&mut self, request: PendingRequest, active: &[Transfer]) {
        let question =
            active_transfers_question(&request.drive_name, request.target.action(), active);
        let path = request.busy_path.clone();
        let choose_sender = self.sender.clone();
        let left_sender = self.sender.clone();
        let choose_path = path.clone();
        let left_path = path.clone();
        let asked = question.ask_or_leave(
            &self.shell.questions,
            move |index| {
                choose_sender.send(Message::Device(DeviceMessage::BusyPromptClosed(
                    choose_path,
                )));
                let reason = if index == 0 {
                    PendingReason::WhenFinished
                } else {
                    PendingReason::AfterCancel
                };
                choose_sender.send(Message::Device(DeviceMessage::QueueRemoval(
                    request, reason,
                )));
            },
            move || left_sender.send(Message::Device(DeviceMessage::BusyPromptClosed(left_path))),
        );
        self.device_prompts.insert_busy(path, asked, true);
    }

    fn queue_or_run_pending(&mut self, request: PendingRequest, reason: PendingReason) {
        let active = self.shell.transfers.active_for_mounts(&request.mounts);
        if reason == PendingReason::AfterCancel {
            for entry in &active {
                self.shell.transfers.cancel(&entry.key);
            }
        }
        if active.is_empty() {
            self.execute_pending_target(&request);
            return;
        }
        let op = match reason {
            PendingReason::WhenFinished => DeviceOp::WaitingForTransfers,
            PendingReason::AfterCancel => match request.target.action() {
                BusyAction::Eject => DeviceOp::Ejecting,
                BusyAction::Lock => DeviceOp::Locking,
            },
        };
        let Some(token) = self.busy_devices.start(&request.busy_path, op) else {
            return;
        };
        let key = request.dock_key.clone();
        let watched = active.into_iter().map(|entry| entry.key).collect();
        self.pending_removals.insert(PendingRemoval {
            request,
            reason,
            watched,
            token,
        });
        self.update_item(&key);
    }

    fn advance_pending_removals(&mut self) {
        let entries = self.shell.transfers.entries();
        for (pending, decision) in self.pending_removals.take_resolved(&entries) {
            self.busy_devices
                .apply(pending.request.busy_path.clone(), pending.token, None);
            self.update_item(&pending.request.dock_key);
            match decision {
                PendingDecision::Proceed => self.execute_pending_target(&pending.request),
                PendingDecision::AbortFailed => abort_pending_failed(&pending.request),
                PendingDecision::AbortCanceled | PendingDecision::Wait => {}
            }
        }
    }

    fn execute_pending_target(&mut self, request: &PendingRequest) {
        match &request.target {
            PendingTarget::Volume {
                object_path,
                action,
            } => {
                let Some(volume) = self.shell.drives.find(object_path) else {
                    return;
                };
                match action {
                    BusyAction::Eject => self.start_volume_remove(&request.dock_key, volume),
                    BusyAction::Lock => self.start_volume_lock(&request.dock_key, volume),
                }
            }
            PendingTarget::Mtp { id } => {
                if let Some(device) = self.shell.mtp.find(id) {
                    self.start_mtp_unmount(&request.dock_key, device);
                }
            }
        }
    }
}

fn abort_pending_failed(request: &PendingRequest) {
    let summary = match request.target.action() {
        BusyAction::Eject => tr!("drive-eject-canceled", drive = &request.drive_name),
        BusyAction::Lock => tr!("drive-lock-canceled", drive = &request.drive_name),
    };
    tell_notice(&summary, &tr!("queued-action-transfer-failed"));
}

fn phase_reporter(
    sender: &Sender<Message>,
    path: &str,
    token: u64,
) -> impl FnMut(OpPhase) + 'static {
    let phase_sender = sender.clone();
    let phase_path = path.to_owned();
    move |phase| {
        phase_sender.send(Message::Device(DeviceMessage::Phase(
            phase_path.clone(),
            token,
            DeviceOp::from_phase(phase),
        )));
    }
}

fn spawn_volume_remove(
    shell: std::rc::Weak<Shell>,
    sender: Sender<Message>,
    volume: Volume,
    snapshot: meridian_loop::bus::Objects,
    (path, token): (String, u64),
    forced: bool,
) {
    meridian_loop::spawn(async move {
        let guard = SlowFlushGuard::start(volume.name.clone());
        let on_phase = phase_reporter(&sender, &path, token);
        let outcome = meridian_drives::remove_with(&volume, &snapshot, forced, on_phase).await;
        let slow_id = guard.finish();
        sender.send(Message::Device(DeviceMessage::Busy(path, token, None)));
        let effect = remove_effect(&volume.name, outcome, forced, slow_id);
        apply_drive_effect(&shell, &sender, volume, effect, BusyAction::Eject).await;
    });
}

fn spawn_volume_lock(
    shell: std::rc::Weak<Shell>,
    sender: Sender<Message>,
    volume: Volume,
    path: String,
    token: u64,
    forced: bool,
) {
    meridian_loop::spawn(async move {
        let guard = SlowFlushGuard::start(volume.name.clone());
        let on_phase = phase_reporter(&sender, &path, token);
        let outcome = meridian_drives::lock_with(&volume, forced, on_phase).await;
        let slow_id = guard.finish();
        sender.send(Message::Device(DeviceMessage::Busy(path, token, None)));
        let effect = lock_effect(&volume.name, outcome, forced, slow_id);
        apply_drive_effect(&shell, &sender, volume, effect, BusyAction::Lock).await;
    });
}

fn apply_unlock_effect(
    name: &str,
    outcome: Result<PathBuf, DriveError>,
    asked: &Asked,
    sender: &Sender<Message>,
    path: String,
) {
    match unlock_effect(name, outcome) {
        UnlockEffect::OpenPath(mount_path) => {
            asked.finish();
            sender.send(Message::Device(DeviceMessage::UnlockPromptClosed(path)));
            crate::apps::open_uri(&meridian_desktop::exec::uri_of_path(&mount_path));
        }
        UnlockEffect::RetryInline(message) => asked.reject(message),
        UnlockEffect::Close => {
            asked.finish();
            sender.send(Message::Device(DeviceMessage::UnlockPromptClosed(path)));
        }
        UnlockEffect::NotifyError { summary, body } => {
            asked.finish();
            sender.send(Message::Device(DeviceMessage::UnlockPromptClosed(path)));
            tell_notice(&summary, &body);
        }
    }
}

async fn apply_drive_effect(
    shell: &std::rc::Weak<Shell>,
    sender: &Sender<Message>,
    volume: Volume,
    effect: DriveEffect,
    action: BusyAction,
) {
    match effect {
        DriveEffect::None => {}
        DriveEffect::CloseNotice(id) => close_notice(id),
        DriveEffect::Notify {
            replaces,
            summary,
            body,
        } => tell_notice_replacing(replaces, &summary, &body),
        DriveEffect::AskForce {
            close_notice: id,
            pids,
        } => {
            if id != 0 {
                close_notice(id);
            }
            if let Some(shell) = shell.upgrade() {
                ask_while_busy(&shell, sender.clone(), volume, pids, action).await;
            }
        }
    }
}

async fn ask_while_busy(
    shell: &Rc<Shell>,
    sender: Sender<Message>,
    volume: Volume,
    pids: Vec<u32>,
    action: BusyAction,
) {
    let apps = meridian_loop::off_thread(move || {
        pids.into_iter()
            .filter_map(crate::apps::app_of)
            .collect::<Vec<_>>()
    })
    .await
    .unwrap_or_default();
    let path = volume.object_path.as_str().to_owned();
    if shell.drives.find(&path).is_none() {
        return;
    }
    let body = std::iter::once(tr!("apps-still-have-files-open-on"))
        .chain(app_names(shell, apps))
        .collect::<Vec<_>>()
        .join("\n");
    let answer = match action {
        BusyAction::Eject => tr!("take-out-anyway"),
        BusyAction::Lock => tr!("lock-anyway"),
    };
    let question = Question {
        heading: tr!("drive-is-in-use", drive = &volume.name),
        body,
        answer,
        kind: Answer::Destructive,
        answer_by_default: false,
        typed: Typed::Nothing,
    };
    open_busy_prompt(shell, &sender, path, question, move |weak, sender| {
        spawn_forced_busy_action(weak, sender, volume, action);
    });
}

fn open_busy_prompt(
    shell: &Rc<Shell>,
    sender: &Sender<Message>,
    path: String,
    question: Question,
    on_force: impl FnOnce(std::rc::Weak<Shell>, Sender<Message>) + 'static,
) {
    let weak = Rc::downgrade(shell);
    let answer_sender = sender.clone();
    let left_sender = sender.clone();
    let answer_path = path.clone();
    let left_path = path.clone();
    let asked = question.ask_or_leave(
        &shell.questions,
        move |_| {
            answer_sender.send(Message::Device(DeviceMessage::BusyPromptClosed(
                answer_path,
            )));
            on_force(weak, answer_sender);
        },
        move || left_sender.send(Message::Device(DeviceMessage::BusyPromptClosed(left_path))),
    );
    sender.send(Message::Device(DeviceMessage::BusyPromptOpened(
        path, asked,
    )));
}

fn spawn_forced_busy_action(
    weak: std::rc::Weak<Shell>,
    sender: Sender<Message>,
    volume: Volume,
    action: BusyAction,
) {
    let path = volume.object_path.as_str().to_owned();
    let op = match action {
        BusyAction::Eject => DeviceOp::Ejecting,
        BusyAction::Lock => DeviceOp::Locking,
    };
    let token = next_busy_token();
    sender.send(Message::Device(DeviceMessage::Busy(
        path.clone(),
        token,
        Some(op),
    )));
    match action {
        BusyAction::Eject => {
            let snapshot = weak
                .upgrade()
                .map(|shell| shell.drives.objects_snapshot())
                .unwrap_or_default();
            spawn_volume_remove(weak, sender, volume, snapshot, (path, token), true);
        }
        BusyAction::Lock => spawn_volume_lock(weak, sender, volume, path, token, true),
    }
}

fn app_names(shell: &Shell, apps: Vec<String>) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for app in apps {
        let name = shell.apps.for_app_id(&app).map_or(app, |info| info.name());
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

fn handle_mtp_unmount_outcome(
    shell: &std::rc::Weak<Shell>,
    sender: &Sender<Message>,
    (device, mount_id): (MtpDevice, String),
    outcome: Result<(), MtpError>,
    forced: bool,
    slow_id: u32,
) {
    match mtp_unmount_effect(&device.name, outcome, forced, slow_id) {
        DriveEffect::None => {}
        DriveEffect::CloseNotice(id) => close_notice(id),
        DriveEffect::Notify {
            replaces,
            summary,
            body,
        } => tell_notice_replacing(replaces, &summary, &body),
        DriveEffect::AskForce {
            close_notice: id, ..
        } => {
            if id != 0 {
                close_notice(id);
            }
            if let Some(shell) = shell.upgrade() {
                ask_mtp_while_busy(&shell, sender, device, mount_id);
            }
        }
    }
}

fn ask_mtp_while_busy(
    shell: &Rc<Shell>,
    sender: &Sender<Message>,
    device: MtpDevice,
    mount_id: String,
) {
    if shell.mtp.find(&device.id).is_none() {
        return;
    }
    let path = mtp_busy_path(&device.id);
    let question = Question {
        heading: tr!("drive-is-in-use", drive = &device.name),
        body: tr!("apps-still-use-it"),
        answer: tr!("take-out-anyway"),
        kind: Answer::Destructive,
        answer_by_default: false,
        typed: Typed::Nothing,
    };
    open_busy_prompt(shell, sender, path, question, move |weak, sender| {
        spawn_forced_mtp_unmount(weak, sender, device, mount_id);
    });
}

fn spawn_forced_mtp_unmount(
    weak: std::rc::Weak<Shell>,
    sender: Sender<Message>,
    device: MtpDevice,
    mount_id: String,
) {
    let path = mtp_busy_path(&device.id);
    let token = next_busy_token();
    sender.send(Message::Device(DeviceMessage::Busy(
        path.clone(),
        token,
        Some(DeviceOp::Ejecting),
    )));
    meridian_loop::spawn(async move {
        let guard = SlowFlushGuard::start(device.name.clone());
        let outcome = crate::mtp::unmount(&mount_id, true).await;
        let slow_id = guard.finish();
        sender.send(Message::Device(DeviceMessage::Busy(path, token, None)));
        handle_mtp_unmount_outcome(&weak, &sender, (device, mount_id), outcome, true, slow_id);
    });
}

fn tell_notice(summary: &str, body: &str) {
    tell_notice_replacing(0, summary, body);
}

fn tell_notice_replacing(replaces: u32, summary: &str, body: &str) {
    let summary = summary.to_owned();
    let body = body.to_owned();
    meridian_loop::spawn(async move {
        let notice = notify::Notice {
            app: &tr!("drives"),
            replaces,
            icon: "drive-removable-media-symbolic",
            summary: &summary,
            body: &body,
            actions: &[],
            hints: HashMap::new(),
        };
        if let Err(error) = notify::post(notice).await {
            tracing::warn!("drive notification was not posted: {error}");
        }
    });
}

fn close_notice(id: u32) {
    meridian_loop::spawn(async move {
        if let Err(error) = notify::close(id).await {
            tracing::debug!("drive notification {id} was not closed: {error}");
        }
    });
}

#[cfg(test)]
mod tests;
