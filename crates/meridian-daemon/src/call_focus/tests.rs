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

    // After POST_A2DP_SETTLE, player resumes while AVRCP guard stays active until t=9000+AVRCP_GUARD.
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

fn desktop_entry(id: &str, body: &str) -> meridian_desktop::DesktopEntry {
    let keyfile = meridian_desktop::KeyFile::parse(body);
    meridian_desktop::DesktopEntry::of(id, Path::new("/applications").join(id).as_path(), keyfile)
        .expect("desktop entry parses")
}

#[test]
fn browser_apps_in_collects_web_browser_desktop_entries_and_excludes_others() {
    let entries = vec![
        desktop_entry(
            "org.example.WebSurf.desktop",
            "[Desktop Entry]\nType=Application\nName=WebSurf\nExec=/usr/bin/websurf %u\n\
             StartupWMClass=websurf-main\nCategories=Network;WebBrowser;\n",
        ),
        desktop_entry(
            "org.example.BoxedBrowser.desktop",
            "[Desktop Entry]\nType=Application\nName=Boxed\nExec=flatpak run org.example.BoxedBrowser\n\
             Categories=Network;WebBrowser;\n",
        ),
        desktop_entry(
            "org.example.VoiceCall.desktop",
            "[Desktop Entry]\nType=Application\nName=VoiceCall\nExec=/usr/bin/voice-call\n\
             Categories=Network;InstantMessaging;\n",
        ),
    ];

    let browsers = browser_apps_in(&entries);
    assert!(browsers.contains("org.example.websurf"));
    assert!(browsers.contains("websurf"));
    assert!(browsers.contains("websurf-main"));
    assert!(browsers.contains("org.example.boxedbrowser"));
    assert!(browsers.contains("boxedbrowser"));
    assert!(!browsers.contains("flatpak"));
    assert!(!browsers.contains("org.example.voicecall"));
    assert!(!browsers.contains("voice-call"));
}

#[test]
fn pauses_browser_mpris_player_even_when_call_shares_browser_pid_or_flatpak_id() {
    let entries = vec![
        desktop_entry(
            "org.example.WebSurf.desktop",
            "[Desktop Entry]\nType=Application\nName=WebSurf\nExec=/usr/bin/websurf %u\n\
             Categories=Network;WebBrowser;\n",
        ),
        desktop_entry(
            "org.example.BoxedBrowser.desktop",
            "[Desktop Entry]\nType=Application\nName=Boxed\nExec=flatpak run org.example.BoxedBrowser\n\
             Categories=Network;WebBrowser;\n",
        ),
    ];
    let mut focus = CallFocus::default();
    focus.set_browser_apps(browser_apps_in(&entries));

    let snapshot = CallSnapshot {
        call_clients: vec![
            CallClient {
                pid: Some(5000),
                sandboxed: None,
                app_id: Some("websurf".to_owned()),
            },
            CallClient {
                pid: Some(5100),
                sandboxed: Some("org.example.BoxedBrowser".to_owned()),
                app_id: Some("org.example.BoxedBrowser".to_owned()),
            },
            CallClient {
                pid: Some(5200),
                sandboxed: None,
                app_id: Some("org.example.VoiceCall".to_owned()),
            },
        ],
        bluez_hfp_devices: Vec::new(),
        bluez_devices: Vec::new(),
        default_output_device: Some(1),
        default_output_ready: true,
    };
    let native_browser = PlayerSnapshot {
        pid: Some(5000),
        desktop_entry: String::new(),
        ..player(
            "org.mpris.MediaPlayer2.websurf.instance_1_52",
            PlaybackStatus::Playing,
        )
    };
    let flatpak_browser = PlayerSnapshot {
        pid: Some(5101),
        flatpak_id: Some("org.example.BoxedBrowser".to_owned()),
        desktop_entry: "org.example.BoxedBrowser".to_owned(),
        ..player(
            "org.mpris.MediaPlayer2.boxed.instance5101",
            PlaybackStatus::Playing,
        )
    };
    let non_browser_call = PlayerSnapshot {
        pid: Some(5200),
        desktop_entry: "org.example.VoiceCall".to_owned(),
        ..player("org.mpris.MediaPlayer2.voice_call", PlaybackStatus::Playing)
    };

    let fx = focus.on_pipewire(
        &snapshot,
        &[native_browser, flatpak_browser, non_browser_call],
        at(1_000),
    );
    assert_eq!(
        fx.pause,
        vec![
            "org.mpris.MediaPlayer2.websurf.instance_1_52",
            "org.mpris.MediaPlayer2.boxed.instance5101",
        ]
    );
}

