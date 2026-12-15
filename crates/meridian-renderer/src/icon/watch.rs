//! Background inotify watcher for icon theme directories.

use std::{
    collections::{HashMap, HashSet},
    ffi::{OsStr, OsString},
    mem::MaybeUninit,
    os::{fd::OwnedFd, unix::ffi::OsStrExt},
    path::Path,
    sync::{
        Arc, Mutex, OnceLock, PoisonError, Weak,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use meridian_icons::IconTheme;
use rustix::{
    event::{PollFd, PollFlags, Timespec},
    fs::inotify::{self, CreateFlags, ReadFlags, WatchFlags},
};
use tracing::warn;

use super::Wake;

const WATCH_CHANGES: WatchFlags = WatchFlags::CREATE
    .union(WatchFlags::DELETE)
    .union(WatchFlags::MOVED_TO)
    .union(WatchFlags::MOVED_FROM)
    .union(WatchFlags::CLOSE_WRITE)
    .union(WatchFlags::ATTRIB)
    .union(WatchFlags::DELETE_SELF)
    .union(WatchFlags::MOVE_SELF)
    .union(WatchFlags::ONLYDIR);

const PARENT_CHANGES: WatchFlags = WatchFlags::CREATE
    .union(WatchFlags::MOVED_TO)
    .union(WatchFlags::ONLYDIR);

// Covers full system and user icon themes while bounding kernel watch descriptors.
const MAX_WATCHES: usize = 4096;

// Quiet window after the last relevant icon change before invalidating,
// coalescing package transaction bursts into a single reload.
const DEBOUNCE: Duration = Duration::from_millis(300);

// Upper bound on coalescing continuous bursts so new icons appear during
// long package transactions.
const MAX_DEBOUNCE: Duration = Duration::from_millis(1200);

#[derive(Clone, Copy)]
struct Debounce {
    quiet: Duration,
    max_wait: Duration,
}

#[derive(Default)]
struct PendingBurst {
    first: Option<Instant>,
    last: Option<Instant>,
    rewatch: bool,
}

impl PendingBurst {
    fn record(&mut self, now: Instant, rewatch: bool) {
        self.first.get_or_insert(now);
        self.last = Some(now);
        self.rewatch |= rewatch;
    }

    fn remaining(&self, now: Instant, debounce: Debounce) -> Option<Duration> {
        let (first, last) = (self.first?, self.last?);
        let quiet_at = last + debounce.quiet;
        let max_at = first + debounce.max_wait;
        Some(quiet_at.min(max_at).saturating_duration_since(now))
    }

    fn take(&mut self) -> Option<bool> {
        self.first.take()?;
        self.last = None;
        Some(std::mem::take(&mut self.rewatch))
    }
}

#[derive(Default)]
struct WatchState {
    themes: HashSet<String>,
    watched_revision: Option<u64>,
    direct: HashSet<i32>,
    parents: HashMap<i32, HashSet<OsString>>,
    wakes: Vec<Weak<dyn Fn() + Send + Sync>>,
}

struct Watcher {
    fd: OwnedFd,
    state: Mutex<WatchState>,
    closed: AtomicBool,
}

type RawEvent = (i32, ReadFlags, Option<OsString>);

fn global_watcher() -> Option<&'static Arc<Watcher>> {
    static GLOBAL: OnceLock<Option<Arc<Watcher>>> = OnceLock::new();
    GLOBAL
        .get_or_init(|| Watcher::start(Arc::new(IconTheme::invalidate_cache), true))
        .as_ref()
}

pub(super) fn active() -> bool {
    global_watcher().is_some()
}

pub(super) fn follow(theme: &str, icons: &IconTheme, wake: Option<&Wake>) {
    if let Some(watcher) = global_watcher() {
        watcher.follow_theme(theme, icons, wake);
    }
}

impl Watcher {
    fn start(on_change: Arc<dyn Fn() + Send + Sync>, reload_themes: bool) -> Option<Arc<Self>> {
        Self::start_with_debounce(
            on_change,
            reload_themes,
            Debounce {
                quiet: DEBOUNCE,
                max_wait: MAX_DEBOUNCE,
            },
        )
    }

    fn start_with_debounce(
        on_change: Arc<dyn Fn() + Send + Sync>,
        reload_themes: bool,
        debounce: Debounce,
    ) -> Option<Arc<Self>> {
        let fd = match inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK) {
            Ok(fd) => fd,
            Err(error) => {
                warn!("icon theme watcher unavailable: {error}");
                return None;
            }
        };
        let watcher = Arc::new(Self {
            fd,
            state: Mutex::default(),
            closed: AtomicBool::new(false),
        });
        let worker = Arc::clone(&watcher);
        if let Err(error) = thread::Builder::new()
            .name("icon-watch".to_owned())
            .spawn(move || run_watch_loop(&worker, &*on_change, reload_themes, debounce))
        {
            warn!("icon theme watcher thread could not start: {error}");
            return None;
        }
        Some(watcher)
    }

    fn follow_theme(&self, theme: &str, icons: &IconTheme, wake: Option<&Wake>) {
        let revision = icons.loaded_revision();
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(wake) = wake {
            register_wake(&mut state.wakes, wake);
        }
        let known_theme = state.themes.contains(theme);
        if known_theme && state.watched_revision == Some(revision) {
            return;
        }
        if !known_theme {
            state.themes.insert(theme.to_owned());
        }
        state.watched_revision = Some(revision);
        drop(state);
        self.add_paths(icons.watched_paths());
    }

    fn add_paths<'a>(&self, paths: impl IntoIterator<Item = &'a Path>) -> bool {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let mut added_direct = false;
        for path in paths {
            if state.direct.len() + state.parents.len() >= MAX_WATCHES {
                break;
            }
            if path.is_dir() {
                if let Ok(wd) = inotify::add_watch(&self.fd, path, WATCH_CHANGES) {
                    state.parents.remove(&wd);
                    added_direct |= state.direct.insert(wd);
                }
            } else if !path.exists()
                && let Some((parent, child)) = missing_entry(path)
                && let Ok(wd) =
                    inotify::add_watch(&self.fd, parent, PARENT_CHANGES | WatchFlags::MASK_ADD)
                && !state.direct.contains(&wd)
            {
                state
                    .parents
                    .entry(wd)
                    .or_default()
                    .insert(child.to_owned());
            }
        }
        added_direct
    }

    fn collect_wakes(&self) -> Vec<Wake> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let mut live = Vec::new();
        state.wakes.retain(|entry| match entry.upgrade() {
            Some(wake) => {
                live.push(wake);
                true
            }
            None => false,
        });
        live
    }

    fn reload_watched_themes(&self) -> bool {
        let themes: Vec<String> = {
            let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            state.themes.iter().cloned().collect()
        };
        let mut added_direct = false;
        for name in themes {
            let icons = IconTheme::cached(&name);
            added_direct |= self.add_paths(icons.watched_paths());
        }
        added_direct
    }
}

