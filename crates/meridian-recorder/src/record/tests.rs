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
