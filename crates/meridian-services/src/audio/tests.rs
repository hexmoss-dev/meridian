use std::time::{Duration, Instant};

use zbus::{Message, message::Flags};

use super::{
    HELD, HeldSlider, INTERFACE, KEY_ACTION, KEY_PRESS, KEY_SOUND_COOLDOWN, KeySoundPace, LOUDER,
    PATH, PaceAction, SLIDER_DEADBAND, SLIDER_PACE, SliderHolds, SliderPace,
    build_play_key_message, levels_from_signal, max_volume,
};

fn at(ms: u64) -> Instant {
    thread_local!(static START: Instant = Instant::now());
    START.with(|start| *start + Duration::from_millis(ms))
}

#[test]
fn max_volume_respects_louder_setting() {
    assert!((max_volume(false) - 1.0).abs() <= f64::EPSILON);
    assert!((max_volume(true) - LOUDER).abs() <= f64::EPSILON);
}

#[test]
fn held_slider_retains_value_while_held_and_until_settled() {
    let held = HeldSlider::new("vol", 0.75, true, at(1_000));
    assert_eq!(held.shown(&"vol", at(10_000)), Some(0.75));
    assert_eq!(held.shown(&"in", at(1_000)), None);
    assert!(held.same_value(&"vol", 0.75));
    assert!(!held.same_value(&"vol", 0.80));
    assert!(!held.settled(at(10_000)));

    let released = HeldSlider::new("vol", 0.75, false, at(1_000));
    assert!(!released.same_value(&"vol", 0.75));
    assert_eq!(released.shown(&"vol", at(1_100)), Some(0.75));
    assert!(!released.settled(at(1_100)));
    assert_eq!(released.shown(&"vol", at(1_000) + HELD), None);
    assert!(released.settled(at(1_000) + HELD));
}

#[test]
fn slider_holds_tracks_independent_sliders_across_hold_and_release() {
    let mut holds = SliderHolds::default();
    holds.set("out", 0.8, true, at(1_000));
    holds.set("bal", -0.2, false, at(1_000));

    assert!((holds.shown(&"out", 0.4, at(5_000)) - 0.8).abs() <= f64::EPSILON);
    assert!((holds.shown(&"bal", 0.0, at(1_200)) - (-0.2)).abs() <= f64::EPSILON);
    assert!((holds.shown(&"bal", 0.0, at(1_000) + HELD) - 0.0).abs() <= f64::EPSILON);
}

#[test]
fn levels_from_signal_matches_audio_path_and_member() {
    let levels = Message::signal(PATH, INTERFACE, "Levels")
        .expect("signal")
        .build(&(0.5_f64, 0.25_f64))
        .expect("body");
    assert_eq!(levels_from_signal(&levels), Some((0.5, 0.25)));

    let other = Message::signal("/other", INTERFACE, "Levels")
        .expect("signal")
        .build(&(0.5_f64, 0.25_f64))
        .expect("body");
    assert_eq!(levels_from_signal(&other), None);
}

#[test]
fn slider_pace_filters_held_jitter_coalesces_bursts_and_flushes_release() {
    let mut pace = SliderPace::default();
    assert_eq!(
        pace.submit("vol", 0.50, true, at(1_000)),
        PaceAction::SendNow(0.50)
    );
    // Sub-deadband finger tremor while held is ignored.
    assert_eq!(
        pace.submit("vol", 0.50 + SLIDER_DEADBAND * 0.4, true, at(1_004)),
        PaceAction::Skip
    );
    // Rapid drag within SLIDER_PACE defers and keeps only the latest value.
    assert_eq!(
        pace.submit("vol", 0.55, true, at(1_008)),
        PaceAction::Defer(SLIDER_PACE.saturating_sub(Duration::from_millis(8)))
    );
    assert_eq!(
        pace.submit("vol", 0.62, true, at(1_016)),
        PaceAction::Defer(SLIDER_PACE.saturating_sub(Duration::from_millis(16)))
    );
    assert_eq!(
        pace.flush_due(at(1_020)),
        (
            Vec::new(),
            Some(SLIDER_PACE.saturating_sub(Duration::from_millis(20)))
        )
    );
    assert_eq!(
        pace.flush_due(at(1_000) + SLIDER_PACE),
        (vec![("vol", 0.62)], None)
    );
    // Release immediately flushes exact final position even inside pace window.
    assert_eq!(
        pace.submit(
            "vol",
            0.6205,
            false,
            at(1_000) + SLIDER_PACE + Duration::from_millis(4)
        ),
        PaceAction::SendNow(0.6205)
    );
    // A later click at the same spot after release (e.g. after an external
    // volume change) still sends immediately.
    assert_eq!(
        pace.submit("vol", 0.6205, true, at(2_000)),
        PaceAction::SendNow(0.6205)
    );
    // Releasing at the exact same spot as the drag sent does not duplicate.
    assert_eq!(
        pace.submit("vol", 0.6205, false, at(2_004)),
        PaceAction::Skip
    );
}

