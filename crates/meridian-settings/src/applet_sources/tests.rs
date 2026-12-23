use std::os::unix::fs::PermissionsExt;

use super::{ShowError, write_diff_file};

#[test]
fn write_diff_file_saves_privately_off_thread_and_reports_io_errors() {
    let mut event_loop = meridian_loop::Loop::new().expect("event loop");
    let dir = tempfile::tempdir().expect("tempdir");
    let nested = dir.path().join("meridian-settings");
    let path = nested.join("source-abc1234.diff");
    let written = std::rc::Rc::new(std::cell::RefCell::new(None));
    let slot = std::rc::Rc::clone(&written);
    let target = path.clone();
    meridian_loop::spawn(async move {
        *slot.borrow_mut() = Some(write_diff_file(target, "diff --git\n".to_owned()).await);
    });
    event_loop.turn_until(|| written.borrow().is_some());
    assert!(written.borrow().as_ref().expect("write result").is_ok());
    assert_eq!(
        std::fs::read_to_string(&path).expect("diff content"),
        "diff --git\n"
    );
    let dir_mode = std::fs::metadata(&nested)
        .expect("nested dir metadata")
        .permissions()
        .mode()
        & 0o777;
    let file_mode = std::fs::metadata(&path)
        .expect("diff file metadata")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(dir_mode, 0o700);
    assert_eq!(file_mode, 0o600);

    let blocked = path.join("child.diff");
    let failed = std::rc::Rc::new(std::cell::RefCell::new(None));
    let slot = std::rc::Rc::clone(&failed);
    meridian_loop::spawn(async move {
        *slot.borrow_mut() = Some(write_diff_file(blocked, "x".to_owned()).await);
    });
    event_loop.turn_until(|| failed.borrow().is_some());
    assert!(matches!(
        failed.borrow().as_ref().expect("error result"),
        Err(ShowError::Folder(_))
    ));
}
