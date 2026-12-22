use std::io::Cursor;

use super::*;

#[test]
fn soname_list_pins_explicit_major_versions() {
    assert_ne!(LIBRARIES.as_slice(), [""; 0]);
    for name in LIBRARIES {
        let major = name
            .strip_prefix("libavformat.so.")
            .and_then(|suffix| suffix.parse::<u32>().ok());
        assert!(
            major.is_some_and(|ver| (60..=63).contains(&ver)),
            "unexpected unpinned libavformat SONAME: {name}"
        );
    }
}

#[test]
fn abi_version_gate_accepts_verified_majors_and_rejects_unknown() {
    for lavf in 60..=63 {
        let lavc = lavf;
        let layout =
            format_layout_for_abi(lavf, lavc, 61, Some(64), Some(120)).expect("lavf 60..=63");
        assert_eq!(layout.start_time_offset, 96);
        assert_eq!(layout.duration_offset, 104);
        assert_eq!(layout.coded_side_data_at_32, lavc >= 61);
    }
    for bad_lavf in [0, 58, 59, 64, 99] {
        assert!(matches!(
            format_layout_for_abi(bad_lavf, 61, 60, Some(64), Some(120)),
            Err(AvformatError::Unavailable(_))
        ));
    }
    assert!(matches!(
        format_layout_for_abi(60, 59, 58, Some(64), Some(120)),
        Err(AvformatError::Unavailable(_))
    ));
    assert!(matches!(
        format_layout_for_abi(60, 60, 57, Some(64), Some(120)),
        Err(AvformatError::Unavailable(_))
    ));
    assert!(matches!(
        format_layout_for_abi(63, 63, 61, Some(56), Some(120)),
        Err(AvformatError::Unavailable(_))
    ));
    assert!(matches!(
        format_layout_for_abi(63, 63, 61, Some(64), Some(72)),
        Err(AvformatError::Unavailable(_))
    ));
    assert!(matches!(
        format_layout_for_abi(63, 63, 61, None, Some(120)),
        Err(AvformatError::Unavailable(_))
    ));
}

#[test]
fn normalize_audio_params_defaults_unknown_values_without_clamping_to_8khz_mono() {
    assert_eq!(normalize_audio_params(0, 0, 0), (48_000, 2));
    assert_eq!(normalize_audio_params(-1, -1, 0), (48_000, 2));
    assert_eq!(normalize_audio_params(44_100, 0, 6), (44_100, 6));
    assert_eq!(normalize_audio_params(1_000, 0, 12), (8_000, 8));
    assert_eq!(normalize_audio_params(999_999, -22, 1), (384_000, 2));
}

#[test]
fn container_origin_keeps_video_and_audio_timestamps_aligned() {
    let tb = AvRational { num: 1, den: 1_000 };
    let origin = resolve_origin_us(
        AV_NOPTS_VALUE,
        &[Some(36_000_000_000), Some(36_000_500_000)],
    );
    assert_eq!(origin, 36_000_000_000);
    assert_eq!(packet_timestamp(36_000_000, tb, origin), Duration::ZERO);
    assert_eq!(
        packet_timestamp(36_000_500, tb, origin),
        Duration::from_millis(500)
    );
    // Earlier container origin is preserved across mismatched streams.
    let explicit = resolve_origin_us(10_000_000, &[Some(10_000_000), Some(10_500_000)]);
    assert_eq!(explicit, 10_000_000);
    assert_eq!(
        packet_timestamp(10_500, tb, explicit),
        Duration::from_millis(500)
    );
}

