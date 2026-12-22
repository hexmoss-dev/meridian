use super::*;

fn inputs(now: Instant) -> TargetInputs {
    TargetInputs {
        power_saver: false,
        adaptive_enabled: false,
        following: false,
        animating: false,
        app_cap_hz: None,
        now,
    }
}

fn feed_steady_video(
    policy: &mut Policy,
    id: WindowId,
    start: Instant,
    fps_mhz: u64,
    duration: Duration,
    explicit_video: bool,
) -> Instant {
    let interval = Duration::from_nanos(1_000_000_000_000 / fps_mhz);
    let mut at = start;
    let mut frame = if policy.video.window == Some(id) {
        policy.video.last_frames + 1
    } else {
        1
    };
    policy.note_video_candidate(id, frame, at, explicit_video);
    while at.saturating_duration_since(start) <= duration {
        at += interval;
        frame += 1;
        policy.note_video_candidate(id, frame, at, explicit_video);
        policy.note_activity();
    }
    at
}

#[test]
fn power_saver_picks_highest_seamless_mode_at_or_below_60hz() {
    let m120 = fake_mode(1800, 2880, 120);
    let m90 = fake_mode(1800, 2880, 90);
    let m60 = fake_mode(1800, 2880, 60);
    let m48 = fake_mode(1800, 2880, 48);
    let m30 = fake_mode(1800, 2880, 30);
    let other_size = fake_mode(1000, 1000, 60);

    let picked = power_saver_candidate(m120, &[m90, m60, m48, m30, other_size]);
    assert_eq!(picked, Some(m60));

    assert_eq!(power_saver_candidate(m60, &[m120, m48]), None);
    assert_eq!(power_saver_candidate(m120, &[]), None);
}

#[test]
fn policy_applies_power_saver_and_opt_in_idle_dwell_with_instant_restore() {
    let m120 = fake_mode(1800, 2880, 120);
    let m60 = fake_mode(1800, 2880, 60);
    let m30 = fake_mode(1800, 2880, 30);
    let m24 = fake_mode(1800, 2880, 24);

    let mut policy = Policy::new(m120);
    policy.seamless = vec![m60, m30, m24];
    policy.probed = true;

    let t0 = Instant::now();
    assert_eq!(policy.target_mode(inputs(t0)), m120);
    assert_eq!(
        policy.target_mode(TargetInputs {
            power_saver: true,
            ..inputs(t0)
        }),
        m60
    );

    assert!(policy.note_idle(t0));
    assert_eq!(
        policy.target_mode(TargetInputs {
            adaptive_enabled: true,
            ..inputs(t0 + Duration::from_secs(1))
        }),
        m120
    );
    assert_eq!(
        policy.target_mode(TargetInputs {
            adaptive_enabled: true,
            ..inputs(t0 + IDLE_DWELL)
        }),
        m30
    );
    policy.note_activity();
    assert_eq!(
        policy.target_mode(TargetInputs {
            adaptive_enabled: true,
            ..inputs(t0 + IDLE_DWELL + Duration::from_secs(1))
        }),
        m120
    );
}

#[test]
fn rejecting_configured_mode_allows_modeset_recovery_and_disables_step_down() {
    let m120 = fake_mode(1800, 2880, 120);
    let m60 = fake_mode(1800, 2880, 60);
    let mut policy = Policy::new(m120);
    policy.seamless = vec![m60];
    policy.probed = true;
    assert!(policy.is_seamless(m120));

    policy.reject(m120);
    assert!(!policy.is_seamless(m120));
    assert!(!policy.is_seamless(m60));
    assert_eq!(
        policy.target_mode(TargetInputs {
            power_saver: true,
            adaptive_enabled: true,
            ..inputs(Instant::now())
        }),
        m120
    );
}

#[test]
fn idle_remaining_tracks_leftover_dwell_for_timer_rearm() {
    let m120 = fake_mode(1800, 2880, 120);
    let mut policy = Policy::new(m120);
    let t0 = Instant::now();
    assert_eq!(policy.idle_remaining(t0), None);
    policy.note_idle(t0);
    assert_eq!(
        policy.idle_remaining(t0 + Duration::from_millis(400)),
        Some(IDLE_DWELL.saturating_sub(Duration::from_millis(400)))
    );
    assert_eq!(policy.idle_remaining(t0 + IDLE_DWELL), None);
}

