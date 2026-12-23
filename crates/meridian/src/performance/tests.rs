use super::*;

const MS: Duration = Duration::from_millis(1);

fn session() -> Session {
    Session {
        renderer: "Vulkan\nA GPU".to_owned(),
        up: Duration::from_secs(3725),
        windows: 3,
        clients: 7,
    }
}

#[test]
fn the_session_follows_the_numbers() {
    let start = Instant::now();
    let performance = Performance::default();
    let text = describe(&performance.summary(start), &session());
    assert!(
        text.ends_with("\n\nup    1:02:05\nwindows   3\nclients   7\nVulkan\nA GPU"),
        "{text}"
    );
}

#[test]
fn frames_that_change_nothing_do_not_count() {
    let start = Instant::now();
    let mut performance = Performance::default();
    for index in 0..10 {
        let at = start + 10 * index * MS;
        performance.drawn(at, at + 2 * MS, index % 2 == 0, None);
    }
    let summary = performance.summary(start + 100 * MS);
    assert_eq!(summary.frames, 5);
    assert_eq!(summary.apart, (20 * MS, 20 * MS));
    assert_eq!(summary.drawing, (2 * MS, 2 * MS));
    assert_eq!(summary.input, None);
}

#[test]
fn input_counts_until_the_display_shows_the_frame_answering_it() {
    let start = Instant::now();
    let mut performance = Performance::default();
    performance.input_seen(start);
    performance.input_seen(start + 3 * MS);
    performance.drawn(start + 5 * MS, start + 6 * MS, false, None);
    performance.drawn(start + 10 * MS, start + 12 * MS, true, None);
    performance.shown(start + 12 * MS, start + 20 * MS, false, None);
    performance.input_seen(start + 30 * MS);
    performance.drawn(start + 34 * MS, start + 36 * MS, true, None);
    let summary = performance.summary(start + 40 * MS);
    assert_eq!(summary.input, Some((13 * MS, 20 * MS)));
}

#[test]
fn input_counts_until_its_frame_is_shown_with_the_next_drawn_already() {
    let start = Instant::now();
    let mut performance = Performance::default();
    performance.input_seen(start);
    performance.drawn(start + MS, start + 8 * MS, true, None);
    performance.drawn(start + 9 * MS, start + 16 * MS, true, None);
    performance.shown(start + 8 * MS, start + 18 * MS, false, None);
    let summary = performance.summary(start + 20 * MS);
    assert_eq!(summary.input, Some((18 * MS, 18 * MS)));
}

#[test]
fn input_nothing_answers_soon_is_let_go() {
    let start = Instant::now();
    let mut performance = Performance::default();
    performance.input_seen(start);
    performance.drawn(start + 250 * MS, start + 251 * MS, true, None);
    assert_eq!(performance.summary(start + 260 * MS).input, None);
}

#[test]
fn only_the_last_second_counts() {
    let start = Instant::now();
    let mut performance = Performance::default();
    performance.drawn(start, start + MS, true, None);
    performance.drawn(start + 1500 * MS, start + 1501 * MS, true, None);
    assert_eq!(performance.summary(start + 1600 * MS).frames, 1);
}

#[test]
fn flips_count_where_the_display_says_when_it_showed() {
    let start = Instant::now();
    let mut performance = Performance::default();
    for (index, shown) in [(0, 7), (1, 21), (2, 28)] {
        let at = start + 7 * index * MS;
        performance.drawn(at, at + MS, true, None);
        let hitch = (shown == 21).then_some((7 * MS, 1));
        performance.shown(at + MS, start + shown * MS, shown == 21, hitch);
    }
    performance.drawn(start + 30 * MS, start + 31 * MS, true, None);
    let summary = performance.summary(start + 40 * MS);
    assert_eq!(
        summary.flips,
        Some((Duration::from_micros(10_500), 14 * MS))
    );
    assert_eq!(summary.late, 1);
    assert_eq!((summary.hitch, summary.skipped), (7 * MS, 1));
    let text = describe(&summary, &session());
    assert!(text.contains("shown  10.5 ms  max  14.0"), "{text}");
    assert!(text.contains("late      1"), "{text}");
    assert!(text.contains("hitch   7.0 ms/s  skipped 1"), "{text}");
}