#[test]
#[cfg(target_pointer_width = "64")]
fn struct_heads_match_64bit_linux_abi() {
    assert_eq!(std::mem::offset_of!(AvFormatContextHead, pb), 32);
    assert_eq!(std::mem::offset_of!(AvFormatContextHead, nb_streams), 44);
    assert_eq!(std::mem::offset_of!(AvFormatContextHead, streams), 48);

    assert_eq!(std::mem::offset_of!(AvIoContextHead, buffer), 8);
    assert_eq!(std::mem::offset_of!(AvIoContextHead, buffer_size), 16);

    assert_eq!(std::mem::offset_of!(AvStreamHead, codecpar), 16);
    assert_eq!(std::mem::offset_of!(AvStreamHead, time_base), 32);
    assert_eq!(std::mem::offset_of!(AvStreamHead, start_time), 40);
    assert_eq!(std::mem::offset_of!(AvStreamHead, duration), 48);
    assert_eq!(std::mem::offset_of!(AvStreamHead, disposition), 64);
    assert_eq!(std::mem::offset_of!(AvStreamHead, metadata), 80);

    assert_eq!(
        std::mem::offset_of!(AvCodecParametersSideDataHead, coded_side_data),
        32
    );
    assert_eq!(
        std::mem::offset_of!(AvCodecParametersSideDataHead, nb_coded_side_data),
        40
    );

    assert_eq!(std::mem::offset_of!(AvPacketHead, pts), 8);
    assert_eq!(std::mem::offset_of!(AvPacketHead, dts), 16);
    assert_eq!(std::mem::offset_of!(AvPacketHead, data), 24);
    assert_eq!(std::mem::offset_of!(AvPacketHead, size), 32);
    assert_eq!(std::mem::offset_of!(AvPacketHead, stream_index), 36);
    assert_eq!(std::mem::offset_of!(AvPacketHead, flags), 40);

    assert_eq!(std::mem::offset_of!(AvOptionHead, offset), 16);
    assert_eq!(std::mem::offset_of!(AvPacketSideData, size), 8);
    assert_eq!(std::mem::offset_of!(AvPacketSideData, kind), 16);
    assert_eq!(std::mem::offset_of!(AvDictionaryEntry, value), 8);
}

#[test]
fn rejects_invalid_container_bytes_cleanly() {
    if !available() {
        return;
    }
    let err = AvformatDemuxer::open(Cursor::new(b"not a container at all".to_vec()));
    assert!(err.is_err());
}

#[cfg(all(feature = "video", feature = "audio"))]
fn ffmpeg_clip(args: &[&str], out: &std::path::Path) -> bool {
    std::process::Command::new("ffmpeg")
        .args(["-y", "-hide_banner", "-loglevel", "error", "-threads", "1"])
        .args(args)
        .args(["-threads", "1"])
        .arg(out)
        .status()
        .is_ok_and(|s| s.success())
}

