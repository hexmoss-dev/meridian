use super::*;

fn at(ms: u64) -> Instant {
    thread_local!(static START: Instant = Instant::now());
    START.with(|start| *start + Duration::from_millis(ms))
}

fn player(name: &str, status: PlaybackStatus) -> PlayerSnapshot {
    PlayerSnapshot {
        player: name.to_owned(),
        status,
        can_pause: true,
        can_play: true,
        pid: Some(1234),
        flatpak_id: None,
        desktop_entry: String::new(),
    }
}

fn call_client() -> CallClient {
    CallClient {
        pid: Some(9000),
        sandboxed: None,
        app_id: Some("call-app".to_owned()),
    }
}

fn desktop_snapshot(in_call: bool) -> CallSnapshot {
    CallSnapshot {
        call_clients: if in_call {
            vec![call_client()]
        } else {
            Vec::new()
        },
        bluez_hfp_devices: Vec::new(),
        bluez_devices: Vec::new(),
        default_output_device: Some(1),
        default_output_ready: true,
    }
}

#[derive(Clone, Copy)]
enum BtMode {
    A2dp,
    Hfp,
    Disconnected,
}

fn bt_snapshot(in_call: bool, mode: BtMode, ready: bool) -> CallSnapshot {
    let connected = !matches!(mode, BtMode::Disconnected);
    let hfp = matches!(mode, BtMode::Hfp);
    CallSnapshot {
        call_clients: if in_call {
            vec![call_client()]
        } else {
            Vec::new()
        },
        bluez_hfp_devices: if hfp { vec![10] } else { Vec::new() },
        bluez_devices: if connected { vec![10] } else { Vec::new() },
        default_output_device: if connected { Some(10) } else { Some(1) },
        default_output_ready: ready,
    }
}

#[test]
fn pauses_playing_player_and_resumes_after_debounce_without_touching_paused_or_stopped() {
    let mut focus = CallFocus::default();
    let players = vec![
        player("org.mpris.MediaPlayer2.music", PlaybackStatus::Playing),
        player("org.mpris.MediaPlayer2.paused", PlaybackStatus::Paused),
        player("org.mpris.MediaPlayer2.stopped", PlaybackStatus::Stopped),
    ];

    let fx = focus.on_pipewire(&desktop_snapshot(true), &players, at(1_000));
    assert_eq!(fx.pause, vec!["org.mpris.MediaPlayer2.music"]);
    assert_eq!(fx.play, Vec::<String>::new());
    assert!(fx.suppress_avrcp_play);

    let paused_players = vec![
        player("org.mpris.MediaPlayer2.music", PlaybackStatus::Paused),
        player("org.mpris.MediaPlayer2.paused", PlaybackStatus::Paused),
        player("org.mpris.MediaPlayer2.stopped", PlaybackStatus::Stopped),
    ];
    focus.on_players(&paused_players, at(1_100));

    let fx = focus.on_pipewire(&desktop_snapshot(false), &paused_players, at(2_000));
    assert_eq!(fx.play, Vec::<String>::new());
    assert!(fx.suppress_avrcp_play);
    assert_eq!(fx.next_deadline, Some(at(2_000) + CALL_END_DEBOUNCE));

    let fx = focus.on_timer(
        &desktop_snapshot(false),
        &paused_players,
        at(2_000) + CALL_END_DEBOUNCE,
    );
    assert_eq!(fx.play, vec!["org.mpris.MediaPlayer2.music"]);
    assert!(!fx.suppress_avrcp_play);
    assert_eq!(fx.next_deadline, None);
}

#[test]
fn manual_resume_mid_call_drops_player_from_resume_list() {
    let mut focus = CallFocus::default();
    let playing = vec![player(
        "org.mpris.MediaPlayer2.music",
        PlaybackStatus::Playing,
    )];
    let paused = vec![player(
        "org.mpris.MediaPlayer2.music",
        PlaybackStatus::Paused,
    )];

    let fx = focus.on_pipewire(&desktop_snapshot(true), &playing, at(1_000));
    assert_eq!(fx.pause, vec!["org.mpris.MediaPlayer2.music"]);

    // Player confirms Paused, then user manually presses Play mid-call.
    focus.on_players(&paused, at(1_100));
    focus.on_players(&playing, at(1_300));
    // Even if the user pauses it again before the call ends, Meridian must not resume it.
    focus.on_players(&paused, at(1_500));

    focus.on_pipewire(&desktop_snapshot(false), &paused, at(2_000));
    let fx = focus.on_timer(
        &desktop_snapshot(false),
        &paused,
        at(2_000) + CALL_END_DEBOUNCE,
    );
    assert_eq!(fx.play, Vec::<String>::new());
}

