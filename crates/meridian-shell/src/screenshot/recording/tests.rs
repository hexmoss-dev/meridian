use super::*;

#[test]
fn bounded_stderr_reader_caps_output_at_limit() {
    let oversized = vec![b'x'; MAX_RECORDER_STDERR_BYTES + 2048];
    let captured = zbus::block_on(read_bounded(&oversized[..]));
    assert_eq!(captured.len(), MAX_RECORDER_STDERR_BYTES);
}

#[test]
fn failure_detail_prefers_last_non_empty_stderr_line() {
    assert_eq!(
        failure_detail("first line\n  real error  \n\n", "exit status: 1"),
        "real error"
    );
    assert_eq!(failure_detail("   \n", "exit status: 1"), "exit status: 1");
}

#[test]
fn stop_during_starting_marks_stop_requested() {
    let recording = Recording::Starting {
        token: 1,
        stop_requested: Cell::new(false),
    };
    assert!(!recording.is_running());
    assert!(!recording.stop_requested());
    recording.stop();
    assert!(recording.stop_requested());
}

#[test]
fn stale_recording_token_does_not_clear_newer_recording() {
    let first = next_recording_token();
    let second = next_recording_token();
    assert!(second > first);

    let slot = RefCell::new(Some(Recording::Starting {
        token: second,
        stop_requested: Cell::new(false),
    }));
    let starting = Cell::new(true);

    assert!(!clear_recording_slot(&slot, &starting, first));
    assert!(starting.get());
    assert_eq!(slot.borrow().as_ref().map(Recording::token), Some(second));

    assert!(!clear_recording_slot(&slot, &starting, second));
    assert!(!starting.get());
    assert!(slot.borrow().is_none());

    let third = next_recording_token();
    slot.replace(Some(Recording::Running {
        token: third,
        input: RefCell::new(None),
        began: Instant::now(),
    }));
    assert!(!clear_recording_slot(&slot, &starting, second));
    assert_eq!(slot.borrow().as_ref().map(Recording::token), Some(third));
    assert!(clear_recording_slot(&slot, &starting, third));
    assert!(slot.borrow().is_none());
}

#[test]
fn resolve_recorder_binary_honors_override_synchronously_and_probes_off_thread() {
    use std::task::{Context, Poll, Waker};

    let mut context = Context::from_waker(Waker::noop());
    let mut fast = std::pin::pin!(resolve_recorder_binary(Some(OsString::from(
        "/custom/meridian-recorder"
    ))));
    assert_eq!(
        fast.as_mut().poll(&mut context),
        Poll::Ready("/custom/meridian-recorder".to_owned())
    );

    let probed = zbus::block_on(resolve_recorder_binary(Some(OsString::new())));
    assert!(probed.ends_with("meridian-recorder"), "{probed}");
    let probed_none = zbus::block_on(resolve_recorder_binary(None));
    assert!(probed_none.ends_with("meridian-recorder"), "{probed_none}");
}

#[test]
fn failure_notices_distinguish_screenshot_and_recording_errors() {
    let shot = screenshot_failure_notice("disk full");
    assert_eq!(shot.icon, "camera-photo-symbolic");
    assert_eq!(shot.summary, tr!("screenshot-failed"));
    assert_eq!(shot.detail, "disk full");

    let rec = recording_failure_notice("permission denied");
    assert_eq!(rec.icon, "camera-video-symbolic");
    assert_eq!(rec.summary, tr!("recording-failed"));
    assert_eq!(rec.detail, "permission denied");
}
