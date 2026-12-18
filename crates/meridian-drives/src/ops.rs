use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::Duration,
};

use meridian_loop::bus::{self, OBJECT_MANAGER, Objects, PROPERTIES};
use rustix::{
    fs::{Mode, OFlags},
    io::Errno,
};
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

use crate::{
    ALREADY_MOUNTED_ERROR, CANCELLED_ERROR, DEVICE_BUSY_ERROR, DRIVE_IFACE, DriveError,
    ENCRYPTED_IFACE, FAILED_ERROR, FILESYSTEM_IFACE, LockOutcome, NOT_AUTHORIZED_CAN_OBTAIN_ERROR,
    NOT_AUTHORIZED_DISMISSED_ERROR, NOT_AUTHORIZED_ERROR, OpPhase, RemoveOutcome, UDISKS_ROOT,
    UDISKS_SERVICE, UnlockOutcome, Volume,
    classify::{decode_nul_path, has_active_siblings, pick_mount_point},
};

const CLEARTEXT_MOUNT_RETRIES: usize = 15;
const CLEARTEXT_MOUNT_DELAY: Duration = Duration::from_millis(100);
const DBUS_UNKNOWN_INTERFACE: &str = "org.freedesktop.DBus.Error.UnknownInterface";
const DBUS_UNKNOWN_METHOD: &str = "org.freedesktop.DBus.Error.UnknownMethod";
const DBUS_UNKNOWN_OBJECT: &str = "org.freedesktop.DBus.Error.UnknownObject";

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
    call_mount(&system, &volume.object_path)
        .await
        .map_err(map_zbus_error)
}

/// Unlocks an encrypted `volume` with `passphrase` via `UDisks2.Encrypted.Unlock`,
/// returning the cleartext block object path.
///
/// # Errors
/// Returns [`DriveError::NotEncrypted`] when `volume` has no encrypted backing
/// block, [`DriveError::WrongPassphrase`] when the passphrase is rejected,
/// [`DriveError::Canceled`] when canceled or dismissed, [`DriveError::NotAuthorized`]
/// when authorization is denied, [`DriveError::Busy`] when the device is busy, or
/// [`DriveError::Call`] on other D-Bus failures.
pub async fn unlock(volume: &Volume, passphrase: &str) -> Result<UnlockOutcome, DriveError> {
    if volume.encrypted.is_none() {
        return Err(DriveError::NotEncrypted);
    }
    if !volume.is_locked() {
        return Ok(UnlockOutcome::AlreadyUnlocked(volume.object_path.clone()));
    }
    let system = bus::system()
        .await
        .map_err(|error| DriveError::Call(error.to_string()))?;
    unlock_on(&system, volume, passphrase).await
}

/// Unlocks an encrypted `volume` with `passphrase`, resolves its cleartext block
/// device, and mounts the resulting filesystem via `UDisks2.Filesystem.Mount`.
///
/// # Errors
/// Returns [`DriveError::NotEncrypted`] for plain volumes, [`DriveError::WrongPassphrase`]
/// for rejected passphrases, [`DriveError::Canceled`] or [`DriveError::NotAuthorized`] on
/// auth cancellation/denial, [`DriveError::Busy`] when busy, or [`DriveError::Call`] on
/// other D-Bus failures.
pub async fn unlock_and_mount(volume: &Volume, passphrase: &str) -> Result<PathBuf, DriveError> {
    if volume.encrypted.is_none() {
        return Err(DriveError::NotEncrypted);
    }
    if let Some(existing) = volume.mount_point() {
        return Ok(existing.to_path_buf());
    }
    let system = bus::system()
        .await
        .map_err(|error| DriveError::Call(error.to_string()))?;
    unlock_and_mount_on(
        &system,
        volume,
        passphrase,
        CLEARTEXT_MOUNT_RETRIES,
        CLEARTEXT_MOUNT_DELAY,
    )
    .await
}