#[test]
fn reentering_call_from_settling_pauses_newly_playing_players() {
    let mut focus = CallFocus::default();
    let initial = vec![
        player("org.mpris.MediaPlayer2.first", PlaybackStatus::Playing),
        player("org.mpris.MediaPlayer2.second", PlaybackStatus::Paused),
    ];

    let fx = focus.on_pipewire(&desktop_snapshot(true), &initial, at(1_000));
    assert_eq!(fx.pause, vec!["org.mpris.MediaPlayer2.first"]);

    let first_paused = vec![
        player("org.mpris.MediaPlayer2.first", PlaybackStatus::Paused),
        player("org.mpris.MediaPlayer2.second", PlaybackStatus::Paused),
    ];
    focus.on_players(&first_paused, at(1_100));
    focus.on_pipewire(&desktop_snapshot(false), &first_paused, at(2_000));

    // A second player starts while CallFocus is still settling.
    let second_playing = vec![
        player("org.mpris.MediaPlayer2.first", PlaybackStatus::Paused),
        player("org.mpris.MediaPlayer2.second", PlaybackStatus::Playing),
    ];
    focus.on_players(&second_playing, at(2_200));

    let fx = focus.on_pipewire(&desktop_snapshot(true), &second_playing, at(2_300));
    assert_eq!(fx.pause, vec!["org.mpris.MediaPlayer2.second"]);
    assert_eq!(fx.play, Vec::<String>::new());

    let both_paused = vec![
        player("org.mpris.MediaPlayer2.first", PlaybackStatus::Paused),
        player("org.mpris.MediaPlayer2.second", PlaybackStatus::Paused),
    ];
    focus.on_players(&both_paused, at(2_400));

    focus.on_pipewire(&desktop_snapshot(false), &both_paused, at(3_000));
    let fx = focus.on_timer(
        &desktop_snapshot(false),
        &both_paused,
        at(3_000) + CALL_END_DEBOUNCE,
    );
    assert_eq!(
        fx.play,
        vec![
            "org.mpris.MediaPlayer2.first",
            "org.mpris.MediaPlayer2.second",
        ]
    );
}

#[test]
fn hfp_restore_timeout_while_hfp_still_active_stays_paused() {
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
    let fx = focus.on_pipewire(&bt_snapshot(false, BtMode::Hfp, true), &paused, at(5_000));
    assert_eq!(fx.next_deadline, Some(at(5_000) + HFP_RESTORE_TIMEOUT));

    // Timeout elapses while the headset is still in HFP: do not resume into mono HFP,
    // and keep AVRCP play suppressed for AVRCP_GUARD while the headset remains connected.
    let timeout_at = at(5_000) + HFP_RESTORE_TIMEOUT;
    let fx = focus.on_timer(&bt_snapshot(false, BtMode::Hfp, true), &paused, timeout_at);
    assert_eq!(fx.play, Vec::<String>::new());
    assert!(fx.suppress_avrcp_play);
    assert_eq!(fx.next_deadline, Some(timeout_at + AVRCP_GUARD));

    let fx = focus.on_timer(
        &bt_snapshot(false, BtMode::Hfp, true),
        &paused,
        timeout_at + AVRCP_GUARD,
    );
    assert!(!fx.suppress_avrcp_play);
    assert_eq!(fx.next_deadline, None);

    // Same when PipeWire delivers an update at or past the timeout while still in HFP.
    let mut focus_pw = CallFocus::default();
    focus_pw.on_pipewire(&bt_snapshot(true, BtMode::Hfp, true), &playing, at(1_000));
    focus_pw.on_players(&paused, at(1_100));
    focus_pw.on_pipewire(&bt_snapshot(false, BtMode::Hfp, true), &paused, at(5_000));
    let fx = focus_pw.on_pipewire(&bt_snapshot(false, BtMode::Hfp, true), &paused, timeout_at);
    assert_eq!(fx.play, Vec::<String>::new());
    assert!(fx.suppress_avrcp_play);
    assert_eq!(fx.next_deadline, Some(timeout_at + AVRCP_GUARD));
}

