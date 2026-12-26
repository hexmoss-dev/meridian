use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use super::*;

fn test_mixer(sources: usize, start: Option<Duration>) -> (Mixer, mpsc::Receiver<Packet>) {
    let (tx, rx) = mpsc::sync_channel(MAX_QUEUED_PACKETS);
    let encoder = opus::Encoder::new(RATE, opus::Channels::Stereo, opus::Application::Audio)
        .expect("opus encoder");
    let mixer = Mixer {
        queues: vec![VecDeque::new(); sources],
        last_heard: vec![None; sources],
        started_at: None,
        encoder,
        packets: tx,
        next_at: start,
    };
    (mixer, rx)
}

fn sine_packet(amplitude: f32) -> Vec<f32> {
    (0..PACKET_SAMPLES * CHANNELS)
        .map(|i| {
            let frame = (i / CHANNELS) as f32;
            (frame * 2.0 * std::f32::consts::PI * 440.0 / RATE as f32).sin() * amplitude
        })
        .collect()
}

#[test]
fn finish_drains_all_queued_tail_packets_without_truncating() {
    let packet_samples = PACKET_SAMPLES * CHANNELS;
    let (mut mixer, rx) = test_mixer(2, Some(Duration::from_secs(1)));

    let tail_samples = packet_samples * 3 + PACKET_SAMPLES;
    let tone = (0..tail_samples).map(|i| {
        let frame = (i / CHANNELS) as f32;
        (frame * 2.0 * std::f32::consts::PI * 440.0 / RATE as f32).sin() * 0.4
    });
    let start = Duration::from_secs(1);
    mixer.heard_at(0, start, tone);
    mixer.heard_at(1, start, std::iter::repeat_n(0.1f32, PACKET_SAMPLES));
    assert_eq!(rx.try_iter().count(), 0);

    mixer.finish();
    let packets: Vec<Packet> = rx.try_iter().collect();
    assert_eq!(
        packets.len(),
        4,
        "70 ms of queued audio must drain into 4 x 20 ms packets"
    );
    for (index, packet) in packets.iter().enumerate() {
        assert_eq!(
            packet.at,
            Duration::from_secs(1) + Duration::from_millis(20 * index as u64)
        );
        assert_ne!(packet.data, b"");
    }
    assert!(mixer.queues.iter().all(VecDeque::is_empty));

    let mut decoder = opus::Decoder::new(RATE, opus::Channels::Stereo).expect("opus decoder");
    let mut pcm = vec![0.0f32; packet_samples];
    for (index, packet) in packets.iter().enumerate() {
        let frames = decoder
            .decode_float(&packet.data, &mut pcm, false)
            .expect("decode packet");
        assert_eq!(frames, PACKET_SAMPLES);
        let peak = pcm.iter().map(|sample| sample.abs()).fold(0.0f32, f32::max);
        assert!(
            peak > 0.05,
            "trailing packet {index} must carry audible signal, peak was {peak}"
        );
    }

    mixer.finish();
    assert_eq!(rx.try_iter().count(), 0);
}

#[test]
fn dual_source_mix_clamps_combined_samples_to_unit_range() {
    let (mut mixer, rx) = test_mixer(2, None);
    let loud = sine_packet(0.8);

    // Directly verify mixed PCM is clamped to [-1.0, 1.0] before Opus encoding.
    mixer.queues[0].extend(loud.iter().copied());
    mixer.queues[1].extend(loud.iter().copied());
    let out = mixer.mix_packet_samples();
    let out_peak = out.iter().fold(0.0f32, |best, &s| best.max(s.abs()));
    assert!(
        out.iter().all(|&s| (-1.0..=1.0).contains(&s)),
        "mixed stereo samples must be clamped to [-1.0, 1.0], peak was {out_peak}"
    );
    assert!(
        (out_peak - 1.0).abs() < 1e-4,
        "0.8+0.8 mix should saturate cleanly at 1.0, peak was {out_peak}"
    );

    for step in 0..3 {
        let at = Duration::from_millis(step * 20);
        mixer.heard_at(0, at, loud.iter().copied());
        mixer.heard_at(1, at, loud.iter().copied());
    }
    let packets: Vec<Packet> = rx.try_iter().collect();
    assert_eq!(packets.len(), 3);

    let mut decoder = opus::Decoder::new(RATE, opus::Channels::Stereo).expect("opus decoder");
    let mut pcm = vec![0.0f32; PACKET_SAMPLES * CHANNELS];
    let mut peak = 0.0f32;
    for packet in &packets {
        let frames = decoder
            .decode_float(&packet.data, &mut pcm, false)
            .expect("decode packet");
        assert_eq!(frames, PACKET_SAMPLES);
        peak = pcm
            .iter()
            .fold(peak, |best, &sample| best.max(sample.abs()));
    }
    // Hard-clipped 1.0 waveforms exhibit ~18% band-limiting Gibbs overshoot in
    // Opus decode, well below the ~1.6 peak produced without clamping.
    assert!(
        peak <= 1.25,
        "clamped 0.8+0.8 mix must stay well below unclamped 1.6 peak, decoded peak was {peak}"
    );
}

