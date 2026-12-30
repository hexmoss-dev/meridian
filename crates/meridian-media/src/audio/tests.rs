use super::*;

#[test]
fn opus_decoder_decodes_encoded_silence_and_applies_pre_skip() {
    let mut encoder = opus::Encoder::new(48_000, opus::Channels::Stereo, opus::Application::Audio)
        .expect("opus encoder");
    let silence = vec![0.0f32; 960 * 2];
    let mut packet = vec![0u8; 512];
    let len = encoder
        .encode_float(&silence, &mut packet)
        .expect("encoded packet");
    packet.truncate(len);

    let track = AudioTrack {
        codec: AudioCodec::Opus,
        sample_rate: 48_000,
        channels: 2,
        pre_skip: 120,
        timescale: 48_000,
        samples: Vec::new(),
        language: None,
        title: None,
    };
    let mut decoder = AudioDecoder::open(&track).expect("opus decoder");
    let mut pcm = Vec::new();
    decoder.decode(&packet, &mut pcm).expect("decoded");
    assert_eq!(pcm.len(), (960 - 120) * 2);
}

#[test]
fn shared_audio_clock_advances_only_when_playing_and_while_muted() {
    let shared = SharedAudio::new(48_000, 2, true);
    shared.buffer.lock().unwrap().ring = VecDeque::from(vec![0.5f32; 480 * 2]);
    let mut buf = vec![1.0f32; 240 * 2];
    shared.pull(&mut buf);
    assert!(buf.iter().all(|&s| s == 0.0));
    assert_eq!(shared.buffer.lock().unwrap().played_frames, 0);

    shared.paused.store(false, Ordering::Release);
    shared.muted.store(true, Ordering::Release);
    shared.pull(&mut buf);
    assert!(buf.iter().all(|&s| s == 0.0));
    assert_eq!(shared.buffer.lock().unwrap().played_frames, 240);
    assert_eq!(frames_to_duration(240, 48_000), Duration::from_millis(5));
}

#[test]
fn max_samples_is_channel_aligned_and_multichannel_pcm_downmixes_to_stereo() {
    let shared = SharedAudio::new(11_025, 2, false);
    assert_eq!(shared.max_samples() % 2, 0);

    // One 6-channel frame downmixes to 2 stereo samples.
    let six_ch = [8192i16, -8192, 4096, 0, 0, 0];
    let mut out = Vec::new();
    append_downmixed(&six_ch, 6, &mut out, i16_sample);
    assert_eq!(out.len(), 2);
    assert!(out[0] > 0.25);
    assert!(out[1] < 0.0);
}

#[test]
fn volume_scales_samples_and_mute_silences_without_losing_it() {
    let shared = SharedAudio::new(48_000, 1, false);
    shared.buffer.lock().unwrap().ring = VecDeque::from(vec![0.8f32; 8]);
    shared.volume.store(0.25f32.to_bits(), Ordering::Release);
    let mut out = [0.0f32; 4];
    shared.pull(&mut out);
    assert!(
        out.iter().all(|&sample| (sample - 0.2).abs() < 1e-6),
        "{out:?}"
    );

    shared.muted.store(true, Ordering::Release);
    shared.pull(&mut out);
    assert!(out.iter().all(|&sample| sample == 0.0));
    assert!((shared.volume() - 0.25).abs() < f32::EPSILON);
    assert_eq!(shared.buffer.lock().unwrap().played_frames, 8);
}