#[test]
fn manual_pause_before_hfp_entry_is_not_resumed_after_call() {
    let mut focus = CallFocus::default();
    let playing = vec![player(
        "org.mpris.MediaPlayer2.music",
        PlaybackStatus::Playing,
    )];
    let paused = vec![player(
        "org.mpris.MediaPlayer2.music",
        PlaybackStatus::Paused,
    )];

    focus.on_players(&playing, at(1_000));
    // User manually pauses 300 ms before accepting the call and entering HFP.
    focus.on_players(&paused, at(2_000));
    let fx = focus.on_pipewire(&bt_snapshot(true, BtMode::Hfp, true), &paused, at(2_300));
    assert_eq!(fx.pause, Vec::<String>::new());

    focus.on_pipewire(&bt_snapshot(false, BtMode::Hfp, true), &paused, at(5_000));
    focus.on_pipewire(&bt_snapshot(false, BtMode::A2dp, true), &paused, at(9_000));
    let fx = focus.on_timer(
        &bt_snapshot(false, BtMode::A2dp, true),
        &paused,
        at(9_000) + POST_A2DP_SETTLE,
    );
    assert_eq!(
        fx.play,
        Vec::<String>::new(),
        "a player manually paused before HFP entry must stay paused after the call"
    );
}

#[test]
fn hfp_teardown_pause_after_hfp_entry_before_call_still_recovers() {
    let mut focus = CallFocus::default();
    let playing = vec![player(
        "org.mpris.MediaPlayer2.music",
        PlaybackStatus::Playing,
    )];
    let paused = vec![player(
        "org.mpris.MediaPlayer2.music",
        PlaybackStatus::Paused,
    )];

    focus.on_players(&playing, at(1_000));
    // PipeWire reports HFP entry first, WirePlumber pauses MPRIS 120 ms later,
    // and the call stream finishes linking 180 ms after that.
    focus.on_pipewire(&bt_snapshot(false, BtMode::Hfp, true), &playing, at(2_000));
    focus.on_players(&paused, at(2_120));
    let fx = focus.on_pipewire(&bt_snapshot(true, BtMode::Hfp, true), &paused, at(2_300));
    assert_eq!(fx.pause, Vec::<String>::new());

    focus.on_pipewire(&bt_snapshot(false, BtMode::Hfp, true), &paused, at(5_000));
    focus.on_pipewire(&bt_snapshot(false, BtMode::A2dp, true), &paused, at(9_000));
    let fx = focus.on_timer(
        &bt_snapshot(false, BtMode::A2dp, true),
        &paused,
        at(9_000) + POST_A2DP_SETTLE,
    );
    assert_eq!(fx.play, vec!["org.mpris.MediaPlayer2.music"]);
}

#[test]
fn manual_pause_after_mid_call_resume_is_not_readopted_on_settling_reentry() {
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
    focus.on_players(&paused, at(1_050));
    // User manually resumes mid-call, then manually pauses again.
    focus.on_players(&playing, at(1_100));
    focus.on_players(&paused, at(1_200));
    // Brief call drop into Settling and re-entry while still within the same HFP session.
    focus.on_pipewire(&bt_snapshot(false, BtMode::Hfp, true), &paused, at(1_300));
    focus.on_pipewire(&bt_snapshot(true, BtMode::Hfp, true), &paused, at(1_400));

    focus.on_pipewire(&bt_snapshot(false, BtMode::Hfp, true), &paused, at(5_000));
    focus.on_pipewire(&bt_snapshot(false, BtMode::A2dp, true), &paused, at(9_000));
    let fx = focus.on_timer(
        &bt_snapshot(false, BtMode::A2dp, true),
        &paused,
        at(9_000) + POST_A2DP_SETTLE,
    );
    assert_eq!(
        fx.play,
        Vec::<String>::new(),
        "settling re-entry in the same HFP session must not re-adopt a manually paused player"
    );
}