#[test]
fn seamless_lower_millihertz_filters_same_size_lower_rates_sorted_descending() {
    let m90 = fake_mode(1800, 2880, 90);
    let m120 = fake_mode(1800, 2880, 120);
    let m50 = fake_mode(1800, 2880, 50);
    let m48 = fake_mode(1800, 2880, 48);
    let m30 = fake_mode(1800, 2880, 30);
    let other = fake_mode(1000, 1000, 60);

    let mut policy = Policy::new(m90);
    policy.seamless = vec![m30, m120, m48, m50, m48, other];
    policy.probed = true;

    assert_eq!(
        policy.seamless_lower_millihertz(),
        vec![50_000, 48_000, 30_000]
    );
}

#[test]
fn video_cadence_on_120hz_family_steps_30_and_60_to_60hz_and_keeps_24_at_120hz() {
    let m120 = fake_mode(1800, 2880, 120);
    let m60 = fake_mode(1800, 2880, 60);
    let t0 = Instant::now();

    for (fps_mhz, expected) in [
        (23_976, m120),
        (24_000, m120),
        (25_000, m120),
        (29_970, m60),
        (30_000, m60),
        (50_000, m120),
        (59_940, m60),
        (60_000, m60),
    ] {
        let mut policy = Policy::new(m120);
        policy.seamless = vec![m60];
        policy.probed = true;
        let now = feed_steady_video(
            &mut policy,
            WindowId(1),
            t0,
            fps_mhz,
            IDLE_DWELL + Duration::from_millis(100),
            true,
        );
        assert_eq!(
            policy.target_mode(TargetInputs {
                adaptive_enabled: true,
                ..inputs(now)
            }),
            expected,
            "fps_mhz={fps_mhz} on [120, 60]"
        );
    }
}

#[test]
fn video_cadence_on_90hz_family_matches_48_50_and_30hz_exact_multiples() {
    let m90 = fake_mode(1800, 2880, 90);
    let m50 = fake_mode(1800, 2880, 50);
    let m48 = fake_mode(1800, 2880, 48);
    let m30 = fake_mode(1800, 2880, 30);
    let t0 = Instant::now();

    for (fps_mhz, expected) in [
        (23_976, m48),
        (24_000, m48),
        (25_000, m50),
        (29_970, m30),
        (30_000, m30),
        (50_000, m50),
        (59_940, m90),
        (60_000, m90),
    ] {
        let mut policy = Policy::new(m90);
        policy.seamless = vec![m50, m48, m30];
        policy.probed = true;
        let now = feed_steady_video(
            &mut policy,
            WindowId(1),
            t0,
            fps_mhz,
            IDLE_DWELL + Duration::from_millis(100),
            true,
        );
        assert_eq!(
            policy.target_mode(TargetInputs {
                adaptive_enabled: true,
                ..inputs(now)
            }),
            expected,
            "fps_mhz={fps_mhz} on [90, 50, 48, 30]"
        );
    }

    // Vblank-quantized 24 fps (3-4-4-4 vblanks at 90 Hz) still averages 24 fps -> 48 Hz.
    let mut policy = Policy::new(m90);
    policy.seamless = vec![m50, m48, m30];
    policy.probed = true;
    let vblank = Duration::from_nanos(11_111_111);
    let mut at = t0;
    let mut frame = 1u64;
    policy.note_video_candidate(WindowId(1), frame, at, false);
    for cycle in 0..16 {
        for steps in [3u32, 4, 4, 4] {
            at += vblank * steps;
            frame += 1;
            policy.note_video_candidate(WindowId(1), frame, at, false);
            policy.note_activity();
        }
        if cycle == 15 {
            assert_eq!(
                policy.target_mode(TargetInputs {
                    adaptive_enabled: true,
                    ..inputs(at)
                }),
                m48
            );
        }
    }
}