fn register_wake(wakes: &mut Vec<Weak<dyn Fn() + Send + Sync>>, wake: &Wake) {
    let weak = Arc::downgrade(wake);
    wakes.retain(|entry| entry.strong_count() > 0);
    if !wakes.iter().any(|entry| entry.ptr_eq(&weak)) {
        wakes.push(weak);
    }
}

fn missing_entry(path: &Path) -> Option<(&Path, &OsStr)> {
    let mut child = path;
    while let Some(parent) = child.parent() {
        if parent.is_dir() {
            return Some((parent, child.file_name()?));
        }
        child = parent;
    }
    None
}

fn poll_readable(fd: &OwnedFd, timeout: Option<Duration>) -> rustix::io::Result<bool> {
    let spec = timeout.and_then(|wait| Timespec::try_from(wait).ok());
    loop {
        let mut fds = [PollFd::new(fd, PollFlags::IN)];
        match rustix::event::poll(&mut fds, spec.as_ref()) {
            Ok(count) => return Ok(count > 0),
            Err(rustix::io::Errno::INTR) => {}
            Err(error) => return Err(error),
        }
    }
}

fn drain_available(
    events: &mut inotify::Reader<'_, &OwnedFd>,
) -> rustix::io::Result<Vec<RawEvent>> {
    let mut batch = Vec::new();
    loop {
        match events.next() {
            Ok(event) => batch.push(capture_event(&event)),
            Err(rustix::io::Errno::AGAIN) => return Ok(batch),
            Err(rustix::io::Errno::INTR) => {}
            Err(error) => return Err(error),
        }
    }
}

