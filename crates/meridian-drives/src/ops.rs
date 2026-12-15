use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use meridian_loop::bus::{self, OBJECT_MANAGER, Objects};
use zbus::zvariant::{OwnedObjectPath, Value};

use crate::{
    DEVICE_BUSY_ERROR, DRIVE_IFACE, DriveError, ENCRYPTED_IFACE, FILESYSTEM_IFACE, LockOutcome,
    RemoveOutcome, UDISKS_ROOT, UDISKS_SERVICE, Volume, classify::has_active_siblings,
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
    remove_on(&system, volume, objects, force).await
}

async fn remove_on(
    system: &zbus::Connection,
    volume: &Volume,
    objects: &Objects,
    force: bool,
) -> Result<RemoveOutcome, DriveError> {
    unmount_if_mounted(system, volume, force).await?;
    if !volume.is_locked()
        && let Some(encrypted) = &volume.encrypted
    {
        call_void(system, encrypted, ENCRYPTED_IFACE, "Lock", &HashMap::new()).await?;
    }
    eject_if_last_active(system, volume, objects).await
}

/// Locks an unlocked encrypted `volume`: unmounts its filesystem first if
/// mounted, then calls `UDisks2.Encrypted.Lock` without ejecting or powering
/// off the underlying drive.
///
/// # Errors
/// Returns [`DriveError::NotEncrypted`] when `volume` has no encrypted backing
/// block, [`DriveError::Busy`] with PIDs holding open paths under the mount
/// point when `UDisks2` reports `DeviceBusy`, or [`DriveError::Call`] on other
/// D-Bus failures.
pub async fn lock(volume: &Volume, force: bool) -> Result<LockOutcome, DriveError> {
    if volume.encrypted.is_none() {
        return Err(DriveError::NotEncrypted);
    }
    if volume.is_locked() {
        return Ok(LockOutcome::AlreadyLocked);
    }
    let system = bus::system()
        .await
        .map_err(|error| DriveError::Call(error.to_string()))?;
    lock_on(&system, volume, force).await
}

async fn lock_on(
    system: &zbus::Connection,
    volume: &Volume,
    force: bool,
) -> Result<LockOutcome, DriveError> {
    let Some(encrypted) = &volume.encrypted else {
        return Err(DriveError::NotEncrypted);
    };
    if volume.is_locked() {
        return Ok(LockOutcome::AlreadyLocked);
    }
    unmount_if_mounted(system, volume, force).await?;
    call_void(system, encrypted, ENCRYPTED_IFACE, "Lock", &HashMap::new()).await?;
    Ok(LockOutcome::Locked)
}

async fn unmount_if_mounted(
    system: &zbus::Connection,
    volume: &Volume,
    force: bool,
) -> Result<(), DriveError> {
    let roots = volume_mount_roots(volume);
    if roots.is_empty() {
        return Ok(());
    }
    let options: HashMap<&str, Value<'_>> = if force {
        HashMap::from([("force", Value::from(true))])
    } else {
        HashMap::new()
    };
    let Err(error) = call_void(
        system,
        &volume.object_path,
        FILESYSTEM_IFACE,
        "Unmount",
        &options,
    )
    .await
    else {
        return Ok(());
    };
    if matches!(error, DriveError::Busy(_)) {
        let pids = meridian_loop::off_thread(move || holders_of(&roots))
            .await
            .unwrap_or_default();
        return Err(DriveError::Busy(pids));
    }
    Err(error)
}

fn volume_mount_roots(volume: &Volume) -> Vec<PathBuf> {
    let Some(primary) = volume.mount_point() else {
        return Vec::new();
    };
    let mut roots = volume.mount_points().to_vec();
    if !roots.iter().any(|point| point == primary) {
        roots.push(primary.to_path_buf());
    }
    roots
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
    holders_of(&[root])
}