#[test]
fn playback_rate_resamples_and_advances_the_clock_by_the_rate() {
    let ramp = |frames: usize| (0..frames).map(|frame| frame as f32 / 100.0).collect();
    let shared = SharedAudio::new(1_000, 1, false);
    shared.buffer.lock().unwrap().ring = ramp(64);
    shared.rate.store(2.0f32.to_bits(), Ordering::Release);
    let mut out = [0.0f32; 8];
    shared.pull(&mut out);
    let expected: Vec<f32> = (0..8).map(|frame| (frame * 2) as f32 / 100.0).collect();
    assert!(
        out.iter().zip(&expected).all(|(a, b)| (a - b).abs() < 1e-6),
        "{out:?}"
    );
    assert_eq!(shared.buffer.lock().unwrap().played_frames, 16);

    let slow = SharedAudio::new(1_000, 1, false);
    slow.buffer.lock().unwrap().ring = ramp(64);
    slow.rate.store(0.5f32.to_bits(), Ordering::Release);
    slow.pull(&mut out);
    let expected = [0.0, 0.005, 0.01, 0.015, 0.02, 0.025, 0.03, 0.035];
    assert!(
        out.iter().zip(&expected).all(|(a, b)| (a - b).abs() < 1e-6),
        "{out:?}"
    );
    let state = slow.buffer.lock().unwrap();
    assert_eq!((state.played_frames, state.phase), (4, 0.0));
    drop(state);

    let at_rate = |rate: f32| {
        let audio = SharedAudio::new(1_000, 2, false);
        audio.buffer.lock().unwrap().ring = VecDeque::from(vec![0.0f32; 2 * 400]);
        audio
            .rate
            .store(clamp_rate(rate).to_bits(), Ordering::Release);
        let mut quantum = vec![0.0f32; 2 * 100];
        audio.pull(&mut quantum);
        audio.buffer.lock().unwrap().played_frames
    };
    assert_eq!([at_rate(1.0), at_rate(1.5), at_rate(9.0)], [100, 150, 200]);
}

#[test]
fn pull_resets_phase_across_underrun_at_fast_rate() {
    let shared = SharedAudio::new(1_000, 1, false);
    shared.rate.store(1.75f32.to_bits(), Ordering::Release);
    shared.buffer.lock().unwrap().ring = VecDeque::from(vec![0.1, 0.2]);
    // 2 frames buffered at 1.75x: frame 0 leaves phase 0.75, frame 1 empties ring at phase 1.5,
    // and frame 2 hits underrun which must reset phase to 0.0.
    let mut out = [0.0f32; 3];
    shared.pull(&mut out);
    assert!(
        shared.buffer.lock().unwrap().phase < 1.0,
        "phase must stay < 1.0 after underrun"
    );

    shared.buffer.lock().unwrap().ring = VecDeque::from(vec![0.0, 1.0]);
    let mut refilled = [0.0f32; 1];
    shared.pull(&mut refilled);
    assert!(
        (0.0..=1.0).contains(&refilled[0]),
        "refilled sample extrapolated past [0.0, 1.0]: {refilled:?}"
    );
    assert!(shared.buffer.lock().unwrap().phase < 1.0);

    // Also test carry-over without an intermediate underrun frame: draining whole frames before
    // interpolation keeps weight in [0.0, 1.0).
    let carried = SharedAudio::new(1_000, 1, false);
    carried.rate.store(1.75f32.to_bits(), Ordering::Release);
    carried.buffer.lock().unwrap().ring = VecDeque::from(vec![0.1, 0.2]);
    let mut exact = [0.0f32; 2];
    carried.pull(&mut exact);
    carried.buffer.lock().unwrap().ring = VecDeque::from(vec![0.0, 1.0, 1.0]);
    let mut next = [0.0f32; 1];
    carried.pull(&mut next);
    assert!(
        (0.0..=1.0).contains(&next[0]),
        "carry-over sample extrapolated past [0.0, 1.0]: {next:?}"
    );
}

#[test]
fn clock_active_requires_streaming_unpaused_and_recent_tick() {
    let shared = SharedAudio::new(48_000, 2, false);
    shared.alive.store(true, Ordering::Release);
    let now = Instant::now();

    // Connected with zero sinks: never reached Streaming and never ticked.
    assert!(!shared.is_clock_active_at(now));

    // Reaches Streaming but process callback has not ticked yet.
    shared.streaming.store(true, Ordering::Release);
    assert!(!shared.is_clock_active_at(now));

    // First process callback ticks while unpaused.
    let mut buf = [0.0f32; 8];
    shared.pull(&mut buf);
    let after_tick = Instant::now();
    assert!(shared.is_clock_active_at(after_tick));

    // Paused or non-streaming streams do not drive the master clock.
    shared.paused.store(true, Ordering::Release);
    assert!(!shared.is_clock_active_at(after_tick));
    shared.paused.store(false, Ordering::Release);
    shared.streaming.store(false, Ordering::Release);
    assert!(!shared.is_clock_active_at(after_tick));
    shared.streaming.store(true, Ordering::Release);

    // Stalled sink past CLOCK_STALL_TIMEOUT falls back to wall clock.
    assert!(
        !shared.is_clock_active_at(after_tick + CLOCK_STALL_TIMEOUT + Duration::from_millis(10))
    );
}