#[test]
fn slider_pace_allows_reaching_exact_zero_inside_deadband() {
    let mut pace = SliderPace::default();
    assert_eq!(
        pace.submit("vol", 0.001, true, at(2_000)),
        PaceAction::SendNow(0.001)
    );
    assert_eq!(
        pace.submit("vol", 0.0, true, at(2_000) + SLIDER_PACE),
        PaceAction::SendNow(0.0)
    );
}

#[test]
fn key_sound_pace_throttles_repeats_to_cooldown() {
    let mut pace = KeySoundPace::default();
    assert!(pace.should_play(at(1_000)));
    assert!(!pace.should_play(at(1_033)));
    assert!(
        !pace.should_play(at(1_000) + KEY_SOUND_COOLDOWN.saturating_sub(Duration::from_millis(1)))
    );
    assert!(pace.should_play(at(1_000) + KEY_SOUND_COOLDOWN));
}

#[test]
fn play_key_message_sets_no_reply_and_no_auto_start_flags() {
    for (name, volume) in [(KEY_PRESS, 0.5), (KEY_ACTION, 0.75)] {
        let message = build_play_key_message(name, volume).expect("method call builds");
        let header = message.header();
        let flags = header.primary().flags();
        assert!(flags.contains(Flags::NoReplyExpected));
        assert!(flags.contains(Flags::NoAutoStart));
        assert_eq!(
            header.member().map(zbus::names::MemberName::as_str),
            Some("PlayKey")
        );
        assert_eq!(
            header.interface().map(zbus::names::InterfaceName::as_str),
            Some(INTERFACE)
        );
        let body: (String, f64) = message.body().deserialize().expect("body deserializes");
        assert_eq!(body.0, name);
        assert!((body.1 - volume).abs() < f64::EPSILON);
    }
}

#[test]
fn slider_holds_prunes_expired_entries_on_set() {
    let mut holds = SliderHolds::default();
    for id in 0..10_u32 {
        holds.set(id, 0.5, false, at(1_000));
    }
    holds.set(99, 0.9, true, at(1_000));
    holds.set(100, 0.7, false, at(1_000) + HELD);

    assert_eq!(holds.entries.len(), 2);
    assert!((holds.shown(&99, 0.0, at(1_000) + HELD) - 0.9).abs() <= f64::EPSILON);
    assert!((holds.shown(&100, 0.0, at(1_000) + HELD) - 0.7).abs() <= f64::EPSILON);
}

#[test]
fn call_queue_caps_pending_entries() {
    let _running = meridian_loop::Loop::new().expect("loop");
    let queue = super::CallQueue::new();
    for idx in 0..100_u32 {
        queue.call("SetVolume", (idx, 0.5_f64));
    }
    assert_eq!(queue.0.borrow().pending.len(), super::MAX_PENDING_CALLS);
}

#[test]
fn call_queue_clears_cached_connection_on_transport_error() {
    let directory = tempfile::tempdir().expect("tempdir");
    let bus = meridian_testing::Bus::start(directory.path());
    let mut running = meridian_loop::Loop::new().expect("loop");
    let address = bus.address().to_owned();
    let mut connect = std::pin::pin!(async {
        zbus::connection::Builder::address(address.as_str())
            .expect("address")
            .build()
            .await
            .expect("connected")
    });
    let waker = std::task::Waker::noop();
    let connection = loop {
        if let std::task::Poll::Ready(conn) = connect
            .as_mut()
            .poll(&mut std::task::Context::from_waker(waker))
        {
            break conn;
        }
        running
            .turn(Some(Duration::from_millis(5)))
            .expect("loop turns");
    };
    drop(bus);

    let queue = super::CallQueue::on(connection);
    queue.call("SetVolume", (0.5_f64,));
    running.turn_until(|| !queue.0.borrow().running);
    assert!(
        queue.0.borrow().connection.is_none(),
        "expected cached connection to be cleared after bus drop"
    );
}
