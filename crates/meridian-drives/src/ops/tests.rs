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

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.freedesktop.UDisks2.Error")]
enum FakeUdisksError {
    #[zbus(error)]
    ZBus(zbus::Error),
    DeviceBusy(String),
    Failed(String),
    Cancelled(String),
    NotAuthorized(String),
    NotAuthorizedDismissed(String),
    AlreadyMounted(String),
    NotMounted(String),
}

#[derive(Clone)]
enum FakeUnlockBehavior {
    Succeed {
        expected_passphrase: String,
        cleartext: String,
    },
    AlreadyUnlocked {
        cleartext: String,
    },
    Cancelled,
    NotAuthorizedDismissed,
    NotAuthorized,
    OtherFailure(String),
}

#[derive(Clone)]
enum FakeMountBehavior {
    Succeed(String),
    AlreadyMounted(Vec<Vec<u8>>),
    Fail(String),
    NotAuthorized,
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
    not_mounted: bool,
    mount_behavior: FakeMountBehavior,
}

#[zbus::interface(name = "org.freedesktop.UDisks2.Filesystem")]
impl FakeFs {
    #[zbus(property)]
    fn mount_points(&self) -> Vec<Vec<u8>> {
        match &self.mount_behavior {
            FakeMountBehavior::AlreadyMounted(points) => points.clone(),
            FakeMountBehavior::Succeed(_)
            | FakeMountBehavior::Fail(_)
            | FakeMountBehavior::NotAuthorized => Vec::new(),
        }
    }

    #[expect(
        clippy::needless_pass_by_value,
        reason = "zbus interface macro deserializes D-Bus method arguments by value"
    )]
    fn mount(
        &self,
        options: HashMap<String, zbus::zvariant::OwnedValue>,
    ) -> Result<String, FakeUdisksError> {
        let _ = options;
        self.log.lock().unwrap().push("Mount".to_owned());
        match &self.mount_behavior {
            FakeMountBehavior::Succeed(path) => Ok(path.clone()),
            FakeMountBehavior::AlreadyMounted(_) => Err(FakeUdisksError::AlreadyMounted(
                "Device is already mounted".to_owned(),
            )),
            FakeMountBehavior::Fail(message) => Err(FakeUdisksError::Failed(message.clone())),
            FakeMountBehavior::NotAuthorized => Err(FakeUdisksError::NotAuthorized(
                "Not authorized to mount".to_owned(),
            )),
        }
    }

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
        if self.not_mounted {
            return Err(FakeUdisksError::NotMounted("not mounted".to_owned()));
        }
        if self.busy && !forced {
            return Err(FakeUdisksError::DeviceBusy("target is busy".to_owned()));
        }
        Ok(())
    }
}

struct FakeEncrypted {
    log: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    fail: bool,
    unlock_behavior: FakeUnlockBehavior,
}

#[zbus::interface(name = "org.freedesktop.UDisks2.Encrypted")]
impl FakeEncrypted {
    #[zbus(property)]
    fn cleartext_device(&self) -> OwnedObjectPath {
        match &self.unlock_behavior {
            FakeUnlockBehavior::AlreadyUnlocked { cleartext } => {
                OwnedObjectPath::try_from(cleartext.clone()).unwrap()
            }
            _ => OwnedObjectPath::try_from("/".to_owned()).unwrap(),
        }
    }

    #[expect(
        clippy::needless_pass_by_value,
        reason = "zbus interface macro deserializes D-Bus method arguments by value"
    )]
    fn unlock(
        &self,
        passphrase: String,
        options: HashMap<String, zbus::zvariant::OwnedValue>,
    ) -> Result<OwnedObjectPath, FakeUdisksError> {
        let _ = options;
        self.log.lock().unwrap().push("Unlock".to_owned());
        match &self.unlock_behavior {
            FakeUnlockBehavior::Succeed {
                expected_passphrase,
                cleartext,
            } => {
                if passphrase == *expected_passphrase {
                    Ok(OwnedObjectPath::try_from(cleartext.clone()).unwrap())
                } else {
                    Err(FakeUdisksError::Failed(
                        "Error unlocking /dev/sdb1: Failed to activate device: Operation not permitted"
                            .to_owned(),
                    ))
                }
            }
            FakeUnlockBehavior::AlreadyUnlocked { .. } => Err(FakeUdisksError::Failed(
                "Error unlocking /dev/sdb1: Device /dev/sdb1 is already unlocked as /dev/dm-0"
                    .to_owned(),
            )),
            FakeUnlockBehavior::Cancelled => {
                Err(FakeUdisksError::Cancelled("Operation canceled".to_owned()))
            }
            FakeUnlockBehavior::NotAuthorizedDismissed => Err(
                FakeUdisksError::NotAuthorizedDismissed("Authentication dismissed".to_owned()),
            ),
            FakeUnlockBehavior::NotAuthorized => Err(FakeUdisksError::NotAuthorized(
                "Not authorized to perform operation".to_owned(),
            )),
            FakeUnlockBehavior::OtherFailure(message) => {
                Err(FakeUdisksError::Failed(message.clone()))
            }
        }
    }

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
    fake_udisks_bus_with(
        fs_busy,
        lock_fail,
        FakeUnlockBehavior::Succeed {
            expected_passphrase: "secret".to_owned(),
            cleartext: "/org/freedesktop/UDisks2/block_devices/dm_0".to_owned(),
        },
        FakeMountBehavior::Succeed("/run/media/alice/Vault".to_owned()),
    )
}

fn fake_udisks_bus_with(
    fs_busy: bool,
    lock_fail: bool,
    unlock_behavior: FakeUnlockBehavior,
    mount_behavior: FakeMountBehavior,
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
                    not_mounted: false,
                    mount_behavior,
                },
            )
            .unwrap()
            .serve_at(
                "/org/freedesktop/UDisks2/block_devices/sdb1",
                FakeEncrypted {
                    log: std::sync::Arc::clone(&log),
                    fail: lock_fail,
                    unlock_behavior,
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

fn locked_luks_volume() -> Volume {
    let enc_path =
        OwnedObjectPath::try_from("/org/freedesktop/UDisks2/block_devices/sdb1".to_owned())
            .unwrap();
    Volume {
        object_path: enc_path.clone(),
        device: PathBuf::from("/dev/sdb1"),
        uuid: String::new(),
        label: "Vault".to_owned(),
        fs_type: "crypto_LUKS".to_owned(),
        size: 0,
        name: "Vault".to_owned(),
        icon: "drive-removable-media-encrypted".to_owned(),
        state: VolumeState::Locked,
        drive: Some(
            OwnedObjectPath::try_from("/org/freedesktop/UDisks2/drives/usb".to_owned()).unwrap(),
        ),
        encrypted: Some(enc_path),
        removable: true,
        ejectable: false,
        can_power_off: true,
        read_only: false,
    }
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
            OwnedObjectPath::try_from("/org/freedesktop/UDisks2/drives/usb".to_owned()).unwrap(),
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

mod remove;
mod unlock;
