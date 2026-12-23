use super::*;
use crate::settings::Animations;

#[test]
fn bar_reveal_carries_release_velocity_and_dismisses_on_upward_flick_or_cancel() {
    let start = Instant::now();
    let mut reveal = BarReveal::new("DP-1".into(), 0.2, start);
    let t1 = start + Duration::from_millis(16);
    reveal.follow(0.5, t1);
    assert!(reveal.velocity > 5.0);
    assert!(reveal.release(Spring::SWIFT, false, t1));
    assert!(reveal.until.is_some());
    let sample = t1 + Duration::from_millis(16);
    let from_rest = Animated::at(0.5)
        .toward(1.0, Spring::SWIFT, t1)
        .value(sample);
    assert!(
        reveal.shown.value(sample) > from_rest + 0.05,
        "release must carry downward pull velocity"
    );

    let mut flicked_up = BarReveal::new("DP-1".into(), 0.8, start);
    flicked_up.follow(0.55, t1);
    assert!(!flicked_up.release(Spring::SWIFT, false, t1));
    assert!(flicked_up.until.is_none());
    assert_eq!(flicked_up.shown.target(), 0.0);

    let mut cancelled = BarReveal::new("DP-1".into(), 0.9, start);
    assert!(!cancelled.release(Spring::SWIFT, true, t1));
    assert!(cancelled.until.is_none());
    assert_eq!(cancelled.shown.target(), 0.0);
}

#[test]
fn bar_reveal_snaps_immediately_under_reduced_motion() {
    let reduced = Animations {
        reduced: true,
        ..Animations::default()
    };
    let spring = reduced.travel(Spring::SWIFT);
    let start = Instant::now();
    let mut reveal = BarReveal::new("DP-1".into(), 0.6, start);
    assert!(reveal.release(spring, false, start));
    assert!(reveal.shown.done(start));
    assert_eq!(reveal.shown.value(start), 1.0);
    reveal.raise(spring, start);
    assert!(reveal.shown.done(start));
    assert_eq!(reveal.shown.value(start), 0.0);
}
