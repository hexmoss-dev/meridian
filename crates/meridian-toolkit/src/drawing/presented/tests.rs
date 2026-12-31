use super::*;

const REFRESH: Duration = Duration::from_micros(16_667);

#[test]
fn nothing_shown_yet_a_frame_is_drawn_for_when_it_is_drawn() {
    let now = Instant::now();
    assert_eq!(Shown::default().aimed(now), (now, now));
}

#[test]
fn a_frame_is_drawn_for_the_refresh_frames_lately_came_at() {
    let start = Instant::now();
    let mut shown = Shown::default();
    // Drawn 4 ms after a refresh, shown not at the next but the one
    // after, as a compositor that takes frames well before the
    // refresh shows them.
    let drawn = start + Duration::from_millis(4);
    let first = start + REFRESH;
    shown.presented(first, start + REFRESH * 2, REFRESH);
    let now = drawn + REFRESH * 2;
    assert_eq!(
        shown.aimed(now),
        (start + REFRESH * 3, start + REFRESH * 4),
        "the first refresh after, and one more"
    );
    // Shown at the first refresh after, it is drawn for that one.
    shown.presented(start + REFRESH * 3, start + REFRESH * 3, REFRESH);
    assert_eq!(shown.aimed(now).1, start + REFRESH * 3);
}

#[test]
fn a_refresh_that_varies_draws_for_when_it_is_drawn() {
    let start = Instant::now();
    let mut shown = Shown::default();
    shown.presented(start, start + REFRESH, REFRESH);
    shown.presented(start, start + REFRESH, Duration::ZERO);
    let now = start + REFRESH * 3;
    assert_eq!(shown.aimed(now), (now, now));
}

#[test]
fn a_stall_is_not_taken_for_how_frames_are_paced() {
    let start = Instant::now();
    let mut shown = Shown::default();
    shown.presented(start, start + REFRESH * 20, REFRESH);
    let now = start + REFRESH * 20 + Duration::from_millis(1);
    let (first, aimed) = shown.aimed(now);
    assert_eq!(aimed, first + REFRESH * MAX_BEHIND);
}

#[test]
fn a_time_on_a_compositor_clock_is_the_instant_it_names() {
    for clock in [ClockId::Monotonic, ClockId::MonotonicRaw, ClockId::Realtime] {
        let time = rustix::time::clock_gettime(clock);
        let instant = Instant::now();
        let read = instant_of(
            clock,
            u64::try_from(time.tv_sec).unwrap(),
            u32::try_from(time.tv_nsec).unwrap(),
        )
        .unwrap();
        let apart = if read > instant {
            read - instant
        } else {
            instant - read
        };
        assert!(apart < Duration::from_millis(1), "{clock:?}: {apart:?}");
    }
}

#[test]
fn deadline_leaves_compositor_margin_ahead_of_next_refresh() {
    let start = Instant::now();
    assert_eq!(Shown::default().deadline(start), None);

    let refresh_120 = Duration::from_micros(8_333);
    let mut shown = Shown::default();
    shown.presented(start, start + refresh_120, refresh_120);
    let now = start + refresh_120 + Duration::from_millis(1);
    let expected = (start + refresh_120 * 2)
        .checked_sub(MAX_DEADLINE_MARGIN)
        .expect("within refresh");
    assert_eq!(shown.deadline(now), Some(expected));

    let refresh_240 = Duration::from_micros(4_166);
    shown.presented(start, start + refresh_240, refresh_240);
    let now = start + refresh_240 + Duration::from_micros(500);
    let expected_240 = (start + refresh_240 * 2)
        .checked_sub(refresh_240 / 4)
        .expect("within refresh");
    assert_eq!(shown.deadline(now), Some(expected_240));
}
