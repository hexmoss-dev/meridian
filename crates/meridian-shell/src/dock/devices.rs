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
mod tests {
    use std::path::PathBuf;

    use zbus::zvariant::OwnedObjectPath;

    use super::*;

    fn sample_volume(state: VolumeState, can_power_off: bool) -> Volume {
        Volume {
            object_path: OwnedObjectPath::try_from(
                "/org/freedesktop/UDisks2/block_devices/sdb1".to_owned(),
            )
            .unwrap(),
            device: PathBuf::from("/dev/sdb1"),
            uuid: String::new(),
            label: "USB".to_owned(),
            fs_type: "vfat".to_owned(),
            size: 0,
            name: "USB".to_owned(),
            icon: "drive-removable-media".to_owned(),
            state,
            drive: Some(
                OwnedObjectPath::try_from("/org/freedesktop/UDisks2/drives/usb".to_owned())
                    .unwrap(),
            ),
            encrypted: None,
            removable: true,
            ejectable: false,
            can_power_off,
            read_only: false,
        }
    }

    #[test]
    fn shown_dims_unmounted_and_locked_drives_and_keeps_mounted_bright() {
        let mounted = sample_volume(
            VolumeState::Mounted {
                mount_point: PathBuf::from("/run/media/alice/USB"),
                mount_points: vec![PathBuf::from("/run/media/alice/USB")],
            },
            true,
        );
        let unmounted = sample_volume(VolumeState::Unmounted, true);
        let locked = sample_volume(VolumeState::Locked, true);

        assert!(!shown_for(&mounted, None).dimmed);
        assert!(shown_for(&unmounted, None).dimmed);
        assert!(shown_for(&locked, None).dimmed);
    }

    #[test]
    fn shown_displays_spinner_across_all_active_drive_operations() {
        let locked = sample_volume(VolumeState::Locked, true);
        let unmounted = sample_volume(VolumeState::Unmounted, true);

        let idle = shown_for_with_encrypted_icon(&locked, false, None);
        assert!(!idle.spinning);
        assert!(idle.badge.is_some());

        let unlocking = shown_for_with_encrypted_icon(&locked, false, Some(DeviceOp::Unlocking));
        assert!(unlocking.spinning);
        assert!(unlocking.badge.is_none());

        let mounting = shown_for_with_encrypted_icon(&unmounted, true, Some(DeviceOp::Mounting));
        assert!(mounting.spinning);
        assert!(mounting.dimmed);

        let waiting =
            shown_for_with_encrypted_icon(&unmounted, true, Some(DeviceOp::WaitingForTransfers));
        assert!(waiting.spinning);
        assert!(!waiting.dimmed);
        assert_eq!(
            waiting.name,
            tr!("drive-waiting-for-transfers", drive = "USB")
        );

        let syncing = shown_for_with_encrypted_icon(&unmounted, true, Some(DeviceOp::Syncing));
        assert!(syncing.spinning);
        assert!(!syncing.dimmed);
        assert_eq!(syncing.name, tr!("drive-syncing", drive = "USB"));

        let locking = shown_for_with_encrypted_icon(&unmounted, true, Some(DeviceOp::Locking));
        assert!(locking.spinning);
        assert!(!locking.dimmed);
        assert_eq!(locking.name, tr!("drive-locking", drive = "USB"));

        let ejecting = shown_for_with_encrypted_icon(&unmounted, true, Some(DeviceOp::Ejecting));
        assert!(ejecting.spinning);
        assert!(!ejecting.dimmed);
        assert_eq!(ejecting.name, tr!("drive-ejecting", drive = "USB"));
    }

