//! Root's part of prioritizing the focused app and Meridian's graphical
//! sessions. VRAM: turns on the dmem controller down to each user's systemd,
//! keeping GPU memory for users and holding a reserve for login sessions and
//! user managers. CPU: lifts `cpu.uclamp.min` on user slices and managers so
//! sessions can lift apps and UI services under them. Memory and OOM: applies
//! runtime `MemoryLow` and `ManagedOOMPreference=avoid` to active Meridian
//! graphical sessions (excluding SSH and plain TTY logins).

mod sessions;

use std::{
    collections::BTreeSet,
    io,
    mem::MaybeUninit,
    os::fd::AsFd,
    path::{Path, PathBuf},
    process::ExitCode,
    time::{Duration, Instant},
};

use meridian_dmem::{Places, Region, children, lift_users_clamps, set_up_users};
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

struct CycleState<P> {
    regions: Vec<Region>,
    protector: Option<P>,
}

impl<P> CycleState<P> {
    fn new(places: &Places, protector: Option<P>) -> Self {
        Self {
            regions: places.regions(),
            protector,
        }
    }

    fn sync_pass(
        &mut self,
        places: &Places,
        mut set_up: impl FnMut(
            &Places,
            &[Region],
            Option<&BTreeSet<(u32, String)>>,
        ) -> io::Result<Vec<PathBuf>>,
        mut lift_clamps: impl FnMut(&Places) -> bool,
        mut connect: impl FnMut() -> Option<P>,
        mut sync_protector: impl FnMut(&mut P, &Places) -> (Option<BTreeSet<(u32, String)>>, bool),
    ) {
        if self.regions.is_empty() {
            self.regions = places.regions();
        }
        if self.protector.is_none() {
            self.protector = connect();
        }
        let active_sessions = if let Some(protector) = &mut self.protector {
            let (active, connected) = sync_protector(protector, places);
            if !connected {
                self.protector = None;
            }
            active
        } else {
            None
        };
        if !self.regions.is_empty()
            && let Err(error) = set_up(places, &self.regions, active_sessions.as_ref())
        {
            tracing::warn!("cannot turn the controller on for users: {error}");
        }
        lift_clamps(places);
    }
}

fn main() -> ExitCode {
    meridian_log::init();
    let places = Places::system();
    let mut state = CycleState::new(&places, SessionProtector::connect());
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
        state.sync_pass(
            &places,
            set_up_users,
            lift_users_clamps,
            SessionProtector::connect,
            |protector, places| {
                let active = protector.sync(places).cloned();
                (active, !protector.is_disconnected())
            },
        );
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
