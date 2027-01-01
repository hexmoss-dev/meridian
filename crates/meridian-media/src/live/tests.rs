use super::*;

fn test_roundtrip(codec: VideoCodec) {
    if !supported_live_encoders().contains(&codec) {
        return;
    }
    let mut encoder = LiveVideoEncoder::open(LiveEncoderConfig {
        codec,
        width: 64,
        height: 48,
        fps: 30,
        bitrate_bps: 250_000,
    })
    .expect("encoder opens");
    let mut decoder = LiveVideoDecoder::open(codec, 64, 48).expect("decoder opens");

    let mut rgba = vec![0u8; 64 * 48 * 4];
    for px in rgba.as_chunks_mut::<4>().0 {
        px.copy_from_slice(&[80, 140, 200, 255]);
    }

    let f0 = encoder
        .encode_rgba(&rgba, 64 * 4, Duration::from_millis(0))
        .expect("first frame");
    assert!(f0.keyframe);
    assert_ne!(f0.data, [] as [u8; 0]);

    encoder.set_bitrate(450_000).expect("set_bitrate");
    encoder.request_keyframe();
    let f1 = encoder
        .encode_rgba(&rgba, 64 * 4, Duration::from_millis(33))
        .expect("second frame");
    assert!(f1.keyframe);

    let d0 = decoder.decode(f0.pts, &f0.data).expect("decode 0");
    let d1 = decoder.decode(f1.pts, &f1.data).expect("decode 1");
    let frame = d0.or(d1).expect("at least one decoded frame");
    assert_eq!((frame.width, frame.height), (64, 48));
    assert_eq!(frame.argb8888.len(), 64 * 48 * 4);
}

#[test]
fn live_h264_roundtrip() {
    test_roundtrip(VideoCodec::H264);
}

#[test]
fn live_vp8_roundtrip() {
    test_roundtrip(VideoCodec::Vp8);
}

#[test]
fn live_vp9_roundtrip() {
    test_roundtrip(VideoCodec::Vp9);
}

fn test_resolution_adaptation(codec: VideoCodec) {
    if !supported_live_encoders().contains(&codec) {
        return;
    }
    // Start with a mismatched initial size and then switch resolutions mid-stream.
    let mut decoder = LiveVideoDecoder::open(codec, 32, 32).expect("decoder opens");

    for (index, &(width, height)) in [(64u32, 48u32), (96, 64), (48, 32)].iter().enumerate() {
        let mut encoder = LiveVideoEncoder::open(LiveEncoderConfig {
            codec,
            width,
            height,
            fps: 30,
            bitrate_bps: 300_000,
        })
        .expect("encoder opens");
        let rgba = vec![140u8; (width as usize) * (height as usize) * 4];
        let packet = encoder
            .encode_rgba(
                &rgba,
                (width as usize) * 4,
                Duration::from_millis((index as u64) * 33),
            )
            .expect("encode");
        let frame = decoder
            .decode(packet.pts, &packet.data)
            .expect("decode resized frame")
            .or_else(|| decoder.next_frame().expect("next_frame"))
            .expect("decoded frame at new resolution");
        assert_eq!((frame.width, frame.height), (width, height));
        assert_eq!(decoder.size(), (width, height));
        assert_eq!(
            frame.argb8888.len(),
            (width as usize) * (height as usize) * 4
        );
    }
}

#[test]
fn live_decoder_adapts_h264_vp8_and_vp9_resolutions() {
    test_resolution_adaptation(VideoCodec::H264);
    test_resolution_adaptation(VideoCodec::Vp8);
    test_resolution_adaptation(VideoCodec::Vp9);
}

