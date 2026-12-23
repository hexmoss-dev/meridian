use wayland_client::protocol::wl_output::Transform;

use super::*;

fn bars_after(signal: &mut Signal, round_trip_us: u64, got: u64, lost: u64) -> Option<u32> {
    signal.round_trip_us = Some(round_trip_us);
    let now = signal.since + SIGNAL_EVERY;
    signal.changed(now, signal.got + got, signal.lost + lost)
}

#[test]
fn bars_fall_with_the_round_trip_and_the_shards_lost() {
    let mut signal = Signal::new(Instant::now());
    assert_eq!(bars_after(&mut signal, 5_000, 1000, 0), Some(3));
    assert_eq!(bars_after(&mut signal, 6_000, 1000, 2), None);
    assert_eq!(bars_after(&mut signal, 40_000, 1000, 0), Some(2));
    assert_eq!(bars_after(&mut signal, 5_000, 900, 100), Some(1));
    assert_eq!(bars_after(&mut signal, 400_000, 0, 0), Some(0));
}

#[test]
fn no_bars_are_told_before_a_round_trip_or_a_second() {
    let started = Instant::now();
    let mut signal = Signal::new(started);
    assert_eq!(signal.changed(started + SIGNAL_EVERY, 10, 0), None);
    signal.round_trip_us = Some(5_000);
    assert_eq!(signal.changed(started + SIGNAL_EVERY, 20, 0), None);
    assert_eq!(signal.changed(started + 2 * SIGNAL_EVERY, 30, 0), Some(3));
}

fn tablet_trial(parts: &'static [(u32, u32)]) -> Trial {
    Trial {
        panel: Panel {
            name: "DSI-1".to_owned(),
            width: 2880,
            height: 1800,
            scale: 240,
            millihertz: 120_000,
            turn: Transform::_270,
        },
        parts,
        at: 0,
        millihertz: 120_000,
        choosing_quality: true,
        awaiting_accept: false,
        encode_us: Vec::new(),
        decode_us: Vec::new(),
        since: None,
    }
}

#[test]
fn trial_ignores_warmup_decode_and_samples_before_accept() {
    let now = Instant::now();
    let mut trial = tablet_trial(&[(1, 1), (3, 4), (1, 2)]);
    // Initial size fails encode -> steps down to 3/4 and awaits Accepted.
    for _ in 0..TRIAL_PICTURES {
        trial.record_encode(15_000);
        trial.record_decode(30_000, true);
        trial.record_decode(3_000, false);
    }
    assert!(matches!(trial.judge(now), Some(Verdict::Fit(_))));
    assert!(trial.awaiting_accept);
    // Stale samples from the old size must be ignored until Accepted.
    for _ in 0..TRIAL_PICTURES {
        trial.record_encode(15_000);
        trial.record_decode(15_000, false);
    }
    assert_eq!(trial.judge(now + TRIAL_FOR * 2), None);
    assert!(trial.accepted());
    assert!(!trial.accepted());
    // Warmup V4L2 buffer-allocation frames (30 ms) must not trigger downgrade.
    for _ in 0..TRIAL_PICTURES {
        trial.record_decode(30_000, true);
    }
    for _ in 0..TRIAL_PICTURES {
        trial.record_encode(3_500);
        trial.record_decode(2_900, false);
    }
    assert_eq!(trial.judge(now + TRIAL_FOR * 3), Some(Verdict::Stay));
}
