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