#[test]
fn player_closed_and_reopened_mid_call_is_never_resumed() {
    let mut focus = CallFocus::default();
    let playing = vec![player(
        "org.mpris.MediaPlayer2.music",
        PlaybackStatus::Playing,
    )];
    let paused = vec![player(
        "org.mpris.MediaPlayer2.music",
        PlaybackStatus::Paused,
    )];

    focus.on_pipewire(&desktop_snapshot(true), &playing, at(1_000));
    focus.on_players(&paused, at(1_100));
    // Player vanishes and later reappears under the same bus name while paused.
    focus.on_players(&[], at(1_500));
    focus.on_players(&paused, at(1_700));

    focus.on_pipewire(&desktop_snapshot(false), &paused, at(2_000));
    let fx = focus.on_timer(
        &desktop_snapshot(false),
        &paused,
        at(2_000) + CALL_END_DEBOUNCE,
    );
    assert_eq!(fx.play, Vec::<String>::new());
}

#[test]
fn brief_call_drop_inside_debounce_keeps_paused_players_without_early_resume() {
    let mut focus = CallFocus::default();
    let playing = vec![player(
        "org.mpris.MediaPlayer2.music",
        PlaybackStatus::Playing,
    )];
    let paused = vec![player(
        "org.mpris.MediaPlayer2.music",
        PlaybackStatus::Paused,
    )];

    focus.on_pipewire(&desktop_snapshot(true), &playing, at(1_000));
    focus.on_players(&paused, at(1_100));
    focus.on_pipewire(&desktop_snapshot(false), &paused, at(2_000));

    // Call resumes before CALL_END_DEBOUNCE expires.
    let fx = focus.on_pipewire(&desktop_snapshot(true), &paused, at(2_300));
    assert_eq!(fx.play, Vec::<String>::new());
    assert_eq!(fx.pause, Vec::<String>::new());

    // Timer at the old deadline is a no-op while back in InCall.
    let fx = focus.on_timer(&desktop_snapshot(true), &paused, at(2_800));
    assert_eq!(fx.play, Vec::<String>::new());

    // Real call end resumes after full debounce.
    focus.on_pipewire(&desktop_snapshot(false), &paused, at(4_000));
    let fx = focus.on_timer(
        &desktop_snapshot(false),
        &paused,
        at(4_000) + CALL_END_DEBOUNCE,
    );
    assert_eq!(fx.play, vec!["org.mpris.MediaPlayer2.music"]);
}

