use std::{io::Write, os::unix::fs::MetadataExt};

use super::*;

fn temp_mp4_path(label: &str) -> PathBuf {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system time")
        .as_nanos();
    std::env::temp_dir().join(format!(
        "meridian-recorder-{label}-{}-{unique}.mp4",
        std::process::id()
    ))
}

#[test]
fn constraints_transitions_preserve_compatible_tracks_and_finalize_on_codec_switch() {
    assert_eq!(
        plan_constraints_action(None, false, false),
        ConstraintsAction::Keep
    );
    assert_eq!(
        plan_constraints_action(Some(EncodingKind::Cpu), false, true),
        ConstraintsAction::Keep
    );
    assert_eq!(
        plan_constraints_action(Some(EncodingKind::Cpu), true, false),
        ConstraintsAction::Reset
    );
    assert_eq!(
        plan_constraints_action(Some(EncodingKind::Cpu), true, true),
        ConstraintsAction::Finalize
    );
    assert_eq!(
        plan_constraints_action(Some(EncodingKind::ReadBack), false, true),
        ConstraintsAction::SwitchReadBackToCpu
    );
    assert_eq!(
        plan_constraints_action(Some(EncodingKind::ReadBack), false, false),
        ConstraintsAction::Reset
    );
}

#[test]
fn h265_to_shared_after_video_started_finalizes_instead_of_mixing_codecs() {
    let mut mp4 = Mp4::new(Vec::new(), None);
    mp4.describe_video(Video {
        codec: VideoCodec::H265,
        width: 128,
        height: 128,
        config: vec![0u8; 23],
    });
    assert!(mp4.has_video());

    assert_eq!(
        plan_constraints_action(Some(EncodingKind::Gpu), false, mp4.has_video()),
        ConstraintsAction::Finalize,
        "GPU-to-shared fallback after opening an H.265 track must finalize cleanly"
    );
    assert_eq!(
        plan_constraints_action(Some(EncodingKind::Gpu), false, false),
        ConstraintsAction::Reset,
        "GPU-to-shared fallback before frame 0 may reset cleanly"
    );
    assert_eq!(
        plan_constraints_action(Some(EncodingKind::Gpu), true, mp4.has_video()),
        ConstraintsAction::Keep
    );
}

#[test]
fn checked_frame_sizing_rejects_zero_and_overflow() {
    assert_eq!(rgba_byte_len(0, 1080), None);
    assert_eq!(rgba_byte_len(1920, 0), None);
    assert_eq!(rgba_byte_len(u32::MAX, u32::MAX), None);
    assert_eq!(rgba_byte_len(1920, 1080), Some(8_294_400));

    assert_eq!(nv12_coded_layout((0, 1080)), None);
    assert_eq!(nv12_coded_layout((1920, 0)), None);
    assert_eq!(nv12_coded_layout((u32::MAX, 16)), None);
    assert_eq!(nv12_coded_layout((16, u32::MAX)), None);
    assert_eq!(
        nv12_coded_layout((1920, 1080)),
        Some(((1920, 1088), 3_133_440))
    );
    assert_eq!(
        nv12_coded_layout((65_536, 65_536)),
        Some(((65_536, 65_536), 6_442_450_944))
    );
}

#[test]
fn lazy_mp4_leaves_no_file_when_stopped_without_video() {
    let path = temp_mp4_path("empty-stop");
    let mut mp4 = Mp4::new(
        LazyFile::new(path.clone()),
        Some(Audio {
            channels: 2,
            pre_skip: 312,
        }),
    );
    mp4.add_audio(Duration::from_millis(20), vec![1, 2, 3], 960)
        .expect("audio queued");
    mp4.finish(Duration::from_secs(1))
        .expect("finish empty mp4");
    assert!(
        !path.exists(),
        "stopping before any video frame must not leave a 0-byte MP4"
    );
}

