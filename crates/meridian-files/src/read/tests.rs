use std::{fs, io::ErrorKind, sync::mpsc, time::Duration};

use super::*;

#[test]
fn reads_regular_files_up_to_exact_limit_and_rejects_overflow() {
    let dir = tempfile::tempdir().unwrap();
    let exact = dir.path().join("exact.txt");
    fs::write(&exact, "hello").unwrap();
    assert_eq!(read_bounded(&exact, 5).unwrap(), b"hello");
    assert_eq!(read_text_bounded(&exact, 5).unwrap(), "hello");

    let error = read_bounded(&exact, 4).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidData);

    let invalid_utf8 = dir.path().join("bytes.bin");
    fs::write(&invalid_utf8, [0xff, 0xfe]).unwrap();
    assert_eq!(
        read_text_bounded(&invalid_utf8, 16).unwrap_err().kind(),
        ErrorKind::InvalidData
    );

    assert_eq!(
        read_bounded(&dir.path().join("missing"), 16)
            .unwrap_err()
            .kind(),
        ErrorKind::NotFound
    );
}

#[test]
fn rejects_fifos_and_directories_without_blocking() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(
        read_bounded(dir.path(), 64).unwrap_err().kind(),
        ErrorKind::InvalidInput
    );

    let fifo = dir.path().join("pipe");
    rustix::fs::mkfifoat(
        rustix::fs::CWD,
        &fifo,
        rustix::fs::Mode::from_raw_mode(0o600),
    )
    .unwrap();
    let (tx, rx) = mpsc::channel();
    let handle = std::thread::spawn(move || {
        let _ = tx.send(read_bounded(&fifo, 64).map_err(|error| error.kind()));
    });
    let result = rx
        .recv_timeout(Duration::from_secs(2))
        .expect("read_bounded must not block on FIFO");
    handle.join().unwrap();
    assert_eq!(result, Err(ErrorKind::InvalidInput));
}