    #[test]
    fn busy_devices_blocks_duplicate_operations_and_transitions_cleanly() {
        let mut busy = BusyDevices::default();
        let path = "/org/freedesktop/UDisks2/block_devices/sdb1";

        let token = busy.start(path, DeviceOp::Mounting).expect("starts op");
        assert!(busy.start(path, DeviceOp::Mounting).is_none());
        assert!(busy.start(path, DeviceOp::Ejecting).is_none());
        assert_eq!(busy.op(path), Some(DeviceOp::Mounting));
        assert!(busy.is_busy(path));

        // A stale token does not clear the active operation.
        busy.apply(path.to_owned(), token.wrapping_add(1), None);
        assert_eq!(busy.op(path), Some(DeviceOp::Mounting));

        busy.apply(path.to_owned(), token, None);
        assert_eq!(busy.op(path), None);
        assert!(!busy.is_busy(path));
        assert!(busy.start(path, DeviceOp::Unlocking).is_some());
    }

    #[test]
    fn unplug_prunes_busy_devices_and_dismisses_busy_prompts() {
        use std::{cell::Cell, rc::Rc};

        let volume = sample_volume(VolumeState::Unmounted, true);
        let path = volume.object_path.as_str().to_owned();

        // Busy state is pruned on unplug so replugging on the same path starts clean,
        // and the stale op completion does not clear the replugged drive's new op.
        let mut busy = BusyDevices::default();
        let stale_token = busy.start(&path, DeviceOp::Mounting).expect("first op");
        assert!(busy.is_busy(&path));
        assert_eq!(busy.prune(&[], &[]), vec![path.clone()]);
        assert!(!busy.is_busy(&path));

        let fresh_token = busy.start(&path, DeviceOp::Mounting).expect("replugged op");
        assert_ne!(stale_token, fresh_token);
        busy.apply(path.clone(), stale_token, None);
        assert_eq!(busy.op(&path), Some(DeviceOp::Mounting));
        busy.apply(path.clone(), fresh_token, None);
        assert!(!busy.is_busy(&path));

        // Force-eject / force-lock prompts are dismissed when the drive unplugs.
        let mut questions = crate::question::TestQuestions::new();
        let mut prompts = DevicePrompts::default();
        let dismissed = Rc::new(Cell::new(false));
        let dismissed_cb = Rc::clone(&dismissed);
        let asked = questions.ask(
            Question {
                heading: "Drive is in use".to_owned(),
                body: "Apps still have files open".to_owned(),
                answer: "Eject Anyway".to_owned(),
                kind: Answer::Destructive,
                answer_by_default: false,
                typed: Typed::Nothing,
            },
            move || dismissed_cb.set(true),
        );
        prompts.insert_busy(path.clone(), asked, true);
        assert_eq!(questions.count(), 1);

        // Present volume keeps the prompt open.
        prompts.prune(&[volume], &[]);
        questions.settle();
        assert_eq!(questions.count(), 1);
        assert!(!dismissed.get());

        // Unplugging removes the volume and dismisses the prompt cleanly.
        prompts.prune(&[], &[]);
        questions.settle();
        assert_eq!(questions.count(), 0);
        assert!(dismissed.get());

        // A late BusyPromptOpened arriving after unplug is dismissed immediately.
        let late_dismissed = Rc::new(Cell::new(false));
        let late_cb = Rc::clone(&late_dismissed);
        let late = questions.ask(
            Question {
                heading: "Drive is in use".to_owned(),
                body: "Apps still have files open".to_owned(),
                answer: "Lock Anyway".to_owned(),
                kind: Answer::Destructive,
                answer_by_default: false,
                typed: Typed::Nothing,
            },
            move || late_cb.set(true),
        );
        prompts.insert_busy(path, late, false);
        questions.settle();
        assert_eq!(questions.count(), 0);
        assert!(late_dismissed.get());
    }

