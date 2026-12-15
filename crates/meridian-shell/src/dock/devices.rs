//! External and removable drives in the dock before the Trash: mounted
//! volumes appear at full strength and open directly, unmounted volumes appear
//! dimmed and mount on click, and locked encrypted volumes open a passphrase
//! prompt to unlock and mount.

use std::{
    collections::HashMap,
    path::PathBuf,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
};

use meridian_drives::{DriveError, LockOutcome, RemoveOutcome, Volume, VolumeState};
use meridian_locale::tr;
use meridian_toolkit::Sender;

use super::{Message, Row};
use crate::{
    Shell,
    apps::Face,
    notify,
    question::{Answer, Asked, Question, Typed},
};

/// Prefix before a volume's `UDisks2` block object path in its dock item key.
pub(super) const DEVICE_KEY: &str = "device:";
const ENCRYPTED_REMOVABLE_ICON: &str = "drive-removable-media-encrypted";
const ENCRYPTED_HARDDISK_ICON: &str = "drive-harddisk-encrypted";
const FALLBACK_LOCK_BADGE: &str = "changes-prevent-symbolic";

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
    Locking,
    Ejecting,
}

impl DeviceOp {
    pub(super) fn shows_spinner(self) -> bool {
        matches!(self, Self::Unlocking | Self::Mounting)
    }
}

static NEXT_BUSY_TOKEN: AtomicU64 = AtomicU64::new(1);

fn next_busy_token() -> u64 {
    NEXT_BUSY_TOKEN.fetch_add(1, Ordering::Relaxed)
}

#[derive(Clone)]
pub(super) enum DeviceMessage {
    Busy(String, u64, Option<DeviceOp>),
    UnlockPromptClosed(String),
    BusyPromptOpened(String, Asked),
    BusyPromptClosed(String),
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

