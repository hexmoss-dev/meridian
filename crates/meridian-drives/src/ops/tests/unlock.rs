use super::*;

#[test]
fn unlock_rejects_plain_volume_and_short_circuits_already_unlocked() {
    let plain = sample_volume(VolumeState::Unmounted);
    assert_eq!(
        zbus::block_on(unlock(&plain, "secret")),
        Err(DriveError::NotEncrypted)
    );
    assert_eq!(
        zbus::block_on(unlock_and_mount(&plain, "secret")),
        Err(DriveError::NotEncrypted)
    );

    let unlocked = unlocked_luks_volume(VolumeState::Unmounted, false);
    assert_eq!(
        zbus::block_on(unlock(&unlocked, "secret")),
        Ok(UnlockOutcome::AlreadyUnlocked(unlocked.object_path.clone()))
    );

    let mounted = unlocked_luks_volume(
        VolumeState::Mounted {
            mount_point: PathBuf::from("/run/media/alice/Vault"),
            mount_points: vec![PathBuf::from("/run/media/alice/Vault")],
        },
        false,
    );
    assert_eq!(
        zbus::block_on(unlock_and_mount(&mounted, "secret")),
        Ok(PathBuf::from("/run/media/alice/Vault"))
    );
}

#[test]
fn unlock_succeeds_and_rejects_wrong_passphrase() {
    let (_bus, _server, client, log) = fake_udisks_bus(false, false);
    let locked = locked_luks_volume();

    let wrong = zbus::block_on(unlock_on(&client, &locked, "bad-pass"));
    assert_eq!(wrong, Err(DriveError::WrongPassphrase));

    let ok = zbus::block_on(unlock_on(&client, &locked, "secret"));
    assert_eq!(
        ok,
        Ok(UnlockOutcome::Unlocked(
            OwnedObjectPath::try_from("/org/freedesktop/UDisks2/block_devices/dm_0".to_owned())
                .unwrap()
        ))
    );
    assert_eq!(*log.lock().unwrap(), vec!["Unlock", "Unlock"]);
}

#[test]
fn unlock_distinguishes_canceled_not_authorized_and_other_errors() {
    let locked = locked_luks_volume();

    let (_bus, _server, client, _) = fake_udisks_bus_with(
        false,
        false,
        FakeUnlockBehavior::Cancelled,
        FakeMountBehavior::Succeed("/run/media/alice/Vault".to_owned()),
    );
    assert_eq!(
        zbus::block_on(unlock_on(&client, &locked, "secret")),
        Err(DriveError::Canceled)
    );

    let (_bus, _server, client, _) = fake_udisks_bus_with(
        false,
        false,
        FakeUnlockBehavior::NotAuthorizedDismissed,
        FakeMountBehavior::Succeed("/run/media/alice/Vault".to_owned()),
    );
    assert_eq!(
        zbus::block_on(unlock_on(&client, &locked, "secret")),
        Err(DriveError::Canceled)
    );

    let (_bus, _server, client, _) = fake_udisks_bus_with(
        false,
        false,
        FakeUnlockBehavior::NotAuthorized,
        FakeMountBehavior::Succeed("/run/media/alice/Vault".to_owned()),
    );
    assert!(matches!(
        zbus::block_on(unlock_on(&client, &locked, "secret")),
        Err(DriveError::NotAuthorized(_))
    ));

    let (_bus, _server, client, _) = fake_udisks_bus_with(
        false,
        false,
        FakeUnlockBehavior::OtherFailure("I/O error reading LUKS header".to_owned()),
        FakeMountBehavior::Succeed("/run/media/alice/Vault".to_owned()),
    );
    assert!(matches!(
        zbus::block_on(unlock_on(&client, &locked, "secret")),
        Err(DriveError::Call(ref msg)) if msg.contains("I/O error")
    ));
}

#[test]
fn unlock_resolves_cleartext_when_bus_reports_already_unlocked() {
    let cleartext = "/org/freedesktop/UDisks2/block_devices/dm_0".to_owned();
    let (_bus, _server, client, _) = fake_udisks_bus_with(
        false,
        false,
        FakeUnlockBehavior::AlreadyUnlocked {
            cleartext: cleartext.clone(),
        },
        FakeMountBehavior::Succeed("/run/media/alice/Vault".to_owned()),
    );
    let locked = locked_luks_volume();
    let outcome = zbus::block_on(unlock_on(&client, &locked, "secret"));
    assert_eq!(
        outcome,
        Ok(UnlockOutcome::AlreadyUnlocked(
            OwnedObjectPath::try_from(cleartext).unwrap()
        ))
    );
}

#[test]
fn unlock_and_mount_unlocks_then_mounts_cleartext_and_stops_on_wrong_passphrase() {
    let (_bus, _server, client, log) = fake_udisks_bus(false, false);
    let locked = locked_luks_volume();

    let wrong = zbus::block_on(unlock_and_mount_on(
        &client,
        &locked,
        "nope",
        2,
        Duration::from_millis(1),
    ));
    assert_eq!(wrong, Err(DriveError::WrongPassphrase));
    assert_eq!(*log.lock().unwrap(), vec!["Unlock"]);

    log.lock().unwrap().clear();
    let mounted = zbus::block_on(unlock_and_mount_on(
        &client,
        &locked,
        "secret",
        2,
        Duration::from_millis(1),
    ));
    assert_eq!(mounted, Ok(PathBuf::from("/run/media/alice/Vault")));
    assert_eq!(*log.lock().unwrap(), vec!["Unlock", "Mount"]);
}

