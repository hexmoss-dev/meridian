use std::time::Instant;

use meridian_kms as kms;

use super::{
    super::screen::{CursorShown, prepare_cursor_fallback},
    frame::{
        FrameAction, UnchangedFrameCheck, apply_turn_off, record_drawn_for,
        should_skip_unchanged_frame,
    },
};
use crate::geometry::Point;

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

#[test]
fn cursor_plane_fallback_clears_promoted_overlays_before_primary_retry() {
    let mut wanted_cursor = CursorShown::At(0, Point::from((120, 80)));
    let mut overlays = [Some("video"), None, Some("game")];

    assert!(prepare_cursor_fallback(
        false,
        true,
        true,
        &mut wanted_cursor,
        overlays.iter_mut(),
    ));
    assert_eq!(wanted_cursor, CursorShown::Off);
    assert!(
        overlays.iter().all(Option::is_none),
        "promoted overlay planes must clear before primary-composited cursor fallback"
    );

    let mut untouched_cursor = CursorShown::At(0, Point::from((120, 80)));
    let mut untouched_overlays = [Some("video")];
    assert!(!prepare_cursor_fallback(
        true,
        true,
        true,
        &mut untouched_cursor,
        untouched_overlays.iter_mut(),
    ));
    assert_eq!(untouched_cursor, CursorShown::At(0, Point::from((120, 80))));
    assert_eq!(untouched_overlays, [Some("video")]);
}

#[test]
fn unchanged_fixed_refresh_frame_skips_until_scene_cursor_signal_or_redraw_changes() {
    let base = UnchangedFrameCheck {
        vrr_unchanged: false,
        scene_changed: false,
        cursor_changed: false,
        needs_redraw: false,
        signal_changed: false,
        cursor_plane_changed: false,
        overlays_changed: false,
        overlays_disabling: false,
        clear_changed: false,
        view_active: false,
        view_matches: true,
    };
    assert!(
        should_skip_unchanged_frame(base),
        "fixed-refresh unchanged frame with matching state must skip swapchain work"
    );
    assert!(!should_skip_unchanged_frame(UnchangedFrameCheck {
        scene_changed: true,
        ..base
    }));
    assert!(!should_skip_unchanged_frame(UnchangedFrameCheck {
        cursor_changed: true,
        ..base
    }));
    assert!(!should_skip_unchanged_frame(UnchangedFrameCheck {
        needs_redraw: true,
        ..base
    }));
    assert!(!should_skip_unchanged_frame(UnchangedFrameCheck {
        signal_changed: true,
        ..base
    }));
    assert!(!should_skip_unchanged_frame(UnchangedFrameCheck {
        cursor_plane_changed: true,
        ..base
    }));
    assert!(!should_skip_unchanged_frame(UnchangedFrameCheck {
        overlays_changed: true,
        ..base
    }));
    assert!(!should_skip_unchanged_frame(UnchangedFrameCheck {
        overlays_disabling: true,
        ..base
    }));
    assert!(!should_skip_unchanged_frame(UnchangedFrameCheck {
        clear_changed: true,
        ..base
    }));
    assert!(!should_skip_unchanged_frame(UnchangedFrameCheck {
        view_active: true,
        ..base
    }));
    assert!(!should_skip_unchanged_frame(UnchangedFrameCheck {
        view_matches: false,
        ..base
    }));
    assert!(should_skip_unchanged_frame(UnchangedFrameCheck {
        vrr_unchanged: true,
        needs_redraw: true,
        ..base
    }));
}