async fn unlock_on(
    system: &zbus::Connection,
    volume: &Volume,
    passphrase: &str,
) -> Result<UnlockOutcome, DriveError> {
    let Some(encrypted) = &volume.encrypted else {
        return Err(DriveError::NotEncrypted);
    };
    if !volume.is_locked() {
        return Ok(UnlockOutcome::AlreadyUnlocked(volume.object_path.clone()));
    }
    let options: HashMap<&str, Value<'_>> = HashMap::new();
    match system
        .call_method(
            Some(UDISKS_SERVICE),
            encrypted,
            Some(ENCRYPTED_IFACE),
            "Unlock",
            &(passphrase, options),
        )
        .await
    {
        Ok(reply) => {
            let (cleartext,): (OwnedObjectPath,) = reply
                .body()
                .deserialize()
                .map_err(|error| DriveError::Call(error.to_string()))?;
            Ok(UnlockOutcome::Unlocked(cleartext))
        }
        Err(error) => {
            if is_already_unlocked_error(&error)
                && let Some(cleartext) = read_cleartext_device(system, encrypted).await
            {
                return Ok(UnlockOutcome::AlreadyUnlocked(cleartext));
            }
            Err(map_unlock_error(error))
        }
    }
}

async fn unlock_and_mount_on(
    system: &zbus::Connection,
    volume: &Volume,
    passphrase: &str,
    retries: usize,
    delay: Duration,
) -> Result<PathBuf, DriveError> {
    let Some(encrypted) = &volume.encrypted else {
        return Err(DriveError::NotEncrypted);
    };
    if let Some(existing) = volume.mount_point() {
        return Ok(existing.to_path_buf());
    }
    let outcome = unlock_on(system, volume, passphrase).await?;
    let freshly_unlocked = matches!(outcome, UnlockOutcome::Unlocked(_));
    match mount_cleartext_on(system, outcome.cleartext_path(), retries, delay).await {
        Ok(path) => Ok(path),
        Err(error) => {
            if freshly_unlocked
                && let Err(lock_error) =
                    call_void(system, encrypted, ENCRYPTED_IFACE, "Lock", &HashMap::new()).await
            {
                tracing::warn!(
                    "failed to roll back unlocked encrypted volume {}: {lock_error}",
                    encrypted.as_str()
                );
            }
            Err(error)
        }
    }
}

async fn mount_cleartext_on(
    system: &zbus::Connection,
    cleartext: &OwnedObjectPath,
    retries: usize,
    delay: Duration,
) -> Result<PathBuf, DriveError> {
    for attempt in 0..=retries {
        match call_mount(system, cleartext).await {
            Ok(path) => return Ok(path),
            Err(error) if is_already_mounted_error(&error) => {
                if let Some(existing) = read_existing_mount_point(system, cleartext).await {
                    return Ok(existing);
                }
                return Err(map_zbus_error(error));
            }
            Err(error) if is_pending_filesystem_error(&error) && attempt < retries => {
                let _ = meridian_loop::off_thread(move || std::thread::sleep(delay)).await;
            }
            Err(error) => return Err(map_zbus_error(error)),
        }
    }
    Err(DriveError::Call(
        "unlocked filesystem did not appear on UDisks2".to_owned(),
    ))
}

async fn call_mount(
    system: &zbus::Connection,
    object_path: &OwnedObjectPath,
) -> Result<PathBuf, zbus::Error> {
    let options: HashMap<&str, Value<'_>> = HashMap::new();
    let reply = system
        .call_method(
            Some(UDISKS_SERVICE),
            object_path,
            Some(FILESYSTEM_IFACE),
            "Mount",
            &(options,),
        )
        .await?;
    let (mount_path,): (String,) = reply.body().deserialize()?;
    Ok(PathBuf::from(mount_path))
}

