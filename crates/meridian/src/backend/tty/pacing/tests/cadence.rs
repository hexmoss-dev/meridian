use super::super::*;
use super::{MS, PERIOD, shown_after};

#[test]
fn a_refresh_on_the_grid_counts_on_from_the_last_sequence() {
    let refreshed = Instant::now();
    assert_eq!(sequence_at(700, refreshed, refreshed + PERIOD, PERIOD), 701);
    let at = shown_at(refreshed + PERIOD * 9 + MS, refreshed, PERIOD, false);
    assert_eq!(sequence_at(700, refreshed, at, PERIOD), 710);
    // Under VRR the refresh comes whenever the frame is ready.
    let late = refreshed + PERIOD * 3 / 2;
    assert_eq!(sequence_at(700, refreshed, late, PERIOD), 702);
    assert_eq!(sequence_at(700, refreshed, refreshed + MS, PERIOD), 701);
}

#[test]
fn motion_kept_up_is_expected_at_the_refresh_after_the_last_flip() {
    let flipped = Instant::now();
    let asked = Some(flipped + PERIOD * 9 / 10);
    // Drawn for the refresh after, with too little left for the next.
    let aimed = Some(flipped + PERIOD * 2);
    assert_eq!(
        hitch(
            flipped + PERIOD * 2,
            Some(flipped),
            asked,
            aimed,
            PERIOD,
            PERIOD
        ),
        Some((PERIOD, 1))
    );
    assert_eq!(
        hitch(
            flipped + PERIOD * 3,
            Some(flipped),
            asked,
            aimed,
            PERIOD,
            PERIOD
        ),
        Some((PERIOD * 2, 2))
    );
    assert_eq!(
        hitch(
            flipped + PERIOD,
            Some(flipped),
            asked,
            Some(flipped + PERIOD),
            PERIOD,
            PERIOD
        ),
        None
    );
}

#[test]
fn steady_multi_vblank_cadence_ignores_idle_refreshes_and_counts_drops() {
    let flipped = Instant::now();
    let cadence = PERIOD * 2;
    let asked_before_first = Some(flipped + PERIOD * 9 / 10);
    let target = flipped + cadence;
    assert_eq!(
        hitch(
            target,
            Some(flipped),
            asked_before_first,
            Some(target),
            PERIOD,
            cadence
        ),
        None
    );
    // A late commit missing the second refresh still counts as skipped.
    let late_ask = (flipped + cadence).checked_sub(MS);
    assert_eq!(
        hitch(
            flipped + PERIOD * 3,
            Some(flipped),
            late_ask,
            Some(flipped + PERIOD * 3),
            PERIOD,
            cadence
        ),
        Some((PERIOD, 1))
    );
    // A frame aimed earlier than the steady cadence still reports lateness.
    assert_eq!(
        hitch(
            target,
            Some(flipped),
            asked_before_first,
            Some(flipped + PERIOD),
            PERIOD,
            cadence
        ),
        Some((PERIOD, 1))
    );
}

#[test]
fn a_frame_asked_for_after_a_rest_is_expected_at_the_refresh_it_was_drawn_for() {
    let flipped = Instant::now();
    let asked = Some(flipped + PERIOD * 99 / 10);
    let aimed = flipped + PERIOD * 11;
    assert_eq!(
        hitch(aimed, Some(flipped), asked, Some(aimed), PERIOD, PERIOD),
        None
    );
    assert_eq!(
        hitch(
            aimed + PERIOD,
            Some(flipped),
            asked,
            Some(aimed),
            PERIOD,
            PERIOD
        ),
        Some((PERIOD, 1))
    );
    // Under VRR a frame after a rest has no refresh to be late for.
    assert_eq!(
        hitch(aimed + PERIOD, Some(flipped), asked, None, PERIOD, PERIOD),
        None
    );
}

#[test]
fn a_flip_off_the_grid_by_less_than_half_a_period_is_no_hitch() {
    let flipped = Instant::now();
    let asked = Some(flipped + MS);
    let shown = flipped + PERIOD + PERIOD / 3;
    assert_eq!(
        hitch(shown, Some(flipped), asked, None, PERIOD, PERIOD),
        None
    );
}

#[test]
fn a_frame_that_changed_nothing_gives_way_once_to_an_update_let_through() {
    let refreshed = Instant::now();
    let lead = Lead {
        ahead: 4 * MS,
        least: 2 * MS,
    };
    let refresh = refreshed + PERIOD;
    let mut drawn = DrawnFor::default();
    drawn.drawn(refresh, false);
    // The update's buffer was ready just after the frame started, with
    // more than the least left.
    let ready = refreshed + 4 * MS;
    let due = |drawn: &DrawnFor| {
        deadline(
            ready,
            refreshed,
            drawn.refresh(),
            PERIOD,
            lead,
            false,
            false,
        )
    };
    assert_eq!(due(&drawn) + lead.ahead, refresh + PERIOD);
    drawn.let_through();
    assert_eq!(due(&drawn), ready, "drawn for the refresh it nearly missed");
    drawn.drawn(refresh, false);
    drawn.let_through();
    assert_eq!(drawn.refresh(), Some(refresh), "given way only once");
    drawn.drawn(refresh + PERIOD, false);
    drawn.let_through();
    assert_eq!(drawn.refresh(), None, "once for each refresh");
}

#[test]
fn a_frame_that_changed_something_keeps_its_refresh() {
    let refresh = Instant::now();
    let mut drawn = DrawnFor::default();
    drawn.drawn(refresh, true);
    drawn.let_through();
    assert_eq!(drawn.refresh(), Some(refresh));
}