#[test]
fn lazy_mp4_writes_private_file_once_video_is_ready() {
    let path = temp_mp4_path("with-video");
    let mut mp4 = Mp4::new(LazyFile::new(path.clone()), None);
    mp4.describe_video(Video {
        codec: VideoCodec::H264,
        width: 64,
        height: 64,
        config: vec![1, 0x42, 0, 0x1e, 0xff, 0xe1, 0, 1, 0x67, 1, 0, 1, 0x68],
    });
    assert!(
        !path.exists(),
        "describing video alone must not create an empty file"
    );
    mp4.add_video(Duration::ZERO, vec![0, 0, 0, 1, 0x65], true)
        .expect("add video");
    mp4.finish(Duration::from_millis(33)).expect("finish mp4");

    let metadata = std::fs::metadata(&path).expect("output mp4 written");
    assert_eq!(metadata.mode() & 0o777, 0o600);
    assert!(metadata.len() > 0);
    std::fs::remove_file(&path).expect("remove temp mp4");
}

#[test]
fn lazy_file_unlinks_unflushed_file_on_drop() {
    let path = temp_mp4_path("unflushed");
    {
        let mut file = LazyFile::new(path.clone());
        file.write_all(b"partial").expect("buffer partial bytes");
        assert!(path.exists());
    }
    assert!(
        !path.exists(),
        "dropping an unflushed LazyFile must remove the partial file"
    );
}

#[test]
fn modifier_retry_bails_out_when_gbm_returns_unlisted_modifier() {
    const DRM_FORMAT_MOD_INVALID: u64 = 0x00ff_ffff_ffff_ffff;

    let mut invalid_attempts = 0;
    let invalid_outcome: Option<()> = try_modifiers(vec![0, 1], |remaining| {
        invalid_attempts += 1;
        assert!(
            invalid_attempts <= remaining.len(),
            "modifier retry looped without shrinking remaining list: {remaining:?}"
        );
        Err(Some(DRM_FORMAT_MOD_INVALID))
    });
    assert_eq!(invalid_outcome, None);
    assert_eq!(invalid_attempts, 1);

    let mut unknown_attempts = 0;
    let unknown_outcome: Option<()> = try_modifiers(vec![10, 20], |remaining| {
        unknown_attempts += 1;
        assert!(
            unknown_attempts <= remaining.len(),
            "modifier retry looped on unlisted modifier: {remaining:?}"
        );
        Err(Some(99))
    });
    assert_eq!(unknown_outcome, None);
    assert_eq!(unknown_attempts, 1);

    let mut tried = Vec::new();
    let recovered = try_modifiers(vec![10, 20], |remaining| {
        tried.push(remaining.to_vec());
        if remaining.contains(&10) {
            Err(Some(10))
        } else {
            Ok(remaining[0])
        }
    });
    assert_eq!(recovered, Some(20));
    assert_eq!(tried, vec![vec![10, 20], vec![20]]);

    let mut fatal_attempts = 0;
    let fatal_outcome: Option<()> = try_modifiers(vec![10, 20], |_| {
        fatal_attempts += 1;
        Err(None)
    });
    assert_eq!(fatal_outcome, None);
    assert_eq!(fatal_attempts, 1);
}

#[test]
fn frame_clock_anchors_to_first_frame_and_drops_duplicate_stale_shown() {
    let started_at = Duration::from_secs(10);
    let mut clock = FrameClock::new(started_at, 60);
    let pre_start_shown = started_at.saturating_sub(Duration::from_millis(10));
    let frame_step = Duration::from_micros(16_670);

    assert_eq!(
        clock.accept(Some(pre_start_shown), started_at),
        Some(Duration::ZERO),
        "first frame must anchor the timeline at zero"
    );
    assert_eq!(
        clock.align_sound(started_at),
        Some(Duration::from_millis(10)),
        "sound must align against the anchored first-frame origin"
    );
    assert_eq!(
        clock.accept(
            Some(pre_start_shown),
            started_at + Duration::from_millis(20)
        ),
        None,
        "duplicate stale presentation timestamp must be dropped"
    );
    assert_eq!(
        clock.accept(
            Some(pre_start_shown + frame_step),
            started_at + Duration::from_millis(25)
        ),
        Some(frame_step),
        "next frame one interval after pre-start origin must be accepted at its true delta"
    );
    assert_eq!(
        clock.accept(
            Some(pre_start_shown + frame_step),
            started_at + Duration::from_millis(80)
        ),
        None,
        "repeating the last shown timestamp even after a long pause must be dropped"
    );
}

