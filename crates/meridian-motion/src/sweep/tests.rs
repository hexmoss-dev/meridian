use super::*;

fn later(start: Instant, seconds: f64) -> Instant {
    start + Duration::from_secs_f64(seconds)
}

#[test]
fn a_sweep_waits_at_each_end_and_crosses_between_them_over_and_over() {
    let start = Instant::now();
    let sweep = Sweep::new(0.0, 0.0, -40.0, (2.0, 1.0), start, 1.0);
    for (seconds, at) in [
        (0.5, 0.0),
        (2.0, -20.0),
        (3.5, -40.0),
        (5.0, -20.0),
        (6.5, 0.0),
        (8.0, -20.0),
    ] {
        let value = sweep.value(later(start, seconds));
        assert!((value - at).abs() < 1e-6, "{value} at {seconds} s");
    }
    assert!(sweep.velocity(later(start, 3.5)).abs() < 1e-9);
    assert!((sweep.velocity(later(start, 2.0)) + 40.0 * PI / 4.0).abs() < 1e-6);
}

#[test]
fn a_sweep_comes_to_where_it_rests_over_its_first_wait() {
    let start = Instant::now();
    let sweep = Sweep::new(-12.0, 0.0, -40.0, (2.0, 1.0), start, 1.0);
    assert!((sweep.value(start) + 12.0).abs() < 1e-9);
    assert!((sweep.value(later(start, 0.5)) + 6.0).abs() < 1e-6);
    assert!(sweep.value(later(start, 1.0)).abs() < 1e-6);
}

#[test]
fn a_sweep_at_an_infinite_pace_rests_where_it_starts_from() {
    let start = Instant::now();
    let sweep = Sweep::new(-12.0, 0.0, -40.0, (2.0, 1.0), start, f64::INFINITY);
    assert!(sweep.value(later(start, 3.0)).abs() < f64::EPSILON);
    assert_eq!(sweep.ends(), Some(start));
    let going = Sweep::new(-12.0, 0.0, -40.0, (2.0, 1.0), start, 1.0);
    assert_eq!(going.ends(), None);
}