#[test]
fn clock_holding_bridges_external_suspend_and_unpause_without_blocking_zero_sinks() {
    let shared = SharedAudio::new(48_000, 2, false);
    shared.alive.store(true, Ordering::Release);
    let t0 = Instant::now();

    // Zero sinks at startup: never ticked, so holding stays false for immediate wall-clock fallback.
    assert!(!shared.is_clock_holding_at(t0));

    // Establish an active stream with one process tick.
    shared.streaming.store(true, Ordering::Release);
    let mut buf = [0.0f32; 8];
    shared.pull(&mut buf);
    let t1 = Instant::now();
    assert!(shared.is_clock_active_at(t1));
    assert!(!shared.is_clock_holding_at(t1));

    // External PipeWire suspend/cork (for example voice call) holds within CLOCK_STALL_TIMEOUT.
    shared.streaming.store(false, Ordering::Release);
    assert!(shared.is_clock_holding_at(t1 + Duration::from_millis(100)));
    assert!(
        !shared.is_clock_holding_at(t1 + CLOCK_STALL_TIMEOUT + Duration::from_millis(10)),
        "prolonged sink loss must release hold so playback falls back to wall clock"
    );

    // Pause for a long call, then unpause: holds within CLOCK_RESUME_GRACE until PipeWire ticks.
    let pause_at = t1 + Duration::from_secs(10);
    shared.set_paused_at(true, pause_at);
    assert!(!shared.is_clock_holding_at(pause_at));

    let resume_at = pause_at + Duration::from_secs(60);
    shared.set_paused_at(false, resume_at);
    assert!(shared.is_clock_holding_at(resume_at + Duration::from_millis(400)));
    assert!(
        !shared.is_clock_holding_at(
            resume_at + output::CLOCK_RESUME_GRACE + Duration::from_millis(10)
        ),
        "resume grace must expire if no sink ever resumes ticking"
    );

    // Once PipeWire ticks again, active clock resumes and hold clears.
    shared.streaming.store(true, Ordering::Release);
    shared.pull(&mut buf);
    let resumed_tick = Instant::now();
    assert!(shared.is_clock_active_at(resumed_tick));
    assert!(!shared.is_clock_holding_at(resumed_tick));

    // Dead PipeWire output never holds the clock.
    shared.alive.store(false, Ordering::Release);
    assert!(!shared.is_clock_holding_at(resumed_tick));
}

#[test]
fn rejects_unsupported_opus_channel_count() {
    for channels in [0u8, 9] {
        let track = AudioTrack {
            codec: AudioCodec::Opus,
            sample_rate: 48_000,
            channels,
            pre_skip: 0,
            timescale: 48_000,
            samples: Vec::new(),
            language: None,
            title: None,
        };
        assert!(matches!(
            AudioDecoder::open(&track),
            Err(AudioError::Channels(c)) if c == channels
        ));
    }
}

#[test]
fn vorbis_rejects_malformed_headers() {
    let track = AudioTrack {
        codec: AudioCodec::Vorbis {
            headers: [b"bad".to_vec(), Vec::new(), Vec::new()],
        },
        sample_rate: 48_000,
        channels: 2,
        pre_skip: 0,
        timescale: 48_000,
        samples: Vec::new(),
        language: None,
        title: None,
    };
    assert!(matches!(
        AudioDecoder::open(&track),
        Err(AudioError::Vorbis(_))
    ));
}

