//! Root's part of prioritizing the focused app and Meridian's graphical
//! sessions. VRAM: turns on the dmem controller down to each user's systemd,
//! keeping GPU memory for users and holding a reserve for login sessions and
//! user managers. CPU: lifts `cpu.uclamp.min` on user slices and managers so
//! sessions can lift apps and UI services under them. Memory and OOM: applies
//! runtime `MemoryLow` and `ManagedOOMPreference=avoid` to active Meridian
//! graphical sessions (excluding SSH and plain TTY logins).

mod sessions;

use std::{
    mem::MaybeUninit,
    os::fd::AsFd,
    path::{Path, PathBuf},
    process::ExitCode,
    time::{Duration, Instant},
};

use meridian_dmem::{Places, children, lift_users_clamps, set_up_users};
use rustix::{
    event::{PollFd, PollFlags, poll},
    fs::inotify,
};
use sessions::SessionProtector;

// Coalesces burst inotify wakeups from user-owned cgroup trees into bounded syncs.
const MIN_SYNC_INTERVAL: Duration = Duration::from_millis(200);

fn follow_dir(watcher: impl AsFd, cgroup: &Path) -> rustix::io::Result<i32> {
    inotify::add_watch(
        watcher,
        cgroup,
        inotify::WatchFlags::CREATE | inotify::WatchFlags::DELETE | inotify::WatchFlags::ONLYDIR,
    )
}

fn follow_file(watcher: impl AsFd, file: PathBuf) {
    let _ = inotify::add_watch(watcher, file, inotify::WatchFlags::MODIFY);
}

fn register_watches(watcher: impl AsFd, users: &Path) {
    follow_file(&watcher, users.join("cgroup.subtree_control"));
    follow_file(&watcher, users.join("cpu.uclamp.min"));
    for slice in children(users, "user-", ".slice") {
        let _ = follow_dir(&watcher, &slice);
        follow_file(&watcher, slice.join("cgroup.subtree_control"));
        follow_file(&watcher, slice.join("cpu.uclamp.min"));
        for manager in children(&slice, "user@", ".service") {
            let _ = follow_dir(&watcher, &manager);
            follow_file(&watcher, manager.join("cgroup.subtree_control"));
            follow_file(&watcher, manager.join("cpu.uclamp.min"));
        }
    }
}

fn drain_ready<T>(mut next: impl FnMut() -> rustix::io::Result<T>) -> rustix::io::Result<usize> {
    let mut drained = 0;
    loop {
        match next() {
            Ok(_) => drained += 1,
            Err(rustix::io::Errno::INTR) => {}
            Err(rustix::io::Errno::AGAIN) => return Ok(drained),
            Err(error) => return Err(error),
        }
    }
}

fn wait_and_drain<T>(
    mut wait: impl FnMut() -> rustix::io::Result<()>,
    next: impl FnMut() -> rustix::io::Result<T>,
) -> rustix::io::Result<usize> {
    loop {
        match wait() {
            Ok(()) => break,
            Err(rustix::io::Errno::INTR) => {}
            Err(error) => return Err(error),
        }
    }
    drain_ready(next)
}

fn wait_debounced<T>(
    last_sync: Instant,
    min_interval: Duration,
    wait: impl FnMut() -> rustix::io::Result<()>,
    mut next: impl FnMut() -> rustix::io::Result<T>,
    mut sleep: impl FnMut(Duration),
) -> rustix::io::Result<usize> {
    let mut drained = wait_and_drain(wait, &mut next)?;
    if let Some(remaining) = min_interval.checked_sub(last_sync.elapsed())
        && !remaining.is_zero()
    {
        sleep(remaining);
        drained += drain_ready(&mut next)?;
    }
    Ok(drained)
}

fn poll_readable(fd: impl AsFd) -> rustix::io::Result<()> {
    let mut fds = [PollFd::new(&fd, PollFlags::IN)];
    poll(&mut fds, None).map(|_| ())
}

fn main() -> ExitCode {
    meridian_log::init();
    let places = Places::system();
    let regions = places.regions();
    let mut protector = SessionProtector::connect();
    if regions.is_empty() && !lift_users_clamps(&places) && protector.is_none() {
        tracing::warn!(
            "dmem.capacity lists no VRAM, the CPU has no clamps, and no system bus is reachable; nothing to prioritize"
        );
        return ExitCode::SUCCESS;
    }
    let watcher =
        match inotify::init(inotify::CreateFlags::CLOEXEC | inotify::CreateFlags::NONBLOCK) {
            Ok(watcher) => watcher,
            Err(error) => {
                tracing::error!("cannot follow the cgroups: {error}");
                return ExitCode::FAILURE;
            }
        };
    let users = places.cgroups.join("user.slice");
    if let Err(error) = follow_dir(&watcher, &users) {
        tracing::error!("cannot follow user.slice: {error}");
        return ExitCode::FAILURE;
    }
    let mut buffer = [MaybeUninit::uninit(); 4096];
    let mut events = inotify::Reader::new(&watcher, &mut buffer);
    loop {
        let active_sessions = protector
            .as_mut()
            .and_then(|protector| protector.sync(&places));
        if !regions.is_empty()
            && let Err(error) = set_up_users(&places, &regions, active_sessions)
        {
            tracing::warn!("cannot turn the controller on for users: {error}");
            return ExitCode::FAILURE;
        }
        lift_users_clamps(&places);
        register_watches(&watcher, &users);
        let last_sync = Instant::now();
        if let Err(error) = wait_debounced(
            last_sync,
            MIN_SYNC_INTERVAL,
            || poll_readable(&watcher),
            || events.next().map(drop),
            std::thread::sleep,
        ) {
            tracing::error!("lost track of the cgroups: {error}");
            return ExitCode::FAILURE;
        }
    }
}

#[cfg(test)]
mod main_tests;