    #[test]
    fn locked_drive_click_requests_unlock_modal_and_ignores_clicks_while_busy() {
        let locked = sample_volume(VolumeState::Locked, true);
        assert_eq!(click_action_for(&locked, false), ClickAction::PromptUnlock);
        assert_eq!(click_action_for(&locked, true), ClickAction::IgnoreBusy);

        let question = unlock_question(&locked);
        assert_eq!(question.typed, Typed::Password);
        assert!(question.answer_by_default);
        assert_eq!(question.kind, Answer::Suggested);
        assert!(question.heading.contains("USB"));
        assert!(question.body.contains("USB"));

        let unmounted = sample_volume(VolumeState::Unmounted, true);
        assert_eq!(
            click_action_for(&unmounted, false),
            ClickAction::MountAndOpen
        );
        assert_eq!(click_action_for(&unmounted, true), ClickAction::IgnoreBusy);
    }

    #[test]
    fn unlock_effect_retries_inline_on_wrong_passphrase_and_opens_on_success() {
        assert_eq!(
            unlock_effect("Vault", Ok(PathBuf::from("/run/media/alice/Vault"))),
            UnlockEffect::OpenPath(PathBuf::from("/run/media/alice/Vault"))
        );
        assert_eq!(
            unlock_effect("Vault", Err(DriveError::WrongPassphrase)),
            UnlockEffect::RetryInline(tr!("incorrect-passphrase"))
        );
        assert_eq!(
            unlock_effect("Vault", Err(DriveError::Canceled)),
            UnlockEffect::Close
        );
        assert_eq!(
            unlock_effect("Vault", Err(DriveError::Call("io error".to_owned()))),
            UnlockEffect::NotifyError {
                summary: tr!("drive-was-not-unlocked", drive = "Vault"),
                body: DriveError::Call("io error".to_owned()).to_string(),
            }
        );
    }

    #[test]
    fn lock_effect_dispatches_notification_on_locked_and_prompts_force_when_busy() {
        assert_eq!(
            lock_effect("Vault", Ok(LockOutcome::Locked), false, 0),
            DriveEffect::Notify {
                replaces: 0,
                summary: tr!("drive-locked", drive = "Vault"),
                body: String::new(),
            }
        );
        assert_eq!(
            lock_effect("Vault", Ok(LockOutcome::Locked), false, 9),
            DriveEffect::Notify {
                replaces: 9,
                summary: tr!("drive-locked", drive = "Vault"),
                body: String::new(),
            }
        );
        assert_eq!(
            lock_effect("Vault", Ok(LockOutcome::AlreadyLocked), false, 0),
            DriveEffect::None
        );
        assert_eq!(
            lock_effect("Vault", Ok(LockOutcome::AlreadyLocked), false, 7),
            DriveEffect::CloseNotice(7)
        );
        assert_eq!(
            lock_effect("Vault", Err(DriveError::Busy(vec![42])), false, 5),
            DriveEffect::AskForce {
                close_notice: 5,
                pids: vec![42],
            }
        );
        assert_eq!(
            lock_effect("Vault", Err(DriveError::Busy(vec![42])), true, 0),
            DriveEffect::Notify {
                replaces: 0,
                summary: tr!("drive-was-not-locked", drive = "Vault"),
                body: tr!("apps-still-use-it"),
            }
        );
    }

    #[test]
    fn menu_actions_match_mounted_unmounted_locked_and_sibling_states() {
        let mounted = sample_volume(
            VolumeState::Mounted {
                mount_point: PathBuf::from("/run/media/alice/USB"),
                mount_points: vec![PathBuf::from("/run/media/alice/USB")],
            },
            true,
        );
        assert_eq!(
            menu_entries_for(&mounted, false),
            vec![DeviceMenuEntry::Open, DeviceMenuEntry::Eject]
        );
        assert_eq!(
            menu_entries_for(&mounted, true),
            vec![DeviceMenuEntry::Open, DeviceMenuEntry::Unmount]
        );

        let unmounted = sample_volume(VolumeState::Unmounted, true);
        assert_eq!(
            menu_entries_for(&unmounted, false),
            vec![DeviceMenuEntry::Mount, DeviceMenuEntry::Eject]
        );
        assert_eq!(
            menu_entries_for(&unmounted, true),
            vec![DeviceMenuEntry::Mount]
        );

        let locked = sample_volume(VolumeState::Locked, true);
        assert_eq!(
            menu_entries_for(&locked, false),
            vec![DeviceMenuEntry::Unlock, DeviceMenuEntry::Eject]
        );
        assert_eq!(
            menu_entries_for(&locked, true),
            vec![DeviceMenuEntry::Unlock]
        );

        let no_power_off = sample_volume(VolumeState::Unmounted, false);
        assert_eq!(
            menu_entries_for(&no_power_off, false),
            vec![DeviceMenuEntry::Mount]
        );
    }

