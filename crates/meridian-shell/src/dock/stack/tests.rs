use std::{fs, io, os::unix::fs::symlink, sync::mpsc, time::Duration};

use super::*;

#[test]
fn newest_in_hides_entries_listed_within_limit() {
    let dir = tempfile::tempdir().expect("tempdir");
    fs::write(dir.path().join("visible.txt"), "ok").expect("write visible");
    fs::write(dir.path().join("secret.txt"), "ok").expect("write secret");
    let prefix = "secret.txt\n";
    let mut exact = String::with_capacity(MAX_HIDDEN_BYTES as usize);
    exact.push_str(prefix);
    exact.extend(std::iter::repeat_n(
        'x',
        MAX_HIDDEN_BYTES as usize - prefix.len(),
    ));
    assert_eq!(exact.len() as u64, MAX_HIDDEN_BYTES);
    fs::write(dir.path().join(".hidden"), exact).expect("write exact .hidden");

    let names: Vec<OsString> = newest_in(dir.path(), 10)
        .into_iter()
        .filter_map(|(path, _, _)| path.file_name().map(OsString::from))
        .collect();
    assert_eq!(names, vec![OsString::from("visible.txt")]);
}

#[test]
fn newest_in_ignores_oversized_hidden_file() {
    let dir = tempfile::tempdir().expect("tempdir");
    fs::write(dir.path().join("visible.txt"), "ok").expect("write visible");
    fs::write(dir.path().join("secret.txt"), "ok").expect("write secret");
    let prefix = "secret.txt\n";
    let mut oversized = String::with_capacity(MAX_HIDDEN_BYTES as usize + 1);
    oversized.push_str(prefix);
    oversized.extend(std::iter::repeat_n(
        'x',
        MAX_HIDDEN_BYTES as usize + 1 - prefix.len(),
    ));
    assert_eq!(oversized.len() as u64, MAX_HIDDEN_BYTES + 1);
    let hidden_path = dir.path().join(".hidden");
    fs::write(&hidden_path, oversized).expect("write oversized .hidden");

    let err = read_hidden_list(&hidden_path).expect_err("oversized .hidden must fail");
    assert_eq!(err.kind(), io::ErrorKind::InvalidData);

    let names: Vec<OsString> = newest_in(dir.path(), 10)
        .into_iter()
        .filter_map(|(path, _, _)| path.file_name().map(OsString::from))
        .collect();
    assert!(names.contains(&OsString::from("visible.txt")));
    assert!(
        names.contains(&OsString::from("secret.txt")),
        "oversized .hidden must be rejected and ignored"
    );
}

#[test]
fn newest_in_rejects_fifo_hidden_file_without_blocking() {
    let dir = tempfile::tempdir().expect("tempdir");
    fs::write(dir.path().join("visible.txt"), "ok").expect("write visible");
    let fifo = dir.path().join(".hidden");
    rustix::fs::mkfifoat(
        rustix::fs::CWD,
        &fifo,
        rustix::fs::Mode::from_raw_mode(0o600),
    )
    .expect("mkfifo");

    let err = read_hidden_list(&fifo).expect_err("FIFO .hidden must fail");
    assert_eq!(err.kind(), io::ErrorKind::InvalidInput);

    let folder = dir.path().to_path_buf();
    let (tx, rx) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        let entries = newest_in(&folder, 10);
        let _ = tx.send(entries);
    });

    let Ok(entries) = rx.recv_timeout(Duration::from_millis(500)) else {
        drop(fs::OpenOptions::new().write(true).open(&fifo));
        let _ = reader.join();
        panic!("newest_in blocked on FIFO .hidden");
    };
    reader.join().expect("reader thread");
    let names: Vec<OsString> = entries
        .into_iter()
        .filter_map(|(path, _, _)| path.file_name().map(OsString::from))
        .collect();
    assert_eq!(names, vec![OsString::from("visible.txt")]);
}

#[test]
fn read_hidden_list_rejects_non_regular_device() {
    let dir = tempfile::tempdir().expect("tempdir");
    let link = dir.path().join(".hidden");
    symlink("/dev/null", &link).expect("symlink /dev/null");

    let err = read_hidden_list(&link).expect_err("device .hidden must fail");
    assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
}
