use std::{
    fs::{self, OpenOptions},
    os::unix::fs::OpenOptionsExt,
    path::PathBuf,
    process::Command,
    sync::mpsc,
    thread,
    time::Duration,
};

use super::*;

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
            .custom_flags(libc::O_NONBLOCK)
            .open(fifo);
        let _ = rx.recv_timeout(Duration::from_secs(2));
        None
    };
    worker.join().expect("fifo worker thread");
    outcome
}

#[test]
fn each_person_keeps_their_own_desktop() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("desktops");
    assert_eq!(read(&file), BTreeMap::default());
    remember(&file, "ada", "meridian").unwrap();
    remember(&file, "grace", "another").unwrap();
    remember(&file, "ada", "another").unwrap();
    let picked = read(&file);
    assert_eq!(picked.get("ada").map(String::as_str), Some("another"));
    assert_eq!(picked.get("grace").map(String::as_str), Some("another"));
}

#[test]
fn the_file_is_as_readable_as_one_written_plainly() {
    use std::os::unix::fs::MetadataExt;

    let directory = tempfile::tempdir().unwrap();
    let plain = directory.path().join("plain");
    fs::write(&plain, "").unwrap();
    let file = directory.path().join("desktops");
    remember(&file, "ada", "meridian").unwrap();
    let mode = |path: &Path| fs::metadata(path).unwrap().mode() & 0o777;
    assert_eq!(mode(&file), mode(&plain));
    assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 2);
}

#[test]
fn a_damaged_file_is_as_none() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("desktops");
    fs::write(&file, "{ada").unwrap();
    assert_eq!(read(&file), BTreeMap::default());
    remember(&file, "ada", "meridian").unwrap();
    assert_eq!(read(&file).len(), 1);
}

#[test]
fn oversized_file_is_rejected() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("desktops");
    let mut oversized = String::from(r#"{"ada":"meridian"}"#);
    oversized.extend(std::iter::repeat_n(' ', 64 * 1024));
    fs::write(&file, oversized).unwrap();
    assert_eq!(read(&file), BTreeMap::default());
}

#[test]
fn fifo_is_rejected_without_blocking() {
    let directory = tempfile::tempdir().unwrap();
    let fifo = directory.path().join("desktops");
    let picked =
        run_against_fifo(&fifo, |path| read(&path)).expect("reading a FIFO must not block");
    assert_eq!(picked, BTreeMap::default());
}