async fn read_cleartext_device(
    system: &zbus::Connection,
    encrypted: &OwnedObjectPath,
) -> Option<OwnedObjectPath> {
    let reply = system
        .call_method(
            Some(UDISKS_SERVICE),
            encrypted,
            Some(PROPERTIES),
            "Get",
            &(ENCRYPTED_IFACE, "CleartextDevice"),
        )
        .await
        .ok()?;
    let (value,): (OwnedValue,) = reply.body().deserialize().ok()?;
    let path = OwnedObjectPath::try_from(value).ok()?;
    (path.as_str() != "/").then_some(path)
}

async fn read_existing_mount_point(
    system: &zbus::Connection,
    cleartext: &OwnedObjectPath,
) -> Option<PathBuf> {
    let reply = system
        .call_method(
            Some(UDISKS_SERVICE),
            cleartext,
            Some(PROPERTIES),
            "Get",
            &(FILESYSTEM_IFACE, "MountPoints"),
        )
        .await
        .ok()?;
    let (value,): (OwnedValue,) = reply.body().deserialize().ok()?;
    let raw = Vec::<Vec<u8>>::try_from(value).ok()?;
    let points: Vec<PathBuf> = raw
        .into_iter()
        .map(decode_nul_path)
        .filter(|path| !path.as_os_str().is_empty())
        .collect();
    pick_mount_point(&points)
}

/// Flushes dirty kernel buffers on each active mount root of `volume` via
/// `syncfs(2)` off the main loop.
///
/// # Errors
/// Returns [`DriveError::Call`] when syncing an existing mount fails with an
/// unexpected I/O error.
pub async fn sync(volume: &Volume) -> Result<(), DriveError> {
    let roots = volume_mount_roots(volume);
    if roots.is_empty() {
        return Ok(());
    }
    meridian_loop::off_thread(move || sync_mount_roots(&roots))
        .await
        .map_err(|_| DriveError::Call("sync worker panicked".to_owned()))?
        .map_err(|error| DriveError::Call(error.to_string()))
}

fn sync_mount_roots(roots: &[PathBuf]) -> std::io::Result<()> {
    let mut synced_devs = Vec::with_capacity(roots.len());
    for root in roots {
        let dir = match rustix::fs::open(
            root,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            Ok(dir) => dir,
            Err(Errno::NOENT | Errno::NOTDIR) => continue,
            Err(error) => return Err(std::io::Error::from(error)),
        };
        if let Ok(stat) = rustix::fs::fstat(&dir) {
            if synced_devs.contains(&stat.st_dev) {
                continue;
            }
            synced_devs.push(stat.st_dev);
        }
        match rustix::fs::syncfs(&dir) {
            Ok(()) | Err(Errno::NOSYS | Errno::OPNOTSUPP | Errno::INVAL) => {}
            Err(error) => return Err(std::io::Error::from(error)),
        }
    }
    Ok(())
}

/// Safely removes `volume`: flushes mounted filesystems, unmounts if mounted,
/// locks its `Encrypted` backing block if unlocked, and calls `Drive.Eject`
/// (if `ejectable`) or `Drive.PowerOff` (if `can_power_off`) only when no
/// sibling partition on the same drive remains active.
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
    remove_with(volume, objects, force, |_| {}).await
}

/// Like [`remove`], invoking `on_phase` as the operation advances through
/// [`OpPhase`] stages.
///
/// # Errors
/// Returns [`DriveError::Busy`] with PIDs holding open paths under the mount
/// point when `UDisks2` reports `DeviceBusy`, or [`DriveError::Call`] on other
/// D-Bus failures.
pub async fn remove_with(
    volume: &Volume,
    objects: &Objects,
    force: bool,
    on_phase: impl FnMut(OpPhase),
) -> Result<RemoveOutcome, DriveError> {
    let system = bus::system()
        .await
        .map_err(|error| DriveError::Call(error.to_string()))?;
    remove_on_with(&system, volume, objects, force, on_phase, sync_mount_roots).await
}