#[test]
fn live_decoder_preserves_buffered_frames_across_midstream_resolution_switch() {
    // 128x64 High-profile H.264 GOP with B-frames (reorder buffer holds trailing
    // 128x64 frames until the next IDR at 64x48 arrives).
    const HIGH_PROFILE_NALS: &[&[u8]] = &[
        &[
            0x67, 0x64, 0x00, 0x0a, 0xac, 0xd9, 0x42, 0x09, 0xb0, 0x11, 0x00, 0x00, 0x03, 0x00,
            0x01, 0x00, 0x00, 0x03, 0x00, 0x3c, 0x0f, 0x12, 0x25, 0x96,
        ],
        &[0x68, 0xea, 0xe3, 0xcb, 0x30, 0x02, 0xc0],
        &[
            0x65, 0x88, 0x84, 0x00, 0x33, 0xff, 0xfe, 0xdf, 0x32, 0xf8, 0x14, 0xb7, 0xc9, 0x07,
            0x43, 0x67, 0xb8, 0x5b, 0x36, 0x64, 0xc2, 0x5c, 0x76, 0x37, 0x17, 0x72, 0xac, 0x52,
            0xfc, 0xd9, 0xe1, 0x6d, 0xb6, 0x82, 0x5f, 0x23, 0x94, 0x30, 0x99, 0x4b, 0x33, 0x7a,
            0x2f, 0xe4, 0xd9, 0x73, 0x0e, 0xa5, 0x43, 0xcc, 0x61, 0x82, 0x4d, 0xf4, 0x82, 0x64,
            0x92, 0x4e, 0xb7, 0x2b, 0xb1,
        ],
        &[0x41, 0x9a, 0x23, 0x6c, 0x42, 0xbf, 0xfe, 0x38, 0x41, 0x23],
        &[0x41, 0x9e, 0x41, 0x78, 0x85, 0x7f, 0x03, 0x47],
        &[0x01, 0x9e, 0x62, 0x44, 0x27, 0xff, 0x04, 0x1c],
        &[
            0x41, 0x9a, 0x64, 0x5e, 0xa1, 0x05, 0x26, 0x53, 0x08, 0x4f, 0xff, 0xfd, 0xf1, 0x02,
            0x8b,
        ],
    ];
    if !crate::avcodec::h264_available() || !supported_live_encoders().contains(&VideoCodec::H264) {
        return;
    }
    let annex_b = |units: &[&[u8]]| {
        let mut out = Vec::new();
        for unit in units {
            out.extend_from_slice(&[0, 0, 0, 1]);
            out.extend_from_slice(unit);
        }
        out
    };
    let mut packets = vec![
        (Duration::from_millis(0), annex_b(&HIGH_PROFILE_NALS[0..3])),
        (Duration::from_millis(30), annex_b(&[HIGH_PROFILE_NALS[3]])),
        (Duration::from_millis(10), annex_b(&[HIGH_PROFILE_NALS[4]])),
        (Duration::from_millis(20), annex_b(&[HIGH_PROFILE_NALS[5]])),
        (Duration::from_millis(40), annex_b(&[HIGH_PROFILE_NALS[6]])),
    ];

    // Append a 64x48 H.264 IDR immediately without flushing.
    let mut encoder = LiveVideoEncoder::open(LiveEncoderConfig {
        codec: VideoCodec::H264,
        width: 64,
        height: 48,
        fps: 30,
        bitrate_bps: 300_000,
    })
    .expect("64x48 encoder opens");
    let rgba = vec![140u8; 64 * 48 * 4];
    let resized = encoder
        .encode_rgba(&rgba, 64 * 4, Duration::from_millis(50))
        .expect("encode 64x48 IDR");
    packets.push((resized.pts, resized.data));

    let mut decoder = LiveVideoDecoder::open(VideoCodec::H264, 128, 64).expect("decoder opens");
    let mut frames = Vec::new();
    for (pts, data) in &packets {
        if let Some(frame) = decoder.decode(*pts, data).expect("decode packet") {
            frames.push((frame.pts, frame.width, frame.height));
        }
        while let Some(frame) = decoder.next_frame().expect("next_frame") {
            frames.push((frame.pts, frame.width, frame.height));
        }
    }
    while let Some(frame) = decoder.flush().expect("flush") {
        frames.push((frame.pts, frame.width, frame.height));
    }

    assert_eq!(
        frames,
        vec![
            (Duration::from_millis(0), 128, 64),
            (Duration::from_millis(10), 128, 64),
            (Duration::from_millis(20), 128, 64),
            (Duration::from_millis(30), 128, 64),
            (Duration::from_millis(40), 128, 64),
            (Duration::from_millis(50), 64, 48),
        ],
        "mid-stream resolution switch must not drop buffered frames from the previous resolution"
    );
}