fn capture_event(event: &inotify::Event<'_>) -> RawEvent {
    let name = event
        .file_name()
        .map(|raw| OsStr::from_bytes(raw.to_bytes()).to_owned());
    (event.wd(), event.events(), name)
}

fn is_cache_file(name: &OsStr) -> bool {
    let bytes = name.as_bytes();
    bytes == b"icon-theme.cache"
        || bytes.starts_with(b"icon-theme.cache.")
        || bytes.starts_with(b".icon-theme.cache")
}

fn classify_event(state: &mut WatchState, (wd, flags, name): &RawEvent) -> (bool, bool) {
    if flags.contains(ReadFlags::QUEUE_OVERFLOW) {
        return (true, true);
    }
    if flags.contains(ReadFlags::IGNORED) {
        let removed = state.direct.remove(wd) || state.parents.remove(wd).is_some();
        return (removed, removed);
    }
    if state.direct.contains(wd) {
        let structural =
            flags.intersects(ReadFlags::ISDIR | ReadFlags::DELETE_SELF | ReadFlags::MOVE_SELF);
        if !structural && name.as_deref().is_some_and(is_cache_file) {
            return (false, false);
        }
        let rewatch = structural || name.as_deref() == Some(OsStr::new("index.theme"));
        return (true, rewatch);
    }
    let parent_hit = state
        .parents
        .get(wd)
        .is_some_and(|expected| name.as_ref().is_some_and(|entry| expected.contains(entry)));
    (parent_hit, parent_hit)
}

fn classify_batch(state: &mut WatchState, batch: &[RawEvent]) -> (bool, bool) {
    let mut relevant = false;
    let mut needs_rewatch = false;
    for event in batch {
        let (event_relevant, event_rewatch) = classify_event(state, event);
        relevant |= event_relevant;
        needs_rewatch |= event_rewatch;
    }
    (relevant, needs_rewatch)
}

fn flush_changes(
    watcher: &Watcher,
    on_change: &(dyn Fn() + Send + Sync),
    reload_themes: bool,
    needs_rewatch: bool,
) {
    on_change();
    if needs_rewatch && reload_themes && watcher.reload_watched_themes() {
        // Re-invalidate once newly created subdirectories are watched so files
        // written between mkdir and add_watch are not missed.
        on_change();
    }
    for wake in watcher.collect_wakes() {
        wake();
    }
}

