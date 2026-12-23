use std::{
    path::{Path, PathBuf},
    rc::Rc,
};

use meridian_drives::{DriveError, OpPhase, Volume, VolumeState};
use meridian_locale::tr;
use meridian_toolkit::Sender;

use super::{
    DEVICE_KEY, mtp_busy_path, mtp_by_busy_path, mtp_of,
    prompts::{
        SlowFlushGuard, abort_pending_failed, active_transfers_question, apply_drive_effect,
        apply_unlock_effect, handle_mtp_unmount_outcome, lock_effect, remove_effect, tell_notice,
        unlock_question,
    },
    state::{
        BusyAction, DeviceMessage, DeviceOp, PendingDecision, PendingReason, PendingRemoval,
        PendingRequest, PendingTarget, next_busy_token,
    },
    volume_of,
};
use crate::{
    Shell,
    dock::{Message, Row},
    mtp::{MtpDevice, MtpState},
    transfers::Transfer,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ClickAction {
    OpenPath(PathBuf),
    MountAndOpen,
    PromptUnlock,
    IgnoreBusy,
}

pub(super) fn click_action_for(volume: &Volume, busy: bool) -> ClickAction {
    if busy {
        return ClickAction::IgnoreBusy;
    }
    match &volume.state {
        VolumeState::Mounted { mount_point, .. } => ClickAction::OpenPath(mount_point.clone()),
        VolumeState::Unmounted => ClickAction::MountAndOpen,
        VolumeState::Locked => ClickAction::PromptUnlock,
    }
}

pub(super) fn click_action_for_mtp(device: &MtpDevice, busy: bool) -> ClickAction {
    if busy {
        return ClickAction::IgnoreBusy;
    }
    match &device.state {
        MtpState::Mounted { mount_path, .. } => ClickAction::OpenPath(mount_path.clone()),
        MtpState::Discovered => ClickAction::MountAndOpen,
    }
}

pub(super) fn dispatch_mtp_click(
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

impl Row {
    pub(in super::super) fn device_op(&self, key: &str) -> Option<DeviceOp> {
        let path = key.strip_prefix(DEVICE_KEY)?;
        self.busy_devices.op(path)
    }

    pub(in super::super) fn handle_device_message(&mut self, message: DeviceMessage) {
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

    pub(in super::super) fn prune_device_state(&mut self) {
        let volumes = self.shell.drives.volumes();
        let mtp_devices = self.shell.mtp.devices();
        self.device_prompts.prune(&volumes, &mtp_devices);
        self.pending_removals.prune(&volumes, &mtp_devices);
        let _ = self.busy_devices.prune(&volumes, &mtp_devices);
    }

    pub(in super::super) fn open_device(&mut self, key: &str) {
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

    pub(in super::super) fn unlock_device(&mut self, key: &str) {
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

    pub(in super::super) fn mount_device(&mut self, key: &str) {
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

    pub(in super::super) fn eject_device(&mut self, key: &str) {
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

    pub(in super::super) fn lock_device(&mut self, key: &str) {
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

pub(super) fn spawn_volume_remove(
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

pub(super) fn spawn_volume_lock(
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
