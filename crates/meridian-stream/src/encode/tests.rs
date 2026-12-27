use super::*;
use crate::net::{
    recovery::{Plan, Recovery},
    wire::Report,
};

#[test]
fn gpu_encode_error_still_waits_for_commands_and_releases_frame() {
    let mut waited = false;
    let res: Result<(u32, ()), EncodeError> = finish_gpu_encode_step(
        || Err(EncodeError::NoCodec),
        || {
            waited = true;
            Ok(())
        },
    );
    assert!(res.is_err());
    assert!(
        waited,
        "wait_converted must still run when encode_from fails after commands.run"
    );
}

#[test]
fn with_gpu_failure_preserves_setup_for_next_codec_and_cpu_fallback() {
    let mut tried = Vec::new();
    let res: Result<&str, (Option<&str>, EncodeError)> = select_gpu_codec(
        "setup",
        wire::CODEC_H265 | wire::CODEC_H264,
        |_, codec| {
            tried.push(codec);
            Ok(codec)
        },
        |setup, codec| match codec {
            nal::Codec::H265 => Err((Some(setup), EncodeError::NoCodec)),
            nal::Codec::H264 => Ok("h264-gpu"),
        },
    );
    assert_eq!(
        tried,
        vec![nal::Codec::H265, nal::Codec::H264],
        "with_gpu failure on H.265 must continue trying H.264"
    );
    assert_eq!(res.expect("H.264 fallback succeeds"), "h264-gpu");

    // When both GPU codecs fail during with_gpu, setup must still be returned for CPU fallback.
    let both_failed: Result<&str, (Option<&str>, EncodeError)> = select_gpu_codec(
        "setup",
        wire::CODEC_H265 | wire::CODEC_H264,
        |_, codec| Ok(codec),
        |setup, _| Err((Some(setup), EncodeError::NoCodec)),
    );
    assert!(
        matches!(both_failed, Err((Some("setup"), _))),
        "setup must be preserved on with_gpu failure for CPU fallback"
    );
}

#[test]
fn cpu_plan_jump_to_safe_forces_keyframe_and_clears_refers_to() {
    let mut recovery = Recovery::default();
    let p0 = recovery.plan(true);
    assert!(cpu_forces_key(Some(&p0), 0));
    recovery.encoded(&p0, 0);
    recovery.report(&Report {
        good: Some(0),
        ..Report::default()
    });

    let p1 = recovery.plan(true);
    assert!(!cpu_forces_key(Some(&p1), 0));
    recovery.encoded(&p1, 1);

    let p2 = recovery.plan(true);
    assert!(!cpu_forces_key(Some(&p2), 1));
    recovery.encoded(&p2, 2);

    assert!(recovery.report(&Report {
        good: Some(0),
        lost: Some(2),
        ..Report::default()
    }));

    // Even if a plan requests jumping back to safe order 0 while CPU is at order 2,
    // CPU forces an IDR (order 0) so Recovery records refers_to == None.
    let gpu_plan = recovery.plan(true);
    assert_eq!(gpu_plan.from, Some(0));
    assert!(cpu_forces_key(Some(&gpu_plan), 2));

    let cpu_plan = recovery.plan(false);
    assert_eq!(
        cpu_plan,
        Plan {
            from: None,
            keep: Vec::new()
        }
    );
    assert!(cpu_forces_key(Some(&cpu_plan), 2));
    let (_, refers_to) = recovery.encoded(&cpu_plan, 0);
    assert_eq!(refers_to, None);
}
