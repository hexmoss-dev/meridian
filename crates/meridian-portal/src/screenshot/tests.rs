use std::{
    cell::Cell,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
};

use super::*;

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "meridian-portal-shot-{label}-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o700));
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn write_screenshot_in_creates_0700_dir_and_0600_file_without_part_residue() {
    let root = TempDir::new("perms");
    let target_dir = root.path().join("meridian");
    let written = write_screenshot_in(&target_dir, b"png-bytes", "20260101-120000-000001").unwrap();

    assert_eq!(
        fs::metadata(&target_dir).unwrap().permissions().mode() & 0o777,
        0o700,
        "screenshot cache directory must be created with 0o700 permissions"
    );
    assert_eq!(
        fs::metadata(&written).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(fs::read(&written).unwrap(), b"png-bytes");
    let names: Vec<String> = fs::read_dir(&target_dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["screenshot-20260101-120000-000001.png"]);
}

#[test]
fn write_screenshot_in_disambiguates_colliding_stamps() {
    let root = TempDir::new("collide");
    let target_dir = root.path().join("meridian");
    let first = write_screenshot_in(&target_dir, b"first", "20260101-120000-000001").unwrap();
    let second = write_screenshot_in(&target_dir, b"second", "20260101-120000-000001").unwrap();

    assert_ne!(first, second);
    assert_eq!(
        first.file_name().unwrap().to_str(),
        Some("screenshot-20260101-120000-000001.png")
    );
    assert_eq!(
        second.file_name().unwrap().to_str(),
        Some("screenshot-20260101-120000-000001-2.png")
    );
    assert_eq!(fs::read(&first).unwrap(), b"first");
    assert_eq!(fs::read(&second).unwrap(), b"second");
}

#[test]
fn write_screenshot_in_error_leaves_no_partial_or_part_files() {
    let root = TempDir::new("notdir");
    let blocking_file = root.path().join("not-a-dir");
    fs::write(&blocking_file, b"sentinel").unwrap();

    let result = write_screenshot_in(
        &blocking_file.join("meridian"),
        b"data",
        "20260101-120000-000001",
    );
    assert!(result.is_err());
    let names: Vec<String> = fs::read_dir(root.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["not-a-dir"]);
}

#[test]
fn settle_with_runs_asynchronously_without_blocking_other_loop_work() {
    let mut event_loop = meridian_loop::Loop::new().expect("event loop starts");
    let flushed = Rc::new(Cell::new(false));
    let other_timer_ran = Rc::new(Cell::new(false));
    let settled = Rc::new(Cell::new(false));

    let (sync_tx, sync_rx) = futures_channel::oneshot::channel::<()>();
    let flushed_in_task = Rc::clone(&flushed);
    let settled_in_task = Rc::clone(&settled);
    meridian_loop::spawn(async move {
        settle_with(
            || flushed_in_task.set(true),
            async move {
                let _ = sync_rx.await;
            },
            Duration::from_secs(1),
            Duration::from_millis(5),
        )
        .await;
        settled_in_task.set(true);
    });

    let timer_flag = Rc::clone(&other_timer_ran);
    let _timer = meridian_loop::after(Duration::from_millis(10), move || {
        timer_flag.set(true);
        let _ = sync_tx.send(());
    });

    event_loop.turn_until(|| settled.get());
    assert!(flushed.get(), "display must flush before waiting on sync");
    assert!(
        other_timer_ran.get(),
        "concurrent event loop timers must run while settle waits"
    );
}

#[test]
fn settle_with_bounds_stalled_wayland_sync_by_timeout() {
    let mut event_loop = meridian_loop::Loop::new().expect("event loop starts");
    let settled = Rc::new(Cell::new(false));
    let settled_in_task = Rc::clone(&settled);
    meridian_loop::spawn(async move {
        settle_with(
            || {},
            futures_util::future::pending::<()>(),
            Duration::from_millis(20),
            Duration::from_millis(5),
        )
        .await;
        settled_in_task.set(true);
    });

    event_loop.turn_until(|| settled.get());
    assert!(settled.get());
}
