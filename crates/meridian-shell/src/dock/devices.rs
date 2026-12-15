//! External and removable drives in the dock before the Trash: mounted
//! volumes appear at full strength and open directly, unmounted volumes appear
//! dimmed and mount on click, and locked encrypted volumes open the file
//! manager to unlock.

use std::{collections::HashMap, rc::Rc};

use meridian_drives::{DriveError, LockOutcome, RemoveOutcome, Volume, VolumeState};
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
const ENCRYPTED_REMOVABLE_ICON: &str = "drive-removable-media-encrypted";
const ENCRYPTED_HARDDISK_ICON: &str = "drive-harddisk-encrypted";
const FALLBACK_LOCK_BADGE: &str = "changes-prevent-symbolic";

pub(super) struct ShownDevice {
    pub face: Face,
    pub badge: Option<Face>,
    pub name: String,
    pub dimmed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DeviceMenuEntry {
    Open,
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
) -> ShownDevice {
    let badge = (volume.is_locked() && !has_encrypted_icon)
        .then(|| Face::Named(FALLBACK_LOCK_BADGE.to_owned()));
    ShownDevice {
        face: Face::Themed(drive_icon_names(volume)),
        badge,
        name: volume.name.clone(),
        dimmed: !volume.is_mounted(),
    }
}

pub(super) fn shown_for(volume: &Volume) -> ShownDevice {
    let has_encrypted_icon = volume.is_locked() && theme_has_encrypted_drive_icon(volume);
    shown_for_with_encrypted_icon(volume, has_encrypted_icon)
}

pub(super) fn shown(shell: &Shell, key: &str) -> Option<ShownDevice> {
    let volume = volume_of(shell, key)?;
    Some(shown_for(&volume))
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
        let outcome = meridian_drives::remove(&volume, &snapshot, false).await;
        handle_remove_outcome(&shell, volume, outcome, false).await;
    });
}

pub(super) fn lock(shell: &Rc<Shell>, key: &str) {
    let Some(volume) = volume_of(shell, key) else {
        return;
    };
    let shell = Rc::downgrade(shell);
    meridian_loop::spawn(async move {
        let outcome = meridian_drives::lock(&volume, false).await;
        handle_lock_outcome(&shell, volume, outcome, false).await;
    });
}

async fn handle_remove_outcome(
    shell: &std::rc::Weak<Shell>,
    volume: Volume,
    outcome: Result<RemoveOutcome, DriveError>,
    forced: bool,
) {
    match outcome {
        Ok(RemoveOutcome::Ejected | RemoveOutcome::Unmounted) => {}
        Ok(RemoveOutcome::UnmountedSiblingsRemain) => tell_notice(
            &tr!("drive-unmounted-siblings-remain", drive = &volume.name),
            &tr!("other-partitions-still-mounted"),
        ),
        Err(DriveError::Busy(pids)) if !forced => {
            if let Some(shell) = shell.upgrade() {
                ask_while_busy(&shell, volume, pids, BusyAction::Eject).await;
            }
        }
        Err(DriveError::Busy(_)) => tell_failed(&volume.name, &tr!("apps-still-use-it")),
        Err(error @ (DriveError::Locked | DriveError::NotEncrypted)) => {
            tell_failed(&volume.name, &error.to_string());
        }
        Err(DriveError::Call(why)) => tell_failed(&volume.name, &why),
    }
}

async fn handle_lock_outcome(
    shell: &std::rc::Weak<Shell>,
    volume: Volume,
    outcome: Result<LockOutcome, DriveError>,
    forced: bool,
) {
    match outcome {
        Ok(LockOutcome::Locked | LockOutcome::AlreadyLocked) => {}
        Err(DriveError::Busy(pids)) if !forced => {
            if let Some(shell) = shell.upgrade() {
                ask_while_busy(&shell, volume, pids, BusyAction::Lock).await;
            }
        }
        Err(DriveError::Busy(_)) => tell_lock_failed(&volume.name, &tr!("apps-still-use-it")),
        Err(error @ (DriveError::Locked | DriveError::NotEncrypted)) => {
            tell_lock_failed(&volume.name, &error.to_string());
        }
        Err(DriveError::Call(why)) => tell_lock_failed(&volume.name, &why),
    }
}

async fn ask_while_busy(shell: &Rc<Shell>, volume: Volume, pids: Vec<u32>, action: BusyAction) {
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
    question.ask(&shell.questions, move |_| {
        let weak = weak.clone();
        let volume = volume.clone();
        meridian_loop::spawn(async move {
            match action {
                BusyAction::Eject => {
                    let snapshot = weak
                        .upgrade()
                        .map(|shell| shell.drives.objects_snapshot())
                        .unwrap_or_default();
                    let outcome = meridian_drives::remove(&volume, &snapshot, true).await;
                    handle_remove_outcome(&weak, volume, outcome, true).await;
                }
                BusyAction::Lock => {
                    let outcome = meridian_drives::lock(&volume, true).await;
                    handle_lock_outcome(&weak, volume, outcome, true).await;
                }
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

fn tell_lock_failed(name: &str, why: &str) {
    tell_notice(&tr!("drive-was-not-locked", drive = name), why);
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
            vec![DeviceMenuEntry::Open, DeviceMenuEntry::Eject]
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

        let with_icon = shown_for_with_encrypted_icon(&locked_usb, true);
        assert!(with_icon.badge.is_none());
        assert!(with_icon.dimmed);

        let without_icon = shown_for_with_encrypted_icon(&locked_usb, false);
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
