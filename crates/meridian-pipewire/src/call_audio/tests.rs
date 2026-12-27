use super::*;

#[test]
fn call_jitter_ring_bounds_latency_and_mutes_cleanly() {
    let state = SharedCallState::new(48_000, 1, CALL_QUANTUM_FRAMES);
    let chunk = vec![0.5f32; 480];
    for _ in 0..30 {
        state.push_playback(&chunk, 1);
    }
    let queued = state.playback_ring.lock().unwrap().len();
    assert!(queued <= state.max_playback_samples);

    let mut out = vec![0.0f32; 480];
    state.pull_playback(&mut out);
    assert!((out[0] - 0.5).abs() < 1e-6);
    assert!(f32::from_bits(state.output_level_bits.load(Ordering::Acquire)) > 0.4);

    state.speaker_muted.store(true, Ordering::Release);
    state.pull_playback(&mut out);
    assert!(out.iter().all(|&s| s.abs() < f32::EPSILON));
    assert_eq!(state.output_level_bits.load(Ordering::Acquire), 0);
}

#[test]
fn echo_cancel_args_escape_targets() {
    let cfg = CallAudioConfig {
        channels: 2,
        input_target: Some("mic\"1\nfoo".to_owned()),
        output_target: Some("spk\\2\r\tbar".to_owned()),
        ..CallAudioConfig::default()
    };
    let args = build_echo_cancel_args(&cfg, 7, "src-7", "sink-7");
    assert!(args.contains("aec.method = webrtc"));
    assert!(args.contains("audio.channels = 2"));
    assert!(args.contains("meridian-aec-capture-7"));
    assert!(args.contains("meridian-aec-playback-7"));
    assert!(args.contains("mic\\\"1\\nfoo"));
    assert!(args.contains("spk\\\\2\\r\\tbar"));
}

#[test]
fn aec_destroy_hook_clears_raw_pointer_and_ignores_null_data() {
    let sentinel = std::ptr::dangling_mut::<pw_sys::pw_impl_module>();
    let raw = Rc::new(Cell::new(sentinel));
    // SAFETY: null data is ignored by `on_aec_module_destroy`.
    unsafe { on_aec_module_destroy(ptr::null_mut()) };
    assert_eq!(raw.get(), sentinel);
    // SAFETY: `raw` is a live `Cell<*mut pw_impl_module>` for the call.
    unsafe { on_aec_module_destroy(Rc::as_ptr(&raw).cast_mut().cast()) };
    assert!(raw.get().is_null());
}

#[test]
fn stereo_playback_push_and_pull_keep_channel_alignment() {
    let state = SharedCallState::new(48_000, 2, CALL_QUANTUM_FRAMES);
    // Push 2 full stereo frames plus 1 trailing odd sample (must be ignored).
    state.push_playback(&[0.25, -0.25, 0.5, -0.5, 0.99], 2);
    state.push_playback(&[0.75, -0.75], 2);

    // Pull into an odd-sized slice: only 1 whole frame (2 samples) is taken,
    // leaving the remaining stereo frames phase-aligned.
    let mut odd_out = [1.0f32; 3];
    state.pull_playback(&mut odd_out);
    for (actual, expected) in odd_out.iter().zip([0.25, -0.25, 0.0]) {
        assert!((actual - expected).abs() < f32::EPSILON);
    }

    let mut rest = [0.0f32; 4];
    state.pull_playback(&mut rest);
    for (actual, expected) in rest.iter().zip([0.5, -0.5, 0.75, -0.75]) {
        assert!((actual - expected).abs() < f32::EPSILON);
    }
}

#[test]
fn compute_rms_rejects_non_finite_samples() {
    let rms = compute_rms(&[f32::NAN, 0.5]);
    assert!(rms.is_finite(), "RMS must never leak NaN");
    assert_eq!(rms, 0.0);
    assert_eq!(compute_rms(&[f32::INFINITY, 0.5]), 0.0);
}

#[test]
fn low_rate_playback_ring_holds_full_quantum_without_truncation() {
    let state = SharedCallState::new(8_000, 1, 2048);
    let chunk: Vec<f32> = (0..2048).map(|i| (i as f32) / 2048.0).collect();
    state.push_playback(&chunk, 1);
    let mut out = vec![0.0f32; 2048];
    state.pull_playback(&mut out);
    assert!(
        (out[2047] - chunk[2047]).abs() < 1e-6,
        "playback ring must retain a full 2048-frame quantum at 8 kHz"
    );
}

#[test]
fn capture_chunk_aligns_stereo_samples_and_sanitizes_rms() {
    let mut bytes = Vec::new();
    for sample in [0.25f32, -0.25, 0.5, -0.5, 0.99] {
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    let mut scratch = Vec::new();
    let rms = decode_capture_chunk(&bytes, 2, false, &mut scratch).expect("two stereo frames");
    assert_eq!(scratch.len(), 4);
    assert!((scratch[3] - (-0.5)).abs() < f32::EPSILON);
    assert!(rms.is_finite() && rms > 0.0);

    let single_sample = 0.5f32.to_le_bytes();
    assert!(
        decode_capture_chunk(&single_sample, 2, false, &mut scratch).is_none(),
        "partial stereo frame must be dropped"
    );
}
