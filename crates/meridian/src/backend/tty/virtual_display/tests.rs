use super::*;

const PERIOD: Duration = Duration::from_millis(10);

#[test]
fn a_frame_after_a_rest_counts_the_ticks_it_missed() {
    let start = Instant::now();
    let mut clock = Clock {
        refreshed: start,
        sequence: 7,
        told: None,
        pending_shift_ns: 0,
    };
    let (at, sequence) = clock.next_refresh(start + PERIOD * 3 + PERIOD / 2, PERIOD);
    assert_eq!(at, start + PERIOD * 4);
    assert_eq!(sequence, 11);
    assert_eq!(clock.ticked(at, PERIOD), (11, 0));
    assert_eq!(clock.next_refresh(at, PERIOD), (at + PERIOD, 12));
}

#[test]
fn callbacks_carry_the_last_tick_and_never_repeat_one() {
    let start = Instant::now();
    let mut clock = Clock {
        refreshed: start,
        sequence: 0,
        told: None,
        pending_shift_ns: 0,
    };
    let now = start + PERIOD * 2 + PERIOD / 2;
    let first = clock.callback_time(now, PERIOD);
    assert_eq!(first, start + PERIOD * 2);
    assert!(clock.callback_time(now, PERIOD) > first);
}

#[test]
fn steering_while_queued_keeps_the_phase_shift_after_tick() {
    let start = Instant::now();
    let mut clock = Clock {
        refreshed: start,
        sequence: 0,
        told: None,
        pending_shift_ns: 0,
    };
    let mut drawn_for = DrawnFor::default();
    let queued_at = start + PERIOD;
    drawn_for.drawn(queued_at, true);
    let shift_ns = -3_000_000_i32;
    let shift = Duration::from_millis(3);
    assert_eq!(clock.steer(shift_ns, PERIOD, true), 0);
    let (_, applied) = clock.ticked(queued_at, PERIOD);
    assert_eq!(applied, i64::from(shift_ns));
    drawn_for.shift(applied);
    let now = queued_at + Duration::from_micros(100);
    let expected_next = start + (PERIOD * 2).saturating_sub(shift);
    let (next, _) = clock.next_refresh(now, PERIOD);
    assert_eq!(next, expected_next);
    let lead = Lead {
        ahead: Duration::from_millis(3),
        least: Duration::from_millis(1),
    };
    let due = deadline(
        now,
        clock.refreshed,
        drawn_for.refresh(),
        PERIOD,
        lead,
        false,
        false,
    );
    assert_eq!(
        due,
        start
            + (PERIOD * 2)
                .saturating_sub(shift)
                .saturating_sub(lead.ahead)
    );
}

#[test]
fn steering_while_idle_shifts_immediately() {
    let start = Instant::now();
    let mut clock = Clock {
        refreshed: start,
        sequence: 0,
        told: None,
        pending_shift_ns: 0,
    };
    let mut drawn_for = DrawnFor::default();
    drawn_for.drawn(start, true);
    let shift = Duration::from_millis(2);
    let applied = clock.steer(2_000_000, PERIOD, false);
    assert_eq!(applied, 2_000_000);
    drawn_for.shift(applied);
    assert_eq!(clock.refreshed, start + shift);
    assert_eq!(drawn_for.refresh(), Some(start + shift));
}

#[test]
fn steering_clamps_immediate_and_accumulated_queued_shifts_to_one_period() {
    let start = Instant::now();
    let mut clock = Clock {
        refreshed: start,
        sequence: 0,
        told: None,
        pending_shift_ns: 0,
    };
    let period_ns = i64::try_from(PERIOD.as_nanos()).unwrap();
    // Repeated steers while queued must clamp accumulated shift to [-period, +period].
    assert_eq!(clock.steer(7_000_000, PERIOD, true), 0);
    assert_eq!(clock.steer(7_000_000, PERIOD, true), 0);
    let (_, applied) = clock.ticked(start + PERIOD, PERIOD);
    assert_eq!(applied, period_ns);

    // Oversized negative steer while idle clamps to -period.
    let idle_applied = clock.steer(-25_000_000, PERIOD, false);
    assert_eq!(idle_applied, -period_ns);
}