    #[test]
    fn menu_actions_offer_lock_for_unlocked_encrypted_volumes_only() {
        let enc_path =
            OwnedObjectPath::try_from("/org/freedesktop/UDisks2/block_devices/sdb1".to_owned())
                .unwrap();

        let mut mounted_luks = sample_volume(
            VolumeState::Mounted {
                mount_point: PathBuf::from("/run/media/alice/Vault"),
                mount_points: vec![PathBuf::from("/run/media/alice/Vault")],
            },
            true,
        );
        mounted_luks.encrypted = Some(enc_path.clone());
        assert_eq!(
            menu_entries_for(&mounted_luks, false),
            vec![
                DeviceMenuEntry::Open,
                DeviceMenuEntry::Lock,
                DeviceMenuEntry::Eject,
            ]
        );
        assert_eq!(
            menu_entries_for(&mounted_luks, true),
            vec![
                DeviceMenuEntry::Open,
                DeviceMenuEntry::Lock,
                DeviceMenuEntry::Unmount,
            ]
        );

        let mut unmounted_luks = sample_volume(VolumeState::Unmounted, true);
        unmounted_luks.encrypted = Some(enc_path.clone());
        assert_eq!(
            menu_entries_for(&unmounted_luks, false),
            vec![
                DeviceMenuEntry::Mount,
                DeviceMenuEntry::Lock,
                DeviceMenuEntry::Eject,
            ]
        );

        let mut locked_luks = sample_volume(VolumeState::Locked, true);
        locked_luks.encrypted = Some(enc_path);
        assert_eq!(
            menu_entries_for(&locked_luks, false),
            vec![DeviceMenuEntry::Unlock, DeviceMenuEntry::Eject]
        );
    }

    #[test]
    fn drive_icon_names_always_fall_back_to_drive_icons_and_badge_missing_locked_icon() {
        let mut locked_usb = sample_volume(VolumeState::Locked, true);
        locked_usb.icon = "drive-harddisk-encrypted".to_owned();
        assert_eq!(
            drive_icon_names(&locked_usb),
            vec![
                "drive-removable-media-encrypted",
                "drive-harddisk-encrypted",
                "drive-removable-media",
                "drive-harddisk",
            ]
        );

        let with_icon = shown_for_with_encrypted_icon(&locked_usb, true, None);
        assert!(with_icon.badge.is_none());
        assert!(with_icon.dimmed);

        let without_icon = shown_for_with_encrypted_icon(&locked_usb, false, None);
        assert!(matches!(
            without_icon.badge,
            Some(Face::Named(ref name)) if name == FALLBACK_LOCK_BADGE
        ));

        let mut locked_hdd = sample_volume(VolumeState::Locked, true);
        locked_hdd.removable = false;
        locked_hdd.icon = "drive-harddisk-encrypted".to_owned();
        assert_eq!(
            drive_icon_names(&locked_hdd),
            vec![
                "drive-harddisk-encrypted",
                "drive-harddisk",
                "drive-removable-media",
            ]
        );
    }

    fn sample_mtp(state: MtpState, icon_name: &str) -> MtpDevice {
        MtpDevice {
            id: "pixel-8".to_owned(),
            uri: "mtp://pixel-8/".to_owned(),
            name: "Pixel 8".to_owned(),
            icon_name: icon_name.to_owned(),
            state,
        }
    }

