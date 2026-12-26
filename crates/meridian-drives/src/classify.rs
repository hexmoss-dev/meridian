use std::{
    collections::HashMap,
    ffi::OsStr,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

use meridian_loop::bus::{self, Objects, Properties};
use zbus::zvariant::{OwnedObjectPath, OwnedValue};

use crate::{
    BLOCK_IFACE, DRIVE_IFACE, ENCRYPTED_IFACE, FILESYSTEM_IFACE, PARTITION_IFACE, Volume,
    VolumeState,
};

const EXTERNAL_BUSES: &[&str] = &["usb", "ieee1394", "sdio"];
const EXTERNAL_MEDIA_PREFIXES: &[&str] = &["flash", "optical", "thumb"];
const SYSTEM_MOUNT_PREFIXES: &[&str] = &[
    "/boot", "/var", "/usr", "/nix", "/etc", "/opt", "/srv", "/sys", "/proc", "/dev", "/root",
    "/snap",
];
// Firmware, boot, recovery, and RAID/LVM partition types hidden as a fallback
// when udev rules do not set HintIgnore on unmounted internal partitions.
const SYSTEM_PARTITION_TYPES: &[&str] = &[
    "c12a7328-f81f-11d2-ba4b-00a0c93ec93b",
    "21686148-6449-6e6f-744e-656564454649",
    "bc13c2ff-59e6-4262-a352-b275fd6f7172",
    "e3c9e316-0b5c-4db8-817d-f92df00215ae",
    "de94bba4-06d1-4d40-a16a-bfd50179d6ac",
    "a19d880f-05fc-4d3b-a006-743f0f84911e",
    "e6d6d379-f507-44c2-a23c-238f2a3df928",
    "426f6f74-0000-11aa-aa11-00306543ecac",
    "0xef",
    "0x27",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum VolumeScope {
    External,
    Internal,
}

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
    } else if path == Path::new("/") {
        4
    } else {
        5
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
    volumes_with_scope(objects, VolumeScope::External)
}

/// Internal (non-external) volumes discovered from a `UDisks2` managed-object
/// snapshot, including the root filesystem, non-system mounted filesystems,
/// unmounted data partitions, and locked encrypted containers.
///
/// Unmounted internal partitions are included regardless of `HintSystem` (which
/// `UDisks2` sets on every non-removable drive), while `HintIgnore`,
/// `x-gvfs-hide`, firmware/boot/recovery partition types, and system-mounted
/// partitions other than `/` remain filtered out unless marked `x-gvfs-show`.
pub fn internal_volumes_in(objects: &Objects) -> Vec<Volume> {
    volumes_with_scope(objects, VolumeScope::Internal)
}

fn volumes_with_scope(objects: &Objects, scope: VolumeScope) -> Vec<Volume> {
    let mut volumes: Vec<Volume> = objects
        .iter()
        .filter_map(|(path, interfaces)| volume_from_object(objects, path, interfaces, scope))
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

struct BlockContext<'a> {
    objects: &'a Objects,
    interfaces: &'a HashMap<String, Properties>,
    block: &'a Properties,
    backing_block: Option<&'a Properties>,
    crypto_backing: Option<&'a str>,
}

fn volume_from_object(
    objects: &Objects,
    path: &OwnedObjectPath,
    interfaces: &HashMap<String, Properties>,
    scope: VolumeScope,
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

    let drive = resolve_drive_path(objects, block);
    let drive_props = drive
        .as_deref()
        .and_then(|drive_path| interface(objects, drive_path, DRIVE_IFACE));
    let ctx = BlockContext {
        objects,
        interfaces,
        block,
        backing_block,
        crypto_backing: crypto_backing.as_ref().map(|backing| backing.as_str()),
    };
    let state = filter_scope_state(&ctx, drive_props, state, scope)?;

    let encrypted = match state {
        VolumeState::Locked => Some(path.clone()),
        VolumeState::Mounted { .. } | VolumeState::Unmounted => crypto_backing,
    };
    let device = decode_nul_path(bus::get::<Vec<u8>>(block, "Device").unwrap_or_default());
    let mount_ref = match &state {
        VolumeState::Mounted { mount_point, .. } => Some(mount_point.as_path()),
        VolumeState::Unmounted | VolumeState::Locked => None,
    };
    let external = scope == VolumeScope::External;
    Some(Volume {
        object_path: path.clone(),
        name: name_of(block, drive_props, mount_ref, &device),
        icon: icon_of(
            block,
            drive_props,
            matches!(state, VolumeState::Locked),
            external,
        ),
        device,
        uuid: text(block, "IdUUID"),
        label: text(block, "IdLabel"),
        fs_type: text(block, "IdType"),
        size: bus::get::<u64>(block, "Size").unwrap_or(0),
        state,
        drive,
        encrypted,
        removable: external,
        ejectable: drive_props.is_some_and(|props| flag(props, "Ejectable")),
        can_power_off: drive_props.is_some_and(|props| flag(props, "CanPowerOff")),
        read_only: flag(block, "ReadOnly"),
    })
}

fn filter_scope_state(
    ctx: &BlockContext<'_>,
    drive_props: Option<&Properties>,
    state: VolumeState,
    scope: VolumeScope,
) -> Option<VolumeState> {
    match scope {
        VolumeScope::External => {
            if !drive_props.is_some_and(is_external_drive) {
                return None;
            }
            if let VolumeState::Mounted { mount_points, .. } = &state
                && mount_points.iter().any(|point| is_system_mount(point))
            {
                return None;
            }
            Some(state)
        }
        VolumeScope::Internal => {
            if drive_props.is_some_and(is_external_drive) {
                return None;
            }
            normalize_internal_state(ctx, state)
        }
    }
}

fn normalize_internal_state(ctx: &BlockContext<'_>, state: VolumeState) -> Option<VolumeState> {
    let explicit_show = has_fstab_option(ctx.block, b"x-gvfs-show")
        || ctx
            .backing_block
            .is_some_and(|backing| has_fstab_option(backing, b"x-gvfs-show"));
    match state {
        VolumeState::Mounted {
            mount_point,
            mount_points,
        } => {
            if mount_points.iter().any(|point| point == Path::new("/")) {
                return Some(VolumeState::Mounted {
                    mount_point: PathBuf::from("/"),
                    mount_points,
                });
            }
            if !explicit_show && is_system_mount(&mount_point) {
                return None;
            }
            Some(VolumeState::Mounted {
                mount_point,
                mount_points,
            })
        }
        VolumeState::Unmounted | VolumeState::Locked => {
            if !explicit_show
                && (is_system_partition(ctx)
                    || has_system_fstab_dir(ctx.block)
                    || ctx.backing_block.is_some_and(has_system_fstab_dir))
            {
                return None;
            }
            Some(state)
        }
    }
}

fn is_system_partition(ctx: &BlockContext<'_>) -> bool {
    let partition = ctx.interfaces.get(PARTITION_IFACE).or_else(|| {
        ctx.crypto_backing
            .and_then(|backing| interface(ctx.objects, backing, PARTITION_IFACE))
    });
    let Some(partition) = partition else {
        return false;
    };
    let kind = text(partition, "Type");
    SYSTEM_PARTITION_TYPES
        .iter()
        .any(|system| kind.eq_ignore_ascii_case(system))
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

fn any_fstab_entry(
    block: &Properties,
    predicate: impl Fn(&HashMap<String, OwnedValue>) -> bool,
) -> bool {
    let Some(raw) = block.get("Configuration") else {
        return false;
    };
    let Ok(entries) = Vec::<(String, HashMap<String, OwnedValue>)>::try_from(raw.clone()) else {
        return false;
    };
    entries
        .iter()
        .any(|(kind, details)| kind == "fstab" && predicate(details))
}

fn has_fstab_option(block: &Properties, target: &[u8]) -> bool {
    any_fstab_entry(block, |details| {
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

fn has_system_fstab_dir(block: &Properties) -> bool {
    any_fstab_entry(block, |details| {
        let Some(dir_value) = details.get("dir") else {
            return false;
        };
        let Ok(raw_dir) = Vec::<u8>::try_from(dir_value.clone()) else {
            return false;
        };
        let dir = decode_nul_path(raw_dir);
        !dir.as_os_str().is_empty() && is_system_mount(&dir)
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

// Bounds volume display names from untrusted removable-media labels.
const MAX_VOLUME_NAME_CHARS: usize = 128;

fn is_bidi_format(ch: char) -> bool {
    matches!(
        ch,
        '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
    )
}

fn sanitize_name(raw: &str) -> String {
    raw.trim()
        .chars()
        .filter(|&ch| !ch.is_control() && !is_bidi_format(ch))
        .take(MAX_VOLUME_NAME_CHARS)
        .collect::<String>()
        .trim()
        .to_owned()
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
    if let Some(found) = candidates
        .into_iter()
        .map(|name| sanitize_name(&name))
        .find(|name| !name.is_empty())
    {
        return found;
    }
    mount_point
        .and_then(Path::file_name)
        .or_else(|| device.file_name())
        .map(|name| sanitize_name(&name.to_string_lossy()))
        .unwrap_or_default()
}

fn icon_of(block: &Properties, drive: Option<&Properties>, locked: bool, external: bool) -> String {
    let given = text(block, "HintIconName");
    if !given.is_empty() {
        return given;
    }
    if locked {
        return "drive-harddisk-encrypted".to_owned();
    }
    let Some(drive) = drive else {
        return if external {
            "drive-removable-media".to_owned()
        } else {
            "drive-harddisk".to_owned()
        };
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
mod tests;
