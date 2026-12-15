use std::{
    collections::HashMap,
    ffi::OsStr,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

use meridian_loop::bus::{self, Objects, Properties};
use zbus::zvariant::{OwnedObjectPath, OwnedValue};

use crate::{BLOCK_IFACE, DRIVE_IFACE, ENCRYPTED_IFACE, FILESYSTEM_IFACE, Volume, VolumeState};

const EXTERNAL_BUSES: &[&str] = &["usb", "ieee1394", "sdio"];
const EXTERNAL_MEDIA_PREFIXES: &[&str] = &["flash", "optical", "thumb"];
const SYSTEM_MOUNT_PREFIXES: &[&str] = &[
    "/boot", "/var", "/usr", "/nix", "/etc", "/opt", "/srv", "/sys", "/proc", "/dev", "/root",
    "/snap",
];

/// Reports whether a `UDisks2.Drive` property map represents external or
/// removable hardware.
pub fn is_external_drive(drive: &Properties) -> bool {
    if flag(drive, "Removable") || flag(drive, "Ejectable") || flag(drive, "CanPowerOff") {
        return true;
    }
    let bus = text(drive, "ConnectionBus");
    if EXTERNAL_BUSES.contains(&bus.as_str()) {
        return true;
    }
    let media = text(drive, "Media");
    EXTERNAL_MEDIA_PREFIXES
        .iter()
        .any(|prefix| media.starts_with(prefix))
}

/// Reports whether `path` is a system mount location that must not appear as an
/// external user volume even when hosted on an external bus.
pub fn is_system_mount(path: &Path) -> bool {
    if path == Path::new("/") || path == Path::new("/home") || path == Path::new("/tmp") {
        return true;
    }
    SYSTEM_MOUNT_PREFIXES
        .iter()
        .any(|prefix| path.starts_with(prefix))
}

/// Selects the most user-facing mount point from a `Filesystem.MountPoints`
/// list, preserving raw non-UTF-8 OS bytes.
pub fn pick_mount_point(points: &[PathBuf]) -> Option<PathBuf> {
    if points.is_empty() {
        return None;
    }
    points
        .iter()
        .min_by_key(|path| mount_point_rank(path))
        .cloned()
}

fn mount_point_rank(path: &Path) -> u8 {
    if path.starts_with("/run/media/") {
        0
    } else if path.starts_with("/media/") {
        1
    } else if path.starts_with("/home/") && path.components().count() >= 4 {
        2
    } else if !is_system_mount(path) {
        3
    } else {
        4
    }
}

/// External and removable `UDisks2.Drive` object paths in `objects`.
pub fn removable_drives_in(objects: &Objects) -> Vec<OwnedObjectPath> {
    objects
        .iter()
        .filter(|(_, interfaces)| interfaces.get(DRIVE_IFACE).is_some_and(is_external_drive))
        .map(|(path, _)| path.clone())
        .collect()
}

/// External and removable volumes discovered from a `UDisks2` managed-object
/// snapshot, including mounted filesystems, unmounted filesystems, and locked
/// encrypted containers.
pub fn external_volumes_in(objects: &Objects) -> Vec<Volume> {
    let mut volumes: Vec<Volume> = objects
        .iter()
        .filter_map(|(path, interfaces)| volume_from_object(objects, path, interfaces))
        .collect();
    volumes.sort_by(|left, right| {
        left.name
            .to_lowercase()
            .cmp(&right.name.to_lowercase())
            .then_with(|| left.object_path.as_str().cmp(right.object_path.as_str()))
    });
    volumes
}

/// Reports whether another mounted filesystem or unlocked encrypted container
/// remains active on `drive`, excluding `exclude_block` and `exclude_encrypted`.
pub fn has_active_siblings(
    objects: &Objects,
    drive: &OwnedObjectPath,
    exclude_block: &OwnedObjectPath,
    exclude_encrypted: Option<&OwnedObjectPath>,
) -> bool {
    objects.iter().any(|(path, interfaces)| {
        if path == exclude_block || exclude_encrypted.is_some_and(|enc| enc == path) {
            return false;
        }
        let Some(block) = interfaces.get(BLOCK_IFACE) else {
            return false;
        };
        let Some(sibling_drive) = resolve_drive_path(objects, block) else {
            return false;
        };
        if &sibling_drive != drive {
            return false;
        }
        let mounted = interfaces
            .get(FILESYSTEM_IFACE)
            .is_some_and(|fs| !mount_points(fs).is_empty());
        let unlocked = interfaces
            .get(ENCRYPTED_IFACE)
            .is_some_and(|enc| object_path_prop(enc, "CleartextDevice").is_some());
        mounted || unlocked
    })
}

fn volume_from_object(
    objects: &Objects,
    path: &OwnedObjectPath,
    interfaces: &HashMap<String, Properties>,
) -> Option<Volume> {
    let block = interfaces.get(BLOCK_IFACE)?;
    let state = classify_state(interfaces)?;

    let crypto_backing = object_path_prop(block, "CryptoBackingDevice");
    let backing_block = crypto_backing
        .as_deref()
        .and_then(|backing| interface(objects, backing, BLOCK_IFACE));

    if is_hidden_block(block) || backing_block.is_some_and(is_hidden_block) {
        return None;
    }

    let drive = resolve_drive_path(objects, block)?;
    let drive_props = interface(objects, &drive, DRIVE_IFACE)?;
    if !is_external_drive(drive_props) {
        return None;
    }

    if let VolumeState::Mounted { mount_points, .. } = &state
        && mount_points.iter().any(|point| is_system_mount(point))
    {
        return None;
    }

    let encrypted = match state {
        VolumeState::Locked => Some(path.clone()),
        VolumeState::Mounted { .. } | VolumeState::Unmounted => crypto_backing,
    };
    let device = decode_nul_path(bus::get::<Vec<u8>>(block, "Device").unwrap_or_default());
    let mount_ref = match &state {
        VolumeState::Mounted { mount_point, .. } => Some(mount_point.as_path()),
        VolumeState::Unmounted | VolumeState::Locked => None,
    };
    let label = text(block, "IdLabel");
    let name = name_of(block, Some(drive_props), mount_ref, &device);
    let icon = icon_of(
        block,
        Some(drive_props),
        matches!(state, VolumeState::Locked),
    );

    Some(Volume {
        object_path: path.clone(),
        device,
        uuid: text(block, "IdUUID"),
        label,
        fs_type: text(block, "IdType"),
        size: bus::get::<u64>(block, "Size").unwrap_or(0),
        name,
        icon,
        state,
        drive: Some(drive),
        encrypted,
        removable: true,
        ejectable: flag(drive_props, "Ejectable"),
        can_power_off: flag(drive_props, "CanPowerOff"),
        read_only: flag(block, "ReadOnly"),
    })
}

fn classify_state(interfaces: &HashMap<String, Properties>) -> Option<VolumeState> {
    if let Some(filesystem) = interfaces.get(FILESYSTEM_IFACE) {
        let points = mount_points(filesystem);
        if let Some(mount_point) = pick_mount_point(&points) {
            return Some(VolumeState::Mounted {
                mount_point,
                mount_points: points,
            });
        }
        return Some(VolumeState::Unmounted);
    }
    if let Some(encrypted) = interfaces.get(ENCRYPTED_IFACE) {
        // Hide the outer encrypted block once its unlocked cleartext device exists.
        if object_path_prop(encrypted, "CleartextDevice").is_some() {
            return None;
        }
        return Some(VolumeState::Locked);
    }
    None
}

fn is_hidden_block(block: &Properties) -> bool {
    flag(block, "HintIgnore") || has_fstab_option(block, b"x-gvfs-hide")
}

fn has_fstab_option(block: &Properties, target: &[u8]) -> bool {
    let Some(raw) = block.get("Configuration") else {
        return false;
    };
    let Ok(entries) = Vec::<(String, HashMap<String, OwnedValue>)>::try_from(raw.clone()) else {
        return false;
    };
    entries.iter().any(|(kind, details)| {
        if kind != "fstab" {
            return false;
        }
        let Some(opts_value) = details.get("opts") else {
            return false;
        };
        let Ok(mut opts) = Vec::<u8>::try_from(opts_value.clone()) else {
            return false;
        };
        if opts.last() == Some(&0) {
            opts.pop();
        }
        opts.split(|&byte| byte == b',').any(|opt| opt == target)
    })
}

fn resolve_drive_path(objects: &Objects, block: &Properties) -> Option<OwnedObjectPath> {
    if let Some(backing) = object_path_prop(block, "CryptoBackingDevice")
        && let Some(backing_block) = interface(objects, &backing, BLOCK_IFACE)
        && let Some(drive) = object_path_prop(backing_block, "Drive")
    {
        return Some(drive);
    }
    object_path_prop(block, "Drive")
}

fn interface<'a>(objects: &'a Objects, path: &str, name: &str) -> Option<&'a Properties> {
    objects
        .iter()
        .find(|(object, _)| object.as_str() == path)?
        .1
        .get(name)
}