    #[test]
    fn mtp_icon_names_strips_symbolic_and_never_falls_back_to_blank_or_folder() {
        assert_eq!(
            mtp_icon_names("phone-symbolic"),
            vec!["phone", "multimedia-player", "drive-removable-media"]
        );
        assert_eq!(
            mtp_icon_names("camera-photo-symbolic"),
            vec![
                "camera-photo",
                "phone",
                "multimedia-player",
                "drive-removable-media"
            ]
        );
        assert_eq!(
            mtp_icon_names(""),
            vec!["phone", "multimedia-player", "drive-removable-media"]
        );
        assert_eq!(
            mtp_icon_names("folder-remote-symbolic"),
            vec!["phone", "multimedia-player", "drive-removable-media"]
        );
        assert_eq!(
            mtp_icon_names("folder"),
            vec!["phone", "multimedia-player", "drive-removable-media"]
        );
    }

    #[test]
    fn mtp_shown_dims_discovered_and_shows_spinner_while_mounting_or_unmounting() {
        let mounted = sample_mtp(
            MtpState::Mounted {
                mount_id: "pixel-8".to_owned(),
                mount_path: PathBuf::from("/run/user/1000/spiral-vfs/mtp-pixel-8"),
            },
            "phone-symbolic",
        );
        let discovered = sample_mtp(MtpState::Discovered, "phone-symbolic");

        let shown_mounted = shown_for_mtp(&mounted, None);
        assert!(!shown_mounted.dimmed);
        assert!(!shown_mounted.spinning);

        let shown_unmounting = shown_for_mtp(&mounted, Some(DeviceOp::Ejecting));
        assert!(shown_unmounting.spinning);

        let shown_discovered = shown_for_mtp(&discovered, None);
        assert!(shown_discovered.dimmed);
        assert!(!shown_discovered.spinning);

        let shown_mounting = shown_for_mtp(&discovered, Some(DeviceOp::Mounting));
        assert!(shown_mounting.spinning);
    }

    #[test]
    fn mtp_click_actions_and_menu_entries_match_mounted_and_discovered_states() {
        let mount_path = PathBuf::from("/run/user/1000/spiral-vfs/mtp-pixel-8");
        let mounted = sample_mtp(
            MtpState::Mounted {
                mount_id: "pixel-8".to_owned(),
                mount_path: mount_path.clone(),
            },
            "phone-symbolic",
        );
        let discovered = sample_mtp(MtpState::Discovered, "phone-symbolic");

        assert_eq!(
            click_action_for_mtp(&mounted, false),
            ClickAction::OpenPath(mount_path)
        );
        assert_eq!(
            click_action_for_mtp(&mounted, true),
            ClickAction::IgnoreBusy
        );
        assert_eq!(
            click_action_for_mtp(&discovered, false),
            ClickAction::MountAndOpen
        );
        assert_eq!(
            click_action_for_mtp(&discovered, true),
            ClickAction::IgnoreBusy
        );

        assert_eq!(
            menu_entries_for_mtp(&mounted),
            vec![DeviceMenuEntry::Open, DeviceMenuEntry::Unmount]
        );
        assert_eq!(
            menu_entries_for_mtp(&discovered),
            vec![DeviceMenuEntry::Mount]
        );
    }

    #[test]
    fn clicking_unmounted_mtp_device_mounts_and_opens_after_mount() {
        let mount_path = PathBuf::from("/run/user/1000/spiral-vfs/mtp-pixel-8");
        let discovered = sample_mtp(MtpState::Discovered, "phone-symbolic");
        let mut opened = None;
        let mut mounted = None;
        assert!(dispatch_mtp_click(
            discovered.clone(),
            false,
            |path| opened = Some(path),
            |device, open_after| mounted = Some((device.id, open_after)),
        ));
        assert_eq!(opened, None);
        assert_eq!(mounted, Some(("pixel-8".to_owned(), true)));

        let mut busy_opened = false;
        let mut busy_mounted = false;
        assert!(!dispatch_mtp_click(
            discovered,
            true,
            |_| busy_opened = true,
            |_, _| busy_mounted = true,
        ));
        assert!(!busy_opened);
        assert!(!busy_mounted);

        let mounted_device = sample_mtp(
            MtpState::Mounted {
                mount_id: "pixel-8".to_owned(),
                mount_path: mount_path.clone(),
            },
            "phone-symbolic",
        );
        let mut opened_path = None;
        let mut mounted_again = false;
        assert!(dispatch_mtp_click(
            mounted_device,
            false,
            |path| opened_path = Some(path),
            |_, _| mounted_again = true,
        ));
        assert_eq!(opened_path, Some(mount_path));
        assert!(!mounted_again);
    }