#[test]
fn video_cadence_restores_on_input_animation_vrr_stop_or_game_clear() {
    let m120 = fake_mode(1800, 2880, 120);
    let m60 = fake_mode(1800, 2880, 60);
    let mut policy = Policy::new(m120);
    policy.seamless = vec![m60];
    policy.probed = true;

    let t0 = Instant::now();
    let before_dwell = feed_steady_video(
        &mut policy,
        WindowId(7),
        t0,
        30_000,
        Duration::from_secs(1),
        true,
    );
    assert_eq!(
        policy.target_mode(TargetInputs {
            adaptive_enabled: true,
            ..inputs(before_dwell)
        }),
        m120
    );

    let after_dwell = feed_steady_video(
        &mut policy,
        WindowId(7),
        t0,
        30_000,
        IDLE_DWELL + Duration::from_millis(100),
        true,
    );
    // Opt-in disabled -> stays at configured rate.
    assert_eq!(policy.target_mode(inputs(after_dwell)), m120);
    // Active once opted in.
    assert_eq!(
        policy.target_mode(TargetInputs {
            adaptive_enabled: true,
            ..inputs(after_dwell)
        }),
        m60
    );
    // VRR / tearing suppresses automatic video step-down.
    assert_eq!(
        policy.target_mode(TargetInputs {
            adaptive_enabled: true,
            following: true,
            ..inputs(after_dwell)
        }),
        m120
    );
    // Shell animation restores immediately.
    assert_eq!(
        policy.target_mode(TargetInputs {
            adaptive_enabled: true,
            animating: true,
            ..inputs(after_dwell)
        }),
        m120
    );
    // Stopping video playback restores once VIDEO_STOPPED elapses.
    assert_eq!(
        policy.target_mode(TargetInputs {
            adaptive_enabled: true,
            ..inputs(after_dwell + VIDEO_STOPPED)
        }),
        m120
    );
    // Any user input immediately restores and restarts the dwell.
    policy.note_input();
    assert_eq!(
        policy.target_mode(TargetInputs {
            adaptive_enabled: true,
            ..inputs(after_dwell)
        }),
        m120
    );
    // Switching to a Type::Game window clears video cadence.
    let again = feed_steady_video(
        &mut policy,
        WindowId(7),
        after_dwell + Duration::from_millis(33),
        30_000,
        IDLE_DWELL + Duration::from_millis(100),
        true,
    );
    assert_eq!(
        policy.target_mode(TargetInputs {
            adaptive_enabled: true,
            ..inputs(again)
        }),
        m60
    );
    policy.clear_video();
    assert_eq!(
        policy.target_mode(TargetInputs {
            adaptive_enabled: true,
            ..inputs(again)
        }),
        m120
    );
}

#[test]
fn video_cadence_rejects_unsteady_commits_and_non_standard_unmarked_rates() {
    let m120 = fake_mode(1800, 2880, 120);
    let m80 = fake_mode(1800, 2880, 80);
    let m60 = fake_mode(1800, 2880, 60);
    let t0 = Instant::now();

    // Unmarked (Type::None) 40 fps does not match a standard video rate -> stays 120 Hz.
    let mut policy = Policy::new(m120);
    policy.seamless = vec![m80, m60];
    policy.probed = true;
    let now = feed_steady_video(
        &mut policy,
        WindowId(2),
        t0,
        40_000,
        IDLE_DWELL + Duration::from_millis(100),
        false,
    );
    assert_eq!(
        policy.target_mode(TargetInputs {
            adaptive_enabled: true,
            ..inputs(now)
        }),
        m120
    );

    // Unsteady alternating 16 ms / 50 ms commits -> rejected even with Type::Video.
    let mut jittery = Policy::new(m120);
    jittery.seamless = vec![m60];
    jittery.probed = true;
    let mut at = t0;
    let mut frame = 1u64;
    jittery.note_video_candidate(WindowId(3), frame, at, true);
    for step in 0..80 {
        at += if step % 2 == 0 {
            Duration::from_millis(16)
        } else {
            Duration::from_millis(50)
        };
        frame += 1;
        jittery.note_video_candidate(WindowId(3), frame, at, true);
        jittery.note_activity();
    }
    assert_eq!(
        jittery.target_mode(TargetInputs {
            adaptive_enabled: true,
            ..inputs(at)
        }),
        m120
    );
}

