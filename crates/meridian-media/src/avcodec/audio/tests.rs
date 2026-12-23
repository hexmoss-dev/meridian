use super::*;

#[test]
fn sample_formats_map_to_kinds_and_planarity() {
    assert_eq!(SampleKind::from_format(1), Some((SampleKind::S16, false)));
    assert_eq!(SampleKind::from_format(8), Some((SampleKind::F32, true)));
    assert_eq!(SampleKind::from_format(11), Some((SampleKind::S64, true)));
    assert_eq!(SampleKind::from_format(12), None);
    assert_eq!(SampleKind::from_format(-1), None);

    let pcm = [i16::MIN, 0, 16384];
    // SAFETY: `pcm` holds three samples.
    let read = |index| unsafe { SampleKind::S16.read(pcm.as_ptr().cast(), index) };
    assert_eq!(
        [read(0), read(1), read(2)].map(f32::to_bits),
        [-1.0f32, 0.0, 0.5].map(f32::to_bits)
    );
}

#[test]
#[cfg(target_pointer_width = "64")]
fn parameter_and_layout_heads_match_64bit_linux_abi() {
    assert_eq!(std::mem::offset_of!(AvCodecParametersHead, codec_tag), 8);
    assert_eq!(std::mem::offset_of!(AvCodecParametersHead, extradata), 16);
    assert_eq!(
        std::mem::offset_of!(AvCodecParametersHead, extradata_size),
        24
    );
    assert_eq!(std::mem::size_of::<AvChannelLayout>(), 24);
    assert_eq!(std::mem::offset_of!(AvBufferRefHead, data), 8);
    assert_eq!(std::mem::offset_of!(AvBufferRefHead, size), 16);
    assert_eq!(std::mem::size_of::<AvBufferRefHead>(), 24);
}

#[test]
fn validate_audio_frame_uses_frame_plane_count_and_checks_buffer_bounds() {
    let mut storage = [0u8; 64];
    let mut heap_planes = [storage.as_mut_ptr(); 9];
    let mut inline_data = [ptr::null_mut::<u8>(); 8];
    inline_data[0] = storage.as_mut_ptr();
    inline_data[1] = storage.as_mut_ptr();
    let data_ptr = inline_data.as_ptr();

    // Mid-stream planar channel count increase: AVCodecContext reports 10
    // channels while the buffered AVFrame has only 9 heap-allocated planes.
    let planar_frame = FrameFields {
        data: inline_data,
        data_ptr,
        linesize: [16, 0, 0, 0, 0, 0, 0, 0],
        extended_data: heap_planes.as_mut_ptr(),
        width: 0,
        height: 0,
        nb_samples: 4,
        format: 8, // FLTP
        pts: 0,
    };
    let validated = validate_audio_frame(&planar_frame, 10, |plane| {
        (plane < heap_planes.len()).then_some((storage.as_ptr(), storage.len()))
    })
    .expect("uses the frame's own 9 planes instead of reading plane 9 OOB");
    assert_eq!(validated.channels, 9);
    assert_eq!(validated.planes.len(), 9);

    // Inline 8-slot AVFrame.data must still be rejected for >8 planar channels.
    let bad_inline = FrameFields {
        extended_data: inline_data.as_mut_ptr(),
        ..planar_frame
    };
    assert!(
        validate_audio_frame(&bad_inline, 10, |plane| {
            (plane < 9).then_some((storage.as_ptr(), storage.len()))
        })
        .is_err()
    );

    // Interleaved S16: linesize and AVBufferRef must cover frames * channels * 2.
    let interleaved = FrameFields {
        data: inline_data,
        data_ptr,
        linesize: [32, 0, 0, 0, 0, 0, 0, 0],
        extended_data: inline_data.as_mut_ptr(),
        width: 0,
        height: 0,
        nb_samples: 8,
        format: 1, // S16
        pts: 0,
    };
    assert!(
        validate_audio_frame(&interleaved, 2, |plane| {
            (plane == 0).then_some((storage.as_ptr(), 32))
        })
        .is_ok()
    );
    // Context grew to 4 channels (64 bytes needed) while frame buffer has 32 bytes.
    assert!(
        validate_audio_frame(&interleaved, 4, |plane| {
            (plane == 0).then_some((storage.as_ptr(), 32))
        })
        .is_err()
    );
    // Short linesize rejected even when backing buffer is large.
    let short_linesize = FrameFields {
        linesize: [16, 0, 0, 0, 0, 0, 0, 0],
        ..interleaved
    };
    assert!(
        validate_audio_frame(&short_linesize, 2, |plane| {
            (plane == 0).then_some((storage.as_ptr(), 64))
        })
        .is_err()
    );
}

#[test]
fn validate_audio_frame_rejects_short_linesize_and_inline_over_eight_planes() {
    let mut storage = [0u8; 64];
    let mut data = [ptr::null_mut::<u8>(); 8];
    data[0] = storage.as_mut_ptr();
    data[1] = storage.as_mut_ptr();
    let data_ptr = data.as_ptr();
    let extended_data = data.as_mut_ptr();
    let make = |format, nb_samples, linesize0| FrameFields {
        data,
        data_ptr,
        linesize: [linesize0, 0, 0, 0, 0, 0, 0, 0],
        extended_data,
        width: 0,
        height: 0,
        nb_samples,
        format,
        pts: 0,
    };

    // Interleaved S16 (format 1), 8 frames * 2 channels * 2 bytes = 32 bytes required.
    let one_buf = |plane| (plane == 0).then_some((storage.as_ptr(), storage.len()));
    assert!(validate_audio_frame(&make(1, 8, 32), 2, one_buf).is_ok());
    assert!(validate_audio_frame(&make(1, 8, 16), 2, one_buf).is_err());
    assert!(validate_audio_frame(&make(1, 8, -4), 2, one_buf).is_err());

    // Planar F32 (format 8): 10 channels cannot point into 8-slot inline AVFrame.data.
    assert!(
        validate_audio_frame(&make(8, 4, 16), 10, |plane| {
            (plane < 10).then_some((storage.as_ptr(), storage.len()))
        })
        .is_err()
    );
    // Planar F32: 4 channels with only 2 non-null planes must be rejected.
    assert!(
        validate_audio_frame(&make(8, 4, 16), 4, |plane| {
            (plane < 4).then_some((storage.as_ptr(), storage.len()))
        })
        .is_err()
    );
}

#[test]
fn decodes_configured_aac_when_the_system_has_libavcodec() {
    // AudioSpecificConfig of AAC-LC, 44.1 kHz, mono.
    let Ok(mut decoder) = AvcodecAudio::new(c"aac", &[0x12, 0x08], 48_000, 2) else {
        return;
    };
    // A single channel element with no spectral data: one frame of silence.
    let silent_frame = [0x01, 0x40, 0x20, 0x07];
    let mut pcm = Vec::new();
    for _ in 0..3 {
        decoder
            .decode(&silent_frame, &mut pcm)
            .expect("AAC frame decodes");
    }
    assert_eq!((decoder.sample_rate(), decoder.channels()), (44_100, 1));
    assert_eq!(pcm.len() % 1024, 0);
    assert!(pcm.len() >= 1024 * 2, "decoded {} samples", pcm.len());
    assert!(pcm.iter().all(|sample| sample.abs() < 1e-3));
}