    pub(super) fn prune(&mut self, volumes: &[Volume]) -> Vec<String> {
        let gone: Vec<String> = self
            .active
            .keys()
            .filter(|path| {
                !volumes
                    .iter()
                    .any(|volume| volume.object_path.as_str() == path.as_str())
            })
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

    fn prune(&mut self, volumes: &[Volume]) {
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
            .filter(|path| {
                !volumes
                    .iter()
                    .any(|volume| volume.object_path.as_str() == path.as_str())
            })
            .cloned()
            .collect();
        for path in gone_busy {
            if let Some(asked) = self.busy.remove(&path) {
                asked.dismiss();
            }
        }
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
enum BusyAction {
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
    Notify { summary: String, body: String },
    AskForce(Vec<u32>),
    None,
}

fn volume_of(shell: &Shell, key: &str) -> Option<Volume> {
    shell.drives.find(key.strip_prefix(DEVICE_KEY)?)
}

pub(super) fn keys(shell: &Shell) -> Vec<String> {
    shell
        .drives
        .volumes()
        .iter()
        .map(|volume| format!("{DEVICE_KEY}{}", volume.object_path.as_str()))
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

pub(super) fn shown_for_with_encrypted_icon(
    volume: &Volume,
    has_encrypted_icon: bool,
    op: Option<DeviceOp>,
) -> ShownDevice {
    let spinning = op.is_some_and(DeviceOp::shows_spinner);
    let badge = (!spinning && volume.is_locked() && !has_encrypted_icon)
        .then(|| Face::Named(FALLBACK_LOCK_BADGE.to_owned()));
    ShownDevice {
        face: Face::Themed(drive_icon_names(volume)),
        badge,
        name: volume.name.clone(),
        dimmed: !volume.is_mounted(),
        spinning,
    }
}

pub(super) fn shown_for(volume: &Volume, op: Option<DeviceOp>) -> ShownDevice {
    let has_encrypted_icon = volume.is_locked() && theme_has_encrypted_drive_icon(volume);
    shown_for_with_encrypted_icon(volume, has_encrypted_icon, op)
}

pub(super) fn shown(shell: &Shell, key: &str, op: Option<DeviceOp>) -> Option<ShownDevice> {
    let volume = volume_of(shell, key)?;
    Some(shown_for(&volume, op))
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

pub(super) fn menu_entries(shell: &Shell, key: &str) -> Vec<DeviceMenuEntry> {
    let Some(volume) = volume_of(shell, key) else {
        return Vec::new();
    };
    let siblings = shell.drives.has_active_siblings(&volume);
    menu_entries_for(&volume, siblings)
}

pub(super) fn watch(shell: &Shell, sender: &Sender<Message>) -> u64 {
    let sender = sender.clone();
    shell.drives.connect(move |before, now| {
        if meridian_drives::external_volumes_in(before) != meridian_drives::external_volumes_in(now)
        {
            sender.send(Message::Refresh);
        }
    })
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

fn remove_effect(
    name: &str,
    outcome: Result<RemoveOutcome, DriveError>,
    forced: bool,
) -> DriveEffect {
    match outcome {
        Ok(RemoveOutcome::Ejected | RemoveOutcome::Unmounted) | Err(DriveError::Canceled) => {
            DriveEffect::None
        }
        Ok(RemoveOutcome::UnmountedSiblingsRemain) => DriveEffect::Notify {
            summary: tr!("drive-unmounted-siblings-remain", drive = name),
            body: tr!("other-partitions-still-mounted"),
        },
        Err(DriveError::Busy(pids)) if !forced => DriveEffect::AskForce(pids),
        Err(DriveError::Busy(_)) => DriveEffect::Notify {
            summary: tr!("drive-was-not-taken-out", drive = name),
            body: tr!("apps-still-use-it"),
        },
        Err(error) => DriveEffect::Notify {
            summary: tr!("drive-was-not-taken-out", drive = name),
            body: error.to_string(),
        },
    }
}

fn lock_effect(name: &str, outcome: Result<LockOutcome, DriveError>, forced: bool) -> DriveEffect {
    match outcome {
        Ok(LockOutcome::Locked) => DriveEffect::Notify {
            summary: tr!("drive-locked", drive = name),
            body: String::new(),
        },
        Ok(LockOutcome::AlreadyLocked) | Err(DriveError::Canceled) => DriveEffect::None,
        Err(DriveError::Busy(pids)) if !forced => DriveEffect::AskForce(pids),
        Err(DriveError::Busy(_)) => DriveEffect::Notify {
            summary: tr!("drive-was-not-locked", drive = name),
            body: tr!("apps-still-use-it"),
        },
        Err(error) => DriveEffect::Notify {
            summary: tr!("drive-was-not-locked", drive = name),
            body: error.to_string(),
        },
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
            DeviceMessage::UnlockPromptClosed(path) => self.device_prompts.remove_unlock(&path),
            DeviceMessage::BusyPromptOpened(path, asked) => {
                let present = self.shell.drives.find(&path).is_some();
                self.device_prompts.insert_busy(path, asked, present);
            }
            DeviceMessage::BusyPromptClosed(path) => self.device_prompts.remove_busy(&path),
        }
    }

    pub(super) fn prune_device_state(&mut self) {
        let volumes = self.shell.drives.volumes();
        self.device_prompts.prune(&volumes);
        let _ = self.busy_devices.prune(&volumes);
    }

    pub(super) fn open_device(&mut self, key: &str) {
        let Some(volume) = volume_of(&self.shell, key) else {
            return;
        };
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
        let Some(volume) = volume_of(&self.shell, key) else {
            return;
        };
        self.start_mount(key, volume, false);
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
        let Some(volume) = volume_of(&self.shell, key) else {
            return;
        };
        let path = volume.object_path.as_str().to_owned();
        let Some(token) = self.busy_devices.start(&path, DeviceOp::Ejecting) else {
            return;
        };
        self.update_item(key);
        let snapshot = self.shell.drives.objects_snapshot();
        let shell = Rc::downgrade(&self.shell);
        let sender = self.sender.clone();
        meridian_loop::spawn(async move {
            let outcome = meridian_drives::remove(&volume, &snapshot, false).await;
            sender.send(Message::Device(DeviceMessage::Busy(path, token, None)));
            handle_remove_outcome(&shell, &sender, volume, outcome, false).await;
        });
    }

    pub(super) fn lock_device(&mut self, key: &str) {
        let Some(volume) = volume_of(&self.shell, key) else {
            return;
        };
        let path = volume.object_path.as_str().to_owned();
        let Some(token) = self.busy_devices.start(&path, DeviceOp::Locking) else {
            return;
        };
        self.update_item(key);
        let shell = Rc::downgrade(&self.shell);
        let sender = self.sender.clone();
        meridian_loop::spawn(async move {
            let outcome = meridian_drives::lock(&volume, false).await;
            sender.send(Message::Device(DeviceMessage::Busy(path, token, None)));
            handle_lock_outcome(&shell, &sender, volume, outcome, false).await;
        });
    }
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

async fn handle_remove_outcome(
    shell: &std::rc::Weak<Shell>,
    sender: &Sender<Message>,
    volume: Volume,
    outcome: Result<RemoveOutcome, DriveError>,
    forced: bool,
) {
    match remove_effect(&volume.name, outcome, forced) {
        DriveEffect::None => {}
        DriveEffect::Notify { summary, body } => tell_notice(&summary, &body),
        DriveEffect::AskForce(pids) => {
            if let Some(shell) = shell.upgrade() {
                ask_while_busy(&shell, sender.clone(), volume, pids, BusyAction::Eject).await;
            }
        }
    }
}

async fn handle_lock_outcome(
    shell: &std::rc::Weak<Shell>,
    sender: &Sender<Message>,
    volume: Volume,
    outcome: Result<LockOutcome, DriveError>,
    forced: bool,
) {
    match lock_effect(&volume.name, outcome, forced) {
        DriveEffect::None => {}
        DriveEffect::Notify { summary, body } => tell_notice(&summary, &body),
        DriveEffect::AskForce(pids) => {
            if let Some(shell) = shell.upgrade() {
                ask_while_busy(&shell, sender.clone(), volume, pids, BusyAction::Lock).await;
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
            spawn_forced_busy_action(weak, answer_sender, volume, action);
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
    meridian_loop::spawn(async move {
        match action {
            BusyAction::Eject => {
                let snapshot = weak
                    .upgrade()
                    .map(|shell| shell.drives.objects_snapshot())
                    .unwrap_or_default();
                let outcome = meridian_drives::remove(&volume, &snapshot, true).await;
                sender.send(Message::Device(DeviceMessage::Busy(path, token, None)));
                handle_remove_outcome(&weak, &sender, volume, outcome, true).await;
            }
            BusyAction::Lock => {
                let outcome = meridian_drives::lock(&volume, true).await;
                sender.send(Message::Device(DeviceMessage::Busy(path, token, None)));
                handle_lock_outcome(&weak, &sender, volume, outcome, true).await;
            }
        }
    });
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

fn tell_notice(summary: &str, body: &str) {
    let summary = summary.to_owned();
    let body = body.to_owned();
    meridian_loop::spawn(async move {
        let notice = notify::Notice {
            app: &tr!("drives"),
            replaces: 0,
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
    fn shown_displays_spinner_only_for_unlocking_and_mounting() {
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

        let locking = shown_for_with_encrypted_icon(&unmounted, true, Some(DeviceOp::Locking));
        assert!(!locking.spinning);

        let ejecting = shown_for_with_encrypted_icon(&unmounted, true, Some(DeviceOp::Ejecting));
        assert!(!ejecting.spinning);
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
        assert_eq!(busy.prune(&[]), vec![path.clone()]);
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
        prompts.prune(&[volume]);
        questions.settle();
        assert_eq!(questions.count(), 1);
        assert!(!dismissed.get());

        // Unplugging removes the volume and dismisses the prompt cleanly.
        prompts.prune(&[]);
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
            lock_effect("Vault", Ok(LockOutcome::Locked), false),
            DriveEffect::Notify {
                summary: tr!("drive-locked", drive = "Vault"),
                body: String::new(),
            }
        );
        assert_eq!(
            lock_effect("Vault", Ok(LockOutcome::AlreadyLocked), false),
            DriveEffect::None
        );
        assert_eq!(
            lock_effect("Vault", Err(DriveError::Busy(vec![42])), false),
            DriveEffect::AskForce(vec![42])
        );
        assert_eq!(
            lock_effect("Vault", Err(DriveError::Busy(vec![42])), true),
            DriveEffect::Notify {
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
}
