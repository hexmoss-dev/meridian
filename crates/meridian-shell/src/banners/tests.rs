use meridian_config::groups::Motion;

use super::*;

#[test]
fn dragged_banner_tracks_directly_without_spring_lag() {
    assert_eq!(banner_spring(Some(42.0)), None);
    assert_eq!(banner_spring(Some(0.0)), None);
    assert_eq!(banner_spring(None), Some(SLIDE));
}

#[test]
fn usual_banner_dwell_is_constant_wall_clock_regardless_of_motion_speed() {
    let expected = Duration::from_millis(u64::from(STAYS_MSEC));
    for speed in [0.5, 1.0, 2.0] {
        let scaled = Motion {
            speed,
            ..Motion::default()
        };
        assert_ne!(
            Duration::from_millis(u64::from(crate::motion::at_speed_for(&scaled, STAYS_MSEC))),
            if (speed - 1.0).abs() < f64::EPSILON {
                Duration::ZERO
            } else {
                expected
            }
        );
        assert_eq!(banner_dwell(Stay::Usual), Some(expected));
    }
    assert_eq!(
        banner_dwell(Stay::For(Duration::from_secs(9))),
        Some(Duration::from_secs(9))
    );
    assert_eq!(banner_dwell(Stay::UntilDismissed), None);
}