#[test]
fn bluetooth_hfp_waits_for_a2dp_and_holds_avrcp_guard() {
    let mut focus = CallFocus::default();
    let playing = vec![player(
        "org.mpris.MediaPlayer2.music",
        PlaybackStatus::Playing,
    )];
    let paused = vec![player(
        "org.mpris.MediaPlayer2.music",
        PlaybackStatus::Paused,
    )];

    // Call starts on BT A2DP, then WirePlumber switches to HFP 500 ms later.
    let fx = focus.on_pipewire(&bt_snapshot(true, BtMode::A2dp, true), &playing, at(1_000));
    assert_eq!(fx.pause, vec!["org.mpris.MediaPlayer2.music"]);
    focus.on_players(&paused, at(1_100));
    focus.on_pipewire(&bt_snapshot(true, BtMode::Hfp, true), &paused, at(1_500));

    // Call ends while headset is still in HFP.
    let fx = focus.on_pipewire(&bt_snapshot(false, BtMode::Hfp, true), &paused, at(5_000));
    assert_eq!(fx.play, Vec::<String>::new());
    assert!(fx.suppress_avrcp_play);
    assert_eq!(fx.next_deadline, Some(at(5_000) + HFP_RESTORE_TIMEOUT));

    // 4 seconds later, HFP exits to A2DP; output is momentarily not ready, then ready.
    let fx = focus.on_pipewire(&bt_snapshot(false, BtMode::A2dp, false), &paused, at(9_000));
    assert_eq!(fx.play, Vec::<String>::new());
    assert!(fx.suppress_avrcp_play);

    let fx = focus.on_pipewire(&bt_snapshot(false, BtMode::A2dp, true), &paused, at(9_100));
    assert_eq!(fx.play, Vec::<String>::new());
    assert!(fx.suppress_avrcp_play);
    assert_eq!(fx.next_deadline, Some(at(9_100) + POST_A2DP_SETTLE));

    // After POST_A2DP_SETTLE, player resumes while AVRCP guard stays active until t=9000+2500.
    let fx = focus.on_timer(
        &bt_snapshot(false, BtMode::A2dp, true),
        &paused,
        at(9_100) + POST_A2DP_SETTLE,
    );
    assert_eq!(fx.play, vec!["org.mpris.MediaPlayer2.music"]);
    assert!(fx.suppress_avrcp_play);
    assert_eq!(fx.next_deadline, Some(at(9_000) + AVRCP_GUARD));

    // When AVRCP guard expires, SuppressAvrcpPlay clears.
    let fx = focus.on_timer(
        &bt_snapshot(false, BtMode::A2dp, true),
        &playing,
        at(9_000) + AVRCP_GUARD,
    );
    assert!(!fx.suppress_avrcp_play);
    assert_eq!(fx.next_deadline, None);
}

#[test]
fn bluetooth_disconnect_mid_call_does_not_resume_onto_speakers() {
    let mut focus = CallFocus::default();
    let playing = vec![player(
        "org.mpris.MediaPlayer2.music",
        PlaybackStatus::Playing,
    )];
    let paused = vec![player(
        "org.mpris.MediaPlayer2.music",
        PlaybackStatus::Paused,
    )];

    focus.on_pipewire(&bt_snapshot(true, BtMode::Hfp, true), &playing, at(1_000));
    focus.on_players(&paused, at(1_100));

    // Headset disconnects and call ends; fallback speakers are ready.
    let fx = focus.on_pipewire(
        &bt_snapshot(false, BtMode::Disconnected, true),
        &paused,
        at(3_000),
    );
    assert_eq!(fx.play, Vec::<String>::new());
    let fx = focus.on_timer(
        &bt_snapshot(false, BtMode::Disconnected, true),
        &paused,
        at(3_000) + CALL_END_DEBOUNCE,
    );
    assert_eq!(fx.play, Vec::<String>::new());
    assert!(!fx.suppress_avrcp_play);
}

#[test]
fn recovers_player_paused_by_hfp_teardown_inside_recent_window_but_not_older_pauses() {
    let mut focus = CallFocus::default();
    let old_playing = vec![
        player("org.mpris.MediaPlayer2.old", PlaybackStatus::Playing),
        player("org.mpris.MediaPlayer2.recent", PlaybackStatus::Playing),
    ];
    focus.on_players(&old_playing, at(1_000));

    // `old` is paused long before the call (> RECENT_PLAY_WINDOW).
    let old_paused = vec![
        player("org.mpris.MediaPlayer2.old", PlaybackStatus::Paused),
        player("org.mpris.MediaPlayer2.recent", PlaybackStatus::Playing),
    ];
    focus.on_players(&old_paused, at(1_200));

    // 2 seconds later, `recent` is paused right as HFP teardown hits, 100 ms before call detection.
    let both_paused = vec![
        player("org.mpris.MediaPlayer2.old", PlaybackStatus::Paused),
        player("org.mpris.MediaPlayer2.recent", PlaybackStatus::Paused),
    ];
    focus.on_players(&both_paused, at(3_200));
    let fx = focus.on_pipewire(
        &bt_snapshot(true, BtMode::Hfp, true),
        &both_paused,
        at(3_300),
    );
    assert_eq!(fx.pause, Vec::<String>::new());

    // Call ends and HFP restores to A2DP: only `recent` resumes.
    focus.on_pipewire(
        &bt_snapshot(false, BtMode::Hfp, true),
        &both_paused,
        at(5_000),
    );
    focus.on_pipewire(
        &bt_snapshot(false, BtMode::A2dp, true),
        &both_paused,
        at(9_000),
    );
    let fx = focus.on_timer(
        &bt_snapshot(false, BtMode::A2dp, true),
        &both_paused,
        at(9_000) + POST_A2DP_SETTLE,
    );
    assert_eq!(fx.play, vec!["org.mpris.MediaPlayer2.recent"]);
}

