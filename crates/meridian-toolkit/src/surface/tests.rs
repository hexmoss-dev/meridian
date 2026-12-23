use super::*;

#[test]
fn resizing_configure_waits_for_frame_callback_unless_suspended() {
    let mut told = Told {
        configure: Some(7),
        resizing: true,
        ..Told::default()
    };
    assert!(!told.awaits_commit());
    told.suspended = true;
    assert!(told.awaits_commit());
    told.suspended = false;
    told.resizing = false;
    assert!(told.awaits_commit());
}

#[test]
fn older_frame_callback_does_not_mark_newer_commit_shown() {
    let seen = Seen::new();
    assert!(seen.shown());
    let first = seen.asked.fetch_add(1, Ordering::Relaxed) + 1;
    let second = seen.asked.fetch_add(1, Ordering::Relaxed) + 1;
    seen.await_shown();
    assert!(!seen.told_shown(first));
    assert!(!seen.shown());
    assert!(seen.told_shown(second));
    assert!(seen.shown());
}
