use std::time::Duration;

use super::*;

const SINES: [Sine; 3] = [
    Sine {
        frequency: 2.0,
        amplitude: 0.5,
        phase: 0.0,
    },
    Sine {
        frequency: 3.0,
        amplitude: 0.25,
        phase: 1.0,
    },
    Sine {
        frequency: 0.0,
        amplitude: 0.0,
        phase: 0.0,
    },
];

fn later(start: Instant, seconds: f64) -> Instant {
    start + Duration::from_secs_f64(seconds)
}

fn sum(seconds: f64) -> f64 {
    0.5 * (2.0 * seconds).sin() + 0.25 * (3.0 * seconds + 1.0).sin()
}

#[test]
fn a_wave_goes_about_where_it_rests_as_its_sines_add_up() {
    let start = Instant::now();
    let wave = Wave::new(10.0 + 4.0 * sum(0.0), 10.0, 4.0, SINES, start, 1.0);
    for seconds in [0.0, 0.3, 1.7, 100.0] {
        let value = wave.value(later(start, seconds));
        assert!(
            (value - (10.0 + 4.0 * sum(seconds))).abs() < 1e-6,
            "{value}"
        );
    }
}

#[test]
fn a_wave_takes_over_from_where_the_value_was() {
    let start = Instant::now();
    let wave = Wave::new(0.0, 10.0, 4.0, SINES, start, 1.0);
    assert!(wave.value(start).abs() < 1e-9);
    let settled = wave.value(later(start, 1.0)) - (10.0 + 4.0 * sum(1.0));
    assert!(settled.abs() < 1e-3, "{settled}");
}

#[test]
fn a_wave_at_an_infinite_pace_rests_where_it_goes_about() {
    let start = Instant::now();
    let wave = Wave::new(0.0, 10.0, 4.0, SINES, start, f64::INFINITY);
    assert!((wave.value(later(start, 1.0)) - 10.0).abs() < f64::EPSILON);
    assert_eq!(wave.ends(), Some(start));
    assert_eq!(Wave::new(0.0, 10.0, 4.0, SINES, start, 1.0).ends(), None);
}

#[test]
fn a_wave_clamps_non_positive_speed_and_guards_non_finite_inputs() {
    let start = Instant::now();
    let neg = Wave::new(0.0, 10.0, 4.0, SINES, start, -1.0);
    let at_later = neg.value(later(start, 100.0));
    assert!(
        at_later.is_finite() && at_later.abs() < 100.0,
        "negative speed must not blow up exponentially: {at_later}"
    );

    let zero = Wave::new(0.0, 10.0, 4.0, SINES, start, 0.0);
    let moved = zero.value(later(start, 100.0));
    assert!(
        (moved - 0.0).abs() > 1.0 && moved.is_finite(),
        "zero speed must clamp like other curves instead of freezing at 0: {moved}"
    );

    let nan_wave = Wave::new(f64::NAN, 10.0, 4.0, SINES, start, 1.0);
    assert!(nan_wave.value(later(start, 1.0)).is_finite());
    assert_eq!(nan_wave.ends(), Some(start));
}