#[test]
fn suspension_gap_advances_mixer_packet_timestamp() {
    let (mut mixer, rx) = test_mixer(1, None);
    let tone = sine_packet(0.3);
    mixer.heard_at(0, Duration::from_secs(1), tone.iter().copied());
    mixer.heard_at(0, Duration::from_secs(3), tone.iter().copied());

    let packets: Vec<Packet> = rx.try_iter().collect();
    assert_eq!(packets.len(), 2);
    assert_eq!(packets[0].at, Duration::from_secs(1));
    assert!(
        packets[1].at >= Duration::from_secs(3),
        "packet after 2s silence gap got timestamp {:?} instead of >= 3s",
        packets[1].at
    );
}

#[test]
fn silent_peer_flushes_active_source_without_80ms_skew() {
    let (mut mixer, rx) = test_mixer(2, None);
    let tone = sine_packet(0.3);
    for step in 0..=10u64 {
        mixer.heard_at(0, Duration::from_millis(step * 20), tone.iter().copied());
    }
    let packets: Vec<Packet> = rx.try_iter().collect();
    assert_eq!(
        packets.len(),
        11,
        "active source must flush while peer is silent past 40ms"
    );
    assert_eq!(
        mixer.queues[0],
        VecDeque::new(),
        "active source kept {} queued samples (skew backlog) while peer was silent",
        mixer.queues[0].len()
    );

    // When the silent peer resumes at 220 ms, both sources mix at the same
    // timestamp with zero accumulated offset (at most one quantum when source 0
    // arrives first).
    mixer.heard_at(1, Duration::from_millis(220), tone.iter().copied());
    mixer.heard_at(0, Duration::from_millis(220), tone.iter().copied());
    let resumed: Vec<Packet> = rx.try_iter().collect();
    assert_eq!(resumed.len(), 1);
    assert_eq!(resumed[0].at, Duration::from_millis(220));
    assert!(mixer.queues.iter().all(VecDeque::is_empty));
}

#[test]
fn stream_properties_use_human_readable_application_name() {
    pipewire::init();
    for output in [false, true] {
        let props = stream_properties(output);
        assert_eq!(
            props.get(*keys::APP_NAME),
            Some("Screen Recording"),
            "privacy indicator must not display binary name"
        );
    }
}

#[test]
fn dropping_sound_without_stop_signals_and_joins_thread() {
    let (_tx, rx) = mpsc::channel();
    let (stop, stopping) = pipewire::channel::channel();
    let (ready_tx, ready_rx) = mpsc::channel();
    let exited = Arc::new(AtomicBool::new(false));
    let exited_worker = Arc::clone(&exited);

    let thread = thread::spawn(move || {
        pipewire::init();
        let main_loop = MainLoopRc::new(None).expect("main loop");
        let quitting = main_loop.clone();
        let _stopping = stopping.attach(main_loop.loop_(), move |()| quitting.quit());
        ready_tx.send(()).expect("notify sound loop started");
        main_loop.run();
        exited_worker.store(true, Ordering::Release);
    });

    ready_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("sound loop started");

    let sound = Sound {
        packets: rx,
        stop,
        thread: Some(thread),
        pre_skip: 0,
    };
    drop(sound);

    assert!(
        exited.load(Ordering::Acquire),
        "dropping Sound must quit the PipeWire loop and join its thread"
    );
}

#[test]
fn stream_error_exhausted_quits_only_when_last_stream_fails() {
    let active = Cell::new(2);
    let mut first = false;
    let mut second = false;

    assert!(!stream_error_exhausted(&mut first, &active));
    assert_eq!(active.get(), 1);
    assert!(!stream_error_exhausted(&mut first, &active));
    assert_eq!(active.get(), 1);
    assert!(stream_error_exhausted(&mut second, &active));
    assert_eq!(active.get(), 0);
}

fn sine_frames(base_frame: usize, frames: usize, amplitude: f32) -> impl Iterator<Item = f32> {
    (0..frames * CHANNELS).map(move |sample_index| {
        let frame = (base_frame + sample_index / CHANNELS) as f32;
        (frame * 2.0 * std::f32::consts::PI * 440.0 / RATE as f32).sin() * amplitude
    })
}