/// Processes holding an open file descriptor, working directory, root, or
/// executable under any path in `roots`. Walks `/proc` once, returning each
/// matching PID at most once, so run off the main loop.
pub fn holders_of<P: AsRef<Path>>(roots: &[P]) -> Vec<u32> {
    if roots.is_empty() {
        return Vec::new();
    }
    let under = |link: PathBuf| {
        std::fs::read_link(link)
            .is_ok_and(|target| roots.iter().any(|root| target.starts_with(root.as_ref())))
    };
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

    #[test]
    fn lock_rejects_plain_volume_and_short_circuits_already_locked() {
        let plain = sample_volume(VolumeState::Unmounted);
        assert_eq!(
            zbus::block_on(lock(&plain, false)),
            Err(DriveError::NotEncrypted)
        );

        let mut locked = sample_volume(VolumeState::Locked);
        locked.encrypted = Some(
            OwnedObjectPath::try_from("/org/freedesktop/UDisks2/block_devices/sdb1".to_owned())
                .unwrap(),
        );
        assert_eq!(
            zbus::block_on(lock(&locked, false)),
            Ok(LockOutcome::AlreadyLocked)
        );
    }

    #[derive(Debug, zbus::DBusError)]
    #[zbus(prefix = "org.freedesktop.UDisks2.Error")]
    enum FakeUdisksError {
        #[zbus(error)]
        ZBus(zbus::Error),
        DeviceBusy(String),
        Failed(String),
    }

    struct PrivateBus {
        child: std::process::Child,
        address: String,
    }

    impl PrivateBus {
        fn start() -> Self {
            use std::io::BufRead as _;
            let mut child = std::process::Command::new("dbus-daemon")
                .args(["--session", "--print-address=1", "--nofork"])
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null())
                .spawn()
                .expect("dbus-daemon must be available for D-Bus tests");
            let mut reader = std::io::BufReader::new(child.stdout.take().unwrap());
            let mut address = String::new();
            reader.read_line(&mut address).unwrap();
            Self {
                child,
                address: address.trim().to_owned(),
            }
        }
    }

    impl Drop for PrivateBus {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    struct FakeFs {
        log: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
        busy: bool,
    }

    #[zbus::interface(name = "org.freedesktop.UDisks2.Filesystem")]
    impl FakeFs {
        #[expect(
            clippy::needless_pass_by_value,
            reason = "zbus interface macro deserializes D-Bus method arguments by value"
        )]
        fn unmount(
            &self,
            options: HashMap<String, zbus::zvariant::OwnedValue>,
        ) -> Result<(), FakeUdisksError> {
            let forced = options
                .get("force")
                .and_then(|value| bool::try_from(value).ok())
                .unwrap_or(false);
            self.log
                .lock()
                .unwrap()
                .push(if forced { "Unmount(force)" } else { "Unmount" }.to_owned());
            if self.busy && !forced {
                return Err(FakeUdisksError::DeviceBusy("target is busy".to_owned()));
            }
            Ok(())
        }
    }

    struct FakeEncrypted {
        log: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
        fail: bool,
    }

    #[zbus::interface(name = "org.freedesktop.UDisks2.Encrypted")]
    impl FakeEncrypted {
        #[expect(
            clippy::needless_pass_by_value,
            reason = "zbus interface macro deserializes D-Bus method arguments by value"
        )]
        fn lock(
            &self,
            options: HashMap<String, zbus::zvariant::OwnedValue>,
        ) -> Result<(), FakeUdisksError> {
            let _ = options;
            self.log.lock().unwrap().push("Lock".to_owned());
            if self.fail {
                return Err(FakeUdisksError::Failed("lock refused".to_owned()));
            }
            Ok(())
        }
    }

    struct FakeDrive {
        log: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    }

    #[zbus::interface(name = "org.freedesktop.UDisks2.Drive")]
    impl FakeDrive {
        #[expect(
            clippy::needless_pass_by_value,
            reason = "zbus interface macro deserializes D-Bus method arguments by value"
        )]
        fn eject(&self, options: HashMap<String, zbus::zvariant::OwnedValue>) {
            let _ = options;
            self.log.lock().unwrap().push("Eject".to_owned());
        }

        #[expect(
            clippy::needless_pass_by_value,
            reason = "zbus interface macro deserializes D-Bus method arguments by value"
        )]
        fn power_off(&self, options: HashMap<String, zbus::zvariant::OwnedValue>) {
            let _ = options;
            self.log.lock().unwrap().push("PowerOff".to_owned());
        }
    }

    fn fake_udisks_bus(
        fs_busy: bool,
        lock_fail: bool,
    ) -> (
        PrivateBus,
        zbus::Connection,
        zbus::Connection,
        std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    ) {
        let bus = PrivateBus::start();
        let log = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let (server, client) = zbus::block_on(async {
            let server = zbus::connection::Builder::address(bus.address.as_str())
                .unwrap()
                .name(UDISKS_SERVICE)
                .unwrap()
                .serve_at(
                    "/org/freedesktop/UDisks2/block_devices/dm_0",
                    FakeFs {
                        log: std::sync::Arc::clone(&log),
                        busy: fs_busy,
                    },
                )
                .unwrap()
                .serve_at(
                    "/org/freedesktop/UDisks2/block_devices/sdb1",
                    FakeEncrypted {
                        log: std::sync::Arc::clone(&log),
                        fail: lock_fail,
                    },
                )
                .unwrap()
                .serve_at(
                    "/org/freedesktop/UDisks2/drives/usb",
                    FakeDrive {
                        log: std::sync::Arc::clone(&log),
                    },
                )
                .unwrap()
                .build()
                .await
                .unwrap();
            let client = zbus::connection::Builder::address(bus.address.as_str())
                .unwrap()
                .build()
                .await
                .unwrap();
            (server, client)
        });
        (bus, server, client, log)
    }

    fn unlocked_luks_volume(state: VolumeState, ejectable: bool) -> Volume {
        Volume {
            object_path: OwnedObjectPath::try_from(
                "/org/freedesktop/UDisks2/block_devices/dm_0".to_owned(),
            )
            .unwrap(),
            device: PathBuf::from("/dev/dm-0"),
            uuid: String::new(),
            label: "Vault".to_owned(),
            fs_type: "ext4".to_owned(),
            size: 0,
            name: "Vault".to_owned(),
            icon: "drive-removable-media".to_owned(),
            state,
            drive: Some(
                OwnedObjectPath::try_from("/org/freedesktop/UDisks2/drives/usb".to_owned())
                    .unwrap(),
            ),
            encrypted: Some(
                OwnedObjectPath::try_from("/org/freedesktop/UDisks2/block_devices/sdb1".to_owned())
                    .unwrap(),
            ),
            removable: true,
            ejectable,
            can_power_off: true,
            read_only: false,
        }
    }

    #[test]
    fn remove_unmounts_and_locks_before_powering_off_or_ejecting() {
        let (_bus, _server, client, log) = fake_udisks_bus(false, false);
        let mounted = unlocked_luks_volume(
            VolumeState::Mounted {
                mount_point: PathBuf::from("/run/media/alice/Vault"),
                mount_points: vec![PathBuf::from("/run/media/alice/Vault")],
            },
            false,
        );
        let outcome = zbus::block_on(remove_on(&client, &mounted, &Objects::new(), false));
        assert_eq!(outcome, Ok(RemoveOutcome::Ejected));
        assert_eq!(*log.lock().unwrap(), vec!["Unmount", "Lock", "PowerOff"]);
    }

    #[test]
    fn remove_aborts_before_power_off_when_lock_fails() {
        let (_bus, _server, client, log) = fake_udisks_bus(false, true);
        let mounted = unlocked_luks_volume(
            VolumeState::Mounted {
                mount_point: PathBuf::from("/run/media/alice/Vault"),
                mount_points: vec![PathBuf::from("/run/media/alice/Vault")],
            },
            true,
        );
        let outcome = zbus::block_on(remove_on(&client, &mounted, &Objects::new(), false));
        assert!(matches!(outcome, Err(DriveError::Call(_))), "{outcome:?}");
        assert_eq!(*log.lock().unwrap(), vec!["Unmount", "Lock"]);
    }

    #[test]
    fn lock_unmounts_and_locks_without_eject_or_power_off() {
        let (_bus, _server, client, log) = fake_udisks_bus(false, false);
        let mounted = unlocked_luks_volume(
            VolumeState::Mounted {
                mount_point: PathBuf::from("/run/media/alice/Vault"),
                mount_points: vec![PathBuf::from("/run/media/alice/Vault")],
            },
            true,
        );
        let outcome = zbus::block_on(lock_on(&client, &mounted, true));
        assert_eq!(outcome, Ok(LockOutcome::Locked));
        assert_eq!(*log.lock().unwrap(), vec!["Unmount(force)", "Lock"]);

        log.lock().unwrap().clear();
        let unmounted = unlocked_luks_volume(VolumeState::Unmounted, true);
        let outcome = zbus::block_on(lock_on(&client, &unmounted, false));
        assert_eq!(outcome, Ok(LockOutcome::Locked));
        assert_eq!(*log.lock().unwrap(), vec!["Lock"]);
    }

    #[test]
    fn lock_reports_busy_holders_and_skips_encrypted_lock() {
        let (_bus, _server, client, log) = fake_udisks_bus(true, false);
        let folder = tempfile::tempdir().unwrap();
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .current_dir(folder.path())
            .spawn()
            .unwrap();
        let root = folder.path().canonicalize().unwrap();
        let mounted = unlocked_luks_volume(
            VolumeState::Mounted {
                mount_point: root.clone(),
                mount_points: vec![root],
            },
            false,
        );
        let outcome = zbus::block_on(lock_on(&client, &mounted, false));
        let _ = child.kill();
        let _ = child.wait();
        match outcome {
            Err(DriveError::Busy(pids)) => assert!(pids.contains(&child.id()), "{pids:?}"),
            other => panic!("expected DriveError::Busy, got {other:?}"),
        }
        assert_eq!(*log.lock().unwrap(), vec!["Unmount"]);
    }

    #[test]
    fn remove_and_lock_report_busy_holders_on_secondary_mount_points() {
        let (_bus, _server, client, _log) = fake_udisks_bus(true, false);
        let primary = tempfile::tempdir().unwrap();
        let secondary = tempfile::tempdir().unwrap();
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .current_dir(secondary.path())
            .spawn()
            .unwrap();
        let primary_root = primary.path().canonicalize().unwrap();
        let secondary_root = secondary.path().canonicalize().unwrap();
        let mounted = unlocked_luks_volume(
            VolumeState::Mounted {
                mount_point: primary_root.clone(),
                mount_points: vec![primary_root, secondary_root.clone()],
            },
            false,
        );
        let remove_outcome = zbus::block_on(remove_on(&client, &mounted, &HashMap::new(), false));
        let lock_outcome = zbus::block_on(lock_on(&client, &mounted, false));
        let duplicate_check = holders_of(&[&secondary_root, &secondary_root]);
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(
            duplicate_check
                .iter()
                .filter(|&&pid| pid == child.id())
                .count(),
            1,
            "duplicate roots must report each PID once: {duplicate_check:?}"
        );
        for (op, outcome) in [
            ("remove", remove_outcome.map(|_| ())),
            ("lock", lock_outcome.map(|_| ())),
        ] {
            match outcome {
                Err(DriveError::Busy(pids)) => assert!(
                    pids.contains(&child.id()),
                    "{op} missed secondary mount point holder {}: {pids:?}",
                    child.id()
                ),
                other => panic!("{op}: expected DriveError::Busy, got {other:?}"),
            }
        }
    }
}
