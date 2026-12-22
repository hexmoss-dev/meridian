use super::super::*;
use super::{MS, PERIOD, draws, shown_after, waking};

#[test]
fn drawing_starts_the_lead_ahead_of_the_next_refresh() {
    let refreshed = Instant::now();
    let due = deadline(
        refreshed + MS,
        refreshed,
        None,
        PERIOD,
        Lead {
            ahead: 2 * MS,
            least: 2 * MS / 2,
        },
        false,
        false,
    );
    assert_eq!(due + 2 * MS, refreshed + PERIOD);
}

#[test]
fn after_a_rest_the_deadline_is_on_the_grid() {
    let refreshed = Instant::now();
    let now = refreshed + PERIOD * 10 + MS;
    let due = deadline(
        now,
        refreshed,
        None,
        PERIOD,
        Lead {
            ahead: 2 * MS,
            least: 2 * MS / 2,
        },
        false,
        false,
    );
    assert_eq!(due + 2 * MS, refreshed + PERIOD * 11);
}

#[test]
fn a_deadline_already_passed_draws_now() {
    let refreshed = Instant::now();
    let now = refreshed + 5 * MS;
    assert_eq!(
        deadline(
            now,
            refreshed,
            None,
            PERIOD,
            Lead {
                ahead: 3 * MS,
                least: 3 * MS / 2
            },
            false,
            false
        ),
        now
    );
}

#[test]
fn with_under_half_the_lead_left_the_deadline_is_for_the_refresh_after() {
    let refreshed = Instant::now();
    let now = refreshed + 6 * MS;
    let due = deadline(
        now,
        refreshed,
        None,
        PERIOD,
        Lead {
            ahead: 3 * MS,
            least: 3 * MS / 2,
        },
        false,
        false,
    );
    assert_eq!(due + 3 * MS, refreshed + PERIOD * 2);
}

#[test]
fn with_a_frame_waiting_the_deadline_is_for_the_refresh_after() {
    let refreshed = Instant::now();
    let now = refreshed + MS;
    let due = deadline(
        now,
        refreshed,
        None,
        PERIOD,
        Lead {
            ahead: 2 * MS,
            least: 2 * MS / 2,
        },
        false,
        true,
    );
    assert_eq!(due + 2 * MS, refreshed + PERIOD * 2);
}

#[test]
fn a_refresh_drawn_for_already_is_not_drawn_for_again() {
    let refreshed = Instant::now();
    let drawn = Some(refreshed + PERIOD);
    // Drawn at the deadline, changing nothing, with the lead not over.
    let now = refreshed + 5 * MS;
    let due = deadline(
        now,
        refreshed,
        drawn,
        PERIOD,
        Lead {
            ahead: 2 * MS,
            least: 2 * MS / 2,
        },
        false,
        false,
    );
    assert_eq!(due + 2 * MS, refreshed + PERIOD * 2);
}

#[test]
fn a_frame_needing_more_than_is_left_is_drawn_for_the_refresh_after() {
    let refreshed = Instant::now();
    // Half the lead is left, but the frame needs more.
    let now = refreshed + PERIOD.saturating_sub(4 * MS);
    let due = deadline(
        now,
        refreshed,
        None,
        PERIOD,
        Lead {
            ahead: 6 * MS,
            least: 5 * MS,
        },
        false,
        false,
    );
    assert_eq!(due + 6 * MS, refreshed + PERIOD * 2);
    let due = deadline(
        now,
        refreshed,
        None,
        PERIOD,
        Lead {
            ahead: 6 * MS,
            least: 3 * MS,
        },
        false,
        false,
    );
    assert_eq!(due, now, "what it needs is left");
}

#[test]
fn a_frame_drawing_nothing_is_still_shown_at_a_refresh_just_ahead() {
    let refreshed = Instant::now();
    let now = refreshed + PERIOD.saturating_sub(DIRECT_LEAD + MS / 2);
    let next = refreshed + PERIOD;
    let direct = deadline(
        now,
        refreshed,
        None,
        PERIOD,
        direct_lead(PERIOD),
        false,
        false,
    );
    assert_eq!(
        direct + DIRECT_LEAD,
        next,
        "for the refresh {:?} away",
        next - now
    );
    // Normal wakeup jitter just past `direct` still targets `next`.
    assert_eq!(
        drawn_for(
            direct + Duration::from_micros(200),
            refreshed,
            PERIOD,
            direct_lead(PERIOD),
            false
        ),
        next
    );
    // Drawn, with the GPU to wake, it is for the refresh after.
    let drawn = deadline(
        now,
        refreshed,
        None,
        PERIOD,
        lead(Some(MS), 5 * MS, PERIOD),
        false,
        false,
    );
    assert_eq!(drawn + lead(Some(MS), 5 * MS, PERIOD).ahead, next + PERIOD);
}