    #[test]
    fn mtp_unmount_effect_prompts_force_when_busy_and_notifies_on_failure() {
        assert_eq!(
            mtp_unmount_effect("Pixel 8", Ok(()), false, 0),
            DriveEffect::None
        );
        assert_eq!(
            mtp_unmount_effect("Pixel 8", Ok(()), false, 11),
            DriveEffect::Notify {
                replaces: 11,
                summary: tr!("drive-safe-to-remove", drive = "Pixel 8"),
                body: String::new(),
            }
        );
        assert_eq!(
            mtp_unmount_effect(
                "Pixel 8",
                Err(MtpError::Busy("target is busy".to_owned())),
                false,
                4
            ),
            DriveEffect::AskForce {
                close_notice: 4,
                pids: Vec::new(),
            }
        );
        assert_eq!(
            mtp_unmount_effect(
                "Pixel 8",
                Err(MtpError::Busy("target is busy".to_owned())),
                true,
                0
            ),
            DriveEffect::Notify {
                replaces: 0,
                summary: tr!("drive-was-not-taken-out", drive = "Pixel 8"),
                body: tr!("apps-still-use-it"),
            }
        );
        assert_eq!(
            mtp_unmount_effect(
                "Pixel 8",
                Err(MtpError::Call("io error".to_owned())),
                false,
                0
            ),
            DriveEffect::Notify {
                replaces: 0,
                summary: tr!("drive-was-not-taken-out", drive = "Pixel 8"),
                body: "io error".to_owned(),
            }
        );
    }

    #[test]
    fn unplug_prunes_mtp_busy_state_and_prompts() {
        use std::{cell::Cell, rc::Rc};

        let device = sample_mtp(MtpState::Discovered, "phone-symbolic");
        let path = mtp_busy_path(&device.id);
        let mut busy = BusyDevices::default();
        let token = busy.start(&path, DeviceOp::Mounting).expect("starts op");
        assert!(busy.is_busy(&path));
        assert_eq!(
            busy.prune(&[], std::slice::from_ref(&device)),
            Vec::<String>::new()
        );
        assert_eq!(busy.prune(&[], &[]), vec![path.clone()]);
        assert!(!busy.is_busy(&path));
        // Stale completion does not resurrect or interfere.
        busy.apply(path.clone(), token, None);
        assert!(!busy.is_busy(&path));

        let mut questions = crate::question::TestQuestions::new();
        let mut prompts = DevicePrompts::default();
        let dismissed = Rc::new(Cell::new(false));
        let dismissed_cb = Rc::clone(&dismissed);
        let asked = questions.ask(
            Question {
                heading: "Pixel 8 is in use".to_owned(),
                body: "Apps still use it".to_owned(),
                answer: "Eject Anyway".to_owned(),
                kind: Answer::Destructive,
                answer_by_default: false,
                typed: Typed::Nothing,
            },
            move || dismissed_cb.set(true),
        );
        prompts.insert_busy(path, asked, true);
        prompts.prune(&[], &[device]);
        questions.settle();
        assert_eq!(questions.count(), 1);
        assert!(!dismissed.get());

        prompts.prune(&[], &[]);
        questions.settle();
        assert_eq!(questions.count(), 0);
        assert!(dismissed.get());
    }

