use super::*;

fn later(start: Instant, seconds: f64) -> Instant {
    start + Duration::from_secs_f64(seconds)
}

#[test]
fn each_leap_tops_out_half_way_and_comes_back_down() {
    let start = Instant::now();
    let leap = Leap::new(0.0, 0.0, -20.0, 0.5, None, start, 1.0);
    for top in [0.25, 0.75, 10.25] {
        assert!((leap.value(later(start, top)) + 20.0).abs() < 1e-6);
        assert!(leap.velocity(later(start, top)).abs() < 1e-6);
    }
    for down in [0.5, 1.0, 10.0] {
        assert!(leap.value(later(start, down)).abs() < 1e-6);
    }
    assert!(!leap.done(later(start, 1000.0)));
    assert_eq!(leap.ends(), None);
}

#[test]
fn a_leap_told_to_land_does_so_once_the_leap_it_is_in_comes_down() {
    let start = Instant::now();
    let mut leap = Leap::new(0.0, 0.0, -20.0, 0.5, None, start, 1.0);
    leap.land_after(Some(1), later(start, 1.1));
    assert_eq!(leap.ends(), Some(later(start, 1.5)));
    assert!(leap.value(later(start, 1.25)) < -19.0);
    assert!(leap.done(later(start, 1.5)));
    assert!(leap.value(later(start, 2.25)).abs() < f64::EPSILON);
}

#[test]
fn a_leap_at_an_infinite_pace_is_at_rest_at_once() {
    let start = Instant::now();
    let leap = Leap::new(5.0, 0.0, -20.0, 0.5, None, start, f64::INFINITY);
    assert!(leap.value(start).abs() < f64::EPSILON);
}

#[test]
fn the_first_leap_goes_from_where_it_was_to_where_it_rests() {
    let start = Instant::now();
    let leap = Leap::new(10.0, 0.0, -20.0, 0.5, Some(1), start, 1.0);
    assert!((leap.value(start) - 10.0).abs() < 1e-9);
    assert!((leap.value(later(start, 0.25)) - (5.0 - 20.0)).abs() < 1e-6);
    assert!(leap.value(later(start, 0.5)).abs() < 1e-9);
}

#[test]
fn non_finite_and_huge_durations_do_not_panic() {
    let start = Instant::now();
    let nan_leap = Leap::new(0.0, 0.0, -10.0, f64::NAN, Some(1), start, 1.0);
    assert_eq!(nan_leap.ends(), Some(start));
    let huge_leap = Leap::new(0.0, 0.0, -10.0, f64::MAX, Some(u32::MAX), start, 1.0);
    let _ = huge_leap.ends();
}
