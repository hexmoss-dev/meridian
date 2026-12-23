use super::*;

fn later(start: Instant, seconds: f64) -> Instant {
    start + Duration::from_secs_f64(seconds)
}

#[test]
fn a_shake_swings_out_as_far_as_each_swing_goes_and_comes_to_rest() {
    let start = Instant::now();
    let shake = Shake::new(5.0, 5.0, SWING, start, 1.0);
    for (when, share) in SWINGS {
        let at = shake.value(later(start, when * SHAKE.as_secs_f64() - 1e-9));
        assert!((at - (5.0 + SWING * share)).abs() < 1e-3, "{at} at {when}");
    }
    assert!(shake.done(start + SHAKE));
    assert!((shake.value(start + SHAKE) - 5.0).abs() < f64::EPSILON);
    assert!(shake.velocity(start).abs() < 1e-9);
}

#[test]
fn a_shake_goes_no_further_out_than_its_swings() {
    let start = Instant::now();
    let shake = Shake::new(0.0, 0.0, SWING, start, 1.0);
    let mut last = 0.0;
    for step in 1..=450 {
        let now = later(start, f64::from(step) / 1000.0);
        let at = shake.value(now);
        assert!(at.abs() <= SWING.abs() + 1e-9, "{at} at {step} ms");
        // What it moved over the millisecond is what its velocity said.
        let moved = (at - last) * 1000.0;
        let said = shake.velocity(later(start, (f64::from(step) - 0.5) / 1000.0));
        assert!(
            (moved - said).abs() < 1.0 + said.abs() * 0.01,
            "{moved} and {said}"
        );
        last = at;
    }
}

#[test]
fn faster_a_shake_is_shorter_and_at_an_infinite_pace_none() {
    let start = Instant::now();
    assert_eq!(
        Shake::new(0.0, 0.0, SWING, start, 2.0).ends(),
        start + SHAKE / 2
    );
    let none = Shake::new(3.0, 0.0, SWING, start, f64::INFINITY);
    assert!(none.done(start));
    assert!(none.value(start).abs() < f64::EPSILON);
}

#[test]
fn eased_in_and_out_it_starts_and_ends_at_rest() {
    assert_eq!(eased_in_out(0.0), (0.0, 0.0));
    let (end, slope) = eased_in_out(1.0);
    assert!((end - 1.0).abs() < 1e-12 && slope.abs() < 1e-12);
    let (middle, _) = eased_in_out(0.5);
    assert!((middle - 0.5).abs() < 1e-9);
}
