use std::{cell::Cell, collections::HashMap, path::PathBuf, rc::Rc, time::Duration};

use meridian_drives::{DriveError, LockOutcome, RemoveOutcome, Volume};
use meridian_locale::tr;
use meridian_toolkit::Sender;
use zbus::zvariant::Value;

use super::{
    actions::{spawn_volume_lock, spawn_volume_remove},
    mtp_busy_path,
    state::{BusyAction, DeviceMessage, DeviceOp, PendingRequest, next_busy_token},
};
use crate::{
    Shell,
    dock::Message,
    mtp::{MtpDevice, MtpError},
    notify,
    question::{Answer, Asked, Choice, ChoiceQuestion, Question, Typed},
    transfers::{Transfer, TransferState},
};

/// Delay before a syncing/ejecting operation posts a "Writing data" warning.
const SLOW_FLUSH_DELAY: Duration = Duration::from_secs(1);
/// Maximum transfer titles listed in the active-transfers eject prompt.
const MAX_LISTED_TRANSFERS: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum UnlockEffect {
    OpenPath(PathBuf),
    RetryInline(String),
    Close,
    NotifyError { summary: String, body: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum DriveEffect {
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

pub(super) fn unlock_question(volume: &Volume) -> Question {
    Question {
        heading: tr!("unlock-drive", drive = &volume.name),
        body: tr!("enter-drive-passphrase", drive = &volume.name),
        answer: tr!("unlock-3"),
        kind: Answer::Suggested,
        answer_by_default: true,
        typed: Typed::Password,
    }
}

pub(super) fn unlock_effect(name: &str, outcome: Result<PathBuf, DriveError>) -> UnlockEffect {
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

pub(super) fn active_transfers_question(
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

pub(super) fn remove_effect(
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

pub(super) fn lock_effect(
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

pub(super) fn mtp_unmount_effect(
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

pub(super) struct SlowFlushGuard {
    done: Rc<Cell<bool>>,
    notice_id: Rc<Cell<u32>>,
    _timer: meridian_loop::Source,
}

impl SlowFlushGuard {
    pub(super) fn start(drive_name: String) -> Self {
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

    pub(super) fn finish(self) -> u32 {
        self.done.set(true);
        self.notice_id.get()
    }
}

pub(super) fn abort_pending_failed(request: &PendingRequest) {
    let summary = match request.target.action() {
        BusyAction::Eject => tr!("drive-eject-canceled", drive = &request.drive_name),
        BusyAction::Lock => tr!("drive-lock-canceled", drive = &request.drive_name),
    };
    tell_notice(&summary, &tr!("queued-action-transfer-failed"));
}

pub(super) fn apply_unlock_effect(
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

pub(super) async fn apply_drive_effect(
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

pub(super) fn handle_mtp_unmount_outcome(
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

pub(super) fn tell_notice(summary: &str, body: &str) {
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
