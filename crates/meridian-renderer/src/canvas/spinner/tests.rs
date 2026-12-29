use std::{
    f64::consts::TAU,
    time::{Duration, Instant},
};

use super::{
    CYCLE, LONGEST, Pace, RESTING_ARC, SHORTEST, SpinnerClock, TURNS, arc_at, end_of_arc, moves,
    start_of_arc,
};

#[test]
fn the_arc_is_never_shorter_or_longer_than_it_may_be() {
    for step in 0..2000 {
        let turned = f64::from(step) * CYCLE / 1000.0;
        let length = start_of_arc(turned) - end_of_arc(turned);
        assert!(
            (SHORTEST - 1e-9..=LONGEST + 1e-9).contains(&length),
            "{length} at {turned}"
        );
    }
}

#[test]
fn the_arc_is_where_it_began_after_its_lap() {
    let lap = f64::from(TURNS) * TAU;
    for (began, lapped) in [
        (start_of_arc(0.0), start_of_arc(lap)),
        (end_of_arc(0.0), end_of_arc(lap)),
    ] {
        assert!((began - lapped).abs() < 1e-6, "{began} and {lapped}");
    }
}

#[test]
fn spinner_respects_pace_speed_and_rests_under_reduced_or_disabled_motion() {
    let assert_arc = |actual: [f32; 2], expected: [f32; 2]| {
        assert!(
            (actual[0] - expected[0]).abs() < 1e-6 && (actual[1] - expected[1]).abs() < 1e-6,
            "{actual:?} != {expected:?}"
        );
    };
    let t0 = Instant::now();
    let half = t0 + Duration::from_millis(300);
    let full = t0 + Duration::from_millis(600);
    let clock = SpinnerClock::start(t0);
    let fast = Pace {
        speed: 2.0,
        reduced: false,
        ..Pace::default()
    };
    assert_arc(
        arc_at(clock.elapsed_at(half, fast), fast),
        arc_at(clock.elapsed_at(full, Pace::default()), Pace::default()),
    );
    assert!(moves(fast));

    let reduced = Pace {
        speed: 1.0,
        reduced: true,
        ..Pace::default()
    };
    assert!(!moves(reduced));
    assert_arc(
        arc_at(clock.elapsed_at(full, reduced), reduced),
        RESTING_ARC,
    );

    let off = Pace {
        speed: f64::INFINITY,
        reduced: false,
        ..Pace::default()
    };
    assert!(!moves(off));
    assert_arc(arc_at(clock.elapsed_at(full, off), off), RESTING_ARC);
}

#[test]
fn changing_spinner_speed_preserves_phase_without_jumping() {
    let t0 = Instant::now();
    let t1 = t0 + Duration::from_millis(400);
    let t2 = t1 + Duration::from_millis(200);
    let normal = Pace::default();
    let fast = Pace {
        speed: 2.0,
        reduced: false,
        ..Pace::default()
    };
    let mut clock = SpinnerClock::start(t0);
    let before = arc_at(clock.elapsed_at(t1, normal), normal);
    clock.advance(t1, normal);
    let right_after = arc_at(clock.elapsed_at(t1, fast), fast);
    assert!(
        (before[0] - right_after[0]).abs() < 1e-6 && (before[1] - right_after[1]).abs() < 1e-6,
        "arc jumped on speed change: {before:?} -> {right_after:?}"
    );
    let expected = arc_at(0.8, normal);
    let actual = arc_at(clock.elapsed_at(t2, fast), fast);
    assert!(
        (actual[0] - expected[0]).abs() < 1e-6 && (actual[1] - expected[1]).abs() < 1e-6,
        "{actual:?} != {expected:?}"
    );
}
