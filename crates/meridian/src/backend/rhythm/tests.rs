use super::*;

const MS: Duration = Duration::from_millis(1);
/// 144 Hz.
const PERIOD: Duration = Duration::from_nanos(6_944_444);
/// A display down to 48 Hz.
const LONGEST: Duration = Duration::from_millis(20);

fn paced(start: Instant, interval: Duration) -> Rhythm {
    let mut rhythm = Rhythm::default();
    for frame in 0..=KEPT as u32 {
        rhythm.shown(start + interval * frame, 1);
    }
    rhythm
}

#[test]
fn at_30_frames_the_pointer_refreshes_evenly_between_them() {
    let start = Instant::now();
    let interval = Duration::from_nanos(33_333_333);
    let rhythm = paced(start, interval);
    let last = start + interval * KEPT as u32;
    // Gaps of 8.3 ms; the last pointer refresh ends at 31.9 ms, before
    // the frame at 33.3 ms.
    let gap = interval / 4;
    let held = |now, refreshed| rhythm.pointer_held(now, refreshed, PERIOD, LONGEST);
    assert_eq!(held(last + MS, last), Some(last + gap));
    assert_eq!(held(last + gap, last), None);
    assert_eq!(held(last + gap + 2 * MS, last + gap), Some(last + gap * 2));
    assert_eq!(held(last + gap * 3, last + gap * 2), None);
    assert!(last + gap * 3 + PERIOD <= last + interval);
}

#[test]
fn a_gap_missed_waits_for_the_next() {
    let start = Instant::now();
    let interval = Duration::from_nanos(33_333_333);
    let rhythm = paced(start, interval);
    let last = start + interval * KEPT as u32;
    let gap = interval / 4;
    let held = rhythm.pointer_held(last + gap + 2 * MS, last, PERIOD, LONGEST);
    assert_eq!(held, Some(last + gap * 2));
}

#[test]
fn a_refresh_just_shown_is_not_followed_at_once() {
    let start = Instant::now();
    let interval = Duration::from_nanos(33_333_333);
    let rhythm = paced(start, interval);
    let last = start + interval * KEPT as u32;
    let gap = interval / 4;
    let now = last + gap + Duration::from_micros(500);
    let held = rhythm.pointer_held(now, last + gap, PERIOD, LONGEST);
    assert_eq!(held, Some(last + gap * 2));
}

#[test]
fn after_the_last_gap_the_pointer_waits_for_the_frame() {
    let start = Instant::now();
    let interval = Duration::from_nanos(33_333_333);
    let rhythm = paced(start, interval);
    let last = start + interval * KEPT as u32;
    let refreshed = last + interval / 4 * 3;
    let held = rhythm.pointer_held(refreshed + 2 * MS, refreshed, PERIOD, LONGEST);
    assert_eq!(held, Some(refreshed + LONGEST));
}

#[test]
fn at_60_frames_the_pointer_waits_for_them() {
    let start = Instant::now();
    let interval = Duration::from_nanos(16_666_667);
    let rhythm = paced(start, interval);
    let last = start + interval * KEPT as u32;
    let held = rhythm.pointer_held(last + MS, last, PERIOD, LONGEST);
    assert_eq!(held, Some(last + interval + PERIOD));
}

#[test]
fn a_jittery_60_frames_is_expected_at_its_median() {
    let start = Instant::now();
    let mut rhythm = Rhythm::default();
    let mut at = start;
    rhythm.shown(at, 1);
    for interval in [14_000, 19_000, 17_000, 16_700] {
        at += Duration::from_micros(interval);
        rhythm.shown(at, 1);
    }
    // The shortest, 14 ms, would let the pointer in at 20.9 ms.
    let median = Duration::from_micros(16_700);
    let now = at + Duration::from_micros(21_500);
    let held = rhythm.pointer_held(now, at, PERIOD, LONGEST);
    assert_eq!(held, Some(at + median + PERIOD));
}

#[test]
fn at_100_frames_the_pointer_goes_with_them() {
    let start = Instant::now();
    let interval = 10 * MS;
    let rhythm = paced(start, interval);
    let last = start + interval * KEPT as u32;
    let held = rhythm.pointer_held(last + 2 * MS, last, PERIOD, LONGEST);
    assert_eq!(held, Some(last + LONGEST));
}

#[test]
fn the_shortest_interval_sets_the_gaps() {
    let start = Instant::now();
    let mut rhythm = Rhythm::default();
    for at in [0, 40, 80, 100, 140] {
        rhythm.shown(start + at * MS, 1);
    }
    // The 20 ms interval sets two gaps of 10 ms.
    let last = start + 140 * MS;
    let held = |now, refreshed| rhythm.pointer_held(now, refreshed, PERIOD, LONGEST);
    assert_eq!(held(last + MS, last), Some(last + 10 * MS));
    assert_eq!(held(last + 11 * MS, last + 10 * MS), Some(last + 30 * MS));
}

#[test]
fn a_window_that_stopped_drawing_holds_nothing() {
    let start = Instant::now();
    let interval = 50 * MS;
    let rhythm = paced(start, interval);
    let last = start + interval * KEPT as u32;
    let refreshed = last + interval + 19 * MS;
    let now = last + interval + LONGEST;
    assert_eq!(rhythm.pointer_held(now, refreshed, PERIOD, LONGEST), None);
}