#[test]
#[cfg(all(feature = "video", feature = "audio"))]
fn demuxes_and_decodes_avi_mpeg4_mp2_and_seeks() {
    if !available() {
        return;
    }
    let dir = tempfile::tempdir().expect("tempdir");
    let avi = dir.path().join("clip.avi");
    if !ffmpeg_clip(
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=0.4:size=64x48:rate=25",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=0.4",
            "-c:v",
            "mpeg4",
            "-c:a",
            "mp2",
        ],
        &avi,
    ) {
        return;
    }
    let file = std::fs::File::open(&avi).expect("open avi");
    let mut demuxer = AvformatDemuxer::open(file).expect("open avi via libavformat");
    let video = demuxer.video().expect("video stream").clone();
    assert_eq!(video.codec_name, "mpeg4");
    assert_eq!((video.width, video.height), (64, 48));
    assert!(video.nal_codec.is_none());
    assert_eq!(demuxer.audio_tracks().len(), 1);
    assert_eq!(demuxer.audio_tracks()[0].codec_name, "mp2");

    let av_video = demuxer.open_video_decoder().expect("open mpeg4 decoder");
    let mut cpu =
        crate::decode::cpu::CpuDecoder::from_avcodec(av_video, (video.width, video.height))
            .expect("cpu decoder")
            .with_auto_resize(true);
    let mut audio = crate::audio::AudioDecoder::from_avcodec(
        demuxer.open_audio_decoder(0).expect("open mp2 decoder"),
    );

    let audio_stream = demuxer.audio_tracks()[0].stream_index;
    let mut decoded_frames = 0usize;
    let mut pcm = Vec::new();
    while let Some(pkt) = demuxer.read_packet().expect("read packet") {
        if pkt.stream_index == video.stream_index {
            let pts_us = u64::try_from(pkt.pts.as_micros()).unwrap_or(0);
            let _ = crate::decode::Decoder::feed(&mut cpu, pts_us, &pkt.data).expect("feed");
            while let Some((slot, _)) = crate::decode::Decoder::take(&mut cpu).expect("take") {
                decoded_frames += 1;
                crate::decode::Decoder::give_back(&mut cpu, slot).expect("give_back");
            }
        } else if pkt.stream_index == audio_stream {
            audio.decode(&pkt.data, &mut pcm).expect("mp2 decode");
        }
    }
    crate::decode::Decoder::flush(&mut cpu).expect("flush");
    while let Some((slot, _)) = crate::decode::Decoder::take(&mut cpu).expect("drain") {
        decoded_frames += 1;
        crate::decode::Decoder::give_back(&mut cpu, slot).expect("give_back");
    }
    assert!(decoded_frames >= 5, "decoded {decoded_frames} frames");
    assert!(!pcm.is_empty(), "expected decoded MP2 audio samples");

    // Seek back to start and confirm packets decode cleanly again.
    demuxer.seek(Duration::ZERO).expect("seek to start");
    cpu.reset();
    let mut after_seek = 0usize;
    while let Some(pkt) = demuxer.read_packet().expect("read after seek") {
        if pkt.stream_index == video.stream_index {
            let pts_us = u64::try_from(pkt.pts.as_micros()).unwrap_or(0);
            let _ = crate::decode::Decoder::feed(&mut cpu, pts_us, &pkt.data).expect("feed");
            if let Some((slot, _)) = crate::decode::Decoder::take(&mut cpu).expect("take") {
                after_seek += 1;
                crate::decode::Decoder::give_back(&mut cpu, slot).expect("give_back");
                break;
            }
        }
    }
    assert!(after_seek >= 1, "expected decoded frame after seek");
}

#[test]
#[cfg(all(feature = "video", feature = "audio"))]
fn demuxes_flv_h264_to_annex_b() {
    if !available() {
        return;
    }
    let dir = tempfile::tempdir().expect("tempdir");
    let flv = dir.path().join("clip.flv");
    if !ffmpeg_clip(
        &[
            "-f",
            "lavfi",
            "-i",
            "color=c=blue:s=64x48:d=0.2:r=25",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=44100:duration=0.2",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
        ],
        &flv,
    ) {
        return;
    }
    let mut demuxer =
        AvformatDemuxer::open(std::fs::File::open(&flv).expect("flv")).expect("open flv");
    let video = demuxer.video().expect("flv video").clone();
    assert_eq!(video.nal_codec, Some(Codec::H264));
    assert!(video.hw_nv12_compatible);
    assert_eq!(video.nal_length_size, 4);
    assert_ne!(video.parameter_sets_annex_b, [] as [u8; 0]);
    let mut annex_b = Vec::new();
    while let Some(pkt) = demuxer.read_packet().expect("flv pkt") {
        if pkt.stream_index == video.stream_index {
            demuxer
                .video_packet_to_annex_b(&pkt.data, true, &mut annex_b)
                .expect("annex b");
            assert!(crate::nal::units(&annex_b).count() >= 3);
            break;
        }
    }
    assert_ne!(annex_b, [] as [u8; 0]);
}

