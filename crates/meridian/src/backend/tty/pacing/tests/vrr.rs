use super::super::*;
use super::{MS, PERIOD};

#[test]
fn a_frame_committed_before_the_blank_is_wanted_by_its_start_and_in_it_at_once() {
    let refreshed = Instant::now();
    let blank = (1080, 1125);
    let start = |refresh: u32| refreshed + PERIOD * refresh + PERIOD * 1080 / 1125;
    let next_shown = shown_at(refreshed + PERIOD / 2, refreshed, PERIOD, false);
    assert_eq!(fence_deadline(next_shown, PERIOD, blank), start(0));
    let in_blank = refreshed + PERIOD * 99 / 100;
    let in_blank_shown = shown_at(in_blank, refreshed, PERIOD, false);
    assert_eq!(fence_deadline(in_blank_shown, PERIOD, blank), start(0));
    assert!(start(0) < in_blank);
    let later = shown_at(
        refreshed + PERIOD * 3 + PERIOD / 4,
        refreshed,
        PERIOD,
        false,
    );
    assert_eq!(fence_deadline(later, PERIOD, blank), start(3));
    // A frame aimed two refreshes ahead targets the blank before its own refresh.
    assert_eq!(
        fence_deadline(refreshed + PERIOD * 2, PERIOD, blank),
        start(1)
    );
}

#[test]
fn a_frame_drawn_right_after_a_refresh_is_shown_at_the_next() {
    let refreshed = Instant::now();
    assert_eq!(
        shown_at(refreshed + MS, refreshed, PERIOD, false),
        refreshed + PERIOD
    );
}

#[test]
fn after_a_rest_a_frame_is_shown_at_the_next_refresh_on_the_grid() {
    let refreshed = Instant::now();
    let now = refreshed + PERIOD * 10 + 3 * MS;
    assert_eq!(
        shown_at(now, refreshed, PERIOD, false),
        refreshed + PERIOD * 11
    );
    assert_eq!(
        shown_at(refreshed + PERIOD * 10, refreshed, PERIOD, false),
        refreshed + PERIOD * 10
    );
}

#[test]
fn callbacks_carry_the_last_refresh_on_the_grid_however_long_ago_one_was_heard() {
    let refreshed = Instant::now();
    let at = |now| callback_time(now, refreshed, PERIOD, false, None);
    assert_eq!(at(refreshed + MS), refreshed);
    assert_eq!(
        at(refreshed + PERIOD * 10 + 3 * MS),
        refreshed + PERIOD * 10
    );
}

#[test]
fn under_vrr_callbacks_carry_the_time_they_are_told_at() {
    let refreshed = Instant::now();
    let now = refreshed + PERIOD * 10 + 3 * MS;
    assert_eq!(callback_time(now, refreshed, PERIOD, true, None), now);
}

#[test]
fn callbacks_told_twice_in_a_refresh_carry_a_later_time_the_second_time() {
    let refreshed = Instant::now();
    let first = callback_time(refreshed + MS, refreshed, PERIOD, false, None);
    let now = refreshed + 2 * MS;
    let second = callback_time(now, refreshed, PERIOD, false, Some(first));
    assert_eq!(second, now);
    let third = callback_time(now, refreshed, PERIOD, true, Some(second));
    assert_eq!(third, now + MS);
}

#[test]
fn a_display_whose_deadline_is_to_come_is_left_to_it_by_another_due_now() {
    let now = Instant::now();
    // A 120 Hz display due now, a 60 Hz one due 6 ms on.
    let dues = [now, now + 6 * MS];
    assert_eq!(left_for_later(&dues, now, MS), [false, true]);
    // Due before the frame's drawing is over, it is drawn with it.
    assert_eq!(left_for_later(&dues, now, 7 * MS), [false, false]);
    // A frame asked for before any deadline draws on every display.
    let none_due = [now + 2 * MS, now + 6 * MS];
    assert_eq!(left_for_later(&none_due, now, MS), [false, false]);
}

#[test]
fn under_vrr_there_is_no_lead() {
    let refreshed = Instant::now();
    let now = refreshed + MS;
    assert_eq!(
        deadline(
            now,
            refreshed,
            None,
            PERIOD,
            Lead {
                ahead: 2 * MS,
                least: 2 * MS / 2
            },
            true,
            false
        ),
        now
    );
    // The loop sleeps until the frame waiting is shown.
    assert!(
        deadline(
            now,
            refreshed,
            None,
            PERIOD,
            Lead {
                ahead: 2 * MS,
                least: MS
            },
            true,
            true
        ) > now
    );
}

#[test]
fn under_vrr_a_frame_that_changed_nothing_waits_a_period() {
    let refreshed = Instant::now();
    let drawn = refreshed + PERIOD * 3;
    let now = drawn + MS;
    let due = deadline(
        now,
        refreshed,
        Some(drawn),
        PERIOD,
        Lead {
            ahead: 2 * MS,
            least: 2 * MS / 2,
        },
        true,
        false,
    );
    assert_eq!(due, drawn + PERIOD);
    let later = drawn + PERIOD * 2;
    let due = deadline(
        later,
        refreshed,
        Some(drawn),
        PERIOD,
        Lead {
            ahead: 2 * MS,
            least: 2 * MS / 2,
        },
        true,
        false,
    );
    assert_eq!(due, later);
}

#[test]
fn under_vrr_a_frame_is_shown_as_soon_as_the_display_may_refresh() {
    let refreshed = Instant::now();
    let now = refreshed + 15 * MS;
    assert_eq!(shown_at(now, refreshed, PERIOD, true), now);
    assert_eq!(
        shown_at(refreshed + 2 * MS, refreshed, PERIOD, true),
        refreshed + PERIOD
    );
}

#[test]
fn vrr_fence_deadline_stays_ahead_of_paced_interval_and_floor() {
    let refreshed = Instant::now();
    let longest = Duration::from_micros(20_833);
    let lead = direct_lead(PERIOD);
    let cap60 = Duration::from_micros(16_667);
    assert_eq!(
        vrr_fence_deadline(refreshed, PERIOD, longest, Some(cap60)),
        (refreshed + cap60).checked_sub(lead.least)
    );
    assert_eq!(
        vrr_fence_deadline(refreshed, PERIOD, longest, None),
        (refreshed + longest).checked_sub(lead.ahead)
    );
    assert_eq!(
        vrr_fence_deadline(refreshed, PERIOD, longest, Some(Duration::from_millis(25))),
        (refreshed + longest).checked_sub(lead.ahead)
    );
}