#[test]
fn frame_clock_keeps_vrr_spacing_bounded_and_preserves_fractional_cadence() {
    let started_at = Duration::from_secs(10);
    let rate = 60;
    let interval = Duration::from_secs(1) / rate;
    let min_step = interval / 2;
    let mut clock = FrameClock::new(started_at, rate);

    let first = clock
        .accept(Some(started_at), started_at)
        .expect("frame 0 accepted");
    assert_eq!(first, Duration::ZERO);

    let late_offset = Duration::from_millis(28);
    let second = clock
        .accept(Some(started_at + late_offset), started_at + late_offset)
        .expect("late frame accepted");
    assert_eq!(second, late_offset);

    let mut accepted = vec![first, second];
    let vrr_tick = Duration::from_micros(4_167);
    for step in 1..=40 {
        let raw = started_at + late_offset + vrr_tick * step;
        if let Some(at) = clock.accept(Some(raw), raw) {
            accepted.push(at);
        }
    }
    assert!(
        accepted.len() >= 8,
        "expected ongoing 60 fps capture from 240 Hz VRR"
    );
    for pair in accepted.windows(2) {
        assert!(
            pair[1] > pair[0] && pair[1].saturating_sub(pair[0]) >= min_step,
            "consecutive accepted timestamps must be spaced by at least {min_step:?}: {pair:?}"
        );
    }

    // 144 Hz recorded at 60 fps alternates 2- and 3-refresh steps to average 60 fps.
    let mut clock_144 = FrameClock::new(started_at, 60);
    let mut kept_144 = Vec::new();
    for refresh in 0..288u64 {
        let raw = started_at + Duration::from_nanos(refresh * 1_000_000_000 / 144);
        if let Some(at) = clock_144.accept(Some(raw), raw) {
            kept_144.push(at);
        }
    }
    let span = kept_144
        .last()
        .expect("last")
        .saturating_sub(*kept_144.first().expect("first"));
    let fps = (kept_144.len() - 1) as f64 / span.as_secs_f64();
    assert!(
        (fps - 60.0).abs() < 1.0,
        "144 Hz -> 60 fps got {fps:.2} fps"
    );
}

#[test]
fn pre_origin_audio_is_bounded_and_dropped_before_first_video_frame_anchor() {
    let started_at = Duration::from_secs(10);
    let mut clock = FrameClock::new(started_at, 60);
    let mut pending = PreOriginAudio::default();

    for step in 1..=25u64 {
        pending.push(sound::Packet {
            at: started_at + Duration::from_millis(step * 20),
            data: vec![step as u8],
        });
    }
    assert!(
        pending.drain_aligned(&clock).is_empty(),
        "audio must wait until the first video frame anchors the origin"
    );
    assert_eq!(pending.packets.len(), 25);

    pending.push(sound::Packet {
        at: started_at + Duration::from_millis(510),
        data: vec![0xAA],
    });
    pending.push(sound::Packet {
        at: started_at + Duration::from_millis(540),
        data: vec![0xBB],
    });

    let origin = started_at + Duration::from_millis(520);
    assert_eq!(clock.accept(Some(origin), origin), Some(Duration::ZERO));
    let aligned = pending.drain_aligned(&clock);
    assert_eq!(
        aligned,
        vec![
            (Duration::ZERO, vec![0xAA]),
            (Duration::from_millis(20), vec![0xBB]),
        ],
        "pre-origin audio ending at or before frame 0 must be dropped"
    );

    let mut capped = PreOriginAudio::default();
    for step in 0..(MAX_PRE_VIDEO_AUDIO_PACKETS + 10) {
        capped.push(sound::Packet {
            at: started_at + Duration::from_millis(step as u64 * 20),
            data: Vec::new(),
        });
    }
    assert_eq!(capped.packets.len(), MAX_PRE_VIDEO_AUDIO_PACKETS);
}