#[test]
fn gpu_time_pairs_with_the_frame_that_submitted_its_ticket() {
    let start = Instant::now();
    let mut performance = Performance::default();
    performance.drawn(start, start + MS, false, None);
    performance.drawn(start + 10 * MS, start + 11 * MS, true, Some(2));
    performance.gpu_run(1, 2 * MS);
    performance.gpu_run(2, MS);
    performance.drawn(start + 20 * MS, start + 21 * MS, true, Some(3));
    let summary = performance.summary(start + 30 * MS);
    assert_eq!(summary.gpu, Some((3 * MS, 3 * MS)));
    assert!(describe(&summary, &session()).contains("gpu     3.0 ms  max   3.0"));
}

#[test]
fn without_flips_the_row_says_so() {
    let start = Instant::now();
    let mut performance = Performance::default();
    performance.drawn(start, start + 3 * MS, true, None);
    performance.drawn(start + 10 * MS, start + 12 * MS, true, None);
    let summary = performance.summary(start + 20 * MS);
    assert_eq!(summary.flips, None);
    assert!(describe(&summary, &session()).contains("shown     -"));
    assert_eq!(performance.draws(start + 20 * MS).longest, Some(3 * MS));
    assert_eq!(performance.draws(start + 1005 * MS).longest, Some(2 * MS));
    assert_eq!(performance.draws(start + 1100 * MS).longest, None);
}

#[test]
fn after_a_rest_the_draws_before_it_are_still_told() {
    let start = Instant::now();
    let mut performance = Performance::default();
    assert_eq!(performance.draws(start).before, None);
    performance.drawn(start, start + 3 * MS, true, None);
    performance.drawn(start + 10 * MS, start + 12 * MS, true, None);
    let rested = performance.draws(start + 5000 * MS);
    assert_eq!((rested.longest, rested.before), (None, Some(3 * MS)));
    // With ten or more, what most of them took.
    for index in 0..10 {
        let at = start + 6000 * MS + 11 * MS * index;
        performance.drawn(at, at + if index == 0 { 9 } else { 4 } * MS, true, None);
    }
    assert_eq!(performance.draws(start + 9000 * MS).before, Some(4 * MS));
}

#[test]
fn the_longest_draw_counts_the_gpu_with_the_cpu() {
    let start = Instant::now();
    let mut performance = Performance::default();
    performance.drawn(start, start + 2 * MS, true, Some(1));
    performance.drawn(start + 10 * MS, start + 11 * MS, true, Some(2));
    performance.gpu_run(2, 3 * MS);
    assert_eq!(performance.draws(start + 20 * MS).longest, Some(4 * MS));
}

#[test]
fn most_draws_leave_out_the_tenth_that_took_longest() {
    let start = Instant::now();
    let mut performance = Performance::default();
    let took = [20].into_iter().chain([5; 9]).chain([9; 9]);
    let mut seen = Vec::new();
    for (index, took) in (0..).zip(took) {
        let at = start + 11 * MS * index;
        performance.drawn(at, at + MS * took, true, None);
        seen.push(performance.draws(at + MS * took));
    }
    assert_eq!(seen[8].mostly, None, "fewer than ten");
    assert_eq!(
        (seen[9].longest, seen[9].mostly),
        (Some(20 * MS), Some(5 * MS))
    );
    assert_eq!(seen[18].mostly, Some(9 * MS));
}

#[test]
fn gpu_runs_finishing_together_do_not_double_count_onto_one_frame() {
    let start = Instant::now();
    let mut performance = Performance::default();
    performance.drawn(start, start + MS, true, Some(10));
    performance.drawn(start + 8 * MS, start + 9 * MS, true, Some(11));
    performance.gpu_run(10, 3 * MS);
    performance.gpu_run(11, 4 * MS);
    assert_eq!(performance.draws(start + 15 * MS).longest, Some(5 * MS));
}