#[test]
fn non_hfp_bluetooth_call_end_arms_avrcp_guard() {
    let mut focus = CallFocus::default();
    let paused = vec![player(
        "org.mpris.MediaPlayer2.music",
        PlaybackStatus::Paused,
    )];

    focus.on_players(&paused, at(1_000));
    let fx = focus.on_pipewire(&bt_snapshot(true, BtMode::A2dp, true), &paused, at(2_000));
    assert_eq!(fx.pause, Vec::<String>::new());
    assert!(fx.suppress_avrcp_play);

    let fx = focus.on_pipewire(&bt_snapshot(false, BtMode::A2dp, true), &paused, at(4_000));
    assert_eq!(fx.next_deadline, Some(at(4_000) + CALL_END_DEBOUNCE));

    let settled_at = at(4_000) + CALL_END_DEBOUNCE;
    let fx = focus.on_timer(&bt_snapshot(false, BtMode::A2dp, true), &paused, settled_at);
    assert_eq!(fx.play, Vec::<String>::new());
    assert!(
        fx.suppress_avrcp_play,
        "AVRCP guard must stay armed after a Bluetooth call ends on A2DP"
    );
    assert_eq!(fx.next_deadline, Some(settled_at + AVRCP_GUARD));

    let fx = focus.on_timer(
        &bt_snapshot(false, BtMode::A2dp, true),
        &paused,
        settled_at + AVRCP_GUARD,
    );
    assert!(!fx.suppress_avrcp_play);
    assert_eq!(fx.next_deadline, None);
}

#[test]
fn brief_hfp_before_non_hfp_call_does_not_adopt_paused_player() {
    let mut focus = CallFocus::default();
    let playing = vec![player(
        "org.mpris.MediaPlayer2.music",
        PlaybackStatus::Playing,
    )];
    let paused = vec![player(
        "org.mpris.MediaPlayer2.music",
        PlaybackStatus::Paused,
    )];

    focus.on_players(&playing, at(1_000));
    // Brief HFP probe enters and exits without a call.
    focus.on_pipewire(&bt_snapshot(false, BtMode::Hfp, true), &playing, at(2_000));
    focus.on_pipewire(&bt_snapshot(false, BtMode::A2dp, true), &playing, at(2_100));
    // User manually pauses playback 200 ms after the ended HFP probe, then accepts
    // a non-HFP call within RECENT_PLAY_WINDOW.
    focus.on_players(&paused, at(2_200));
    let fx = focus.on_pipewire(&bt_snapshot(true, BtMode::A2dp, true), &paused, at(2_500));
    assert_eq!(fx.pause, Vec::<String>::new());

    focus.on_pipewire(&bt_snapshot(false, BtMode::A2dp, true), &paused, at(5_000));
    let fx = focus.on_timer(
        &bt_snapshot(false, BtMode::A2dp, true),
        &paused,
        at(5_000) + CALL_END_DEBOUNCE,
    );
    assert_eq!(
        fx.play,
        Vec::<String>::new(),
        "a prior ended HFP transition must not adopt a paused player for a later non-HFP call"
    );
}

#[test]
fn expired_pauses_prune_and_player_maps_enforce_max_tracked_players() {
    let mut focus = CallFocus::default();
    let playing_64: Vec<PlayerSnapshot> = (0..MAX_TRACKED_PLAYERS)
        .map(|i| {
            player(
                &format!("org.mpris.MediaPlayer2.p{i}"),
                PlaybackStatus::Playing,
            )
        })
        .collect();
    let paused_64: Vec<PlayerSnapshot> = (0..MAX_TRACKED_PLAYERS)
        .map(|i| {
            player(
                &format!("org.mpris.MediaPlayer2.p{i}"),
                PlaybackStatus::Paused,
            )
        })
        .collect();

    focus.on_players(&playing_64, at(1_000));
    focus.on_players(&paused_64, at(1_100));
    assert_eq!(focus.recently_paused.len(), MAX_TRACKED_PLAYERS);

    // After RECENT_PLAY_WINDOW expires, prune_expired clears stale recently_paused entries.
    let t_after = at(1_100) + RECENT_PLAY_WINDOW + Duration::from_millis(200);
    focus.on_players(&paused_64, t_after);
    assert_eq!(focus.recently_paused.len(), 0);
}

