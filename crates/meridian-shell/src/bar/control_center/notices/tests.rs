use meridian_config::groups::Motion;

use super::*;

#[test]
fn dragged_notice_row_tracks_without_glide_spring() {
    assert_eq!(row_spring(Some(18.0)), None);
    assert_eq!(row_spring(None), Some(GLIDE));
}

#[test]
fn clear_schedule_skips_stagger_on_reduced_motion_and_clears_immediately_when_off() {
    let off = Motion {
        animations: false,
        ..Motion::default()
    };
    assert_eq!(clear_schedule(&off, 4), ClearSchedule::Immediate);

    let reduced = Motion {
        animations: true,
        reduced_motion: true,
        ..Motion::default()
    };
    let expected_settle = motion::settles_for(&reduced, GLIDE);
    assert_eq!(
        clear_schedule(&reduced, 4),
        ClearSchedule::Together(expected_settle)
    );
    assert!(expected_settle > motion::lingers_for(&reduced, GLIDE));

    let full = Motion::default();
    assert_eq!(
        clear_schedule(&full, 3),
        ClearSchedule::Staggered {
            apart: Duration::from_millis(u64::from(CLEARING_MSEC)),
            finish: Duration::from_millis(u64::from(CLEARING_MSEC) * 2)
                + motion::settles_for(&full, GLIDE),
        }
    );
}

#[test]
fn going_retains_throw_velocity() {
    let going = Going {
        toward: 1.0,
        velocity: 850.0,
    };
    assert_eq!(going.toward, 1.0);
    assert_eq!(going.velocity, 850.0);
}