    #[test]
    fn ejecting_and_locking_show_spinner_and_stay_undimmed_while_in_flight() {
        let unmounted = sample_volume(VolumeState::Unmounted, true);
        let ejecting = shown_for_with_encrypted_icon(&unmounted, true, Some(DeviceOp::Ejecting));
        assert!(ejecting.spinning);
        assert!(!ejecting.dimmed);
        assert_ne!(ejecting.name, unmounted.name);

        let locking = shown_for_with_encrypted_icon(&unmounted, true, Some(DeviceOp::Locking));
        assert!(locking.spinning);
        assert!(!locking.dimmed);
        assert_ne!(locking.name, unmounted.name);
    }

    #[test]
    fn remove_effect_replaces_slow_notice_with_safe_to_remove_and_stays_quiet_when_fast() {
        assert_eq!(
            remove_effect("USB", Ok(RemoveOutcome::Ejected), false, 0),
            DriveEffect::None
        );
        assert_eq!(
            remove_effect("USB", Ok(RemoveOutcome::Ejected), false, 42),
            DriveEffect::Notify {
                replaces: 42,
                summary: tr!("drive-safe-to-remove", drive = "USB"),
                body: String::new(),
            }
        );
        assert_eq!(
            remove_effect("USB", Ok(RemoveOutcome::Unmounted), false, 42),
            DriveEffect::Notify {
                replaces: 42,
                summary: tr!("drive-safe-to-remove", drive = "USB"),
                body: String::new(),
            }
        );
        assert_eq!(
            remove_effect("USB", Err(DriveError::Canceled), false, 42),
            DriveEffect::CloseNotice(42)
        );
        assert_eq!(
            remove_effect("USB", Err(DriveError::Busy(vec![99])), false, 42),
            DriveEffect::AskForce {
                close_notice: 42,
                pids: vec![99],
            }
        );
    }

    #[test]
    fn busy_devices_update_phase_respects_active_token_only() {
        let mut busy = BusyDevices::default();
        let path = "/org/freedesktop/UDisks2/block_devices/sdb1";
        let token = busy.start(path, DeviceOp::Ejecting).expect("starts op");

        busy.update_phase(path, token.wrapping_add(1), DeviceOp::Syncing);
        assert_eq!(busy.op(path), Some(DeviceOp::Ejecting));

        busy.update_phase(path, token, DeviceOp::Syncing);
        assert_eq!(busy.op(path), Some(DeviceOp::Syncing));

        busy.apply(path.to_owned(), token, None);
        busy.update_phase(path, token, DeviceOp::Locking);
        assert_eq!(busy.op(path), None);
    }

    fn transfer_on(id: &str, state: TransferState, target: &str) -> Transfer {
        Transfer {
            key: TransferKey {
                sender: ":1.1".to_owned(),
                id: id.to_owned(),
            },
            title: format!("Copying item {id}"),
            detail: String::new(),
            progress: Some(0.5),
            state,
            pausable: true,
            cancellable: true,
            can_open: true,
            app_id: None,
            targets: vec![PathBuf::from(target)],
        }
    }

    fn pending_eject(reason: PendingReason, watched: &[&str]) -> PendingRemoval {
        let object_path = "/org/freedesktop/UDisks2/block_devices/sdb1".to_owned();
        PendingRemoval {
            request: PendingRequest {
                busy_path: object_path.clone(),
                dock_key: format!("{DEVICE_KEY}{object_path}"),
                drive_name: "USB".to_owned(),
                mounts: vec![PathBuf::from("/run/media/alice/USB")],
                target: PendingTarget::Volume {
                    object_path,
                    action: BusyAction::Eject,
                },
            },
            reason,
            watched: watched
                .iter()
                .map(|id| TransferKey {
                    sender: ":1.1".to_owned(),
                    id: (*id).to_owned(),
                })
                .collect(),
            token: 1,
        }
    }

