use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use meridian_loop::bus::{self, OBJECT_MANAGER, Objects};
use zbus::zvariant::{OwnedObjectPath, Value};

use crate::{
    DEVICE_BUSY_ERROR, DRIVE_IFACE, DriveError, ENCRYPTED_IFACE, FILESYSTEM_IFACE, RemoveOutcome,
    UDISKS_ROOT, UDISKS_SERVICE, Volume, classify::has_active_siblings,
};

/// Mounts `volume` via `UDisks2.Filesystem.Mount` and returns its mount path.
///
/// # Errors
/// Returns [`DriveError::Locked`] for locked encrypted volumes or
/// [`DriveError::Call`] when `UDisks2` refuses the mount.
pub async fn mount(volume: &Volume) -> Result<PathBuf, DriveError> {
    if let Some(existing) = volume.mount_point() {
        return Ok(existing.to_path_buf());
    }
    if volume.is_locked() {
        return Err(DriveError::Locked);
    }
    let system = bus::system()
        .await
        .map_err(|error| DriveError::Call(error.to_string()))?;
    let options: HashMap<&str, Value<'_>> = HashMap::new();
    let reply = system
        .call_method(
            Some(UDISKS_SERVICE),
            &volume.object_path,
            Some(FILESYSTEM_IFACE),
            "Mount",
            &(options,),
        )
        .await
        .map_err(map_zbus_error)?;
    let (mount_path,): (String,) = reply
        .body()
        .deserialize()
        .map_err(|error| DriveError::Call(error.to_string()))?;
    Ok(PathBuf::from(mount_path))
}

/// Safely removes `volume`: unmounts if mounted, locks its `Encrypted` backing
/// block if unlocked, and calls `Drive.Eject` (if `ejectable`) or
/// `Drive.PowerOff` (if `can_power_off`) only when no sibling partition on the
/// same drive remains active.
///
/// # Errors
/// Returns [`DriveError::Busy`] with PIDs holding open paths under the mount
/// point when `UDisks2` reports `DeviceBusy`, or [`DriveError::Call`] on other
/// D-Bus failures.
pub async fn remove(
    volume: &Volume,
    objects: &Objects,
    force: bool,
) -> Result<RemoveOutcome, DriveError> {
    let system = bus::system()
        .await
        .map_err(|error| DriveError::Call(error.to_string()))?;
    if let Some(mount_point) = volume.mount_point() {
        let options: HashMap<&str, Value<'_>> = if force {
            HashMap::from([("force", Value::from(true))])
        } else {
            HashMap::new()
        };
        if let Err(error) = call_void(
            &system,
            &volume.object_path,
            FILESYSTEM_IFACE,
            "Unmount",
            &options,
        )
        .await
        {
            if matches!(error, DriveError::Busy(_)) {
                let root = mount_point.to_path_buf();
                let pids = meridian_loop::off_thread(move || holders(&root))
                    .await
                    .unwrap_or_default();
                return Err(DriveError::Busy(pids));
            }
            return Err(error);
        }
    }
    if !volume.is_locked()
        && let Some(encrypted) = &volume.encrypted
    {
        call_void(&system, encrypted, ENCRYPTED_IFACE, "Lock", &HashMap::new()).await?;
    }
    eject_if_last_active(&system, volume, objects).await
}

async fn eject_if_last_active(
    system: &zbus::Connection,
    volume: &Volume,
    fallback_objects: &Objects,
) -> Result<RemoveOutcome, DriveError> {
    let Some(drive) = &volume.drive else {
        return Ok(RemoveOutcome::Unmounted);
    };
    let live = read_managed_objects(system).await;
    let snapshot = live.as_ref().unwrap_or(fallback_objects);
    if has_active_siblings(
        snapshot,
        drive,
        &volume.object_path,
        volume.encrypted.as_ref(),
    ) {
        return Ok(RemoveOutcome::UnmountedSiblingsRemain);
    }
    let empty = HashMap::new();
    if volume.ejectable {
        call_void(system, drive, DRIVE_IFACE, "Eject", &empty).await?;
        Ok(RemoveOutcome::Ejected)
    } else if volume.can_power_off {
        call_void(system, drive, DRIVE_IFACE, "PowerOff", &empty).await?;
        Ok(RemoveOutcome::Ejected)
    } else {
        Ok(RemoveOutcome::Unmounted)
    }
}

async fn read_managed_objects(system: &zbus::Connection) -> Option<Objects> {
    let reply = system
        .call_method(
            Some(UDISKS_SERVICE),
            UDISKS_ROOT,
            Some(OBJECT_MANAGER),
            "GetManagedObjects",
            &(),
        )
        .await
        .ok()?;
    reply
        .body()
        .deserialize::<(Objects,)>()
        .ok()
        .map(|(objects,)| objects)
}

async fn call_void(
    system: &zbus::Connection,
    path: &OwnedObjectPath,
    interface: &str,
    method: &str,
    options: &HashMap<&str, Value<'_>>,
) -> Result<(), DriveError> {
    system
        .call_method(
            Some(UDISKS_SERVICE),
            path,
            Some(interface),
            method,
            &(options,),
        )
        .await
        .map(|_| ())
        .map_err(map_zbus_error)
}

fn map_zbus_error(error: zbus::Error) -> DriveError {
    match error {
        zbus::Error::MethodError(name, ..) if name.as_str() == DEVICE_BUSY_ERROR => {
            DriveError::Busy(Vec::new())
        }
        zbus::Error::MethodError(_, Some(message), _) => DriveError::Call(message),
        other => DriveError::Call(other.to_string()),
    }
}

/// Processes holding an open file descriptor, working directory, root, or
/// executable under `root`. Walks `/proc`, so run off the main loop.
pub fn holders(root: &Path) -> Vec<u32> {
    let under =
        |link: PathBuf| std::fs::read_link(link).is_ok_and(|target| target.starts_with(root));
    let Ok(processes) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    processes
        .flatten()
        .filter_map(|process| {
            let pid: u32 = process.file_name().to_str()?.parse().ok()?;
            let folder = process.path();
            let holds = ["cwd", "root", "exe"]
                .iter()
                .any(|link| under(folder.join(link)))
                || std::fs::read_dir(folder.join("fd"))
                    .is_ok_and(|fds| fds.flatten().any(|fd| under(fd.path())));
            holds.then_some(pid)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::VolumeState;

    fn sample_volume(state: VolumeState) -> Volume {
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
            drive: None,
            encrypted: None,
            removable: true,
            ejectable: false,
            can_power_off: true,
            read_only: false,
        }
    }

    #[test]
    fn holders_detects_child_process_working_under_root() {
        let folder = tempfile::tempdir().unwrap();
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .current_dir(folder.path())
            .spawn()
            .unwrap();
        let held = holders(&folder.path().canonicalize().unwrap());
        let _ = child.kill();
        let _ = child.wait();
        assert!(held.contains(&child.id()), "{held:?}");
        assert!(!held.contains(&std::process::id()));
    }

    #[test]
    fn mount_returns_existing_mount_point_and_rejects_locked_volume() {
        let mounted = sample_volume(VolumeState::Mounted {
            mount_point: PathBuf::from("/run/media/alice/USB"),
            mount_points: vec![PathBuf::from("/run/media/alice/USB")],
        });
        assert_eq!(
            zbus::block_on(mount(&mounted)),
            Ok(PathBuf::from("/run/media/alice/USB"))
        );

        let locked = sample_volume(VolumeState::Locked);
        assert_eq!(zbus::block_on(mount(&locked)), Err(DriveError::Locked));
    }
}
