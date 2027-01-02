use super::*;

#[test]
fn future_timers_do_not_count_as_queued_frame_requests() {
    let now = Instant::now();
    assert!(!frame_asked_by(None, now));
    assert!(!frame_asked_by(Some(now + Duration::from_secs(1)), now));
    assert!(frame_asked_by(Some(now), now));
    assert!(frame_asked_by(
        now.checked_sub(Duration::from_millis(2)),
        now
    ));
}

#[test]
fn headless_frame_grid_does_not_drift_under_late_wakeups() {
    let period = Duration::from_nanos(1_000_000_000_000 / 144_000);
    let jitter = Duration::from_micros(400);
    let start = Instant::now();
    let mut last_frame = start;
    let mut woken = start;

    for _ in 0..100 {
        let due = last_frame + period;
        woken = due + jitter;
        last_frame = advance_frame_grid(last_frame, woken, period);
    }

    let elapsed = woken.duration_since(start);
    let expected = period * 100 + jitter;
    assert!(
        elapsed.abs_diff(expected) < Duration::from_micros(50),
        "100 frames drifted: elapsed {elapsed:?} vs expected {expected:?}"
    );

    let stalled_at = last_frame + period * 3 + Duration::from_millis(1);
    let after_stall = advance_frame_grid(last_frame, stalled_at, period);
    assert_eq!(after_stall, last_frame + period * 3);

    let after_idle = stalled_at + period * 20;
    assert_eq!(
        advance_frame_grid(after_stall, after_idle, period),
        after_idle
    );

    let early = after_idle + Duration::from_millis(1);
    assert_eq!(advance_frame_grid(after_idle, early, period), early);
}

#[test]
fn idle_warming_schedules_defers_finishes_and_rearms() {
    let start = Instant::now();

    let mut disabled = IdleWarming::new(false, start);
    assert_eq!(disabled.due(), None);
    assert!(!disabled.ready(start + WARM_IDLE_STEP));
    disabled.arm(start);
    disabled.defer(start);
    assert_eq!(disabled.due(), None);

    let mut warming = IdleWarming::new(true, start);
    assert_eq!(warming.due(), Some(start + WARM_IDLE_STEP));
    assert!(!warming.ready(start + WARM_IDLE_STEP.saturating_sub(Duration::from_nanos(1))));
    assert!(warming.ready(start + WARM_IDLE_STEP));

    // An active frame pushes the next warm step out by a full quiet interval.
    let frame_at = start + Duration::from_millis(100);
    warming.defer(frame_at);
    assert!(!warming.ready(start + WARM_IDLE_STEP));
    assert!(warming.ready(frame_at + WARM_IDLE_STEP));

    // Finishing disarms the timer so subsequent frames do not wake it.
    warming.finish();
    assert_eq!(warming.due(), None);
    warming.defer(frame_at + WARM_IDLE_STEP);
    assert_eq!(warming.due(), None);

    // Wallpaper, glass, output, or GPU recovery events re-arm warming.
    let event_at = frame_at + Duration::from_secs(2);
    warming.arm(event_at);
    assert_eq!(warming.due(), Some(event_at + WARM_IDLE_STEP));
    assert!(warming.ready(event_at + WARM_IDLE_STEP));
}

#[test]
fn frame_imminent_defers_only_for_asked_or_soon_frames() {
    let now = Instant::now();
    assert!(!frame_imminent(None, None, now));
    assert!(!frame_imminent(
        None,
        Some(now + Duration::from_secs(5)),
        now
    ));
    assert!(!frame_imminent(None, Some(now + WARM_IDLE_STEP), now));
    assert!(frame_imminent(
        None,
        Some(now + WARM_IDLE_STEP.saturating_sub(Duration::from_nanos(1))),
        now
    ));
    assert!(frame_imminent(Some(now), None, now));
    assert!(frame_imminent(
        Some(now + Duration::from_secs(10)),
        Some(now + Duration::from_secs(10)),
        now
    ));
}

