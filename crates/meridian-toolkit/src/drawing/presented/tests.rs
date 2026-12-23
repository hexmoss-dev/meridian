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