async fn remove_on_with(
    system: &zbus::Connection,
    volume: &Volume,
    objects: &Objects,
    force: bool,
    mut on_phase: impl FnMut(OpPhase),
    sync_roots: impl Fn(&[PathBuf]) -> std::io::Result<()> + Send + 'static,
) -> Result<RemoveOutcome, DriveError> {
    unmount_if_mounted(system, volume, force, &mut on_phase, sync_roots).await?;
    if !volume.is_locked()
        && let Some(encrypted) = &volume.encrypted
    {
        on_phase(OpPhase::Locking);
        call_void(system, encrypted, ENCRYPTED_IFACE, "Lock", &HashMap::new()).await?;
    }
    eject_if_last_active(system, volume, objects, &mut on_phase).await
}

#[cfg(test)]
async fn remove_on(
    system: &zbus::Connection,
    volume: &Volume,
    objects: &Objects,
    force: bool,
) -> Result<RemoveOutcome, DriveError> {
    remove_on_with(system, volume, objects, force, |_| {}, sync_mount_roots).await
}

/// Locks an unlocked encrypted `volume`: flushes and unmounts its filesystem
/// first if mounted, then calls `UDisks2.Encrypted.Lock` without ejecting or
/// powering off the underlying drive.
///
/// # Errors
/// Returns [`DriveError::NotEncrypted`] when `volume` has no encrypted backing
/// block, [`DriveError::Busy`] with PIDs holding open paths under the mount
/// point when `UDisks2` reports `DeviceBusy`, or [`DriveError::Call`] on other
/// D-Bus failures.
pub async fn lock(volume: &Volume, force: bool) -> Result<LockOutcome, DriveError> {
    lock_with(volume, force, |_| {}).await
}

/// Like [`lock`], invoking `on_phase` as the operation advances through
/// [`OpPhase`] stages.
///
/// # Errors
/// Returns [`DriveError::NotEncrypted`] when `volume` has no encrypted backing
/// block, [`DriveError::Busy`] with PIDs holding open paths under the mount
/// point when `UDisks2` reports `DeviceBusy`, or [`DriveError::Call`] on other
/// D-Bus failures.
pub async fn lock_with(
    volume: &Volume,
    force: bool,
    on_phase: impl FnMut(OpPhase),
) -> Result<LockOutcome, DriveError> {
    if volume.encrypted.is_none() {
        return Err(DriveError::NotEncrypted);
    }
    if volume.is_locked() {
        return Ok(LockOutcome::AlreadyLocked);
    }
    let system = bus::system()
        .await
        .map_err(|error| DriveError::Call(error.to_string()))?;
    lock_on_with(&system, volume, force, on_phase, sync_mount_roots).await
}

async fn lock_on_with(
    system: &zbus::Connection,
    volume: &Volume,
    force: bool,
    mut on_phase: impl FnMut(OpPhase),
    sync_roots: impl Fn(&[PathBuf]) -> std::io::Result<()> + Send + 'static,
) -> Result<LockOutcome, DriveError> {
    let Some(encrypted) = &volume.encrypted else {
        return Err(DriveError::NotEncrypted);
    };
    if volume.is_locked() {
        return Ok(LockOutcome::AlreadyLocked);
    }
    unmount_if_mounted(system, volume, force, &mut on_phase, sync_roots).await?;
    on_phase(OpPhase::Locking);
    call_void(system, encrypted, ENCRYPTED_IFACE, "Lock", &HashMap::new()).await?;
    Ok(LockOutcome::Locked)
}

#[cfg(test)]
async fn lock_on(
    system: &zbus::Connection,
    volume: &Volume,
    force: bool,
) -> Result<LockOutcome, DriveError> {
    lock_on_with(system, volume, force, |_| {}, sync_mount_roots).await
}