struct FakePendingFs {
    log: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    pending_attempts: usize,
    attempts: std::sync::atomic::AtomicUsize,
    mount_path: String,
}

#[zbus::interface(name = "org.freedesktop.UDisks2.Filesystem")]
impl FakePendingFs {
    #[expect(
        clippy::needless_pass_by_value,
        reason = "zbus interface macro deserializes D-Bus method arguments by value"
    )]
    fn mount(
        &self,
        options: HashMap<String, zbus::zvariant::OwnedValue>,
    ) -> Result<String, zbus::fdo::Error> {
        let _ = options;
        let attempt = self
            .attempts
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.log.lock().unwrap().push("Mount".to_owned());
        if attempt < self.pending_attempts {
            return Err(zbus::fdo::Error::UnknownInterface(
                "interface not yet registered".to_owned(),
            ));
        }
        Ok(self.mount_path.clone())
    }
}

#[test]
fn unlock_and_mount_retries_pending_filesystem_and_handles_already_mounted() {
    let locked = locked_luks_volume();

    let bus = PrivateBus::start();
    let log = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let (_server, client) = zbus::block_on(async {
        let server = zbus::connection::Builder::address(bus.address.as_str())
            .unwrap()
            .name(UDISKS_SERVICE)
            .unwrap()
            .serve_at(
                "/org/freedesktop/UDisks2/block_devices/dm_0",
                FakePendingFs {
                    log: std::sync::Arc::clone(&log),
                    pending_attempts: 2,
                    attempts: std::sync::atomic::AtomicUsize::new(0),
                    mount_path: "/run/media/alice/Vault".to_owned(),
                },
            )
            .unwrap()
            .serve_at(
                "/org/freedesktop/UDisks2/block_devices/sdb1",
                FakeEncrypted {
                    log: std::sync::Arc::clone(&log),
                    fail: false,
                    unlock_behavior: FakeUnlockBehavior::Succeed {
                        expected_passphrase: "secret".to_owned(),
                        cleartext: "/org/freedesktop/UDisks2/block_devices/dm_0".to_owned(),
                    },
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
    let mounted = zbus::block_on(unlock_and_mount_on(
        &client,
        &locked,
        "secret",
        4,
        Duration::from_millis(1),
    ));
    assert_eq!(mounted, Ok(PathBuf::from("/run/media/alice/Vault")));
    assert_eq!(
        *log.lock().unwrap(),
        vec!["Unlock", "Mount", "Mount", "Mount"]
    );

    let (_bus, _server, client, _) = fake_udisks_bus_with(
        false,
        false,
        FakeUnlockBehavior::AlreadyUnlocked {
            cleartext: "/org/freedesktop/UDisks2/block_devices/dm_0".to_owned(),
        },
        FakeMountBehavior::AlreadyMounted(vec![b"/run/media/alice/Vault\0".to_vec()]),
    );
    let existing = zbus::block_on(unlock_and_mount_on(
        &client,
        &locked,
        "secret",
        1,
        Duration::from_millis(1),
    ));
    assert_eq!(existing, Ok(PathBuf::from("/run/media/alice/Vault")));
}

#[test]
fn unlock_and_mount_rolls_back_fresh_unlock_when_mount_fails() {
    let locked = locked_luks_volume();

    // Freshly unlocked container is locked again when mount fails.
    let (_bus, _server, client, log) = fake_udisks_bus_with(
        false,
        false,
        FakeUnlockBehavior::Succeed {
            expected_passphrase: "secret".to_owned(),
            cleartext: "/org/freedesktop/UDisks2/block_devices/dm_0".to_owned(),
        },
        FakeMountBehavior::NotAuthorized,
    );
    let result = zbus::block_on(unlock_and_mount_on(
        &client,
        &locked,
        "secret",
        1,
        Duration::from_millis(1),
    ));
    assert!(matches!(result, Err(DriveError::NotAuthorized(_))));
    assert_eq!(*log.lock().unwrap(), vec!["Unlock", "Mount", "Lock"]);

    // Rollback failure still returns the original mount error.
    let (_bus, _server, client, log) = fake_udisks_bus_with(
        false,
        true,
        FakeUnlockBehavior::Succeed {
            expected_passphrase: "secret".to_owned(),
            cleartext: "/org/freedesktop/UDisks2/block_devices/dm_0".to_owned(),
        },
        FakeMountBehavior::Fail("unsupported filesystem".to_owned()),
    );
    let result = zbus::block_on(unlock_and_mount_on(
        &client,
        &locked,
        "secret",
        1,
        Duration::from_millis(1),
    ));
    assert!(matches!(
        result,
        Err(DriveError::Call(ref msg)) if msg.contains("unsupported filesystem")
    ));
    assert_eq!(*log.lock().unwrap(), vec!["Unlock", "Mount", "Lock"]);

    // An already-unlocked container is not locked on mount failure.
    let (_bus, _server, client, log) = fake_udisks_bus_with(
        false,
        false,
        FakeUnlockBehavior::AlreadyUnlocked {
            cleartext: "/org/freedesktop/UDisks2/block_devices/dm_0".to_owned(),
        },
        FakeMountBehavior::Fail("mount refused".to_owned()),
    );
    let result = zbus::block_on(unlock_and_mount_on(
        &client,
        &locked,
        "secret",
        1,
        Duration::from_millis(1),
    ));
    assert!(matches!(
        result,
        Err(DriveError::Call(ref msg)) if msg.contains("mount refused")
    ));
    assert_eq!(*log.lock().unwrap(), vec!["Unlock", "Mount"]);
}