#[test]
fn rejects_odd_or_oversized_dimensions() {
    assert!(matches!(
        LiveVideoEncoder::open(LiveEncoderConfig {
            codec: VideoCodec::Vp8,
            width: 63,
            height: 48,
            fps: 30,
            bitrate_bps: 200_000,
        }),
        Err(LiveCodecError::InvalidDimensions(63, 48))
    ));
}

fn prefill_full_slots() -> Option<(LiveVideoDecoder, Vec<EncodedFrame>, usize)> {
    let &codec = supported_live_encoders().first()?;
    let mut encoder = LiveVideoEncoder::open(LiveEncoderConfig {
        codec,
        width: 64,
        height: 48,
        fps: 30,
        bitrate_bps: 250_000,
    })
    .expect("encoder opens");
    let mut decoder = LiveVideoDecoder::open(codec, 64, 48).expect("decoder opens");
    let rgba = vec![120u8; 64 * 48 * 4];
    let packets: Vec<EncodedFrame> = (0u64..8)
        .map(|index| {
            encoder.request_keyframe();
            encoder
                .encode_rgba(&rgba, 64 * 4, Duration::from_millis(index * 33))
                .expect("encode frame")
        })
        .collect();

    let mut overflow_idx = None;
    for (index, packet) in packets.iter().enumerate() {
        let pts_us = u64::try_from(packet.pts.as_micros()).unwrap_or(u64::MAX);
        if matches!(
            decoder.decoder.feed(pts_us, &packet.data).expect("prefill"),
            Fed::Full
        ) {
            overflow_idx = Some(index);
            break;
        }
    }
    let overflow_idx = overflow_idx.expect("cpu decoder fills its output slots");
    Some((decoder, packets, overflow_idx))
}

#[test]
fn live_decoder_drains_and_retries_when_cpu_slots_are_full() {
    let Some((mut decoder, packets, overflow_idx)) = prefill_full_slots() else {
        return;
    };
    let overflow_packet = &packets[overflow_idx];

    let mut decoded_pts = Vec::new();
    if let Some(frame) = decoder
        .decode(overflow_packet.pts, &overflow_packet.data)
        .expect("decode retries after draining full slots")
    {
        decoded_pts.push(frame.pts);
    }
    while let Some(frame) = decoder.next_frame().expect("next_frame") {
        decoded_pts.push(frame.pts);
    }
    while let Some(frame) = decoder.flush().expect("flush") {
        decoded_pts.push(frame.pts);
    }

    let expected_pts: Vec<Duration> = packets[..=overflow_idx].iter().map(|p| p.pts).collect();
    assert_eq!(
        decoded_pts, expected_pts,
        "LiveVideoDecoder::decode must not drop packets when CpuDecoder returns Fed::Full"
    );
}

#[test]
fn live_decoder_returns_queue_full_when_pending_cap_reached() {
    let Some((mut decoder, packets, overflow_idx)) = prefill_full_slots() else {
        return;
    };
    for i in 0..MAX_PENDING_FRAMES {
        decoder.pending.push_back(DecodedFrame {
            width: 64,
            height: 48,
            stride: 64 * 4,
            pts: Duration::from_millis(i as u64),
            argb8888: Vec::new(),
        });
    }
    let packet = &packets[overflow_idx];
    assert!(matches!(
        decoder.decode(packet.pts, &packet.data),
        Err(LiveCodecError::QueueFull)
    ));
    assert!(decoder.next_frame().expect("drain one pending").is_some());
    assert!(decoder.decode(packet.pts, &packet.data).is_ok());
}