#[test]
fn mostly_reacts_to_a_heavier_run_after_many_light_frames() {
    let start = Instant::now();
    let mut performance = Performance::default();
    for index in 0..40 {
        let at = start + 8 * MS * index;
        performance.drawn(at, at + 2 * MS, true, None);
    }
    assert_eq!(performance.draws(start + 320 * MS).mostly, Some(2 * MS));
    // A single spike is still ignored, while two heavy frames in a row
    // raise `mostly` immediately instead of being masked by the 40 light ones.
    performance.drawn(start + 330 * MS, start + 338 * MS, true, None);
    assert_eq!(performance.draws(start + 338 * MS).mostly, Some(2 * MS));
    performance.drawn(start + 340 * MS, start + 347 * MS, true, None);
    assert_eq!(performance.draws(start + 347 * MS).mostly, Some(7 * MS));
}

#[test]
fn run_catches_three_heavy_frames_from_idle_without_reacting_to_one_spike() {
    let start = Instant::now();
    let mut performance = Performance::default();
    performance.drawn(start, start + 2 * MS, true, Some(1));
    performance.gpu_run(1, 12 * MS);
    assert_eq!(performance.draws(start + 14 * MS).run, None);
    performance.drawn(start + 16 * MS, start + 18 * MS, true, Some(2));
    performance.gpu_run(2, 7 * MS);
    assert_eq!(performance.draws(start + 25 * MS).run, None);
    performance.drawn(start + 32 * MS, start + 34 * MS, true, Some(3));
    performance.gpu_run(3, 7 * MS);
    assert_eq!(performance.draws(start + 41 * MS).run, Some(9 * MS));
    // An in-flight ticketed frame whose GPU timestamp has not arrived yet
    // must not drag `run` down to its CPU-only time.
    performance.drawn(start + 42 * MS, start + 44 * MS, true, Some(4));
    assert_eq!(performance.draws(start + 44 * MS).run, Some(9 * MS));
    // Once that frame completes lightly, `run` drops.
    performance.gpu_run(4, MS);
    assert_eq!(performance.draws(start + 45 * MS).run, Some(3 * MS));
}

#[test]
fn draws_cache_hits_within_span_and_invalidates_on_expiry_and_mutations() {
    let start = Instant::now();
    let mut performance = Performance::default();
    let first_end = start + 5 * MS;
    performance.drawn(start, first_end, true, None);
    performance.drawn(start + 20 * MS, start + 22 * MS, true, Some(1));

    let initial = performance.draws(start + 100 * MS);
    assert_eq!(
        (
            initial.longest,
            initial.drawing,
            initial.before,
            initial.run
        ),
        (Some(5 * MS), Some(5 * MS), Some(5 * MS), None)
    );
    let cached = performance
        .cached_draws
        .get()
        .expect("draws populates cache");
    assert_eq!(cached.valid_until, Some(first_end + SPAN));

    assert_eq!(performance.draws(first_end + SPAN), initial);
    assert_eq!(
        performance
            .cached_draws
            .get()
            .expect("cache retained on hit")
            .valid_from,
        start + 100 * MS
    );

    let after_expiry = performance.draws(first_end + SPAN + Duration::from_nanos(1));
    assert_eq!(
        (
            after_expiry.longest,
            after_expiry.drawing,
            after_expiry.before
        ),
        (Some(2 * MS), Some(2 * MS), Some(5 * MS))
    );

    let earlier = performance.draws(start + 50 * MS);
    assert_eq!(earlier, initial);

    performance.gpu_run(1, 6 * MS);
    assert!(performance.cached_draws.get().is_none());
    let after_gpu = performance.draws(start + 50 * MS);
    assert_eq!(
        (after_gpu.longest, after_gpu.drawing, after_gpu.before),
        (Some(8 * MS), Some(5 * MS), Some(8 * MS))
    );

    performance.drawn(start + 60 * MS, start + 70 * MS, true, None);
    assert!(performance.cached_draws.get().is_none());
    let after_drawn = performance.draws(start + 70 * MS);
    assert_eq!(
        (after_drawn.longest, after_drawn.drawing, after_drawn.before),
        (Some(10 * MS), Some(10 * MS), Some(10 * MS))
    );

    let idle = performance.draws(start + 5000 * MS);
    assert_eq!(
        (
            idle.longest,
            idle.drawing,
            idle.run,
            idle.mostly,
            idle.before
        ),
        (None, None, None, None, Some(10 * MS))
    );
    assert_eq!(
        performance
            .cached_draws
            .get()
            .expect("idle draws cached")
            .valid_until,
        None
    );
    assert_eq!(performance.draws(start + 9000 * MS), idle);
}