#[test]
fn pause_active_last_status_and_adopt_hfp_cap_at_max_tracked_players() {
    let mut focus = CallFocus::default();
    let playing_65: Vec<PlayerSnapshot> = (0..=MAX_TRACKED_PLAYERS)
        .map(|i| {
            player(
                &format!("org.mpris.MediaPlayer2.p{i}"),
                PlaybackStatus::Playing,
            )
        })
        .collect();
    let fx = focus.on_pipewire(&desktop_snapshot(true), &playing_65, at(1_000));
    assert_eq!(fx.pause.len(), MAX_TRACKED_PLAYERS);

    // last_status caps at MAX_TRACKED_PLAYERS, so the 65th player has no tracked Playing->Paused transition.
    let mut focus_last = CallFocus::default();
    focus_last.on_players(&playing_65, at(1_000));
    let last_paused: Vec<PlayerSnapshot> = playing_65
        .iter()
        .enumerate()
        .map(|(i, p)| PlayerSnapshot {
            status: if i == MAX_TRACKED_PLAYERS {
                PlaybackStatus::Paused
            } else {
                PlaybackStatus::Stopped
            },
            ..p.clone()
        })
        .collect();
    focus_last.on_players(&last_paused, at(1_100));
    focus_last.on_pipewire(
        &bt_snapshot(true, BtMode::Hfp, true),
        &last_paused,
        at(1_150),
    );
    focus_last.on_pipewire(
        &bt_snapshot(false, BtMode::Hfp, true),
        &last_paused,
        at(2_000),
    );
    focus_last.on_pipewire(
        &bt_snapshot(false, BtMode::A2dp, true),
        &last_paused,
        at(2_500),
    );
    let fx = focus_last.on_timer(
        &bt_snapshot(false, BtMode::A2dp, true),
        &last_paused,
        at(2_500) + POST_A2DP_SETTLE,
    );
    assert_eq!(fx.play, Vec::<String>::new());

    // When paused_by_us is already full from 64 playing players, HFP adoption does not exceed the cap.
    let mut focus_adopt = CallFocus::default();
    let hfp_player = player("org.mpris.MediaPlayer2.hfp", PlaybackStatus::Playing);
    focus_adopt.on_players(std::slice::from_ref(&hfp_player), at(1_000));
    let hfp_paused = player("org.mpris.MediaPlayer2.hfp", PlaybackStatus::Paused);
    focus_adopt.on_players(std::slice::from_ref(&hfp_paused), at(1_100));
    let mut combined: Vec<PlayerSnapshot> = (0..MAX_TRACKED_PLAYERS)
        .map(|i| {
            player(
                &format!("org.mpris.MediaPlayer2.p{i}"),
                PlaybackStatus::Playing,
            )
        })
        .collect();
    combined.push(hfp_paused);
    focus_adopt.on_pipewire(&bt_snapshot(true, BtMode::Hfp, true), &combined, at(1_150));
    let all_paused: Vec<PlayerSnapshot> = combined
        .into_iter()
        .map(|mut p| {
            p.status = PlaybackStatus::Paused;
            p
        })
        .collect();
    focus_adopt.on_players(&all_paused, at(1_200));
    focus_adopt.on_pipewire(
        &bt_snapshot(false, BtMode::Hfp, true),
        &all_paused,
        at(2_000),
    );
    focus_adopt.on_pipewire(
        &bt_snapshot(false, BtMode::A2dp, true),
        &all_paused,
        at(2_500),
    );
    let fx = focus_adopt.on_timer(
        &bt_snapshot(false, BtMode::A2dp, true),
        &all_paused,
        at(2_500) + POST_A2DP_SETTLE,
    );
    assert_eq!(fx.play.len(), MAX_TRACKED_PLAYERS);
    assert!(!fx.play.iter().any(|p| p == "org.mpris.MediaPlayer2.hfp"));
}

#[test]
fn waiting_hfp_timeout_preserves_existing_active_avrcp_guard() {
    let mut focus = CallFocus::default();
    let paused = vec![player(
        "org.mpris.MediaPlayer2.music",
        PlaybackStatus::Paused,
    )];
    let dual_hfp = CallSnapshot {
        call_clients: vec![call_client()],
        bluez_hfp_devices: vec![10, 11],
        bluez_devices: vec![10, 11],
        default_output_device: Some(10),
        default_output_ready: true,
    };
    focus.on_pipewire(&dual_hfp, &paused, at(1_000));

    let settling_both = CallSnapshot {
        call_clients: Vec::new(),
        ..dual_hfp.clone()
    };
    focus.on_pipewire(&settling_both, &paused, at(5_000));

    // Device 11 exits HFP to A2DP 1 s before device 10's HFP timeout, arming AVRCP_GUARD.
    let guard_armed_at = (at(5_000) + HFP_RESTORE_TIMEOUT)
        .checked_sub(Duration::from_secs(1))
        .unwrap();
    let one_hfp = CallSnapshot {
        call_clients: Vec::new(),
        bluez_hfp_devices: vec![10],
        bluez_devices: vec![10, 11],
        default_output_device: Some(10),
        default_output_ready: true,
    };
    focus.on_pipewire(&one_hfp, &paused, guard_armed_at);

    let timeout_at = at(5_000) + HFP_RESTORE_TIMEOUT;
    let fx = focus.on_timer(&one_hfp, &paused, timeout_at);
    assert!(fx.suppress_avrcp_play);
    assert_eq!(
        fx.next_deadline,
        Some(guard_armed_at + AVRCP_GUARD),
        "timeout must not extend an already active AVRCP guard"
    );
}