#[test]
fn aac_surround_left_downmixes_to_left_channel() {
    const SURROUND_LEFT_FRAMES: &[&[u8]] = &[
        &[
            0x01, 0x18, 0x20, 0x01, 0x08, 0x80, 0x23, 0x04, 0x60, 0x22, 0xb1, 0x44, 0x6c, 0x52,
            0xc8, 0xbb, 0x24, 0xec, 0xa3, 0x7f, 0xb7, 0xef, 0xe6, 0xbf, 0xe3, 0xf7, 0xf3, 0x7f,
            0xf4, 0xfd, 0xfc, 0xfd, 0xff, 0xfa, 0x7e, 0x3c, 0x85, 0x93, 0x19, 0x95, 0xae, 0x13,
            0xb9, 0x03, 0xda, 0xa5, 0xfd, 0x7c, 0xa7, 0x68, 0x96, 0x05, 0xe8, 0xb0, 0xec, 0x7f,
            0x2d, 0x97, 0x22, 0x0c, 0x09, 0x0c, 0x8c, 0x3a, 0x90, 0x33, 0x2e, 0xfb, 0x8e, 0x61,
            0x48, 0xdd, 0x8a, 0x44, 0x21, 0x89, 0x9f, 0x28, 0x98, 0x4a, 0x87, 0x2c, 0x27, 0xe0,
            0x3c, 0xe2, 0xce, 0x04, 0xc6, 0x08, 0x00, 0xc2, 0x30, 0x00, 0x0e,
        ],
        &[
            0x01, 0x18, 0x20, 0x01, 0x08, 0x80, 0x23, 0x04, 0x60, 0x22, 0x9c, 0x75, 0x05, 0x46,
            0x3f, 0x4f, 0xe9, 0xfa, 0xf5, 0xc7, 0x1c, 0x75, 0x3a, 0x9c, 0x34, 0xd5, 0x87, 0xfe,
            0x0c, 0x97, 0xdc, 0xf8, 0xf8, 0xcc, 0x67, 0x7d, 0xfd, 0xc1, 0xfe, 0x3e, 0x02, 0x7d,
            0xfd, 0xc0, 0xf8, 0xf8, 0x03, 0xdf, 0xde, 0x11, 0xf1, 0xf1, 0x18, 0x20, 0x03, 0x08,
            0xc0, 0x00, 0x38,
        ],
    ];
    if !aac_available() {
        return;
    }
    let track = AudioTrack {
        codec: AudioCodec::Aac {
            config: vec![0x11, 0xb0],
        },
        sample_rate: 48_000,
        channels: 6,
        pre_skip: 0,
        timescale: 48_000,
        samples: Vec::new(),
        language: None,
        title: None,
    };
    let mut decoder = AudioDecoder::open(&track).expect("AAC decoder opens");
    let mut pcm = Vec::new();
    for frame in SURROUND_LEFT_FRAMES {
        pcm.clear();
        decoder.decode(frame, &mut pcm).expect("AAC frame decodes");
    }
    assert_eq!(decoder.channels(), 2);
    assert_eq!(pcm.len(), 1024 * 2);

    let (mut max_left, mut max_right) = (0.0f32, 0.0f32);
    for sample in pcm.as_chunks::<2>().0 {
        max_left = max_left.max(sample[0].abs());
        max_right = max_right.max(sample[1].abs());
    }
    assert!(
        max_left > 0.05 && max_right < 0.001,
        "expected surround-left tone on left stereo channel, got L={max_left} R={max_right}"
    );
}

