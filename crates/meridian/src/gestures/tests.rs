use super::*;

#[test]
fn a_row_let_go_settles_on_the_nearest_workspace() {
    assert_eq!(snap(0.3, 0.0, 0, 4), 0);
    assert_eq!(snap(0.6, 0.0, 0, 4), 1);
    assert_eq!(snap(2.4, 0.0, 2, 4), 2);
    assert_eq!(snap(1.7, 0.0, 2, 4), 2);
}

#[test]
fn a_flick_takes_the_row_further_than_it_got() {
    assert_eq!(snap(0.2, 3.0, 0, 4), 1);
    assert_eq!(snap(0.8, -3.0, 0, 4), 0);
    assert_eq!(snap(0.2, 1.0, 0, 4), 0);
}

#[test]
fn a_row_goes_no_more_than_one_workspace_a_time_and_stays_in_the_row() {
    assert_eq!(snap(0.9, 30.0, 0, 5), 1);
    assert_eq!(snap(-0.4, 0.0, 0, 5), 0);
    assert_eq!(snap(4.9, 0.0, 4, 4), 4);
    assert_eq!(snap(0.9, 30.0, 0, 0), 0);
}

/// A tracker fed `speed(ms)` pixels a second every 8 ms for 100 ms.
fn tracked(speed: impl Fn(f64) -> f64) -> (Tracker, Instant) {
    let start = Instant::now();
    let mut tracker = Tracker::default();
    let mut at = 0.0;
    let mut now = start;
    for step in 0..=12u32 {
        let ms = f64::from(step) * 8.0;
        if step > 0 {
            at += speed(ms) * 0.008;
        }
        now = start + Duration::from_millis(u64::from(step) * 8);
        tracker.seen(at, now);
    }
    (tracker, now)
}

#[test]
fn a_steady_finger_is_as_fast_as_it_goes() {
    let (tracker, now) = tracked(|_| 1200.0);
    assert!((tracker.speed(now) - 1200.0).abs() < 1.0);
}

#[test]
fn a_finger_slowing_before_it_lifts_is_as_fast_as_it_goes_at_the_end() {
    let (tracker, now) = tracked(|ms| if ms <= 70.0 { 2000.0 } else { 500.0 });
    let speed = tracker.speed(now);
    assert!(speed < 1000.0, "{speed}");
    let (tracker, now) = tracked(|ms| if ms <= 70.0 { 500.0 } else { 2000.0 });
    let speed = tracker.speed(now);
    assert!(speed > 1500.0, "{speed}");
}

#[test]
fn pausing_still_before_lifting_decays_and_zeroes_speed_for_swipe_home() {
    let (tracker, last) = tracked(|_| 1500.0);
    assert!(tracker.speed(last) >= HOME_FLICK_SPEED);

    // Pausing 40 ms decays speed well below the Home flick threshold.
    let brief_pause = tracker.speed(last + Duration::from_millis(40));
    assert!(
        brief_pause < HOME_FLICK_SPEED,
        "40 ms stillness still looked like a flick: {brief_pause}"
    );

    // Pausing past STILL zeroes speed completely.
    assert_eq!(tracker.speed(last + STILL + Duration::from_millis(10)), 0.0);

    // A gentle drag stays well below the Home flick threshold even without pausing.
    let (gentle, gentle_now) = tracked(|_| 400.0);
    assert!(
        gentle.speed(gentle_now) < HOME_FLICK_SPEED,
        "gentle drag exceeded HOME_FLICK_SPEED: {}",
        gentle.speed(gentle_now)
    );
}

#[test]
fn past_the_ends_the_row_gives_less_and_less() {
    assert!((rubber(1.5, 3) - 1.5).abs() < 1e-9);
    let (near, far) = (rubber(-0.1, 3), rubber(-5.0, 3));
    assert!(near < 0.0 && near > -0.1, "{near}");
    assert!(far < near && far > -RUBBER, "{far}");
    assert!(rubber(3.0 + 5.0, 3) < 3.0 + RUBBER);
    assert!(rubber(3.2, 3) > 3.0);
}