#[test]
fn draws_single_pass_handles_pending_tickets_and_run_window_edges() {
    let start = Instant::now();
    let mut performance = Performance::default();

    performance.drawn(start, start + 10 * MS, true, None);
    performance.drawn(start + 15 * MS, start + 17 * MS, true, Some(1));
    performance.drawn(start + 30 * MS, start + 36 * MS, true, Some(2));
    performance.gpu_run(2, 2 * MS);
    performance.drawn(start + 45 * MS, start + 57 * MS, true, Some(3));

    let two_done = performance.draws(start + 60 * MS);
    assert_eq!(two_done.run, None);
    assert_eq!(two_done.longest, Some(12 * MS));
    assert_eq!(two_done.drawing, Some(12 * MS));

    performance.drawn(start + 65 * MS, start + 70 * MS, true, Some(4));
    performance.gpu_run(4, 4 * MS);
    let three_done = performance.draws(start + 80 * MS);
    assert_eq!(three_done.run, Some(8 * MS));

    performance.drawn(start + 85 * MS, start + 90 * MS, true, Some(5));
    let with_trailing_pending = performance.draws(start + 95 * MS);
    assert_eq!(with_trailing_pending.run, Some(8 * MS));

    performance.drawn(start + 100 * MS, start + 103 * MS, true, None);
    let four_done = performance.draws(start + 110 * MS);
    assert_eq!(four_done.run, Some(3 * MS));

    // Dropping the oldest completed frame below RUN_FRAMES clears `run`.
    let mut three_only = Performance::default();
    let oldest_end = start + 4 * MS;
    three_only.drawn(start, oldest_end, true, None);
    three_only.drawn(start + 20 * MS, start + 26 * MS, true, None);
    three_only.drawn(start + 40 * MS, start + 45 * MS, true, None);
    assert_eq!(three_only.draws(oldest_end + SPAN).run, Some(4 * MS));
    assert_eq!(
        three_only
            .draws(oldest_end + SPAN + Duration::from_nanos(1))
            .run,
        None
    );

    // Non-monotonic `ended` timestamps still retain in-span frames at boundary probes.
    let mut out_of_order = Performance::default();
    out_of_order.drawn(start, start + 20 * MS, true, None);
    out_of_order.drawn(start + 11 * MS, start + 16 * MS, true, None);
    assert_eq!(out_of_order.draws(start + 1017 * MS).longest, Some(20 * MS));
}

#[test]
fn lead_draw_recovers_after_recent_window_while_preserving_span_longest() {
    let start = Instant::now();
    let mut performance = Performance::default();
    // Single spike followed by 24 fast frames at 120 Hz (~200 ms).
    performance.drawn(start, start + 9 * MS, true, None);
    for index in 1..=24 {
        let at = start + 8 * MS * index + 10 * MS;
        performance.drawn(at, at + 2 * MS, true, None);
    }
    let now = start + 220 * MS;
    let draws = performance.draws(now);
    assert_eq!(draws.longest, Some(9 * MS));
    assert_eq!(draws.for_lead(), Some(2 * MS));
}