#[test]
fn browser_apps_in_includes_distinct_program_basename_and_skips_generic_stems() {
    let entries = vec![
        desktop_entry(
            "org.example.App.desktop",
            "[Desktop Entry]\nType=Application\nName=Surf\nExec=/usr/bin/surf-bin %u\n\
             Categories=Network;WebBrowser;\n",
        ),
        desktop_entry(
            "org.example.Generic.desktop",
            "[Desktop Entry]\nType=Application\nName=Generic\nExec=/usr/bin/browser %u\n\
             Categories=Network;WebBrowser;\n",
        ),
    ];
    let browsers = browser_apps_in(&entries);
    assert!(browsers.contains("surf-bin"));
    assert!(!browsers.contains("browser"));
}

#[test]
fn browser_matching_checks_isolated_identifiers_and_pauses_flatpak_music() {
    let mut focus = CallFocus::default();
    focus.set_browser_apps(HashSet::from([
        "org.example.app".to_owned(),
        "surf-bin".to_owned(),
    ]));
    let snapshot = CallSnapshot {
        call_clients: vec![
            CallClient {
                pid: Some(5000),
                sandboxed: None,
                app_id: Some("surf-bin".to_owned()),
            },
            CallClient {
                pid: Some(5100),
                sandboxed: Some("org.example.App".to_owned()),
                app_id: Some("org.example.App".to_owned()),
            },
        ],
        default_output_device: Some(1),
        default_output_ready: true,
        ..CallSnapshot::default()
    };
    let desktop_only = PlayerSnapshot {
        pid: Some(5000),
        flatpak_id: None,
        desktop_entry: "org.example.App".to_owned(),
        ..player(
            "org.mpris.MediaPlayer2.unmatched_a",
            PlaybackStatus::Playing,
        )
    };
    let flatpak_only = PlayerSnapshot {
        pid: Some(5101),
        flatpak_id: Some("org.example.App".to_owned()),
        desktop_entry: String::new(),
        ..player(
            "org.mpris.MediaPlayer2.unmatched_b",
            PlaybackStatus::Playing,
        )
    };
    let flatpak_music = PlayerSnapshot {
        pid: Some(5200),
        flatpak_id: Some("org.example.Music".to_owned()),
        desktop_entry: "org.example.Music".to_owned(),
        ..player("org.mpris.MediaPlayer2.music", PlaybackStatus::Playing)
    };
    let fx = focus.on_pipewire(
        &snapshot,
        &[desktop_only, flatpak_only, flatpak_music],
        at(1_000),
    );
    assert_eq!(
        fx.pause,
        vec![
            "org.mpris.MediaPlayer2.unmatched_a",
            "org.mpris.MediaPlayer2.unmatched_b",
            "org.mpris.MediaPlayer2.music",
        ]
    );
}

