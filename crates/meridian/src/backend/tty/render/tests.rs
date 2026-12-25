use std::time::Instant;

use meridian_kms as kms;

use super::frame::{FrameAction, apply_turn_off, record_drawn_for};

#[test]
fn held_vrr_frame_lets_subsequent_client_commit_through() {
    let now = Instant::now();
    let mut drawn_for = super::super::pacing::DrawnFor::default();
    assert!(record_drawn_for(
        &mut drawn_for,
        now,
        true,
        false,
        FrameAction::Held,
    ));
    assert_eq!(drawn_for.refresh(), Some(now));
    drawn_for.let_through();
    assert_eq!(drawn_for.refresh(), None);
}

#[test]
fn apply_turn_off_keeps_screen_lit_and_requests_retry_on_error() {
    let mut dark = false;
    let retry = apply_turn_off(
        &mut dark,
        Err(kms::KmsError::Call(
            "atomic commit",
            std::io::Error::from_raw_os_error(libc::EBUSY),
        )),
        "DSI-1",
    );
    assert!(retry);
    assert!(!dark);
}

#[test]
fn apply_turn_off_marks_screen_dark_on_success() {
    let mut dark = false;
    let retry = apply_turn_off(&mut dark, Ok(()), "DSI-1");
    assert!(!retry);
    assert!(dark);
}
