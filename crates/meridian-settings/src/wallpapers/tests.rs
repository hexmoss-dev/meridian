use std::{
    fs::{self, OpenOptions},
    io::Write as _,
    os::unix::fs::OpenOptionsExt as _,
    sync::mpsc,
    time::Duration,
};

use super::*;

#[test]
fn is_thumbnail_of_rejects_fifo_and_oversized_files() {
    let dir = tempfile::tempdir().unwrap();
    let expected = ("file:///wallpaper.png".to_owned(), "42".to_owned());

    let fifo = dir.path().join("fifo.png");
    rustix::fs::mkfifoat(
        rustix::fs::CWD,
        &fifo,
        rustix::fs::Mode::from_raw_mode(0o600),
    )
    .unwrap();
    let (tx, rx) = mpsc::channel();
    let fifo_for_thread = fifo.clone();
    let expected_for_thread = expected.clone();
    let handle = std::thread::spawn(move || {
        let _ = tx.send(is_thumbnail_of(&fifo_for_thread, &expected_for_thread));
    });
    let received = rx.recv_timeout(Duration::from_millis(300));
    if received.is_err() {
        let _ = OpenOptions::new()
            .write(true)
            .custom_flags(rustix::fs::OFlags::NONBLOCK.bits().cast_signed())
            .open(&fifo);
    }
    let _ = handle.join();
    assert!(!received.expect("is_thumbnail_of must not block on FIFO"));

    let valid = dir.path().join("valid.png");
    keep(1, 1, &[0, 0, 0, 255], &valid, &expected.0, &expected.1).unwrap();
    assert!(is_thumbnail_of(&valid, &expected));

    let oversized = dir.path().join("oversized.png");
    fs::copy(&valid, &oversized).unwrap();
    let mut file = OpenOptions::new().append(true).open(&oversized).unwrap();
    file.write_all(&vec![0u8; 8 * 1024 * 1024 + 64]).unwrap();
    drop(file);
    assert!(
        !is_thumbnail_of(&oversized, &expected),
        "oversized cached thumbnail must be rejected"
    );
}
