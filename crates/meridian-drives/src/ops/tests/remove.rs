use super::*;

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

#[test]
fn remove_syncs_mount_roots_before_unmount_and_reports_phases() {
    let (_bus, _server, client, log) = fake_udisks_bus(false, false);
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().canonicalize().unwrap();
    let mounted = unlocked_luks_volume(
        VolumeState::Mounted {
            mount_point: root.clone(),
            mount_points: vec![root],
        },
        false,
    );
    let sync_log = std::sync::Arc::clone(&log);
    let mut phases = Vec::new();
    let outcome = zbus::block_on(remove_on_with(
        &client,
        &mounted,
        &Objects::new(),
        false,
        |phase| phases.push(phase),
        move |_| {
            sync_log.lock().unwrap().push("Sync".to_owned());
            Ok(())
        },
    ));
    assert_eq!(outcome, Ok(RemoveOutcome::Ejected));
    assert_eq!(
        *log.lock().unwrap(),
        vec!["Sync", "Unmount", "Lock", "PowerOff"]
    );
    assert_eq!(
        phases,
        vec![
            OpPhase::Syncing,
            OpPhase::Unmounting,
            OpPhase::Locking,
            OpPhase::Ejecting,
        ]
    );
}

#[test]
fn remove_skips_pre_sync_when_non_force_mount_has_active_holders() {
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
    let sync_log = std::sync::Arc::clone(&log);
    let mut phases = Vec::new();
    let outcome = zbus::block_on(remove_on_with(
        &client,
        &mounted,
        &Objects::new(),
        false,
        |phase| phases.push(phase),
        move |_| {
            sync_log.lock().unwrap().push("Sync".to_owned());
            Ok(())
        },
    ));
    let _ = child.kill();
    let _ = child.wait();
    assert!(matches!(outcome, Err(DriveError::Busy(ref pids)) if pids.contains(&child.id())));
    assert_eq!(*log.lock().unwrap(), vec!["Unmount"]);
    assert_eq!(phases, vec![OpPhase::Unmounting]);
}

#[test]
fn force_remove_and_force_lock_sync_mount_roots_before_forced_unmount() {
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
    let sync_log = std::sync::Arc::clone(&log);
    let mut remove_phases = Vec::new();
    let remove_res = zbus::block_on(remove_on_with(
        &client,
        &mounted,
        &Objects::new(),
        true,
        |phase| remove_phases.push(phase),
        move |_| {
            sync_log.lock().unwrap().push("Sync".to_owned());
            Ok(())
        },
    ));
    assert_eq!(remove_res, Ok(RemoveOutcome::Ejected));
    assert_eq!(
        *log.lock().unwrap(),
        vec!["Sync", "Unmount(force)", "Lock", "PowerOff"]
    );
    assert_eq!(
        remove_phases,
        vec![
            OpPhase::Syncing,
            OpPhase::Unmounting,
            OpPhase::Locking,
            OpPhase::Ejecting,
        ]
    );

    log.lock().unwrap().clear();
    let sync_log = std::sync::Arc::clone(&log);
    let mut lock_phases = Vec::new();
    let lock_res = zbus::block_on(lock_on_with(
        &client,
        &mounted,
        true,
        |phase| lock_phases.push(phase),
        move |_| {
            sync_log.lock().unwrap().push("Sync".to_owned());
            Ok(())
        },
    ));
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(lock_res, Ok(LockOutcome::Locked));
    assert_eq!(*log.lock().unwrap(), vec!["Sync", "Unmount(force)", "Lock"]);
    assert_eq!(
        lock_phases,
        vec![OpPhase::Syncing, OpPhase::Unmounting, OpPhase::Locking]
    );
}

#[test]
fn sync_flushes_existing_mount_and_succeeds_on_unmounted_volume() {
    let unmounted = sample_volume(VolumeState::Unmounted);
    assert_eq!(zbus::block_on(sync(&unmounted)), Ok(()));

    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().canonicalize().unwrap();
    let mounted = sample_volume(VolumeState::Mounted {
        mount_point: root.clone(),
        mount_points: vec![root.clone(), root],
    });
    assert_eq!(zbus::block_on(sync(&mounted)), Ok(()));
}

#[test]
fn remove_internal_volume_with_siblings_returns_unmounted_without_eject() {
    let (_bus, _server, client, log) = fake_udisks_bus(false, true);
    let drive =
        OwnedObjectPath::try_from("/org/freedesktop/UDisks2/drives/usb".to_owned()).unwrap();
    let mut volume = sample_volume(VolumeState::Mounted {
        mount_point: PathBuf::from("/run/media/alice/Data"),
        mount_points: vec![PathBuf::from("/run/media/alice/Data")],
    });
    volume.object_path =
        OwnedObjectPath::try_from("/org/freedesktop/UDisks2/block_devices/dm_0".to_owned())
            .unwrap();
    volume.drive = Some(drive.clone());
    volume.removable = false;
    volume.ejectable = false;
    volume.can_power_off = false;

    let mut objects = Objects::new();
    objects.insert(
        OwnedObjectPath::try_from("/org/freedesktop/UDisks2/block_devices/sdb2".to_owned())
            .unwrap(),
        HashMap::from([
            (
                crate::BLOCK_IFACE.to_owned(),
                HashMap::from([(
                    "Drive".to_owned(),
                    OwnedValue::try_from(Value::from(drive)).unwrap(),
                )]),
            ),
            (
                FILESYSTEM_IFACE.to_owned(),
                HashMap::from([(
                    "MountPoints".to_owned(),
                    OwnedValue::try_from(Value::from(vec![b"/\0".to_vec()])).unwrap(),
                )]),
            ),
        ]),
    );

    let outcome = zbus::block_on(remove_on(&client, &volume, &objects, false));
    assert_eq!(outcome, Ok(RemoveOutcome::Unmounted));
    assert_eq!(*log.lock().unwrap(), vec!["Unmount"]);
}