#[test]
fn a_gpu_waking_up_takes_its_wait_from_the_lead_whole() {
    let sixty = Duration::from_micros(16_667);
    let warm = lead(Some(2 * MS), Duration::ZERO, sixty);
    assert_eq!((warm.ahead, warm.least), (5 * MS, 5 * MS / 2));
    let waking = lead(Some(2 * MS), 4 * MS, sixty);
    assert_eq!(waking.ahead, 9 * MS);
    assert_eq!(waking.least, 5 * MS / 2 + 4 * MS);
    let after_a_rest = lead(None, 4 * MS, sixty);
    assert_eq!(after_a_rest.ahead, sixty.saturating_sub(FLIP_HEARD));
}

#[test]
fn a_frame_waiting_for_the_gpu_longer_than_a_period_leaves_is_drawn_for_the_refresh_after() {
    let period = Duration::from_micros(8_333);
    let most = period.saturating_sub(FLIP_HEARD);
    let waking = lead(Some(4 * MS), 6 * MS, period);
    assert_eq!(waking.ahead, most + 6 * MS);
    assert!(waking.least > period, "{waking:?}");
    let refreshed = Instant::now();
    let due = deadline(
        refreshed + MS,
        refreshed,
        None,
        period,
        waking,
        false,
        false,
    );
    assert_eq!(due + waking.ahead, refreshed + period * 2);
    // Never further than a period more than the most.
    assert_eq!(lead(Some(4 * MS), 20 * MS, period).ahead, period + most);
    // After a rest the draw is given its whole margin with the wait;
    // in a row it is kept within the most.
    assert_eq!(rested_lead(6 * MS, 4 * MS, period).ahead, 15 * MS);
    assert_eq!(rested_lead(6 * MS, 5 * MS, period).ahead, period + most);
    assert_eq!(rested_lead(2 * MS, 2 * MS, period).ahead, 7 * MS);
    assert_eq!(lead(Some(6 * MS), 4 * MS, period).ahead, most + 4 * MS);
    // Started at its deadline, it is drawn for the refresh it was due for.
    assert_eq!(
        drawn_for(due, refreshed, period, waking, false),
        refreshed + period * 2
    );
    // Even a clamped rested lead keeps enough room below `ahead` that
    // slight wakeup jitter does not push it three refreshes out.
    let clamped = rested_lead(20 * MS, MS, period);
    let due_clamped = deadline(
        refreshed + MS,
        refreshed,
        None,
        period,
        clamped,
        false,
        false,
    );
    assert_eq!(
        drawn_for(
            due_clamped + Duration::from_micros(200),
            refreshed,
            period,
            clamped,
            false
        ),
        refreshed + period * 2
    );
    // Behind a frame queued, it starts once that one is shown.
    let behind = waking.behind_one(period);
    assert_eq!((behind.ahead, behind.least), (most, most));
    let due = deadline(refreshed + MS, refreshed, None, period, behind, false, true);
    assert!(due > refreshed + MS, "no deadline passed already: {due:?}");
}

#[test]
fn frames_fitting_in_the_most_lead_are_not_drawn_ahead() {
    let ninety = Duration::from_micros(11_111);
    let now = Instant::now();
    let unknown = Wake::default();
    assert_eq!(
        ahead_lead(Draws::default(), &unknown, Duration::ZERO, ninety, now),
        None
    );
    assert_eq!(
        ahead_lead(draws(8, 8), &unknown, Duration::ZERO, ninety, now),
        None
    );
    // The wait for the GPU to wake that frames one at a time get, after
    // the 3 ms the period leaves them, counts too.
    let (waking, at) = waking(3 * MS, MS);
    assert!(ahead_lead(draws(8, 8), &waking, Duration::ZERO, ninety, at).is_some());
    // One long frame now and then is not enough.
    assert_eq!(
        ahead_lead(draws(20, 6), &unknown, Duration::ZERO, ninety, now),
        None
    );
}