#[test]
fn open_hardware_first_decodes_h264_and_rejects_invalid_dimensions() {
    assert!(matches!(
        LiveVideoDecoder::open_hardware_first(VideoCodec::H264, 1, 64),
        Err(LiveCodecError::InvalidDimensions(1, 64))
    ));
    if !supported_live_encoders().contains(&VideoCodec::H264) {
        return;
    }
    let mut live_enc = LiveVideoEncoder::open(LiveEncoderConfig {
        codec: VideoCodec::H264,
        width: 128,
        height: 64,
        fps: 30,
        bitrate_bps: 300_000,
    })
    .expect("H.264 encoder opens");
    let rgba = vec![100u8; 128 * 64 * 4];
    let pkt = live_enc
        .encode_rgba(&rgba, 128 * 4, Duration::ZERO)
        .expect("encode H.264");

    let mut decoder =
        LiveVideoDecoder::open_hardware_first_for_packet(VideoCodec::H264, 128, 64, &pkt.data)
            .expect("hardware-first decoder opens");
    decoder.feed(0, &pkt.data).expect("feed keyframe");
    decoder.flush().expect("flush");
    let (slot, _) = decoder.take().expect("take").expect("decoded frame");
    decoder.give_back(slot).expect("give_back");
}

fn encode_live_keyframe(codec: VideoCodec, width: u32, height: u32, pts_ms: u64) -> EncodedFrame {
    let mut encoder = LiveVideoEncoder::open(LiveEncoderConfig {
        codec,
        width,
        height,
        fps: 30,
        bitrate_bps: 300_000,
    })
    .expect("encoder opens");
    let rgba = vec![140u8; (width as usize) * (height as usize) * 4];
    encoder
        .encode_rgba(&rgba, (width as usize) * 4, Duration::from_millis(pts_ms))
        .expect("encode keyframe")
}

fn assert_hardware_first_adapts(codec: VideoCodec, with_packet: bool) {
    if !supported_live_encoders().contains(&codec) {
        return;
    }
    let packets: Vec<((u32, u32), EncodedFrame)> = [(64u32, 48u32), (96, 64), (48, 32)]
        .into_iter()
        .enumerate()
        .map(|(index, size)| {
            (
                size,
                encode_live_keyframe(codec, size.0, size.1, (index as u64) * 33),
            )
        })
        .collect();
    // Initial 32x32 hint differs from the stream's actual dimensions and subsequent switches.
    let mut decoder = if with_packet {
        LiveVideoDecoder::open_hardware_first_for_packet(codec, 32, 32, &packets[0].1.data)
            .expect("hardware-first decoder opens for packet")
    } else {
        LiveVideoDecoder::open_hardware_first(codec, 32, 32).expect("hardware-first decoder opens")
    };
    // V4L2 and Vulkan Video return SizeChanged on mid-stream H.264 switches; VP8/VP9 and CPU
    // fallback always adapt across every resolution change.
    if codec == VideoCodec::H264 && matches!(decoder.buffers(), DecodeBuffers::Dmabuf(_)) {
        return;
    }

    for (expected_size, packet) in &packets {
        let pts_us = u64::try_from(packet.pts.as_micros()).unwrap_or(u64::MAX);
        decoder
            .feed(pts_us, &packet.data)
            .expect("feed resized frame without SizeChanged");
        let (slot, _) = decoder
            .take()
            .expect("take decoded frame")
            .expect("decoded frame at new resolution");
        let actual_size = match decoder.buffers() {
            DecodeBuffers::Shm(buffers) => (buffers[slot].width, buffers[slot].height),
            DecodeBuffers::Dmabuf(planes) => (planes[slot].width, planes[slot].height),
        };
        decoder.give_back(slot).expect("give_back");
        assert_eq!(actual_size, *expected_size);
    }
}

#[test]
fn open_hardware_first_adapts_dynamic_resolutions_without_size_changed() {
    for codec in [VideoCodec::H264, VideoCodec::Vp8, VideoCodec::Vp9] {
        assert_hardware_first_adapts(codec, false);
        assert_hardware_first_adapts(codec, true);
    }
}
