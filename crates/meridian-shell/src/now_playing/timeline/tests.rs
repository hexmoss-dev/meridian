use super::*;

fn track(title: &str, length: i64, can_seek: bool) -> Playing {
    Playing {
        player: "org.mpris.MediaPlayer2.browser".to_owned(),
        identity: "Browser".to_owned(),
        desktop_entry: "org.example.browser".to_owned(),
        track_id: format!("/track/{title}"),
        title: title.to_owned(),
        artist: "Artist".to_owned(),
        playing: true,
        can_play_pause: true,
        can_seek,
        length,
        rate_millis: Some(1000),
        ..Playing::default()
    }
}

#[test]
fn scrubbing_updates_display_without_flooding_dbus_or_jumping_back() {
    let t0 = Instant::now();
    let mut timeline = Timeline::new(t0);
    let song = track("Song A", 200_000_000, true);
    assert!(timeline.on_player_changed(Some(&song), 0, None, true, t0));
    let pre_seek_gen = timeline.position_gen();
    assert!(timeline.on_position_reply(pre_seek_gen, 20_000_000, t0));

    // Dragging updates displayed time live without committing D-Bus seeks.
    let t1 = t0 + Duration::from_millis(50);
    assert_eq!(timeline.on_seek(0.25, true, true, t1), None);
    assert_eq!(timeline.displayed(t1), (50_000_000, 200_000_000, 0.25));
    assert_eq!(timeline.on_seek(0.75, true, true, t1), None);
    assert_eq!(timeline.displayed(t1), (150_000_000, 200_000_000, 0.75));

    // Stale position replies during drag are ignored.
    assert!(!timeline.on_position_reply(pre_seek_gen, 21_000_000, t1));
    assert_eq!(timeline.displayed(t1).0, 150_000_000);

    // Releasing commits once and ignores stale pre-seek replies and grace-window polls.
    let t2 = t1 + Duration::from_millis(20);
    assert_eq!(timeline.on_seek(0.75, false, true, t2), Some(150_000_000));
    assert!(!timeline.on_position_reply(pre_seek_gen, 22_000_000, t2));
    assert!(!timeline.on_position_reply(timeline.position_gen(), 22_000_000, t2));
    assert_eq!(timeline.displayed(t2).0, 150_000_000);

    // After the settle grace passes, fresh replies are accepted again.
    let t3 = t2 + SEEK_SETTLE_GRACE + Duration::from_millis(10);
    assert!(timeline.on_position_reply(timeline.position_gen(), 151_000_000, t3));
    assert_eq!(timeline.displayed(t3).0, 151_000_000);
}

#[test]
fn seek_respects_can_seek_and_zero_length() {
    let t0 = Instant::now();
    let mut timeline = Timeline::new(t0);
    let unseekable = track("Live", 200_000_000, false);
    timeline.on_player_changed(Some(&unseekable), 0, None, true, t0);
    assert_eq!(timeline.on_seek(0.5, false, false, t0), None);
    assert_eq!(timeline.displayed(t0).0, 0);

    let unknown_len = track("Stream", 0, true);
    timeline.on_player_changed(Some(&unknown_len), 0, None, true, t0);
    assert_eq!(timeline.on_seek(0.5, false, true, t0), None);
    assert_eq!(timeline.displayed(t0), (0, 0, 0.0));
}

#[test]
fn track_change_resets_position_and_rate_scales_progression() {
    let t0 = Instant::now();
    let mut timeline = Timeline::new(t0);
    let mut fast = track("Fast", 200_000_000, true);
    fast.rate_millis = Some(2000);
    timeline.on_player_changed(Some(&fast), 0, None, true, t0);
    let rev = timeline.position_gen();
    timeline.on_position_reply(rev, 10_000_000, t0);

    // 5 seconds elapsed at 2.0x rate => +10 seconds => 20s.
    let t1 = t0 + Duration::from_secs(5);
    assert_eq!(timeline.displayed(t1).0, 20_000_000);

    // Switching to a new track with the same length resets to 0 and invalidates stale replies.
    let next = track("Next", 200_000_000, true);
    assert!(timeline.on_player_changed(Some(&next), 0, None, true, t1));
    assert_eq!(timeline.displayed(t1).0, 0);
    assert!(!timeline.on_position_reply(rev, 20_000_000, t1));
}

#[test]
fn seeked_signal_updates_position_and_ends_grace_immediately() {
    let t0 = Instant::now();
    let mut timeline = Timeline::new(t0);
    let song = track("Song", 200_000_000, true);
    timeline.on_player_changed(Some(&song), 0, None, true, t0);
    assert_eq!(timeline.on_seek(0.5, false, true, t0), Some(100_000_000));

    let t1 = t0 + Duration::from_millis(80);
    let should_poll = timeline.on_player_changed(Some(&song), 1, Some((99_500_000, t1)), true, t1);
    assert!(
        !should_poll,
        "Seeked signal already supplied exact position"
    );
    assert_eq!(timeline.displayed(t1).0, 99_500_000);
}