#[test]
fn frames_go_ahead_or_not_alike_with_a_frame_on_the_gpu_or_none() {
    let ninety = Duration::from_micros(11_111);
    let (mut wake, at) = waking(3 * MS, MS);
    let now = at + 3 * MS;
    let rested = wake.expected(now);
    let ahead_rested = ahead_lead(draws(8, 8), &wake, rested, ninety, now);
    let fits_rested = ahead_lead(draws(7, 7), &wake, rested, ninety, now);
    wake.handed();
    let busy = wake.expected(now);
    assert!(busy < rested);
    assert!(ahead_rested.is_some());
    assert!(ahead_lead(draws(8, 8), &wake, busy, ninety, now).is_some());
    assert_eq!(fits_rested, None);
    assert_eq!(ahead_lead(draws(7, 7), &wake, busy, ninety, now), None);
}

#[test]
fn frames_longer_than_one_lead_gives_are_drawn_ahead_by_the_longest() {
    let ninety = Duration::from_micros(11_111);
    let now = Instant::now();
    let unknown = Wake::default();
    let ahead = ahead_lead(draws(12, 9), &unknown, Duration::ZERO, ninety, now).unwrap();
    assert_eq!(ahead.ahead, 20 * MS);
    assert_eq!(ahead.least, 10 * MS);
    // At most a period more than one frame at a time has.
    let longest = ahead_lead(draws(20, 9), &unknown, Duration::ZERO, ninety, now).unwrap();
    assert_eq!(longest.ahead, ninety + ninety.saturating_sub(FLIP_HEARD));
}

#[test]
fn the_lead_is_a_draw_and_a_half_and_a_margin_within_bounds() {
    let sixty = Duration::from_micros(16_667);
    assert_eq!(
        lead(Some(Duration::ZERO), Duration::ZERO, sixty).ahead,
        MIN_LEAD
    );
    assert_eq!(lead(Some(2 * MS), Duration::ZERO, sixty).ahead, 5 * MS);
    assert_eq!(
        lead(Some(10 * MS), Duration::ZERO, sixty).ahead,
        sixty.saturating_sub(FLIP_HEARD)
    );
    // At 144 Hz a frame drawn under load, the GPU's part with it, still
    // fits.
    assert_eq!(lead(Some(2 * MS), Duration::ZERO, PERIOD).ahead, 5 * MS);
    assert_eq!(
        lead(Some(4 * MS), Duration::ZERO, PERIOD).ahead,
        PERIOD.saturating_sub(FLIP_HEARD)
    );
    // Above 250 Hz three quarters of a period is less than the least
    // lead, and more than all but the time a flip is heard in.
    let fast = Duration::from_micros(2_778);
    assert_eq!(
        lead(Some(Duration::ZERO), Duration::ZERO, fast).ahead,
        fast * 3 / 4
    );
    // After a rest the most.
    assert_eq!(
        lead(None, Duration::ZERO, sixty).ahead,
        sixty.saturating_sub(FLIP_HEARD)
    );
}

#[test]
fn after_a_rest_the_gpu_is_expected_to_wait_as_it_did_after_one_before() {
    let mut wake = Wake::default();
    let mut at = Instant::now();
    shown_after(&mut wake, &mut at, MS, 2 * MS);
    for _ in 0..20 {
        shown_after(&mut wake, &mut at, MS, 2 * MS);
    }
    shown_after(&mut wake, &mut at, 300 * MS, 7 * MS);
    for _ in 0..100 {
        shown_after(&mut wake, &mut at, MS, 2 * MS);
    }
    assert_eq!(
        wake.expected(at + MS),
        MS,
        "busy, it waits what it did busy"
    );
    assert_eq!(
        wake.expected(at + 300 * MS),
        6 * MS,
        "the wait after the last rest as long, not forgotten among frames in a row"
    );
    assert_eq!(
        wake.expected(at + 2000 * MS),
        6 * MS,
        "longer rests are counted with the longest"
    );
}

#[test]
fn with_a_frame_still_on_the_gpu_it_is_not_resting() {
    let mut wake = Wake::default();
    let mut at = Instant::now();
    shown_after(&mut wake, &mut at, MS, 2 * MS);
    shown_after(&mut wake, &mut at, MS, 2 * MS);
    shown_after(&mut wake, &mut at, 300 * MS, 7 * MS);
    wake.handed();
    assert_eq!(wake.expected(at + 300 * MS), MS);
}

#[test]
fn a_frame_handed_over_behind_one_waking_up_does_not_learn_its_wait() {
    let mut wake = Wake::default();
    let mut at = Instant::now();
    shown_after(&mut wake, &mut at, MS, 2 * MS);
    // Handed over 300 ms after the last, this one waits 6 ms, and the
    // next is handed over 2 ms into it.
    let woken = at + 300 * MS;
    wake.shown(100, woken, woken + 7 * MS, false);
    wake.gpu_took(100, MS);
    wake.shown(101, woken + 2 * MS, woken + 9 * MS, false);
    wake.gpu_took(101, MS);
    wake.handed();
    assert_eq!(wake.expected(woken + 9 * MS), MS);
}