fn object_path_prop(properties: &Properties, key: &str) -> Option<OwnedObjectPath> {
    let raw = bus::path_of(properties, key);
    if raw.is_empty() || raw == "/" {
        return None;
    }
    OwnedObjectPath::try_from(raw).ok()
}

fn text(properties: &Properties, key: &str) -> String {
    bus::get::<String>(properties, key).unwrap_or_default()
}

fn flag(properties: &Properties, key: &str) -> bool {
    bus::get::<bool>(properties, key).unwrap_or(false)
}

pub(crate) fn decode_nul_path(mut bytes: Vec<u8>) -> PathBuf {
    if bytes.last() == Some(&0) {
        bytes.pop();
    }
    PathBuf::from(OsStr::from_bytes(&bytes))
}

fn mount_points(filesystem: &Properties) -> Vec<PathBuf> {
    bus::get::<Vec<Vec<u8>>>(filesystem, "MountPoints")
        .unwrap_or_default()
        .into_iter()
        .map(decode_nul_path)
        .filter(|path| !path.as_os_str().is_empty())
        .collect()
}

fn name_of(
    block: &Properties,
    drive: Option<&Properties>,
    mount_point: Option<&Path>,
    device: &Path,
) -> String {
    let model = drive
        .map(|drive| {
            [text(drive, "Vendor"), text(drive, "Model")]
                .iter()
                .map(|part| part.trim())
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default();
    let candidates = [text(block, "IdLabel"), text(block, "HintName"), model];
    if let Some(found) = candidates.into_iter().find(|name| !name.trim().is_empty()) {
        return found.trim().to_owned();
    }
    mount_point
        .and_then(Path::file_name)
        .or_else(|| device.file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn icon_of(block: &Properties, drive: Option<&Properties>, locked: bool) -> String {
    let given = text(block, "HintIconName");
    if !given.is_empty() {
        return given;
    }
    if locked {
        return "drive-harddisk-encrypted".to_owned();
    }
    let Some(drive) = drive else {
        return "drive-removable-media".to_owned();
    };
    let media = text(drive, "Media");
    if media.starts_with("optical") {
        "media-optical".to_owned()
    } else if media.starts_with("flash") {
        "media-flash".to_owned()
    } else if flag(drive, "Removable")
        || text(drive, "ConnectionBus") == "usb"
        || media.starts_with("thumb")
    {
        "drive-removable-media".to_owned()
    } else {
        "drive-harddisk".to_owned()
    }
}

#[cfg(test)]
mod tests {
    use zbus::zvariant::Value;

    use super::*;

    fn props(pairs: &[(&str, Value<'_>)]) -> Properties {
        pairs
            .iter()
            .map(|(key, value)| {
                (
                    (*key).to_owned(),
                    OwnedValue::try_from(value.clone()).unwrap(),
                )
            })
            .collect()
    }

    fn insert_obj(objects: &mut Objects, path: &str, interfaces: Vec<(&str, Properties)>) {
        objects.insert(
            OwnedObjectPath::try_from(path.to_owned()).unwrap(),
            interfaces
                .into_iter()
                .map(|(name, props)| (name.to_owned(), props))
                .collect(),
        );
    }

    fn nul_bytes(raw: &[u8]) -> Vec<u8> {
        let mut out = raw.to_vec();
        out.push(0);
        out
    }

    fn mount_list(points: &[&[u8]]) -> Value<'static> {
        Value::from(
            points
                .iter()
                .map(|point| nul_bytes(point))
                .collect::<Vec<_>>(),
        )
    }

    fn path_val(path: &str) -> OwnedObjectPath {
        OwnedObjectPath::try_from(path.to_owned()).unwrap()
    }

    #[test]
    fn superfloppy_usb_stick_and_unmounted_partition_are_discovered() {
        let mut objects = Objects::new();
        let drive = path_val("/org/freedesktop/UDisks2/drives/usb_stick");
        insert_obj(
            &mut objects,
            drive.as_str(),
            vec![(
                DRIVE_IFACE,
                props(&[
                    ("Removable", true.into()),
                    ("Ejectable", false.into()),
                    ("CanPowerOff", true.into()),
                    ("ConnectionBus", "usb".into()),
                    ("Media", "thumb".into()),
                    ("Vendor", "Acme ".into()),
                    ("Model", "Flash".into()),
                ]),
            )],
        );
        // Superfloppy: Filesystem directly on /dev/sdb without Partition interface.
        insert_obj(
            &mut objects,
            "/org/freedesktop/UDisks2/block_devices/sdb",
            vec![
                (
                    BLOCK_IFACE,
                    props(&[
                        ("Drive", Value::from(drive.clone())),
                        ("Device", Value::from(nul_bytes(b"/dev/sdb"))),
                        ("IdLabel", "".into()),
                    ]),
                ),
                (FILESYSTEM_IFACE, props(&[("MountPoints", mount_list(&[]))])),
            ],
        );

        let found = external_volumes_in(&objects);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "Acme Flash");
        assert_eq!(found[0].icon, "drive-removable-media");
        assert_eq!(found[0].state, VolumeState::Unmounted);
        assert!(found[0].can_power_off);
        assert!(!found[0].ejectable);
        assert!(found[0].can_safely_remove());
        assert_eq!(removable_drives_in(&objects), vec![drive]);
    }

    #[test]
    fn usb_ssd_with_hint_system_allowed_unless_mounted_on_system_path() {
        let mut objects = Objects::new();
        let ssd = path_val("/org/freedesktop/UDisks2/drives/usb_ssd");
        let internal = path_val("/org/freedesktop/UDisks2/drives/nvme0");
        insert_obj(
            &mut objects,
            ssd.as_str(),
            vec![(
                DRIVE_IFACE,
                props(&[
                    ("Removable", false.into()),
                    ("Ejectable", false.into()),
                    ("CanPowerOff", false.into()),
                    ("ConnectionBus", "usb".into()),
                    ("Model", "FastSSD".into()),
                ]),
            )],
        );
        insert_obj(
            &mut objects,
            internal.as_str(),
            vec![(
                DRIVE_IFACE,
                props(&[
                    ("Removable", false.into()),
                    ("Ejectable", false.into()),
                    ("CanPowerOff", false.into()),
                    ("ConnectionBus", "pci".into()),
                ]),
            )],
        );
        insert_obj(
            &mut objects,
            "/org/freedesktop/UDisks2/block_devices/sdc1",
            vec![
                (
                    BLOCK_IFACE,
                    props(&[
                        ("Drive", Value::from(ssd.clone())),
                        ("HintSystem", true.into()),
                        ("IdLabel", "Projects".into()),
                    ]),
                ),
                (
                    FILESYSTEM_IFACE,
                    props(&[("MountPoints", mount_list(&[b"/run/media/alice/Projects"]))]),
                ),
            ],
        );
        // Same USB SSD but mounted on /boot must be excluded.
        insert_obj(
            &mut objects,
            "/org/freedesktop/UDisks2/block_devices/sdc2",
            vec![
                (
                    BLOCK_IFACE,
                    props(&[
                        ("Drive", Value::from(ssd)),
                        ("HintSystem", true.into()),
                        ("IdLabel", "Boot".into()),
                    ]),
                ),
                (
                    FILESYSTEM_IFACE,
                    props(&[("MountPoints", mount_list(&[b"/boot/efi"]))]),
                ),
            ],
        );
        // Internal NVMe disk must be excluded even when unmounted.
        insert_obj(
            &mut objects,
            "/org/freedesktop/UDisks2/block_devices/nvme0n1p1",
            vec![
                (
                    BLOCK_IFACE,
                    props(&[
                        ("Drive", Value::from(internal)),
                        ("HintSystem", true.into()),
                        ("IdLabel", "Root".into()),
                    ]),
                ),
                (FILESYSTEM_IFACE, props(&[("MountPoints", mount_list(&[]))])),
            ],
        );

        let found = external_volumes_in(&objects);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].name, "Projects");
        assert_eq!(
            found[0].mount_point(),
            Some(Path::new("/run/media/alice/Projects"))
        );
    }

    #[test]
    fn sdio_and_optical_drives_resolve_expected_icons() {
        let mut objects = Objects::new();
        let sd = path_val("/org/freedesktop/UDisks2/drives/sd0");
        let dvd = path_val("/org/freedesktop/UDisks2/drives/sr0");
        insert_obj(
            &mut objects,
            sd.as_str(),
            vec![(
                DRIVE_IFACE,
                props(&[
                    ("ConnectionBus", "sdio".into()),
                    ("Media", "flash_sd".into()),
                ]),
            )],
        );
        insert_obj(
            &mut objects,
            dvd.as_str(),
            vec![(
                DRIVE_IFACE,
                props(&[("Ejectable", true.into()), ("Media", "optical_dvd".into())]),
            )],
        );
        insert_obj(
            &mut objects,
            "/org/freedesktop/UDisks2/block_devices/mmcblk0p1",
            vec![
                (
                    BLOCK_IFACE,
                    props(&[("Drive", Value::from(sd)), ("IdLabel", "Camera SD".into())]),
                ),
                (FILESYSTEM_IFACE, props(&[("MountPoints", mount_list(&[]))])),
            ],
        );
        insert_obj(
            &mut objects,
            "/org/freedesktop/UDisks2/block_devices/sr0",
            vec![
                (
                    BLOCK_IFACE,
                    props(&[("Drive", Value::from(dvd)), ("IdLabel", "Disc".into())]),
                ),
                (
                    FILESYSTEM_IFACE,
                    props(&[("MountPoints", mount_list(&[b"/run/media/alice/Disc"]))]),
                ),
            ],
        );

        let found = external_volumes_in(&objects);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].name, "Camera SD");
        assert_eq!(found[0].icon, "media-flash");
        assert_eq!(found[1].name, "Disc");
        assert_eq!(found[1].icon, "media-optical");
        assert!(found[1].ejectable);
    }

    #[test]
    fn luks_locked_and_unlocked_volumes_inherit_drive_without_duplicates() {
        let mut objects = Objects::new();
        let drive = path_val("/org/freedesktop/UDisks2/drives/vault_usb");
        insert_obj(
            &mut objects,
            drive.as_str(),
            vec![(
                DRIVE_IFACE,
                props(&[
                    ("Removable", true.into()),
                    ("CanPowerOff", true.into()),
                    ("ConnectionBus", "usb".into()),
                ]),
            )],
        );
        // Locked LUKS partition.
        insert_obj(
            &mut objects,
            "/org/freedesktop/UDisks2/block_devices/sdb1",
            vec![
                (
                    BLOCK_IFACE,
                    props(&[
                        ("Drive", Value::from(drive.clone())),
                        ("IdLabel", "Secret Locked".into()),
                    ]),
                ),
                (
                    ENCRYPTED_IFACE,
                    props(&[("CleartextDevice", Value::from(path_val("/")))]),
                ),
            ],
        );
        // Unlocked LUKS partition: outer sdb2 has CleartextDevice = dm_0.
        let dm0 = path_val("/org/freedesktop/UDisks2/block_devices/dm_0");
        let sdb2 = path_val("/org/freedesktop/UDisks2/block_devices/sdb2");
        insert_obj(
            &mut objects,
            sdb2.as_str(),
            vec![
                (BLOCK_IFACE, props(&[("Drive", Value::from(drive.clone()))])),
                (
                    ENCRYPTED_IFACE,
                    props(&[("CleartextDevice", Value::from(dm0.clone()))]),
                ),
            ],
        );
        insert_obj(
            &mut objects,
            dm0.as_str(),
            vec![
                (
                    BLOCK_IFACE,
                    props(&[
                        ("Drive", Value::from(path_val("/"))),
                        ("CryptoBackingDevice", Value::from(sdb2.clone())),
                        ("IdLabel", "Vault Open".into()),
                    ]),
                ),
                (
                    FILESYSTEM_IFACE,
                    props(&[("MountPoints", mount_list(&[b"/run/media/alice/Vault"]))]),
                ),
            ],
        );

        let found = external_volumes_in(&objects);
        assert_eq!(found.len(), 2, "{found:?}");
        assert_eq!(found[0].name, "Secret Locked");
        assert_eq!(found[0].state, VolumeState::Locked);
        assert_eq!(found[0].icon, "drive-harddisk-encrypted");
        assert_eq!(
            found[0].encrypted,
            Some(path_val("/org/freedesktop/UDisks2/block_devices/sdb1"))
        );

        assert_eq!(found[1].name, "Vault Open");
        assert!(found[1].is_mounted());
        assert_eq!(found[1].drive, Some(drive));
        assert_eq!(found[1].encrypted, Some(sdb2));
        assert!(found[1].can_power_off);
    }

    #[test]
    fn luks_unlocked_volume_inherits_backing_hint_ignore() {
        let mut objects = Objects::new();
        let drive = path_val("/org/freedesktop/UDisks2/drives/vault_usb");
        let dm1 = path_val("/org/freedesktop/UDisks2/block_devices/dm_1");
        let sdb3 = path_val("/org/freedesktop/UDisks2/block_devices/sdb3");
        insert_obj(
            &mut objects,
            drive.as_str(),
            vec![(DRIVE_IFACE, props(&[("ConnectionBus", "usb".into())]))],
        );
        insert_obj(
            &mut objects,
            sdb3.as_str(),
            vec![
                (
                    BLOCK_IFACE,
                    props(&[("Drive", Value::from(drive)), ("HintIgnore", true.into())]),
                ),
                (
                    ENCRYPTED_IFACE,
                    props(&[("CleartextDevice", Value::from(dm1.clone()))]),
                ),
            ],
        );
        insert_obj(
            &mut objects,
            dm1.as_str(),
            vec![
                (
                    BLOCK_IFACE,
                    props(&[
                        ("Drive", Value::from(path_val("/"))),
                        ("CryptoBackingDevice", Value::from(sdb3)),
                        ("IdLabel", "Hidden Vault".into()),
                    ]),
                ),
                (
                    FILESYSTEM_IFACE,
                    props(&[("MountPoints", mount_list(&[b"/run/media/alice/Hidden"]))]),
                ),
            ],
        );

        assert_eq!(external_volumes_in(&objects), []);
    }

    #[test]
    fn multi_mount_btrfs_selects_user_facing_non_utf8_mount_point() {
        let mut objects = Objects::new();
        let drive = path_val("/org/freedesktop/UDisks2/drives/btrfs_usb");
        insert_obj(
            &mut objects,
            drive.as_str(),
            vec![(DRIVE_IFACE, props(&[("ConnectionBus", "usb".into())]))],
        );
        let non_utf8_media = b"/run/media/alice/disk-\xff";
        insert_obj(
            &mut objects,
            "/org/freedesktop/UDisks2/block_devices/sdd1",
            vec![
                (
                    BLOCK_IFACE,
                    props(&[("Drive", Value::from(drive)), ("IdLabel", "Backup".into())]),
                ),
                (
                    FILESYSTEM_IFACE,
                    props(&[("MountPoints", mount_list(&[b"/mnt/subvol", non_utf8_media]))]),
                ),
            ],
        );

        let found = external_volumes_in(&objects);
        assert_eq!(found.len(), 1);
        assert_eq!(
            found[0].mount_point().unwrap().as_os_str().as_bytes(),
            non_utf8_media
        );
    }

    #[test]
    fn hint_ignore_and_gvfs_hide_exclude_volumes() {
        let mut objects = Objects::new();
        let drive = path_val("/org/freedesktop/UDisks2/drives/usb0");
        insert_obj(
            &mut objects,
            drive.as_str(),
            vec![(DRIVE_IFACE, props(&[("Removable", true.into())]))],
        );
        insert_obj(
            &mut objects,
            "/org/freedesktop/UDisks2/block_devices/sde1",
            vec![
                (
                    BLOCK_IFACE,
                    props(&[
                        ("Drive", Value::from(drive.clone())),
                        ("HintIgnore", true.into()),
                    ]),
                ),
                (FILESYSTEM_IFACE, props(&[("MountPoints", mount_list(&[]))])),
            ],
        );
        let mut fstab_details = HashMap::<String, OwnedValue>::new();
        fstab_details.insert(
            "opts".to_owned(),
            OwnedValue::try_from(Value::from(nul_bytes(b"defaults,noauto,x-gvfs-hide"))).unwrap(),
        );
        let config_entry = vec![("fstab".to_owned(), fstab_details)];
        let mut block_props = props(&[("Drive", Value::from(drive))]);
        block_props.insert(
            "Configuration".to_owned(),
            OwnedValue::try_from(Value::from(config_entry)).unwrap(),
        );
        insert_obj(
            &mut objects,
            "/org/freedesktop/UDisks2/block_devices/sde2",
            vec![
                (BLOCK_IFACE, block_props),
                (FILESYSTEM_IFACE, props(&[("MountPoints", mount_list(&[]))])),
            ],
        );

        assert_eq!(external_volumes_in(&objects), []);
    }

    #[test]
    fn has_active_siblings_detects_mounted_and_unlocked_partitions_on_same_drive() {
        let mut objects = Objects::new();
        let drive = path_val("/org/freedesktop/UDisks2/drives/multi");
        let p1 = path_val("/org/freedesktop/UDisks2/block_devices/sdf1");
        let p2 = path_val("/org/freedesktop/UDisks2/block_devices/sdf2");
        insert_obj(
            &mut objects,
            drive.as_str(),
            vec![(DRIVE_IFACE, props(&[("CanPowerOff", true.into())]))],
        );
        insert_obj(
            &mut objects,
            p1.as_str(),
            vec![
                (BLOCK_IFACE, props(&[("Drive", Value::from(drive.clone()))])),
                (
                    FILESYSTEM_IFACE,
                    props(&[("MountPoints", mount_list(&[b"/run/media/alice/Part1"]))]),
                ),
            ],
        );
        insert_obj(
            &mut objects,
            p2.as_str(),
            vec![
                (BLOCK_IFACE, props(&[("Drive", Value::from(drive.clone()))])),
                (
                    FILESYSTEM_IFACE,
                    props(&[("MountPoints", mount_list(&[b"/run/media/alice/Part2"]))]),
                ),
            ],
        );

        assert!(has_active_siblings(&objects, &drive, &p1, None));

        // Unmount p2 -> no active siblings remain for p1.
        insert_obj(
            &mut objects,
            p2.as_str(),
            vec![
                (BLOCK_IFACE, props(&[("Drive", Value::from(drive.clone()))])),
                (FILESYSTEM_IFACE, props(&[("MountPoints", mount_list(&[]))])),
            ],
        );
        assert!(!has_active_siblings(&objects, &drive, &p1, None));
    }

    #[test]
    fn system_mount_classification_allows_user_mounts_under_home_and_media() {
        assert!(is_system_mount(Path::new("/")));
        assert!(is_system_mount(Path::new("/boot")));
        assert!(is_system_mount(Path::new("/boot/efi")));
        assert!(is_system_mount(Path::new("/var/lib")));
        assert!(is_system_mount(Path::new("/usr/local")));
        assert!(is_system_mount(Path::new("/home")));
        assert!(is_system_mount(Path::new("/tmp")));
        assert!(is_system_mount(Path::new("/nix/store")));
        assert!(!is_system_mount(Path::new("/tmp/session/media/USB")));
        assert!(!is_system_mount(Path::new("/home/alice/usb")));
        assert!(!is_system_mount(Path::new("/run/media/alice/USB")));
        assert!(!is_system_mount(Path::new("/media/usb")));
    }
}