#[test]
fn length_jitter_on_same_track_preserves_position() {
    let t0 = Instant::now();
    let mut timeline = Timeline::new(t0);
    let mut stream = track("HTTPS Video", 200_000_000, true);
    timeline.on_player_changed(Some(&stream), 0, None, true, t0);
    let rev = timeline.position_gen();
    assert!(timeline.on_position_reply(rev, 45_000_000, t0));

    // Duration estimate changes slightly on the same stream: must not reset to 0:00.
    let t1 = t0 + Duration::from_secs(2);
    stream.length = 200_500_000;
    assert!(!timeline.on_player_changed(Some(&stream), 0, None, true, t1));
    assert_eq!(timeline.displayed(t1).0, 47_000_000);

    // Transient length = 0 during stream reconnect must keep the current position.
    let t2 = t1 + Duration::from_secs(1);
    stream.length = 0;
    assert!(!timeline.on_player_changed(Some(&stream), 0, None, true, t2));
    assert_eq!(timeline.displayed(t2).0, 48_000_000);

    // Duration returns and shrinks below current position: clamps instead of zeroing.
    let t3 = t2 + Duration::from_secs(1);
    stream.length = 40_000_000;
    assert!(!timeline.on_player_changed(Some(&stream), 0, None, true, t3));
    assert_eq!(timeline.displayed(t3).0, 40_000_000);
}

#[test]
fn pause_polls_position_and_rejects_stale_pre_pause_replies() {
    let t0 = Instant::now();
    let mut timeline = Timeline::new(t0);
    let mut song = track("Podcast", 200_000_000, true);
    timeline.on_player_changed(Some(&song), 0, None, true, t0);
    let pre_pause_gen = timeline.position_gen();
    assert!(timeline.on_position_reply(pre_pause_gen, 30_000_000, t0));

    // External pause (for example a voice call) must poll Position and bump generation.
    let t1 = t0 + Duration::from_secs(3);
    song.playing = false;
    assert!(
        timeline.on_player_changed(Some(&song), 0, None, true, t1),
        "pausing while card is open must poll true paused Position"
    );
    let paused_gen = timeline.position_gen();
    assert_ne!(
        paused_gen, pre_pause_gen,
        "pausing must invalidate in-flight pre-pause Position replies"
    );
    assert!(!timeline.on_position_reply(pre_pause_gen, 29_000_000, t1));
    assert!(timeline.on_position_reply(paused_gen, 32_500_000, t1));
    assert_eq!(
        timeline.displayed(t1 + Duration::from_secs(5)).0,
        32_500_000
    );
}

#[test]
fn zero_rate_halts_extrapolation_and_polls_on_buffering_transitions() {
    let t0 = Instant::now();
    let mut timeline = Timeline::new(t0);
    let mut stream = track("Buffered Stream", 200_000_000, true);
    timeline.on_player_changed(Some(&stream), 0, None, true, t0);
    let rev = timeline.position_gen();
    assert!(timeline.on_position_reply(rev, 20_000_000, t0));

    // Explicit MPRIS Rate = 0.0 (buffering) must freeze extrapolation and poll Position.
    let t1 = t0 + Duration::from_secs(2);
    stream.rate_millis = Some(0);
    assert!(
        timeline.on_player_changed(Some(&stream), 0, None, true, t1),
        "rate change to 0.0 must poll Position"
    );
    let buf_gen = timeline.position_gen();
    assert_ne!(buf_gen, rev);
    assert_eq!(
        timeline.displayed(t1 + Duration::from_secs(5)).0,
        22_000_000,
        "explicit Rate = 0.0 must halt timeline extrapolation while buffering"
    );

    // Rate returning to 1.0 resumes extrapolation and polls Position.
    let t2 = t1 + Duration::from_secs(5);
    stream.rate_millis = Some(1000);
    assert!(timeline.on_player_changed(Some(&stream), 0, None, true, t2));
    assert_eq!(
        timeline.displayed(t2 + Duration::from_secs(3)).0,
        25_000_000
    );
}

#[test]
fn optimistic_pause_still_polls_position_when_dbus_confirms() {
    let t0 = Instant::now();
    let mut timeline = Timeline::new(t0);
    let mut song = track("Track", 200_000_000, true);
    timeline.on_player_changed(Some(&song), 0, None, true, t0);
    let initial_gen = timeline.position_gen();
    assert!(timeline.on_position_reply(initial_gen, 10_000_000, t0));

    // User clicks Pause: optimistic state freezes display immediately.
    let t1 = t0 + Duration::from_secs(4);
    timeline.set_optimistic_playing(Some(false), t1);
    assert_eq!(
        timeline.displayed(t1 + Duration::from_secs(2)).0,
        14_000_000
    );

    // Unrelated update before D-Bus confirms pause keeps optimistic freeze intact.
    let t2 = t1 + Duration::from_millis(50);
    assert!(!timeline.on_player_changed(Some(&song), 0, None, true, t2));
    assert_eq!(
        timeline.displayed(t2 + Duration::from_secs(2)).0,
        14_000_000
    );

    // D-Bus confirms Paused: still counts as state_flipped and polls true paused Position.
    let t3 = t2 + Duration::from_millis(50);
    song.playing = false;
    assert!(timeline.on_player_changed(Some(&song), 0, None, true, t3));
    let confirm_gen = timeline.position_gen();
    assert!(timeline.on_position_reply(confirm_gen, 14_200_000, t3));
    assert_eq!(
        timeline.displayed(t3 + Duration::from_secs(3)).0,
        14_200_000
    );
}
