use super::*;

#[test]
fn encoder_taker_hints_fence_deadline_immediately() {
    let now = Instant::now();
    let at = now + Duration::from_millis(4);
    assert_eq!(memory_fence_deadline(now, at, false), Some(at));
    assert_eq!(memory_fence_deadline(now, now, false), None);
    assert_eq!(memory_fence_deadline(now, at, true), Some(now));
    assert_eq!(memory_fence_deadline(now, now, true), Some(now));
}

#[test]
fn a_period_no_display_has_is_not_steered_to() {
    const PERIOD: Duration = Duration::from_millis(10);
    let now = Instant::now();
    let mut steered = Steered {
        tick: now,
        period: PERIOD,
        drawn: None,
    };
    steered.steer(1, 0);
    assert_eq!(steered.period, PERIOD);
    steered.steer(u32::MAX, i32::MAX);
    assert_eq!(steered.period, PERIOD);
    assert_eq!(steered.tick, now + PERIOD, "moved by a period at most");
    steered.steer(5_000_000, 0);
    assert_eq!(steered.period, Duration::from_millis(5));
}
