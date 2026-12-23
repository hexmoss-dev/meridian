use meridian_drives::{Volume, VolumeState};
use meridian_locale::tr;

use super::{DEVICE_KEY, MTP_DEVICE_KEY, mtp_of, state::DeviceOp, volume_of};
use crate::{
    Shell,
    apps::Face,
    mtp::{MtpDevice, MtpState},
};

const ENCRYPTED_REMOVABLE_ICON: &str = "drive-removable-media-encrypted";
const ENCRYPTED_HARDDISK_ICON: &str = "drive-harddisk-encrypted";
pub(super) const FALLBACK_LOCK_BADGE: &str = "changes-prevent-symbolic";

pub(in super::super) struct ShownDevice {
    pub face: Face,
    pub badge: Option<Face>,
    pub name: String,
    pub dimmed: bool,
    pub spinning: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in super::super) enum DeviceMenuEntry {
    Open,
    Unlock,
    Mount,
    Lock,
    Eject,
    Unmount,
}

pub(in super::super) fn keys(shell: &Shell) -> Vec<String> {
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

pub(in super::super) fn shown(
    shell: &Shell,
    key: &str,
    op: Option<DeviceOp>,
) -> Option<ShownDevice> {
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

pub(in super::super) fn menu_entries(shell: &Shell, key: &str) -> Vec<DeviceMenuEntry> {
    if let Some(volume) = volume_of(shell, key) {
        let siblings = shell.drives.has_active_siblings(&volume);
        return menu_entries_for(&volume, siblings);
    }
    let Some(device) = mtp_of(shell, key) else {
        return Vec::new();
    };
    menu_entries_for_mtp(&device)
}