#[test]
fn a_frame_that_waited_for_clients_buffers_does_not_learn_its_wait() {
    let mut wake = Wake::default();
    let mut at = Instant::now();
    shown_after(&mut wake, &mut at, MS, 2 * MS);
    shown_after(&mut wake, &mut at, MS, 2 * MS);
    at += MS;
    wake.shown(200, at, at + 9 * MS, true);
    wake.gpu_took(200, MS);
    at += 9 * MS;
    assert_eq!(wake.expected(at + MS), MS);
}

#[test]
fn unrelated_gpu_runs_and_early_timestamps_do_not_poison_wait() {
    let mut wake = Wake::default();
    let mut at = Instant::now();
    shown_after(&mut wake, &mut at, MS, 2 * MS);
    shown_after(&mut wake, &mut at, MS, 2 * MS);
    // An unrelated short offscreen pass arrives right after a heavy
    // frame flips, while the real frame's GPU time arrived earlier.
    at += MS;
    wake.gpu_took(501, 6 * MS);
    wake.shown(501, at, at + 7 * MS, false);
    wake.gpu_took(500, Duration::from_micros(200));
    at += 7 * MS;
    assert_eq!(wake.expected(at + MS), MS);
}

#[test]
fn a_gpu_resting_into_a_wait_is_kept_from_it() {
    let mut wake = Wake::default();
    let mut at = Instant::now();
    assert!(!wake.rests_too_long_by(at), "nothing learned");
    shown_after(&mut wake, &mut at, MS, 2 * MS);
    shown_after(&mut wake, &mut at, MS, 2 * MS);
    shown_after(&mut wake, &mut at, 100 * MS, 6 * MS);
    shown_after(&mut wake, &mut at, MS, 2 * MS);
    assert!(
        !wake.rests_too_long_by(at + 40 * MS),
        "a rest that did not cost a wait"
    );
    assert!(wake.rests_too_long_by(at + 70 * MS));
    wake.kept_awake(at + 60 * MS);
    assert!(!wake.rests_too_long_by(at + 70 * MS));
    assert_eq!(wake.expected(at + 70 * MS), MS);
    wake.handed();
    assert!(
        !wake.rests_too_long_by(at + 200 * MS),
        "a frame on the GPU keeps it up"
    );
}

#[test]
fn ring_contention_triggers_ahead_lead_and_recovers_after_kept_fast_frames() {
    let period = Duration::from_micros(8_333);
    let draws = Draws {
        longest: Some(Duration::from_micros(1_200)),
        recent: Some(Duration::from_micros(1_200)),
        mostly: Some(MS),
        run: Some(MS),
        before: None,
        drawing: Some(Duration::from_micros(500)),
    };
    let mut wake = Wake::default();
    let mut at = Instant::now();
    shown_after(&mut wake, &mut at, 6 * MS, 2 * MS);
    shown_after(&mut wake, &mut at, 6 * MS, 2 * MS);
    assert_eq!(
        ahead_lead(
            draws,
            &wake,
            wake.expected(at + 6 * MS),
            period,
            at + 6 * MS
        ),
        None
    );

    shown_after(&mut wake, &mut at, 6 * MS, 10 * MS);
    let contended = ahead_lead(
        draws,
        &wake,
        wake.expected(at + 6 * MS),
        period,
        at + 6 * MS,
    )
    .expect("contended ring wait exceeds one refresh");
    assert!(contended.ahead > period, "{contended:?}");
    assert!(contended.least < contended.ahead, "{contended:?}");

    for _ in 0..KEPT {
        shown_after(&mut wake, &mut at, 6 * MS, 2 * MS);
    }
    assert_eq!(
        ahead_lead(
            draws,
            &wake,
            wake.expected(at + 6 * MS),
            period,
            at + 6 * MS
        ),
        None
    );
}

