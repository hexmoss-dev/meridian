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
    NOT_AUTHORIZED_DISMISSED_ERROR, NOT_AUTHORIZED_ERROR, NOT_MOUNTED_ERROR, OpPhase,
    RemoveOutcome, UDISKS_ROOT, UDISKS_SERVICE, UnlockOutcome, Volume,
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
    mount_on(&system, volume).await
}

async fn mount_on(system: &zbus::Connection, volume: &Volume) -> Result<PathBuf, DriveError> {
    if let Some(existing) = volume.mount_point() {
        return Ok(existing.to_path_buf());
    }
    if volume.is_locked() {
        return Err(DriveError::Locked);
    }
    match call_mount(system, &volume.object_path).await {
        Ok(path) => Ok(path),
        Err(error) if is_already_mounted_error(&error) => {
            if let Some(existing) = read_existing_mount_point(system, &volume.object_path).await {
                return Ok(existing);
            }
            Err(map_zbus_error(error))
        }
        Err(error) => Err(map_zbus_error(error)),
    }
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
                wait_delay(delay).await;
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
    let Err(raw_error) = system
        .call_method(
            Some(UDISKS_SERVICE),
            &volume.object_path,
            Some(FILESYSTEM_IFACE),
            "Unmount",
            &(&options,),
        )
        .await
    else {
        return Ok(());
    };
    if is_not_mounted_error(&raw_error) {
        return Ok(());
    }
    let error = map_zbus_error(raw_error);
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

fn is_not_mounted_error(error: &zbus::Error) -> bool {
    matches!(
        error,
        zbus::Error::MethodError(name, ..) if name.as_str() == NOT_MOUNTED_ERROR
    )
}

async fn wait_delay(delay: Duration) {
    use std::{
        future::Future,
        pin::Pin,
        sync::{
            Arc, Mutex, PoisonError,
            atomic::{AtomicBool, Ordering},
        },
        task::{Context, Poll, Waker},
    };

    struct LoopSleep {
        done: Arc<AtomicBool>,
        waker: Arc<Mutex<Option<Waker>>>,
    }

    impl Future for LoopSleep {
        type Output = ();

        fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
            if self.done.load(Ordering::Acquire) {
                return Poll::Ready(());
            }
            *self.waker.lock().unwrap_or_else(PoisonError::into_inner) = Some(cx.waker().clone());
            if self.done.load(Ordering::Acquire) {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        }
    }

    let done = Arc::new(AtomicBool::new(false));
    let waker: Arc<Mutex<Option<Waker>>> = Arc::new(Mutex::new(None));
    let done_task = Arc::clone(&done);
    let waker_task = Arc::clone(&waker);
    if meridian_loop::try_spawn(async move {
        meridian_loop::sleep(delay).await;
        done_task.store(true, Ordering::Release);
        if let Some(waker) = waker_task
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            waker.wake();
        }
    }) {
        LoopSleep { done, waker }.await;
        return;
    }
    let _ = meridian_loop::off_thread(move || std::thread::sleep(delay)).await;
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
mod tests;