#[test]
fn early_flip_reclaims_over_aimed_refresh_for_next_deadline() {
    let start = Instant::now();
    let period = Duration::from_micros(8_333);
    let first = start + period;
    let second = start + period * 2;
    let mut drawn = DrawnFor::default();
    // Rested lead > period aimed two refreshes ahead, but the frame
    // finished in time to flip on `first`.
    drawn.drawn(second, true);
    drawn.shown(first, period);
    let now = first + Duration::from_micros(200);
    let due = deadline(
        now,
        first,
        drawn.refresh(),
        period,
        Lead {
            ahead: 4 * MS,
            least: 2 * MS,
        },
        false,
        false,
    );
    assert_eq!(due + 4 * MS, second);
}

#[test]
fn a_refresh_is_placed_where_the_flips_before_it_put_it_on_average() {
    let start = Instant::now();
    let mut grid = Grid::default();
    let off = [-300, 300, -100, 100, -250, 250, 0, -50, 50];
    let mut placed = start;
    // Every other refresh flips, as while something moves at half rate.
    for (refresh, &off) in (0_u32..128).step_by(2).zip(off.iter().cycle()) {
        placed = grid.place(shifted(start + PERIOD * refresh, off * 1000), PERIOD);
    }
    let truth = start + PERIOD * 126;
    assert!(
        apart(placed, truth).abs() < 30_000,
        "{:?}",
        apart(placed, truth)
    );
}

#[test]
fn after_a_rest_longer_than_the_grid_reaches_a_refresh_is_where_its_flip_says() {
    let start = Instant::now();
    let mut grid = Grid::default();
    for refresh in 0..10 {
        grid.place(start + PERIOD * refresh, PERIOD);
    }
    let later = start + PERIOD * 500 + MS / 2;
    assert_eq!(grid.place(later, PERIOD), later);
    let sooner = start + PERIOD * 5;
    assert_eq!(
        Grid::default().place(sooner, PERIOD),
        sooner,
        "nothing heard before"
    );
}

#[test]
fn a_grid_starts_over_at_another_period() {
    let start = Instant::now();
    let mut grid = Grid::default();
    grid.place(start, PERIOD);
    let at = start + 3 * MS;
    assert_eq!(grid.place(at, PERIOD / 2), at);
}

#[test]
fn grid_period_remains_stable_once_locked_within_deadband() {
    let start = Instant::now();
    let nominal = Duration::from_nanos(8_333_333);
    let actual = Duration::from_nanos(8_333_038);
    let jitter_us = [-280_i128, 310, -140, 220, -90, 175, -240, 110, 45];
    let mut grid = Grid::default();
    let mut changes_after_lock = 0_u32;
    let mut prev = nominal;
    for (refresh, &off) in (0_u32..1000).zip(jitter_us.iter().cycle()) {
        let at = shifted(start + actual * refresh, off * 1000);
        grid.place(at, nominal);
        let cur = grid.period(nominal);
        if refresh > 400 && cur != prev {
            changes_after_lock += 1;
        }
        prev = cur;
    }
    assert!(
        changes_after_lock <= 2,
        "period jiggled {changes_after_lock} times after lock"
    );
}

#[test]
fn grid_calibrates_actual_panel_period_under_timestamp_jitter() {
    let start = Instant::now();
    let nominal = Duration::from_nanos(8_333_333);
    let actual = Duration::from_nanos(8_333_038);
    let jitter_us = [-280_i128, 310, -140, 220, -90, 175, -240, 110, 45];
    let mut grid = Grid::default();
    let mut placed = start;
    for (refresh, &off) in (0_u32..600).zip(jitter_us.iter().cycle()) {
        let at = shifted(start + actual * refresh, off * 1000);
        placed = grid.place(at, nominal);
    }
    let calibrated = grid.period(nominal);
    let drift_60s = apart(
        shown_at(
            shifted(start + actual * 7800, -1_000_000),
            placed,
            calibrated,
            false,
        ),
        start + actual * 7800,
    );
    assert!(
        drift_60s.abs() < 350_000,
        "60s drift too large: {drift_60s} ns (calibrated={calibrated:?})"
    );
    grid.forget();
    assert_eq!(grid.period(nominal), nominal);
}

#[test]
fn after_a_rest_ignores_steady_60hz_and_30hz_cadences_on_high_refresh_panels() {
    let period_144 = PERIOD;
    let period_120 = Duration::from_micros(8_333);
    let mut wake = Wake::default();
    let mut at = Instant::now();
    shown_after(&mut wake, &mut at, MS, 2 * MS);
    assert!(!after_a_rest(
        &wake,
        at + Duration::from_micros(16_667),
        period_144
    ));
    assert!(!after_a_rest(
        &wake,
        at + Duration::from_micros(33_333),
        period_120
    ));
    assert!(after_a_rest(&wake, at + 50 * MS, period_120));
}

#[test]
fn vrr_noop_drawn_for_defers_until_let_through_clears_it() {
    let prev_shown = Instant::now();
    let now = prev_shown + 4 * MS;
    let lead = Lead {
        ahead: 2 * MS,
        least: MS,
    };
    let mut drawn = DrawnFor::default();
    drawn.drawn(prev_shown + PERIOD, false);

    assert_eq!(
        deadline(now, prev_shown, drawn.refresh(), PERIOD, lead, true, false),
        prev_shown + PERIOD * 2,
        "un-cleared no-op DrawnFor defers VRR frame by an extra full period"
    );

    drawn.let_through();
    assert_eq!(
        deadline(now, prev_shown, drawn.refresh(), PERIOD, lead, true, false),
        now,
        "clearing no-op DrawnFor via let_through restores immediate VRR deadline"
    );
}