#[test]
fn without_a_pace_yet_the_pointer_waits_for_a_frame_on_its_way() {
    let start = Instant::now();
    let mut rhythm = Rhythm::default();
    rhythm.shown(start, 1);
    rhythm.shown(start + 10 * MS, 1);
    let last = start + 10 * MS;
    let held = |now, refreshed| rhythm.pointer_held(now, refreshed, PERIOD, LONGEST);
    assert_eq!(held(last + MS, last), Some(last + LONGEST));
    // No frame within the longest wait: not drawing.
    assert_eq!(held(last + LONGEST + MS, last + 15 * MS), None);
}

#[test]
fn over_a_window_that_never_drew_nothing_waits() {
    let now = Instant::now();
    let rhythm = Rhythm::default();
    assert_eq!(rhythm.pointer_held(now, now, PERIOD, LONGEST), None);
}

#[test]
fn only_a_window_drawing_30_frames_or_more_is_steady() {
    let start = Instant::now();
    let fast = paced(start, 16 * MS);
    let last = start + 16 * MS * KEPT as u32;
    assert!(fast.steady(last + 50 * MS));
    assert!(!fast.steady(last + STOPPED));
    let slow = paced(start, 40 * MS);
    assert!(!slow.steady(start + 40 * MS * KEPT as u32));
    let mut forgotten = fast;
    forgotten.forget();
    assert!(!forgotten.steady(last));
}

#[test]
fn steady_multiple_matches_fixed_divisor_streams_and_rejects_mixed_intervals() {
    let start = Instant::now();
    let hz120 = Duration::from_nanos(8_333_333);
    let half = paced(start, hz120 * 2);
    assert_eq!(half.steady_multiple(hz120), 2);
    let quarter = paced(start, hz120 * 4);
    assert_eq!(quarter.steady_multiple(hz120), 4);
    assert_eq!(Rhythm::default().steady_multiple(hz120), 1);

    let mut mixed = Rhythm::default();
    let mut at = start;
    mixed.shown(at, 1);
    for gap in [hz120 * 2, hz120 * 3, hz120 * 2, hz120 * 3] {
        at += gap;
        mixed.shown(at, 1);
    }
    assert_eq!(mixed.steady_multiple(hz120), 1);
}

#[test]
fn steady_interval_matches_steady_vrr_rates_and_rejects_jitter() {
    let start = Instant::now();
    let hz144 = Duration::from_nanos(6_944_444);
    let hz90 = Duration::from_nanos(11_111_111);
    assert_eq!(Rhythm::default().steady_interval(hz144), None);
    assert_eq!(paced(start, hz90).steady_interval(hz144), Some(hz90));
    let hz40 = Duration::from_millis(25);
    assert_eq!(paced(start, hz40).steady_interval(hz144), Some(hz40));

    let mut jittery = Rhythm::default();
    let mut at = start;
    jittery.shown(at, 1);
    for us in [10_000, 15_000, 9_500, 15_500] {
        at += Duration::from_micros(us);
        jittery.shown(at, 1);
    }
    assert_eq!(jittery.steady_interval(hz144), None);
}

#[test]
fn exceeds_half_rate_distinguishes_high_rate_streams_from_half_rate_games() {
    let start = Instant::now();
    let hz120 = Duration::from_nanos(8_333_333);
    assert!(!Rhythm::default().exceeds_half_rate(hz120));

    // 60 fps FIFO on 120 Hz stays single-in-flight, even after a 4-vblank stall with 2 commits.
    let mut sixty = paced(start, hz120 * 2);
    assert!(!sixty.exceeds_half_rate(hz120));
    sixty.shown(start + hz120 * (2 * KEPT as u32 + 4), 2);
    assert!(!sixty.exceeds_half_rate(hz120));

    // Superseding MAILBOX stuck at 60 Hz qualifies on the first multi-commit interval.
    let mut mailbox = Rhythm::default();
    mailbox.shown(start, 1);
    mailbox.shown(start + hz120 * 2, 4);
    assert!(mailbox.exceeds_half_rate(hz120));

    // 120 fps FIFO qualifies once full and drops back after two half-rate frames.
    let mut full = paced(start, hz120);
    assert!(full.exceeds_half_rate(hz120));
    let last = start + hz120 * KEPT as u32;
    full.shown(last + hz120 * 2, 1);
    assert!(full.exceeds_half_rate(hz120));
    full.shown(last + hz120 * 4, 1);
    assert!(!full.exceeds_half_rate(hz120));
}

#[test]
fn expected_interval_returns_median_within_longest_vrr_period() {
    let start = Instant::now();
    let longest = Duration::from_micros(20_833);
    let cap60 = paced(start, Duration::from_micros(16_667));
    assert_eq!(
        cap60.expected_interval(longest),
        Some(Duration::from_micros(16_667))
    );
    let cap40 = paced(start, Duration::from_millis(25));
    assert_eq!(cap40.expected_interval(longest), None);
    assert_eq!(Rhythm::default().expected_interval(longest), None);
}