#[test]
#[cfg(all(feature = "video", feature = "audio"))]
fn demuxes_ts_hevc_with_multichannel_audio() {
    if !available() {
        return;
    }
    let dir = tempfile::tempdir().expect("tempdir");
    let ts = dir.path().join("clip.ts");
    if !ffmpeg_clip(
        &[
            "-f",
            "lavfi",
            "-i",
            "color=c=red:s=64x48:d=0.2:r=25",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=0.2",
            "-f",
            "lavfi",
            "-i",
            "anullsrc=r=48000:cl=mono:d=0.2",
            "-filter_complex",
            "[1:a][2:a][2:a][2:a][2:a][2:a]join=inputs=6:channel_layout=5.1[a]",
            "-map",
            "0:v",
            "-map",
            "[a]",
            "-c:v",
            "libx265",
            "-x265-params",
            "log-level=none:pools=none:frame-threads=1",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "ac3",
        ],
        &ts,
    ) {
        return;
    }
    let mut demuxer =
        AvformatDemuxer::open(std::fs::File::open(&ts).expect("ts")).expect("open ts");
    let video = demuxer.video().expect("ts video").clone();
    assert_eq!(video.nal_codec, Some(Codec::H265));
    assert!(video.hw_nv12_compatible);
    let av_video = demuxer.open_video_decoder().expect("hevc decoder");
    let mut cpu = crate::decode::cpu::CpuDecoder::from_avcodec(av_video, (64, 48))
        .expect("cpu")
        .with_auto_resize(true);
    let mut audio = crate::audio::AudioDecoder::from_avcodec(
        demuxer.open_audio_decoder(0).expect("ac3 decoder"),
    );
    let audio_stream = demuxer.audio_tracks()[0].stream_index;
    let mut got_video = false;
    let mut pcm = Vec::new();
    while let Some(pkt) = demuxer.read_packet().expect("ts pkt") {
        if pkt.stream_index == video.stream_index {
            let _ = crate::decode::Decoder::feed(&mut cpu, 0, &pkt.data).expect("feed");
            if let Some((slot, _)) = crate::decode::Decoder::take(&mut cpu).expect("take") {
                got_video = true;
                crate::decode::Decoder::give_back(&mut cpu, slot).expect("give_back");
            }
        } else if pkt.stream_index == audio_stream {
            audio.decode(&pkt.data, &mut pcm).expect("ac3 decode");
        }
    }
    crate::decode::Decoder::flush(&mut cpu).expect("flush");
    if let Some((slot, _)) = crate::decode::Decoder::take(&mut cpu).expect("drain") {
        got_video = true;
        crate::decode::Decoder::give_back(&mut cpu, slot).expect("give_back");
    }
    assert!(got_video, "expected HEVC frame from MPEG-TS");
    assert_eq!(audio.channels(), 2);
    assert_ne!(pcm, [] as [f32; 0]);
}

#[test]
#[cfg(all(feature = "video", feature = "audio"))]
fn decodes_10bit_422_444_and_gbrp_pixel_formats_into_bgrx() {
    if !available() {
        return;
    }
    let dir = tempfile::tempdir().expect("tempdir");
    for (name, encoder, pix_fmt) in [
        ("422p10.mkv", "libx264", "yuv422p10le"),
        ("444p10.mkv", "libx264", "yuv444p10le"),
        ("420p12.mkv", "libx265", "yuv420p12le"),
        ("gbrp.mkv", "libx264rgb", "gbrp"),
    ] {
        let path = dir.path().join(name);
        let mut args = vec![
            "-f",
            "lavfi",
            "-i",
            "color=c=green:s=64x48:d=0.12:r=25",
            "-c:v",
            encoder,
            "-pix_fmt",
            pix_fmt,
        ];
        if encoder == "libx265" {
            args.extend(["-x265-params", "log-level=none:pools=none:frame-threads=1"]);
        }
        if !ffmpeg_clip(&args, &path) {
            continue;
        }
        let mut demuxer =
            AvformatDemuxer::open(std::fs::File::open(&path).expect("open")).expect("demux");
        let video = demuxer.video().expect("video");
        assert!(
            !video.hw_nv12_compatible,
            "{name} ({pix_fmt}) must not be marked NV12 hardware compatible"
        );
        let v_stream = video.stream_index;
        let av_video = demuxer.open_video_decoder().expect("decoder");
        let mut cpu = crate::decode::cpu::CpuDecoder::from_avcodec(av_video, (64, 48))
            .expect("cpu")
            .with_auto_resize(true);
        let mut got = false;
        while let Some(pkt) = demuxer.read_packet().expect("pkt") {
            if pkt.stream_index == v_stream {
                let _ = crate::decode::Decoder::feed(&mut cpu, 0, &pkt.data).expect("feed");
                if let Some((slot, _)) = crate::decode::Decoder::take(&mut cpu).expect("take") {
                    got = true;
                    let crate::decode::DecodeBuffers::Shm(bufs) =
                        crate::decode::Decoder::buffers(&cpu)
                    else {
                        panic!("expected shm buffers");
                    };
                    let shm = &bufs[slot];
                    assert_eq!((shm.width, shm.height), (64, 48));
                    let mut bytes = vec![0u8; (shm.stride * shm.height) as usize];
                    shm.read_into(&mut bytes).expect("read shm");
                    assert!(bytes.as_chunks::<4>().0.iter().all(|px| px[3] == 0xff));
                    // Green frame must have G channel well above R and B.
                    assert!(
                        bytes[1] > bytes[0] && bytes[1] > bytes[2],
                        "{name}: got {:?}",
                        &bytes[..4]
                    );
                    crate::decode::Decoder::give_back(&mut cpu, slot).expect("give_back");
                    break;
                }
            }
        }
        if !got {
            crate::decode::Decoder::flush(&mut cpu).expect("flush");
            got = crate::decode::Decoder::take(&mut cpu)
                .expect("drain")
                .is_some();
        }
        assert!(got, "expected decoded frame for {name} ({pix_fmt})");
    }
}