    #[test]
    fn active_transfers_question_lists_jobs_and_warns_when_paused() {
        let running = vec![transfer_on(
            "1",
            TransferState::Running,
            "/run/media/alice/USB/a",
        )];
        let eject_q = active_transfers_question("USB", BusyAction::Eject, &running);
        assert_eq!(eject_q.choices.len(), 2);
        assert_eq!(eject_q.choices[0].label, tr!("eject-when-finished"));
        assert_eq!(eject_q.choices[1].label, tr!("cancel-transfers-and-eject"));
        assert_eq!(eject_q.cancel, tr!("keep-copying"));
        assert!(eject_q.body.contains("Copying item 1"));
        assert!(!eject_q.body.contains(&tr!("paused-transfers-warning")));

        let paused = vec![transfer_on(
            "2",
            TransferState::Paused,
            "/run/media/alice/USB/b",
        )];
        let lock_q = active_transfers_question("Vault", BusyAction::Lock, &paused);
        assert_eq!(lock_q.choices[0].label, tr!("lock-when-finished"));
        assert_eq!(lock_q.choices[1].label, tr!("cancel-transfers-and-lock"));
        assert!(lock_q.body.contains(&tr!("paused-transfers-warning")));
    }

    #[test]
    fn pending_removals_proceeds_on_clean_completion_and_aborts_on_failure_or_disconnect() {
        let mut pending = PendingRemovals::default();
        pending.insert(pending_eject(PendingReason::WhenFinished, &["1", "2"]));

        // First transfer finishes while second is still running; even after the
        // first is removed post-Done, pending waits cleanly for the second.
        let step1 = vec![
            transfer_on("1", TransferState::Done, "/run/media/alice/USB/a"),
            transfer_on("2", TransferState::Running, "/run/media/alice/USB/b"),
        ];
        assert_eq!(pending.take_resolved(&step1), Vec::new());

        let step2 = vec![
            transfer_on("2", TransferState::Paused, "/run/media/alice/USB/b"),
            transfer_on("3", TransferState::Running, "/run/media/alice/USB/c"),
        ];
        assert_eq!(pending.take_resolved(&step2), Vec::new());

        let step3 = vec![
            transfer_on("2", TransferState::Done, "/run/media/alice/USB/b"),
            transfer_on("3", TransferState::Done, "/run/media/alice/USB/c"),
        ];
        let resolved = pending.take_resolved(&step3);
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].1, PendingDecision::Proceed);

        // Failure aborts queued eject.
        pending.insert(pending_eject(PendingReason::WhenFinished, &["4"]));
        let failed = vec![transfer_on(
            "4",
            TransferState::Failed,
            "/run/media/alice/USB/d",
        )];
        let resolved = pending.take_resolved(&failed);
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].1, PendingDecision::AbortFailed);

        // Manual cancellation aborts WhenFinished without error notice.
        pending.insert(pending_eject(PendingReason::WhenFinished, &["5"]));
        let canceled = vec![transfer_on(
            "5",
            TransferState::Cancelled,
            "/run/media/alice/USB/e",
        )];
        let resolved = pending.take_resolved(&canceled);
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].1, PendingDecision::AbortCanceled);

        // Sender disconnect while still running aborts as failed.
        pending.insert(pending_eject(PendingReason::WhenFinished, &["6"]));
        let resolved = pending.take_resolved(&[]);
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].1, PendingDecision::AbortFailed);

        // AfterCancel waits until active transfers drain, then proceeds.
        pending.insert(pending_eject(PendingReason::AfterCancel, &["7"]));
        let still_stopping = vec![transfer_on(
            "7",
            TransferState::Running,
            "/run/media/alice/USB/f",
        )];
        assert_eq!(pending.take_resolved(&still_stopping), Vec::new());
        let drained = vec![transfer_on(
            "7",
            TransferState::Cancelled,
            "/run/media/alice/USB/f",
        )];
        let resolved = pending.take_resolved(&drained);
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].1, PendingDecision::Proceed);
    }
}
