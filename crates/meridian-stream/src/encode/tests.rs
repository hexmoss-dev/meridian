use super::*;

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
