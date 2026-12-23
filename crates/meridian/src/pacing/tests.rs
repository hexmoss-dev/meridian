use super::*;

const VRR_PERIOD: Duration = Duration::from_nanos(6_944_444);
const FIXED_PERIOD: Duration = Duration::from_micros(8_333);

fn vrr_target(shown: Instant) -> RefreshTarget {
    RefreshTarget {
        shown,
        period: VRR_PERIOD,
        variable: true,
        lead_ahead: Duration::from_micros(2_500),
        lead_least: Duration::from_micros(1_250),
    }
}

fn fixed_target(shown: Instant, lead_ahead: Duration, lead_least: Duration) -> RefreshTarget {
    RefreshTarget {
        shown,
        period: FIXED_PERIOD,
        variable: false,
        lead_ahead,
        lead_least,
    }
}

#[test]
fn vrr_wakes_at_requested_due_time() {
    let now = Instant::now();
    let target = Some(vrr_target(now + Duration::from_micros(6_444)));
    let cap60 = Duration::from_micros(16_170);
    let cap120 = Duration::from_micros(7_830);
    assert_eq!(wake_for(cap60, now, target), Some(now + cap60));
    assert_eq!(wake_for(cap120, now, target), Some(now + cap120));
}

#[test]
fn vrr_releases_once_minimum_period_reaches_due() {
    let now = Instant::now();
    let clock = Duration::from_secs(10);
    let target = Some(vrr_target(now + VRR_PERIOD));
    let due = clock + Duration::from_micros(6_444);
    assert!(is_due(due, clock, now, target));
    assert_eq!(
        wake_for(Duration::from_micros(6_444), now, target),
        Some(now)
    );
}

#[test]
fn fixed_refresh_wakes_at_target_draw_deadline() {
    let now = Instant::now();
    let lead_ahead = Duration::from_micros(4_500);
    let lead_least = Duration::from_micros(2_250);
    let first = now + Duration::from_micros(7_833);
    let target = Some(fixed_target(first, lead_ahead, lead_least));
    let due_left = Duration::from_micros(15_666);
    let second = first + FIXED_PERIOD;
    assert_eq!(
        wake_for(due_left, now, target),
        second.checked_sub(lead_ahead)
    );
}

#[test]
fn fixed_refresh_long_lead_waits_for_target_switch() {
    let now = Instant::now();
    let lead_ahead = Duration::from_millis(12);
    let lead_least = Duration::from_millis(2);
    let first = now + Duration::from_millis(7);
    let target = Some(fixed_target(first, lead_ahead, lead_least));
    let expected_switch = first.checked_sub(lead_least).unwrap() + Duration::from_nanos(1);
    assert_eq!(
        wake_for(Duration::from_millis(14), now, target),
        Some(expected_switch)
    );
}

#[test]
fn fixed_refresh_releases_when_drawn_for_reaches_due() {
    let now = Instant::now();
    let clock = Duration::from_secs(10);
    let second = now + FIXED_PERIOD + Duration::from_micros(2_166);
    let target = Some(fixed_target(
        second,
        Duration::from_micros(10_500),
        Duration::from_micros(5_250),
    ));
    let due = clock + Duration::from_millis(10);
    assert!(is_due(due, clock, now, target));
}

#[test]
fn without_output_clock_wakes_at_exact_due() {
    let now = Instant::now();
    let left = Duration::from_millis(25);
    assert_eq!(wake_for(left, now, None), Some(now + left));
}

#[test]
fn a_time_further_off_than_the_clock_counts_wakes_nothing() {
    let now = Instant::now();
    assert_eq!(wake_for(Duration::MAX, now, None), None);
    assert_eq!(
        wake_for(Duration::MAX, now, Some(vrr_target(now + VRR_PERIOD))),
        None
    );
    assert_eq!(
        wake_for(
            Duration::MAX,
            now,
            Some(fixed_target(
                now + FIXED_PERIOD,
                Duration::from_millis(3),
                Duration::from_millis(1),
            )),
        ),
        None
    );
}

#[test]
fn barrier_release_without_applied_or_unfinished_commit_skips_frame_queue() {
    let empty = TimedRelease {
        wake: None,
        applied: false,
        signalled: true,
    };
    assert!(!empty.queues_frame(false));
    assert!(empty.queues_frame(true));
    let applied = TimedRelease {
        wake: None,
        applied: true,
        signalled: true,
    };
    assert!(applied.queues_frame(false));
}

#[test]
fn clamp_due_bounds_far_future_timestamps_and_skips_past() {
    let now = Duration::from_secs(100);
    assert_eq!(clamp_due(now, now), None);
    assert_eq!(
        clamp_due(now.saturating_sub(Duration::from_millis(1)), now),
        None
    );

    let near = now + Duration::from_millis(50);
    assert_eq!(
        clamp_due(near, now),
        Some((near, Duration::from_millis(50)))
    );

    let far = Duration::MAX;
    assert_eq!(
        clamp_due(far, now),
        Some((now + MAX_TIMED_HORIZON, MAX_TIMED_HORIZON))
    );
}

#[test]
fn accept_timed_caps_per_surface_and_total_and_prunes_dead_entries() {
    let counter = Arc::new(AtomicUsize::new(0));
    let mut entries: Vec<(bool, PendingSlot)> = (0..MAX_TIMED_PER_SURFACE)
        .map(|_| (true, PendingSlot::acquire(&counter)))
        .collect();
    assert_eq!(counter.load(Ordering::Relaxed), MAX_TIMED_PER_SURFACE);
    assert!(!accept_timed(
        &mut entries,
        counter.load(Ordering::Relaxed),
        |&(alive, _)| alive,
        |_| {},
    ));
    assert!(accept_timed(&mut entries, 0, |&(alive, _)| alive, |_| {}));
    entries.pop();
    assert_eq!(counter.load(Ordering::Relaxed), MAX_TIMED_PER_SURFACE - 1);
    assert!(accept_timed(
        &mut entries,
        counter.load(Ordering::Relaxed),
        |&(alive, _)| alive,
        |_| {},
    ));

    let mut full: Vec<bool> = (0..MAX_TIMED_TOTAL).map(|index| index != 0).collect();
    let mut pruned = 0usize;
    assert!(accept_timed(&mut full, 0, |&alive| alive, |_| pruned += 1));
    assert_eq!(pruned, 1);
    assert_eq!(full.len(), MAX_TIMED_TOTAL - 1);

    full.push(true);
    assert!(!accept_timed(&mut full, 0, |&alive| alive, |_| {}));
}