#[test]
fn lazy_file_refuses_symlink_and_fifo_and_enforces_0600_mode() {
    use std::os::unix::fs::PermissionsExt as _;

    let path = temp_mp4_path("symlink-check");
    let target = temp_mp4_path("symlink-target");
    std::os::unix::fs::symlink(&target, &path).expect("create symlink");
    {
        let mut file = LazyFile::new(path.clone());
        let err = file
            .write_all(b"secret")
            .expect_err("symlink output path must fail");
        assert!(err.raw_os_error().is_some());
    }
    assert!(!target.exists(), "symlink target must not be created");
    let _ = std::fs::remove_file(&path);

    let mode_path = temp_mp4_path("mode-tighten");
    std::fs::write(&mode_path, b"old").expect("write existing file");
    std::fs::set_permissions(&mode_path, std::fs::Permissions::from_mode(0o644))
        .expect("set loose permissions");
    {
        let mut file = LazyFile::new(mode_path.clone());
        file.write_all(b"fresh").expect("write existing regular");
        file.flush().expect("flush existing regular");
    }
    let meta = std::fs::metadata(&mode_path).expect("metadata");
    assert_eq!(meta.mode() & 0o777, 0o600);
    let _ = std::fs::remove_file(&mode_path);

    let fifo_path = temp_mp4_path("fifo-check");
    rustix::fs::mknodat(
        rustix::fs::CWD,
        &fifo_path,
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::from_raw_mode(0o600),
        0,
    )
    .expect("create fifo");
    {
        let mut file = LazyFile::new(fifo_path.clone());
        assert!(
            file.write_all(b"data").is_err(),
            "fifo output must fail without blocking"
        );
    }
    let _ = std::fs::remove_file(&fifo_path);
}

#[test]
fn finalize_recording_flushes_and_patches_duration_after_loop_error() {
    let path = temp_mp4_path("finalize-after-error");
    let mut mp4 = Mp4::new(LazyFile::new(path.clone()), None);
    mp4.describe_video(Video {
        codec: VideoCodec::H264,
        width: 64,
        height: 64,
        config: vec![1, 0x42, 0, 0x1e, 0xff, 0xe1, 0, 1, 0x67, 1, 0, 1, 0x68],
    });
    mp4.add_video(Duration::ZERO, vec![0, 0, 0, 1, 0x65], true)
        .expect("first frame");
    mp4.add_video(Duration::from_millis(500), vec![0, 0, 0, 1, 0x65], true)
        .expect("second keyframe flushes first fragment");

    let mut encoder_finished = false;
    let mut sound_stopped = false;
    let err = finalize_recording(
        Err(RecordError::Unreadable),
        |_mp4| {
            encoder_finished = true;
            Ok(())
        },
        |_mp4| {
            sound_stopped = true;
            Ok(())
        },
        mp4,
        Duration::from_millis(1000),
        path.clone(),
    )
    .err()
    .expect("loop error must still be returned");
    assert!(matches!(err, RecordError::Unreadable));
    assert!(encoder_finished, "encoder must finish on loop error");
    assert!(sound_stopped, "sound must stop on loop error");

    let bytes = std::fs::read(&path).expect("finalized mp4 on disk");
    let index = meridian_media::mp4::Mp4Index::parse(&mut std::io::Cursor::new(&bytes))
        .expect("finalized mp4 must parse cleanly");
    assert_eq!(index.video.samples.len(), 2);
    assert!(
        index.duration() >= Duration::from_millis(900),
        "mvhd/mehd duration must be patched, got {:?}",
        index.duration()
    );
    let _ = std::fs::remove_file(&path);
}