#[test]
fn frames_in_a_row_drawn_two_refreshes_on_are_not_first_after_a_rest() {
    let period = Duration::from_micros(8_333);
    let mut wake = Wake::default();
    let mut at = Instant::now();
    shown_after(&mut wake, &mut at, 300 * MS, 3 * MS);
    let after = rested_lead(16 * MS, Duration::ZERO, period);
    assert!(after.ahead > period, "{after:?}");
    // Started at once, done 3 ms in, the next asked for once it shows.
    let next = at + after.ahead.saturating_sub(3 * MS);
    assert!(!after_a_rest(&wake, next, period));
    assert!(!after_a_rest(&wake, at + period * 2, period));
    assert!(after_a_rest(&wake, at + REST_THRESHOLD, period));
}

#[test]
fn the_gpu_has_rested_once_a_whole_period_passed_with_nothing_on_it() {
    let mut wake = Wake::default();
    let mut at = Instant::now();
    assert!(!wake.rested(at + PERIOD * 10, PERIOD), "nothing drawn yet");
    shown_after(&mut wake, &mut at, MS, 2 * MS);
    assert!(!wake.rested(at + PERIOD / 2, PERIOD));
    assert!(wake.rested(at + PERIOD, PERIOD));
    wake.handed();
    assert!(!wake.rested(at + PERIOD * 10, PERIOD), "busy");
}

#[test]
fn a_rest_not_seen_yet_is_expected_to_wait_as_the_nearest_shorter_one() {
    let mut wake = Wake::default();
    let mut at = Instant::now();
    assert_eq!(wake.expected(at), Duration::ZERO, "nothing shown yet");
    // The first frame shown has no rest before it to be learned from.
    shown_after(&mut wake, &mut at, MS, 2 * MS);
    shown_after(&mut wake, &mut at, MS, 2 * MS);
    shown_after(&mut wake, &mut at, 20 * MS, 3 * MS);
    assert_eq!(wake.expected(at + 100 * MS), 2 * MS);
    assert_eq!(wake.expected(at + 4 * MS), MS);
}

#[test]
fn cursor_only_direct_lead_requires_visible_unblocked_cursor() {
    // Direct scanout always gets direct_lead regardless of cursor state.
    assert!(uses_direct_lead(LastFlip::DirectScanout, false));
    // Sustained pointer hover over a static scene gets direct_lead.
    assert!(uses_direct_lead(LastFlip::CursorOnly { shown: true }, true));
    // Touch-down cursor hide leaves cursor_shown == false: next frame
    // (touch scroll) must not inherit direct_lead.
    assert!(!uses_direct_lead(
        LastFlip::CursorOnly { shown: false },
        false
    ));
    assert!(!uses_direct_lead(
        LastFlip::CursorOnly { shown: false },
        true
    ));
    // Hover followed by drag start, button press, or shell/canvas animation
    // has cursor_only_expected == false: must use normal GPU lead.
    assert!(!uses_direct_lead(
        LastFlip::CursorOnly { shown: true },
        false
    ));
    // After a GPU-drawn frame, never direct_lead unless direct scanout.
    assert!(!uses_direct_lead(LastFlip::Drawn, true));
}

#[test]
fn wake_tracks_concurrent_in_flight_frames_and_expires_stale_samples() {
    let mut wake = Wake::default();
    let mut at = Instant::now();
    shown_after(&mut wake, &mut at, MS, 2 * MS);
    shown_after(&mut wake, &mut at, 4 * MS, 6 * MS);
    shown_after(&mut wake, &mut at, 300 * MS, 8 * MS);

    // Two overlapping GPU frames: finishing the first must keep GPU busy.
    wake.handed();
    wake.handed();
    wake.shown(900, at + MS, at + 2 * MS, false);
    assert!(
        !wake.rested(at + 100 * MS, PERIOD),
        "second frame is still in flight"
    );
    wake.shown(901, at + 2 * MS, at + 3 * MS, false);
    assert!(wake.rested(at + 100 * MS, PERIOD));

    // Short-rest spike expires after 30 s while cold-wake sample persists until 300 s.
    let base = at + 3 * MS;
    assert_eq!(wake.expected(base + 4 * MS), 5 * MS);
    assert_eq!(wake.expected(base + Duration::from_secs(31)), 7 * MS);
    // After 31 s, a fresh short rest (4 ms) must not inherit the expired 5 ms spike.
    wake.kept_awake(base + Duration::from_secs(31));
    assert_eq!(
        wake.expected(base + Duration::from_secs(31) + 4 * MS),
        Duration::ZERO
    );
    assert_eq!(
        wake.expected(base + Duration::from_secs(60) + 300 * MS),
        7 * MS
    );
    wake.kept_awake(base + Duration::from_secs(301));
    assert_eq!(
        wake.expected(base + Duration::from_secs(301) + 300 * MS),
        Duration::ZERO
    );
}