#[test]
fn multichannel_opus_opens_and_downmixes_51_to_stereo() {
    let head = opus_multistream_head(6, 312).expect("5.1 OpusHead");
    assert_eq!(&head[..8], b"OpusHead");
    assert_eq!(head[9], 6);
    assert_eq!(head[18], 1);
    assert_eq!(&head[19..], &[4, 2, 0, 4, 1, 2, 3, 5]);
    assert!(opus_multistream_head(2, 0).is_none());
    assert!(opus_multistream_head(9, 0).is_none());

    let track = AudioTrack {
        codec: AudioCodec::Opus,
        sample_rate: 48_000,
        channels: 6,
        pre_skip: 312,
        timescale: 48_000,
        samples: Vec::new(),
        language: None,
        title: None,
    };
    let Ok(mut decoder) = AudioDecoder::open(&track) else {
        return;
    };
    assert_eq!(decoder.sample_rate(), 48_000);
    assert_eq!(decoder.channels(), 2);

    // Generate a real 5.1 Opus packet using `ffmpeg` if installed and verify stereo downmix.
    let Ok(dir) = tempfile::tempdir() else {
        return;
    };
    let ogg_path = dir.path().join("opus51.webm");
    let status = std::process::Command::new("ffmpeg")
        .args([
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=0.1",
            "-f",
            "lavfi",
            "-i",
            "anullsrc=r=48000:cl=mono:d=0.1",
            "-filter_complex",
            "[0:a][1:a][1:a][1:a][1:a][1:a]join=inputs=6:channel_layout=5.1[a]",
            "-map",
            "[a]",
            "-c:a",
            "libopus",
            "-threads",
            "1",
        ])
        .arg(&ogg_path)
        .status();
    if !status.is_ok_and(|s| s.success()) {
        return;
    }
    let mut file = std::fs::File::open(&ogg_path).expect("open 5.1 webm");
    let audio_index = crate::container::MediaAudioIndex::parse(&mut file).expect("parse 5.1 webm");
    assert_eq!(audio_index.audio[0].channels, 6);
    let mut pkt = Vec::new();
    let mut pcm = Vec::new();
    for idx in 0..audio_index.audio[0].samples.len().min(4) {
        audio_index
            .read_audio_packet(&mut file, 0, idx, &mut pkt)
            .expect("read opus packet");
        decoder.decode(&pkt, &mut pcm).expect("5.1 opus decodes");
    }
    assert_eq!(decoder.channels(), 2);
    assert_ne!(pcm, [] as [f32; 0]);
    assert_eq!(pcm.len() % 2, 0);
    let peak_left = pcm
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| pair[0].abs())
        .fold(0.0f32, f32::max);
    assert!(
        peak_left > 0.05,
        "expected audible left channel, got {peak_left}"
    );
}

#[test]
fn smpte_and_vorbis_51_downmix_route_surround_and_skip_lfe() {
    // SMPTE 5.1: [FL, FR, FC, LFE, BL, BR]
    let mut out = Vec::new();
    append_downmixed(&[0.0f32, 0.0, 0.0, 0.8, 0.0, 0.0], 6, &mut out, |s| s);
    assert_eq!(out, [0.0, 0.0], "LFE must not pan left");

    out.clear();
    append_downmixed(&[0.0f32, 0.0, 0.0, 0.0, 0.6, 0.0], 6, &mut out, |s| s);
    assert!((out[0] - 0.3).abs() < 1e-6 && out[1].abs() < 1e-6);

    out.clear();
    append_downmixed(&[0.0f32, 0.0, 0.0, 0.0, 0.0, 0.6], 6, &mut out, |s| s);
    assert!(out[0].abs() < 1e-6 && (out[1] - 0.3).abs() < 1e-6);

    // Vorbis 5.1: [FL, FC, FR, BL, BR, LFE]
    out.clear();
    append_downmixed_with_order(
        &[0.0f32, 0.0, 0.0, 0.6, 0.0, 0.8],
        6,
        ChannelOrder::Vorbis,
        &mut out,
        |s| s,
    );
    assert!((out[0] - 0.3).abs() < 1e-6 && out[1].abs() < 1e-6);
}

#[test]
fn he_aac_backward_compatible_config_skips_symphonia() {
    assert!(is_plain_aac_lc(&[0x12, 0x08]));
    assert!(is_plain_aac_lc(&[0x11, 0xb0]));
    // Explicit backward-compatible HE-AAC: AOT=2 + 0x2b7 SBR extension.
    assert!(!is_plain_aac_lc(&[0x12, 0x10, 0x56, 0xe5, 0x00]));
    // Explicit SBR (AOT=5) and empty configs.
    assert!(!is_plain_aac_lc(&[0x2b, 0x92, 0x08, 0x00]));
    assert!(!is_plain_aac_lc(&[]));
}

#[test]
fn fdk_stream_info_rejects_zero_channels_and_clamps_sample_rate() {
    assert_eq!(fdk::validated_stream_info(48_000, 1024, 0, 4096), None);
    assert_eq!(fdk::validated_stream_info(48_000, 0, 2, 4096), None);
    assert_eq!(
        fdk::validated_stream_info(1_000, 1024, 2, 4096),
        Some((Some(8_000), 2, 1024))
    );
    assert_eq!(
        fdk::validated_stream_info(1_000_000, 1024, 2, 4096),
        Some((Some(384_000), 2, 1024))
    );
}
