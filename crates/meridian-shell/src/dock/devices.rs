//! External and removable drives in the dock before the Trash: mounted
//! volumes appear at full strength and open directly, unmounted volumes appear
//! dimmed and mount on click, and locked encrypted volumes open the file
//! manager to unlock.

use std::{collections::HashMap, rc::Rc};

use meridian_drives::{DriveError, RemoveOutcome, Volume, VolumeState};
use meridian_locale::tr;
use meridian_toolkit::Sender;

use super::{Message, Row};
use crate::{
    Shell,
    apps::Face,
    notify,
    question::{Answer, Question, Typed},
};

/// Prefix before a volume's `UDisks2` block object path in its dock item key.
pub(super) const DEVICE_KEY: &str = "device:";

pub(super) struct ShownDevice {
    pub face: Face,
    pub name: String,
    pub dimmed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DeviceMenuEntry {
    Open,
    Mount,
    Eject,
    Unmount,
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

pub(super) fn shown_for(volume: &Volume) -> ShownDevice {
    ShownDevice {
        face: Face::Named(volume.icon.clone()),
        name: volume.name.clone(),
        dimmed: !volume.is_mounted(),
    }
}

pub(super) fn shown(shell: &Shell, key: &str) -> Option<ShownDevice> {
    let volume = volume_of(shell, key)?;
    Some(shown_for(&volume))
}

pub(super) fn menu_entries_for(volume: &Volume, has_siblings: bool) -> Vec<DeviceMenuEntry> {
    let can_eject_drive = volume.can_safely_remove() && !has_siblings;
    match volume.state {
        VolumeState::Mounted { .. } => {
            let remove = if can_eject_drive {
                DeviceMenuEntry::Eject
            } else {
                DeviceMenuEntry::Unmount
            };
            vec![DeviceMenuEntry::Open, remove]
        }
        VolumeState::Unmounted => {
            let mut items = vec![DeviceMenuEntry::Mount];
            if can_eject_drive {
                items.push(DeviceMenuEntry::Eject);
            }
            items
        }
        VolumeState::Locked => {
            let mut items = vec![DeviceMenuEntry::Open];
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

impl Row {
    pub(super) fn open_device(&mut self, key: &str) {
        let Some(volume) = volume_of(&self.shell, key) else {
            return;
        };
        self.hop(key);
        match &volume.state {
            VolumeState::Mounted { mount_point, .. } => {
                crate::apps::open_uri(&meridian_desktop::exec::uri_of_path(mount_point));
            }
            VolumeState::Unmounted => mount_and_open(volume),
            VolumeState::Locked => crate::apps::open_file_manager(),
        }
    }
}

fn mount_and_open(volume: Volume) {
    meridian_loop::spawn(async move {
        match meridian_drives::mount(&volume).await {
            Ok(path) => crate::apps::open_uri(&meridian_desktop::exec::uri_of_path(&path)),
            Err(error) => tell_notice(
                &tr!("drive-was-not-mounted", drive = &volume.name),
                &error.to_string(),
            ),
        }
    });
}

pub(super) fn mount(shell: &Rc<Shell>, key: &str) {
    let Some(volume) = volume_of(shell, key) else {
        return;
    };
    meridian_loop::spawn(async move {
        if let Err(error) = meridian_drives::mount(&volume).await {
            tell_notice(
                &tr!("drive-was-not-mounted", drive = &volume.name),
                &error.to_string(),
            );
        }
    });
}

pub(super) fn eject(shell: &Rc<Shell>, key: &str) {
    let Some(volume) = volume_of(shell, key) else {
        return;
    };
    let snapshot = shell.drives.objects_snapshot();
    let shell = Rc::downgrade(shell);
    meridian_loop::spawn(async move {
        match meridian_drives::remove(&volume, &snapshot, false).await {
            Ok(RemoveOutcome::Ejected | RemoveOutcome::Unmounted) => {}
            Ok(RemoveOutcome::UnmountedSiblingsRemain) => tell_notice(
                &tr!("drive-unmounted-siblings-remain", drive = &volume.name),
                &tr!("other-partitions-still-mounted"),
            ),
            Err(DriveError::Busy(pids)) => {
                if let Some(shell) = shell.upgrade() {
                    ask_while_busy(&shell, volume, pids).await;
                }
            }
            Err(DriveError::Locked) => tell_failed(&volume.name, &DriveError::Locked.to_string()),
            Err(DriveError::Call(why)) => tell_failed(&volume.name, &why),
        }
    });
}

async fn ask_while_busy(shell: &Rc<Shell>, volume: Volume, pids: Vec<u32>) {
    let apps = meridian_loop::off_thread(move || {
        pids.into_iter()
            .filter_map(crate::apps::app_of)
            .collect::<Vec<_>>()
    })
    .await
    .unwrap_or_default();
    let body = std::iter::once(tr!("apps-still-have-files-open-on"))
        .chain(app_names(shell, apps))
        .collect::<Vec<_>>()
        .join("\n");
    let question = Question {
        heading: tr!("drive-is-in-use", drive = &volume.name),
        body,
        answer: tr!("take-out-anyway"),
        kind: Answer::Destructive,
        answer_by_default: false,
        typed: Typed::Nothing,
    };
    let weak = Rc::downgrade(shell);
    question.ask(&shell.questions, move |_| {
        let snapshot = weak
            .upgrade()
            .map(|shell| shell.drives.objects_snapshot())
            .unwrap_or_default();
        meridian_loop::spawn(async move {
            match meridian_drives::remove(&volume, &snapshot, true).await {
                Ok(RemoveOutcome::Ejected | RemoveOutcome::Unmounted) => {}
                Ok(RemoveOutcome::UnmountedSiblingsRemain) => tell_notice(
                    &tr!("drive-unmounted-siblings-remain", drive = &volume.name),
                    &tr!("other-partitions-still-mounted"),
                ),
                Err(DriveError::Busy(_)) => tell_failed(&volume.name, &tr!("apps-still-use-it")),
                Err(DriveError::Locked) => {
                    tell_failed(&volume.name, &DriveError::Locked.to_string());
                }
                Err(DriveError::Call(why)) => tell_failed(&volume.name, &why),
            }
        });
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

fn tell_failed(name: &str, why: &str) {
    tell_notice(&tr!("drive-was-not-taken-out", drive = name), why);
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

        assert!(!shown_for(&mounted).dimmed);
        assert!(shown_for(&unmounted).dimmed);
        assert!(shown_for(&locked).dimmed);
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
            vec![DeviceMenuEntry::Open, DeviceMenuEntry::Eject]
        );
        assert_eq!(menu_entries_for(&locked, true), vec![DeviceMenuEntry::Open]);

        let no_power_off = sample_volume(VolumeState::Unmounted, false);
        assert_eq!(
            menu_entries_for(&no_power_off, false),
            vec![DeviceMenuEntry::Mount]
        );
    }
}