fn run_watch_loop(
    watcher: &Watcher,
    on_change: &(dyn Fn() + Send + Sync),
    reload_themes: bool,
    debounce: Debounce,
) {
    let mut buffer = [MaybeUninit::<u8>::uninit(); 4096];
    let mut events = inotify::Reader::new(&watcher.fd, &mut buffer);
    let mut pending = PendingBurst::default();
    loop {
        let wait = pending.remaining(Instant::now(), debounce);
        if wait == Some(Duration::ZERO) {
            if let Some(rewatch) = pending.take() {
                flush_changes(watcher, on_change, reload_themes, rewatch);
            }
            continue;
        }
        let ready = match poll_readable(&watcher.fd, wait) {
            Ok(ready) => ready,
            Err(error) => {
                warn!("icon theme watcher stopped: {error}");
                return;
            }
        };
        if watcher.closed.load(Ordering::Acquire) {
            return;
        }
        if !ready {
            if let Some(rewatch) = pending.take() {
                flush_changes(watcher, on_change, reload_themes, rewatch);
            }
            continue;
        }
        let batch = match drain_available(&mut events) {
            Ok(batch) => batch,
            Err(error) => {
                warn!("icon theme watcher stopped: {error}");
                return;
            }
        };
        if watcher.closed.load(Ordering::Acquire) {
            return;
        }
        let (relevant, needs_rewatch) = {
            let mut state = watcher.state.lock().unwrap_or_else(PoisonError::into_inner);
            classify_batch(&mut state, &batch)
        };
        if relevant {
            pending.record(Instant::now(), needs_rewatch);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{Condvar, atomic::AtomicUsize},
        time::Duration,
    };

    use super::*;

    impl Watcher {
        fn stop(&self) {
            self.closed.store(true, Ordering::Release);
            let wds: Vec<i32> = {
                let state = &mut *self.state.lock().unwrap_or_else(PoisonError::into_inner);
                state
                    .direct
                    .drain()
                    .chain(state.parents.drain().map(|(wd, _)| wd))
                    .collect()
            };
            for wd in wds {
                let _ = inotify::remove_watch(&self.fd, wd);
            }
        }
    }

    fn wait_until(signal: &(Mutex<usize>, Condvar), target: usize) -> usize {
        let (lock, cond) = signal;
        let guard = lock.lock().unwrap_or_else(PoisonError::into_inner);
        let (guard, _) = cond
            .wait_timeout_while(guard, Duration::from_secs(2), |count| *count < target)
            .unwrap_or_else(PoisonError::into_inner);
        *guard
    }

    struct TestWatcher {
        watcher: Arc<Watcher>,
        changes: Arc<AtomicUsize>,
        woken: Arc<(Mutex<usize>, Condvar)>,
        _wake: Wake,
    }

    impl TestWatcher {
        fn start(debounce: Debounce) -> Self {
            let changes = Arc::new(AtomicUsize::new(0));
            let woken = Arc::new((Mutex::new(0usize), Condvar::new()));
            let on_change = {
                let changes = Arc::clone(&changes);
                Arc::new(move || {
                    changes.fetch_add(1, Ordering::AcqRel);
                })
            };
            let watcher =
                Watcher::start_with_debounce(on_change, false, debounce).expect("watcher started");
            let wake: Wake = {
                let woken = Arc::clone(&woken);
                Arc::new(move || {
                    let (lock, cond) = &*woken;
                    *lock.lock().unwrap_or_else(PoisonError::into_inner) += 1;
                    cond.notify_all();
                })
            };
            {
                let mut state = watcher.state.lock().unwrap_or_else(PoisonError::into_inner);
                register_wake(&mut state.wakes, &wake);
            }
            Self {
                watcher,
                changes,
                woken,
                _wake: wake,
            }
        }
    }

    impl Drop for TestWatcher {
        fn drop(&mut self) {
            self.watcher.stop();
        }
    }

    const FAST_DEBOUNCE: Debounce = Debounce {
        quiet: Duration::from_millis(40),
        max_wait: Duration::from_millis(160),
    };

    #[test]
    fn inotify_detects_new_and_overwritten_svgs_in_preexisting_leaf_folder() {
        let base = tempfile::tempdir().expect("tempdir");
        let hicolor = base.path().join("hicolor");
        let apps = hicolor.join("scalable/apps");
        std::fs::create_dir_all(&apps).expect("create apps");
        let hicolor_mtime = std::fs::metadata(&hicolor)
            .and_then(|meta| meta.modified())
            .expect("hicolor mtime");

        let harness = TestWatcher::start(FAST_DEBOUNCE);
        let missing_icons = base.path().join("absent/icons");
        assert!(
            harness
                .watcher
                .add_paths([apps.as_path(), missing_icons.as_path()])
        );

        // Unrelated sibling in the parent of a missing base directory is ignored.
        std::fs::write(base.path().join("unrelated.txt"), "noise").expect("write noise");

        let svg = apps.join("demo.svg");
        std::fs::write(&svg, "<svg/>").expect("write svg");
        let after_create = wait_until(&harness.woken, 1);
        assert!(after_create >= 1, "new svg in scalable/apps fires watcher");
        let changes_after_create = harness.changes.load(Ordering::Acquire);
        assert!(changes_after_create >= 1, "on_change ran before wake");
        assert_eq!(
            std::fs::metadata(&hicolor)
                .and_then(|meta| meta.modified())
                .expect("hicolor mtime"),
            hicolor_mtime,
            "hicolor mtime stayed unchanged"
        );

        // Overwriting an existing svg in place triggers CLOSE_WRITE.
        std::fs::write(&svg, "<svg width=\"16\"/>").expect("overwrite svg");
        let after_overwrite = wait_until(&harness.woken, after_create + 1);
        assert!(
            after_overwrite > after_create,
            "overwriting existing svg in place fires watcher"
        );
        assert!(
            harness.changes.load(Ordering::Acquire) > changes_after_create,
            "overwrite incremented change count"
        );
    }

    #[test]
    fn rapid_burst_of_icon_writes_coalesces_into_single_reload() {
        let base = tempfile::tempdir().expect("tempdir");
        let apps = base.path().join("hicolor/scalable/apps");
        std::fs::create_dir_all(&apps).expect("create apps");

        let harness = TestWatcher::start(Debounce {
            quiet: Duration::from_millis(80),
            max_wait: Duration::from_millis(500),
        });
        assert!(harness.watcher.add_paths([apps.as_path()]));

        // Write 20 icons spaced 5 ms apart so they arrive across separate inotify reads.
        for index in 0..20 {
            let file = apps.join(format!("pkg-{index}.svg"));
            std::fs::write(&file, "<svg/>").expect("write burst svg");
            thread::sleep(Duration::from_millis(5));
        }
        let wake_count = wait_until(&harness.woken, 1);
        thread::sleep(Duration::from_millis(120));
        assert_eq!(wake_count, 1, "burst should wake listeners once");
        assert_eq!(
            harness.changes.load(Ordering::Acquire),
            1,
            "rapid burst of icon writes must coalesce into a single invalidation"
        );
    }

    #[test]
    fn sustained_burst_flushes_at_max_debounce_cap() {
        let base = tempfile::tempdir().expect("tempdir");
        let apps = base.path().join("hicolor/scalable/apps");
        std::fs::create_dir_all(&apps).expect("create apps");

        let harness = TestWatcher::start(Debounce {
            quiet: Duration::from_millis(80),
            max_wait: Duration::from_millis(120),
        });
        assert!(harness.watcher.add_paths([apps.as_path()]));

        for index in 0..10 {
            let file = apps.join(format!("stream-{index}.svg"));
            std::fs::write(&file, "<svg/>").expect("write stream svg");
            thread::sleep(Duration::from_millis(25));
        }
        let flushed_during_burst = harness.changes.load(Ordering::Acquire);
        assert!(
            flushed_during_burst >= 1,
            "sustained burst exceeding max_wait must flush without starving"
        );
        let after = wait_until(&harness.woken, flushed_during_burst);
        assert!(after < 10, "sustained burst must still coalesce events");
    }

    #[test]
    fn icon_theme_cache_files_do_not_trigger_invalidation() {
        let base = tempfile::tempdir().expect("tempdir");
        let hicolor = base.path().join("hicolor");
        let apps = hicolor.join("scalable/apps");
        std::fs::create_dir_all(&apps).expect("create apps");

        let harness = TestWatcher::start(FAST_DEBOUNCE);
        assert!(
            harness
                .watcher
                .add_paths([hicolor.as_path(), apps.as_path()])
        );

        std::fs::write(hicolor.join(".icon-theme.cache.tmp"), b"cache").expect("write temp cache");
        std::fs::rename(
            hicolor.join(".icon-theme.cache.tmp"),
            hicolor.join("icon-theme.cache"),
        )
        .expect("rename cache");
        thread::sleep(Duration::from_millis(120));
        assert_eq!(
            harness.changes.load(Ordering::Acquire),
            0,
            "icon-theme.cache updates must not invalidate icon cache"
        );

        std::fs::write(apps.join("real.svg"), "<svg/>").expect("write real svg");
        let wake_count = wait_until(&harness.woken, 1);
        assert_eq!(wake_count, 1);
        assert_eq!(harness.changes.load(Ordering::Acquire), 1);
    }
}