#[test]
fn tell_drawn_matches_told_windows_and_reuses_out_of_sight_buffer() {
    use crate::handlers::tests::{headless_state, spawn_shm_window, turn_until};

    let (mut event_loop, mut state) = headless_state(1, (800, 600), false);
    let _visible = spawn_shm_window(&mut state, (200, 150), None, 0xFF30_60C0);
    let _minimized = spawn_shm_window(&mut state, (200, 150), None, 0xFF60_C030);
    turn_until(&mut state, &mut event_loop, |state| {
        state.shell.windows.len() == 2 && state.shell.windows.iter().all(|window| window.mapped)
    });

    let hidden_id = state.shell.windows[1].id;
    state.set_minimized(hidden_id, true);
    state.pacing.out_of_sight = Vec::with_capacity(8);
    let initial_ptr = state.pacing.out_of_sight.as_ptr();
    state.frame();

    let (_, expected_hidden) = state.told_windows(false);
    assert_eq!(state.pacing.out_of_sight, expected_hidden);
    assert_eq!(state.pacing.out_of_sight, vec![hidden_id]);
    assert_eq!(
        state.pacing.out_of_sight.as_ptr(),
        initial_ptr,
        "tell_drawn must reuse out_of_sight capacity across frames"
    );
}

#[test]
fn timed_not_before_survives_uncommitted_render_and_clears_when_queued_or_due() {
    use crate::outputs::{PhysicalProperties, Subpixel};

    let make_output = |name: &str| {
        Output::new(
            name.to_owned(),
            PhysicalProperties {
                size: (0, 0).into(),
                subpixel: Subpixel::Unknown,
                make: String::new(),
                model: String::new(),
                serial_number: String::new(),
            },
        )
    };
    let primary = make_output("DP-1");
    let busy = make_output("DP-2");
    let deferred = make_output("HDMI-A-1");
    let expired = make_output("DP-3");

    let now = Instant::now();
    let until = now + Duration::from_millis(8);
    let mut entries = vec![
        (primary.clone(), until),
        (busy.clone(), until),
        (deferred.clone(), until),
        (expired, now),
    ];

    let active = active_timed_not_before(
        &mut entries,
        now,
        std::slice::from_ref(&deferred),
        |output| *output == busy,
    );
    assert_eq!(active, vec![(primary.clone(), until)]);
    assert_eq!(
        entries.len(),
        3,
        "expired entry must be dropped while active, busy, and deferred holds remain"
    );

    let offered: Vec<Output> = active.iter().map(|(output, _)| output.clone()).collect();
    // Skipped/held render pass queues no flip on primary; busy keeps its hold for its next frame.
    prune_timed_not_before(&mut entries, now, &offered, |output| *output == busy);
    assert_eq!(
        entries,
        vec![
            (primary.clone(), until),
            (busy.clone(), until),
            (deferred.clone(), until),
        ],
        "uncommitted render pass must preserve timed_not_before for the next attempt"
    );

    // Once primary queues a KMS flip, its hold is consumed while busy and deferred stay intact.
    prune_timed_not_before(&mut entries, now, &offered, |output| {
        *output == primary || *output == busy
    });
    assert_eq!(
        entries,
        vec![(busy.clone(), until), (deferred.clone(), until)]
    );

    // Passing `until` clears remaining expired holds even without a queued flip.
    prune_timed_not_before(&mut entries, until, &[], |_| false);
    assert_eq!(entries.len(), 0);
}

#[test]
fn pass_summary_formats_shaders_and_sizes_without_uploads() {
    use meridian_vulkan::{Pass, UPLOADS};

    let passes = [
        (
            Pass {
                size: (1800, 2880),
                what: "scene",
            },
            Duration::from_micros(2560),
        ),
        (
            Pass {
                size: (256, 256),
                what: "blur_down",
            },
            Duration::from_micros(200),
        ),
        (
            Pass {
                size: (256, 256),
                what: "blur_down",
            },
            Duration::from_micros(300),
        ),
        (
            Pass {
                size: (0, 0),
                what: UPLOADS,
            },
            Duration::from_micros(400),
        ),
    ];
    assert_eq!(
        PassSummary::shaders(&passes).to_string(),
        "scene:2.56/1,blur_down:0.50/2,uploads:0.40/1"
    );
    assert_eq!(
        PassSummary::sizes(&passes).to_string(),
        "1800x2880:2.56/1,256x256:0.50/2"
    );
    assert_eq!(PassSummary::shaders(&[]).to_string(), "");
    assert_eq!(PassSummary::sizes(&[]).to_string(), "");
}