#[test]
fn per_app_refresh_cap_applies_without_opt_in_and_stays_strictly_seamless() {
    let m120 = fake_mode(1800, 2880, 120);
    let m60 = fake_mode(1800, 2880, 60);
    let m90 = fake_mode(1800, 2880, 90);
    let m50 = fake_mode(1800, 2880, 50);
    let m48 = fake_mode(1800, 2880, 48);
    let m30 = fake_mode(1800, 2880, 30);
    let t0 = Instant::now();

    let mut p120 = Policy::new(m120);
    p120.seamless = vec![m60];
    p120.probed = true;

    // Works with adaptive_enabled = false.
    assert_eq!(
        p120.target_mode(TargetInputs {
            app_cap_hz: Some(60),
            ..inputs(t0)
        }),
        m60
    );
    // Focus leaves -> restores immediately.
    assert_eq!(p120.target_mode(inputs(t0)), m120);
    // No seamless mode <= 30 Hz exists -> never forces a non-seamless modeset.
    assert_eq!(
        p120.target_mode(TargetInputs {
            app_cap_hz: Some(30),
            ..inputs(t0)
        }),
        m120
    );
    // Empty seamless list -> stays at configured mode.
    let empty = Policy::new(m120);
    assert_eq!(
        empty.target_mode(TargetInputs {
            app_cap_hz: Some(60),
            ..inputs(t0)
        }),
        m120
    );

    let mut p90 = Policy::new(m90);
    p90.seamless = vec![m50, m48, m30];
    p90.probed = true;
    assert_eq!(
        p90.target_mode(TargetInputs {
            app_cap_hz: Some(60),
            ..inputs(t0)
        }),
        m50
    );
    assert_eq!(
        p90.target_mode(TargetInputs {
            app_cap_hz: Some(48),
            ..inputs(t0)
        }),
        m48
    );
    assert_eq!(
        p90.target_mode(TargetInputs {
            app_cap_hz: Some(30),
            ..inputs(t0)
        }),
        m30
    );
}

#[test]
fn per_app_refresh_cap_combines_monotonically_with_power_saver() {
    let m120 = fake_mode(1800, 2880, 120);
    let m90 = fake_mode(1800, 2880, 90);
    let m60 = fake_mode(1800, 2880, 60);
    let m30 = fake_mode(1800, 2880, 30);
    let t0 = Instant::now();

    let mut p_two = Policy::new(m120);
    p_two.seamless = vec![m90, m60];
    p_two.probed = true;
    // Power-saver (60 Hz) wins over higher per-app cap (90 Hz).
    assert_eq!(
        p_two.target_mode(TargetInputs {
            power_saver: true,
            app_cap_hz: Some(90),
            ..inputs(t0)
        }),
        m60
    );
    // Unsatisfiable 30 Hz app cap under power-saver keeps 60 Hz power-saver ceiling.
    assert_eq!(
        p_two.target_mode(TargetInputs {
            power_saver: true,
            app_cap_hz: Some(30),
            ..inputs(t0)
        }),
        m60
    );

    let mut p_three = Policy::new(m120);
    p_three.seamless = vec![m60, m30];
    p_three.probed = true;
    // Lower 30 Hz app cap wins over 60 Hz power-saver ceiling.
    assert_eq!(
        p_three.target_mode(TargetInputs {
            power_saver: true,
            app_cap_hz: Some(30),
            ..inputs(t0)
        }),
        m30
    );
}

#[test]
fn passive_step_down_frame_preserves_idle_dwell_and_target_mode() {
    let m120 = fake_mode(1800, 2880, 120);
    let m60 = fake_mode(1800, 2880, 60);
    let mut policy = Policy::new(m120);
    policy.seamless = vec![m60];
    policy.probed = true;

    let t0 = Instant::now();
    assert!(policy.note_idle(t0));
    let due = t0 + IDLE_DWELL;
    assert_eq!(
        policy.target_mode(TargetInputs {
            adaptive_enabled: true,
            ..inputs(due)
        }),
        m60
    );

    policy.note_frame(FrameActivity::Passive);
    assert_eq!(
        policy.target_mode(TargetInputs {
            adaptive_enabled: true,
            ..inputs(due)
        }),
        m60
    );

    policy.note_frame(FrameActivity::Visual);
    assert_eq!(
        policy.target_mode(TargetInputs {
            adaptive_enabled: true,
            ..inputs(due + Duration::from_millis(16))
        }),
        m120
    );

    let t1 = due + Duration::from_secs(1);
    assert!(policy.note_idle(t1));
    let due1 = t1 + IDLE_DWELL;
    assert_eq!(
        policy.target_mode(TargetInputs {
            adaptive_enabled: true,
            ..inputs(due1)
        }),
        m60
    );
    policy.note_frame(FrameActivity::Input);
    assert_eq!(
        policy.target_mode(TargetInputs {
            adaptive_enabled: true,
            ..inputs(due1)
        }),
        m120
    );
}

