use std::{
    fs::OpenOptions,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::Command,
    sync::mpsc,
    thread,
    time::Duration,
};

use super::{read_from_path, remove_from_path};
use serde::Deserialize;

pub(crate) fn run_against_fifo<T: Send + 'static>(
    fifo: &Path,
    action: impl FnOnce(PathBuf) -> T + Send + 'static,
) -> Option<T> {
    let status = Command::new("mkfifo")
        .arg(fifo)
        .status()
        .expect("run mkfifo");
    assert!(status.success(), "mkfifo failed");
    let target = fifo.to_path_buf();
    let (tx, rx) = mpsc::channel();
    let worker = thread::spawn(move || {
        let _ = tx.send(action(target));
    });
    let outcome = if let Ok(value) = rx.recv_timeout(Duration::from_millis(300)) {
        Some(value)
    } else {
        let _unblock = OpenOptions::new()
            .write(true)
            .custom_flags(rustix::fs::OFlags::NONBLOCK.bits().cast_signed())
            .open(fifo);
        let _ = rx.recv_timeout(Duration::from_secs(2));
        None
    };
    worker.join().expect("fifo worker thread");
    outcome
}

#[derive(Debug, Default, PartialEq, Eq, Deserialize)]
struct Sample {
    #[serde(default)]
    count: u32,
}

#[test]
fn missing_file_returns_default() {
    let dir = tempfile::tempdir().expect("tempdir");
    let loaded: Sample = read_from_path(&dir.path().join("absent.json"));
    assert_eq!(loaded, Sample::default());
}

#[test]
fn corrupt_json_returns_default() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("corrupt.json");
    std::fs::write(&path, "{not valid json").expect("write");
    let loaded: Sample = read_from_path(&path);
    assert_eq!(loaded, Sample::default());
}

#[test]
fn valid_json_deserializes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("ok.json");
    std::fs::write(&path, r#"{"count":7}"#).expect("write");
    let loaded: Sample = read_from_path(&path);
    assert_eq!(loaded, Sample { count: 7 });
}

#[test]
fn removing_existing_and_missing_files_succeeds() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("kept.json");
    std::fs::write(&path, "{}").expect("write");
    remove_from_path(&path).expect("remove existing");
    assert!(!path.exists());
    remove_from_path(&path).expect("remove missing");
}

#[test]
fn oversized_state_file_returns_default() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("huge.json");
    let mut payload = String::from(r#"{"count":7}"#);
    payload.extend(std::iter::repeat_n(' ', 1024 * 1024));
    std::fs::write(&path, payload).expect("write");
    let loaded: Sample = read_from_path(&path);
    assert_eq!(loaded, Sample::default());
}

#[test]
fn fifo_state_file_returns_default_without_blocking() {
    let dir = tempfile::tempdir().expect("tempdir");
    let fifo = dir.path().join("pipe.json");
    let loaded: Sample = run_against_fifo(&fifo, |path| read_from_path(&path))
        .expect("reading a FIFO state file must not block");
    assert_eq!(loaded, Sample::default());
}
