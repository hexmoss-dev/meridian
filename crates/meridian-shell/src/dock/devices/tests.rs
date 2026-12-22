mod mtp;
mod removals;
mod volumes;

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
            OwnedObjectPath::try_from("/org/freedesktop/UDisks2/drives/usb".to_owned()).unwrap(),
        ),
        encrypted: None,
        removable: true,
        ejectable: false,
        can_power_off,
        read_only: false,
    }
}