#[test]
fn passive_frame_during_video_cadence_preserves_step_down_and_restores_on_input() {
    let m120 = fake_mode(1800, 2880, 120);
    let m60 = fake_mode(1800, 2880, 60);
    let mut policy = Policy::new(m120);
    policy.seamless = vec![m60];
    policy.probed = true;

    let t0 = Instant::now();
    let after_dwell = feed_steady_video(
        &mut policy,
        WindowId(5),
        t0,
        30_000,
        IDLE_DWELL + Duration::from_millis(100),
        true,
    );
    assert_eq!(
        policy.target_mode(TargetInputs {
            adaptive_enabled: true,
            ..inputs(after_dwell)
        }),
        m60
    );

    policy.note_frame(FrameActivity::Passive);
    assert_eq!(
        policy.target_mode(TargetInputs {
            adaptive_enabled: true,
            ..inputs(after_dwell)
        }),
        m60
    );

    policy.note_frame(FrameActivity::Input);
    assert_eq!(
        policy.target_mode(TargetInputs {
            adaptive_enabled: true,
            ..inputs(after_dwell)
        }),
        m120
    );
}

#[test]
fn quiet_video_pause_holds_step_down_until_idle_dwell_without_bounce() {
    let m120 = fake_mode(1800, 2880, 120);
    let m60 = fake_mode(1800, 2880, 60);
    let m30 = fake_mode(1800, 2880, 30);
    let t0 = Instant::now();

    let mut policy = Policy::new(m120);
    policy.seamless = vec![m60, m30];
    policy.probed = true;

    let after_dwell = feed_steady_video(
        &mut policy,
        WindowId(11),
        t0,
        60_000,
        IDLE_DWELL + Duration::from_millis(100),
        true,
    );
    assert!(policy.note_idle(after_dwell));
    // Steady playback does not schedule 300 ms VIDEO_STOPPED timer wakeups.
    assert_eq!(policy.next_deadline(after_dwell), Some(IDLE_DWELL));

    // Pausing quietly holds 60 Hz across VIDEO_STOPPED and transitions straight to 30 Hz at IDLE_DWELL.
    for offset in [
        VIDEO_STOPPED,
        Duration::from_millis(500),
        IDLE_DWELL.saturating_sub(Duration::from_millis(50)),
    ] {
        assert_eq!(
            policy.target_mode(TargetInputs {
                adaptive_enabled: true,
                ..inputs(after_dwell + offset)
            }),
            m60,
            "offset={offset:?}"
        );
    }
    assert_eq!(
        policy.target_mode(TargetInputs {
            adaptive_enabled: true,
            ..inputs(after_dwell + IDLE_DWELL)
        }),
        m30
    );

    // Non-video visual activity after VIDEO_STOPPED restores 120 Hz immediately.
    let mut interrupted = policy.clone();
    interrupted.note_activity();
    assert_eq!(
        interrupted.target_mode(TargetInputs {
            adaptive_enabled: true,
            ..inputs(after_dwell + VIDEO_STOPPED + Duration::from_millis(100))
        }),
        m120
    );

    // Video that stopped before reaching IDLE_DWELL never falsely promotes to 60 Hz.
    let mut short = Policy::new(m120);
    short.seamless = vec![m60, m30];
    short.probed = true;
    let stopped_early = feed_steady_video(
        &mut short,
        WindowId(12),
        t0,
        60_000,
        Duration::from_secs(1),
        true,
    );
    assert!(short.note_idle(stopped_early));
    assert_eq!(
        short.target_mode(TargetInputs {
            adaptive_enabled: true,
            ..inputs(t0 + IDLE_DWELL + Duration::from_millis(100))
        }),
        m120
    );

    // Probed display without seamless lower modes schedules no idle timer.
    let mut single = Policy::new(m120);
    single.probed = true;
    assert!(single.note_idle(t0));
    assert_eq!(single.next_deadline(t0), None);
}