fn assert_continuous_quantum(quantum_frames: usize, quanta: usize, jitter_step: usize) {
    assert!(
        frames_duration(quantum_frames) > SILENCE_GAP,
        "{quantum_frames}-sample quantum must exceed the 40 ms silence threshold"
    );
    let (mut mixer, rx) = test_mixer(1, None);
    let origin = Duration::from_secs(1);
    for step in 0..quanta {
        let base_frame = step * quantum_frames;
        let jitter = if step == jitter_step {
            Duration::from_millis(25)
        } else {
            Duration::ZERO
        };
        let now = origin + frames_duration(base_frame) + jitter;
        mixer.heard_at(0, now, sine_frames(base_frame, quantum_frames, 0.4));
    }
    let total_frames = quantum_frames * quanta;
    let streamed: Vec<Packet> = rx.try_iter().collect();
    assert_eq!(streamed.len(), total_frames / PACKET_SAMPLES);
    assert_eq!(
        mixer.queues[0].len(),
        (total_frames % PACKET_SAMPLES) * CHANNELS
    );
    for (index, packet) in streamed.iter().enumerate() {
        assert_eq!(packet.at, origin + Duration::from_millis(20 * index as u64));
    }
    let mut decoder = opus::Decoder::new(RATE, opus::Channels::Stereo).expect("opus decoder");
    let mut pcm = vec![0.0f32; PACKET_SAMPLES * CHANNELS];
    for (index, packet) in streamed.iter().enumerate() {
        let frames = decoder
            .decode_float(&packet.data, &mut pcm, false)
            .expect("decode packet");
        assert_eq!(frames, PACKET_SAMPLES);
        let peak = pcm.iter().map(|sample| sample.abs()).fold(0.0f32, f32::max);
        assert!(
            peak > 0.1,
            "packet {index} must carry continuous tone without zero-padding, peak was {peak}"
        );
    }
    mixer.finish();
    let tail: Vec<Packet> = rx.try_iter().collect();
    assert_eq!(tail.len(), 1);
    assert_eq!(
        tail[0].at,
        origin + Duration::from_millis(20 * streamed.len() as u64)
    );
}

#[test]
fn large_pipewire_quantum_keeps_continuous_timeline_without_spurious_padding() {
    assert_continuous_quantum(2048, 8, 3);
    assert_continuous_quantum(4096, 4, 2);
}

#[test]
fn gap_flush_advances_monotonically_past_flushed_tail() {
    let (mut mixer, rx) = test_mixer(1, None);
    let origin = Duration::from_secs(1);

    // 2048 frames encode 2 packets (40 ms) and leave 128 frames (~2.7 ms) queued.
    mixer.heard_at(0, origin, sine_frames(0, 2048, 0.3));
    assert_eq!(rx.try_iter().count(), 2);

    let resumed_at = origin + Duration::from_millis(90);
    mixer.heard_at(0, resumed_at, sine_packet(0.3).into_iter());
    let packets: Vec<Packet> = rx.try_iter().collect();
    assert_eq!(packets.len(), 2);
    assert_eq!(packets[0].at, origin + Duration::from_millis(40));
    assert_eq!(packets[1].at, resumed_at);
    assert!(packets[1].at >= packets[0].at + PACKET_DURATION);
}

#[test]
fn nan_samples_odd_chunks_and_encode_errors_preserve_audio_invariants() {
    let (mut mixer, _rx) = test_mixer(2, Some(Duration::from_secs(1)));

    // Source 0 has a NaN sample; source 1 has valid stereo samples.
    // Mixed output must be finite and preserve source 1's audio.
    mixer.queues[0].extend([f32::NAN, 0.2, f32::INFINITY, f32::NEG_INFINITY]);
    mixer.queues[1].extend([0.5, 0.25, -0.5, 0.1]);
    let samples = mixer.mix_packet_samples();
    assert!(
        samples.iter().all(|s| s.is_finite()),
        "mixed samples must not contain NaN or infinity: {:?}",
        &samples[..4]
    );
    assert!((samples[0] - 0.5).abs() < 1e-6);

    // Pushing an odd-length sample chunk must keep queue aligned to CHANNELS (2).
    let (mut aligned, _rx2) = test_mixer(1, Some(Duration::from_secs(1)));
    aligned.heard_at(0, Duration::from_secs(1), [0.1, 0.2, 0.3].into_iter());
    assert_eq!(
        aligned.queues[0].len() % CHANNELS,
        0,
        "odd sample chunk must be truncated to whole stereo frames"
    );

    // A failed encode (wrong frame length) must still advance next_at by PACKET_DURATION.
    let (mut failing, _rx3) = test_mixer(1, Some(Duration::from_secs(5)));
    failing.encode(&[0.0f32; 7]);
    assert_eq!(
        failing.next_at,
        Some(Duration::from_secs(5) + PACKET_DURATION),
        "encode failure must still advance next_at to prevent permanent A/V drift"
    );
}