#[test]
fn avrcp_guard_arms_when_call_switches_to_bt_output_or_uses_bt_hfp_mic() {
    let paused = vec![player(
        "org.mpris.MediaPlayer2.music",
        PlaybackStatus::Paused,
    )];

    // Starts on speakers, switches default output to BT A2DP before settling.
    let mut focus_out = CallFocus::default();
    focus_out.on_pipewire(&desktop_snapshot(true), &paused, at(1_000));
    let bt_end = CallSnapshot {
        call_clients: Vec::new(),
        bluez_hfp_devices: Vec::new(),
        bluez_devices: vec![10],
        default_output_device: Some(10),
        default_output_ready: true,
    };
    focus_out.on_pipewire(&bt_end, &paused, at(2_000));
    let fx = focus_out.on_timer(&bt_end, &paused, at(2_000) + CALL_END_DEBOUNCE);
    assert!(fx.suppress_avrcp_play);

    // Starts on speakers with BT HFP mic while speakers remain default output.
    let mut focus_hfp = CallFocus::default();
    let hfp_mic = CallSnapshot {
        call_clients: vec![call_client()],
        bluez_hfp_devices: vec![10],
        bluez_devices: vec![10],
        default_output_device: Some(1),
        default_output_ready: true,
    };
    focus_hfp.on_pipewire(&hfp_mic, &paused, at(1_000));
    let hfp_end = CallSnapshot {
        call_clients: Vec::new(),
        ..hfp_mic
    };
    focus_hfp.on_pipewire(&hfp_end, &paused, at(2_000));
    let fx = focus_hfp.on_timer(&hfp_end, &paused, at(2_000) + HFP_RESTORE_TIMEOUT);
    assert!(fx.suppress_avrcp_play);
}

#[test]
fn reconcile_pause_grace_and_resume_respect_status_and_can_play() {
    let playing = vec![player(
        "org.mpris.MediaPlayer2.music",
        PlaybackStatus::Playing,
    )];
    let paused = vec![player(
        "org.mpris.MediaPlayer2.music",
        PlaybackStatus::Paused,
    )];

    // Still Playing inside PAUSE_CONFIRM_GRACE, then confirms Paused -> resumes.
    let mut within = CallFocus::default();
    within.on_pipewire(&desktop_snapshot(true), &playing, at(1_000));
    within.on_players(
        &playing,
        (at(1_000) + PAUSE_CONFIRM_GRACE)
            .checked_sub(Duration::from_millis(100))
            .unwrap(),
    );
    within.on_players(&paused, at(1_000) + PAUSE_CONFIRM_GRACE);
    within.on_pipewire(&desktop_snapshot(false), &paused, at(3_000));
    let fx = within.on_timer(
        &desktop_snapshot(false),
        &paused,
        at(3_000) + CALL_END_DEBOUNCE,
    );
    assert_eq!(fx.play, vec!["org.mpris.MediaPlayer2.music"]);

    // Still Playing at exact PAUSE_CONFIRM_GRACE -> dropped and never resumed.
    let mut expired = CallFocus::default();
    expired.on_pipewire(&desktop_snapshot(true), &playing, at(1_000));
    expired.on_players(&playing, at(1_000) + PAUSE_CONFIRM_GRACE);
    expired.on_players(
        &paused,
        at(1_000) + PAUSE_CONFIRM_GRACE + Duration::from_millis(100),
    );
    expired.on_pipewire(&desktop_snapshot(false), &paused, at(3_000));
    let fx = expired.on_timer(
        &desktop_snapshot(false),
        &paused,
        at(3_000) + CALL_END_DEBOUNCE,
    );
    assert_eq!(fx.play, Vec::<String>::new());

    // Cannot resume when can_play becomes false.
    let mut no_play = CallFocus::default();
    no_play.on_pipewire(&desktop_snapshot(true), &playing, at(1_000));
    let unplayable = vec![PlayerSnapshot {
        can_play: false,
        ..player("org.mpris.MediaPlayer2.music", PlaybackStatus::Paused)
    }];
    no_play.on_players(&unplayable, at(1_100));
    no_play.on_pipewire(&desktop_snapshot(false), &unplayable, at(2_000));
    let fx = no_play.on_timer(
        &desktop_snapshot(false),
        &unplayable,
        at(2_000) + CALL_END_DEBOUNCE,
    );
    assert_eq!(fx.play, Vec::<String>::new());

    // If our player is still Playing within grace when settling finishes alongside
    // another paused player, do not emit play for our still-playing player.
    let mut quick = CallFocus::default();
    let pair = vec![
        player("org.mpris.MediaPlayer2.music", PlaybackStatus::Playing),
        player("org.mpris.MediaPlayer2.other", PlaybackStatus::Paused),
    ];
    quick.on_pipewire(&desktop_snapshot(true), &pair, at(1_000));
    quick.on_pipewire(&desktop_snapshot(false), &pair, at(1_050));
    let fx = quick.on_timer(
        &desktop_snapshot(false),
        &pair,
        at(1_050) + CALL_END_DEBOUNCE,
    );
    assert_eq!(fx.play, Vec::<String>::new());
}