#[test]
fn pipewire_lost_resets_state_and_clears_avrcp_suppression() {
    let mut focus = CallFocus::default();
    let playing = vec![player(
        "org.mpris.MediaPlayer2.music",
        PlaybackStatus::Playing,
    )];
    let paused = vec![player(
        "org.mpris.MediaPlayer2.music",
        PlaybackStatus::Paused,
    )];

    let fx = focus.on_pipewire(&bt_snapshot(true, BtMode::Hfp, true), &playing, at(1_000));
    assert!(fx.suppress_avrcp_play);

    let fx = focus.on_pipewire_lost();
    assert!(!fx.suppress_avrcp_play);
    assert_eq!(fx.play, Vec::<String>::new());
    assert_eq!(fx.next_deadline, None);

    // PipeWire returns idle: nothing is resumed.
    let fx = focus.on_pipewire(&bt_snapshot(false, BtMode::A2dp, true), &paused, at(2_000));
    assert_eq!(fx.play, Vec::<String>::new());
    assert!(!fx.suppress_avrcp_play);
}

#[test]
fn non_call_hfp_exit_still_arms_avrcp_guard() {
    let mut focus = CallFocus::default();
    let paused = vec![player(
        "org.mpris.MediaPlayer2.music",
        PlaybackStatus::Paused,
    )];

    focus.on_pipewire(&bt_snapshot(false, BtMode::Hfp, true), &paused, at(1_000));
    let fx = focus.on_pipewire(&bt_snapshot(false, BtMode::A2dp, true), &paused, at(2_000));
    assert!(fx.suppress_avrcp_play);
    assert_eq!(fx.next_deadline, Some(at(2_000) + AVRCP_GUARD));

    let fx = focus.on_timer(
        &bt_snapshot(false, BtMode::A2dp, true),
        &paused,
        at(2_000) + AVRCP_GUARD,
    );
    assert!(!fx.suppress_avrcp_play);
}

#[test]
fn skips_mpris_players_matching_active_call_client_by_pid_or_flatpak_id() {
    let mut focus = CallFocus::default();
    let snapshot = CallSnapshot {
        call_clients: vec![
            CallClient {
                pid: Some(9000),
                sandboxed: None,
                app_id: Some("org.example.NativeCall".to_owned()),
            },
            CallClient {
                pid: Some(9100),
                sandboxed: Some("org.example.FlatpakCall".to_owned()),
                app_id: Some("org.example.FlatpakCall".to_owned()),
            },
        ],
        bluez_hfp_devices: Vec::new(),
        bluez_devices: Vec::new(),
        default_output_device: Some(1),
        default_output_ready: true,
    };
    let same_pid = PlayerSnapshot {
        pid: Some(9000),
        ..player(
            "org.mpris.MediaPlayer2.native_call",
            PlaybackStatus::Playing,
        )
    };
    let same_flatpak = PlayerSnapshot {
        pid: Some(9101),
        flatpak_id: Some("org.example.FlatpakCall".to_owned()),
        ..player(
            "org.mpris.MediaPlayer2.flatpak_call",
            PlaybackStatus::Playing,
        )
    };
    let unrelated = player("org.mpris.MediaPlayer2.music", PlaybackStatus::Playing);

    let fx = focus.on_pipewire(&snapshot, &[same_pid, same_flatpak, unrelated], at(1_000));
    assert_eq!(
        fx.pause,
        vec!["org.mpris.MediaPlayer2.music"],
        "players matching an active call client by pid or flatpak_id must not be paused"
    );
}
