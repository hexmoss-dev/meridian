use meridian_config::groups::Motion;

use super::*;

#[test]
fn zoom_handoff_defers_while_pointer_moves_and_clears_after_settle() {
    let t0 = Instant::now();
    let settle = Duration::from_millis(290);
    assert_eq!(zoom_remaining(None, t0 + settle, settle), None);
    assert_eq!(
        zoom_remaining(Some(t0 + Duration::from_millis(200)), t0 + settle, settle),
        Some(Duration::from_millis(200))
    );
    assert_eq!(
        zoom_remaining(
            Some(t0 + Duration::from_millis(200)),
            t0 + Duration::from_millis(490),
            settle,
        ),
        None
    );
    assert_eq!(zoom_remaining(Some(t0), t0, Duration::ZERO), None);
}

#[test]
fn launch_bounce_skips_when_animations_off_or_reduced_motion() {
    let off = Motion {
        animations: false,
        ..Motion::default()
    };
    let reduced = Motion {
        animations: true,
        reduced_motion: true,
        ..Motion::default()
    };
    let elapsed = Duration::from_millis(100);
    assert_eq!(bounce_leaps_for(&off, elapsed), None);
    assert_eq!(bounce_leaps_for(&reduced, elapsed), None);
    assert_eq!(bounce_remaining_for(&off, elapsed, 1), None);
    assert_eq!(bounce_remaining_for(&reduced, elapsed, 1), None);

    let full = Motion::default();
    assert_eq!(bounce_leaps_for(&full, elapsed), Some(1));
    assert_eq!(
        bounce_remaining_for(&full, elapsed, 1),
        Some(BOUNCE.saturating_sub(elapsed))
    );
}