#[test]
#[cfg(all(feature = "video", feature = "audio"))]
fn open_audio_only_demuxes_and_decodes_ogg_audio() {
    if !available() {
        return;
    }
    let dir = tempfile::tempdir().expect("tempdir");
    let ogg = dir.path().join("tone.ogg");
    if !ffmpeg_clip(
        &[
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=0.3",
            "-c:a",
            "libopus",
        ],
        &ogg,
    ) {
        return;
    }
    assert!(matches!(
        AvformatDemuxer::open(std::fs::File::open(&ogg).expect("open")),
        Err(AvformatError::NoVideoTrack)
    ));
    let mut demuxer = AvformatDemuxer::open_audio_only(std::fs::File::open(&ogg).expect("open"))
        .expect("open audio only");
    assert!(demuxer.video().is_none());
    assert_eq!(demuxer.audio_tracks().len(), 1);
    let mut audio = crate::audio::AudioDecoder::from_avcodec(
        demuxer.open_audio_decoder(0).expect("opus decoder"),
    );
    let stream_idx = demuxer.audio_tracks()[0].stream_index;
    let mut pcm = Vec::new();
    while let Some(pkt) = demuxer.read_packet().expect("pkt") {
        if pkt.stream_index == stream_idx {
            audio.decode(&pkt.data, &mut pcm).expect("decode opus");
        }
    }
    assert!(!pcm.is_empty(), "expected PCM samples from audio-only OGG");
}

#[test]
#[cfg(all(feature = "video", feature = "audio"))]
fn discovers_and_decodes_multiple_audio_tracks_with_language_tags() {
    if !available() {
        return;
    }
    let dir = tempfile::tempdir().expect("tempdir");
    let ts = dir.path().join("dual_audio.ts");
    if !ffmpeg_clip(
        &[
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=64x48:d=0.2:r=25",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=0.2",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=880:sample_rate=48000:duration=0.2",
            "-map",
            "0:v",
            "-map",
            "1:a",
            "-map",
            "2:a",
            "-metadata:s:a:0",
            "language=eng",
            "-metadata:s:a:1",
            "language=spa",
            "-c:v",
            "mpeg2video",
            "-c:a",
            "mp2",
        ],
        &ts,
    ) {
        return;
    }
    let demuxer =
        AvformatDemuxer::open(std::fs::File::open(&ts).expect("open ts")).expect("open ts");
    assert_eq!(demuxer.audio_tracks().len(), 2);
    assert_eq!(demuxer.audio_tracks()[0].language.as_deref(), Some("eng"));
    assert_eq!(demuxer.audio_tracks()[1].language.as_deref(), Some("spa"));
    assert!(demuxer.open_audio_decoder(0).is_ok());
    assert!(demuxer.open_audio_decoder(1).is_ok());
    assert!(demuxer.open_audio_decoder(2).is_err());
}
