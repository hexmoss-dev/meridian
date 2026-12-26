use std::{fs::File, io};

use super::read_screenshot_png;

#[test]
fn oversized_screenshot_png_is_rejected() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("huge.png");
    let file = File::create(&path).expect("create");
    file.set_len(128 * 1024 * 1024 + 1).expect("set_len");
    drop(file);
    match read_screenshot_png(&path) {
        Err(error) => assert_eq!(error.kind(), io::ErrorKind::InvalidData),
        Ok(bytes) => panic!("expected InvalidData, read {} bytes", bytes.len()),
    }
}

#[test]
fn fifo_screenshot_png_is_rejected_without_blocking() {
    let dir = tempfile::tempdir().expect("tempdir");
    let fifo = dir.path().join("shot.png");
    let result = crate::state::tests::run_against_fifo(&fifo, |path| read_screenshot_png(&path))
        .expect("reading a FIFO screenshot file must not block");
    let error = result.expect_err("FIFO screenshot must fail");
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
}