async fn unmount_if_mounted(
    system: &zbus::Connection,
    volume: &Volume,
    force: bool,
    on_phase: &mut impl FnMut(OpPhase),
    sync_roots: impl Fn(&[PathBuf]) -> std::io::Result<()> + Send + 'static,
) -> Result<(), DriveError> {
    let roots = volume_mount_roots(volume);
    if roots.is_empty() {
        return Ok(());
    }
    let should_sync = if force {
        true
    } else {
        let check_roots = roots.clone();
        meridian_loop::off_thread(move || holders_of(&check_roots))
            .await
            .unwrap_or_default()
            .is_empty()
    };
    if should_sync {
        on_phase(OpPhase::Syncing);
        let sync_list = roots.clone();
        match meridian_loop::off_thread(move || sync_roots(&sync_list)).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                tracing::warn!(
                    "failed to flush {} before unmount: {error}",
                    volume.device.display()
                );
            }
            Err(_) => {
                tracing::warn!("sync worker panicked for {}", volume.device.display());
            }
        }
    }
    on_phase(OpPhase::Unmounting);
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
    on_phase: &mut impl FnMut(OpPhase),
) -> Result<RemoveOutcome, DriveError> {
    if !volume.can_safely_remove() {
        return Ok(RemoveOutcome::Unmounted);
    }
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
        on_phase(OpPhase::Ejecting);
        call_void(system, drive, DRIVE_IFACE, "Eject", &empty).await?;
        Ok(RemoveOutcome::Ejected)
    } else if volume.can_power_off {
        on_phase(OpPhase::Ejecting);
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
        zbus::Error::MethodError(name, message, _) => match name.as_str() {
            DEVICE_BUSY_ERROR => DriveError::Busy(Vec::new()),
            CANCELLED_ERROR | NOT_AUTHORIZED_DISMISSED_ERROR => DriveError::Canceled,
            NOT_AUTHORIZED_ERROR | NOT_AUTHORIZED_CAN_OBTAIN_ERROR => {
                DriveError::NotAuthorized(message.unwrap_or_else(|| name.to_string()))
            }
            _ => DriveError::Call(message.unwrap_or_else(|| name.to_string())),
        },
        other => DriveError::Call(other.to_string()),
    }
}

fn map_unlock_error(error: zbus::Error) -> DriveError {
    if let zbus::Error::MethodError(ref name, Some(ref message), _) = error
        && name.as_str() == FAILED_ERROR
        && is_wrong_passphrase_message(message)
    {
        return DriveError::WrongPassphrase;
    }
    map_zbus_error(error)
}

fn is_wrong_passphrase_message(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower.contains("incorrect passphrase")
        || lower.contains("wrong passphrase")
        || lower.contains("no key available")
        || lower.contains("operation not permitted")
}

fn is_already_unlocked_error(error: &zbus::Error) -> bool {
    matches!(
        error,
        zbus::Error::MethodError(name, Some(message), _)
            if name.as_str() == FAILED_ERROR
                && message.to_ascii_lowercase().contains("already unlocked")
    )
}

fn is_already_mounted_error(error: &zbus::Error) -> bool {
    matches!(
        error,
        zbus::Error::MethodError(name, ..) if name.as_str() == ALREADY_MOUNTED_ERROR
    )
}

fn is_pending_filesystem_error(error: &zbus::Error) -> bool {
    matches!(
        error,
        zbus::Error::MethodError(name, ..)
            if matches!(
                name.as_str(),
                DBUS_UNKNOWN_INTERFACE | DBUS_UNKNOWN_METHOD | DBUS_UNKNOWN_OBJECT
            )
    )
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
        Cancelled(String),
        NotAuthorized(String),
        NotAuthorizedDismissed(String),
        AlreadyMounted(String),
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
                OwnedObjectPath::try_from("/org/freedesktop/UDisks2/drives/usb".to_owned())
                    .unwrap(),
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
}
