use super::*;

#[test]
fn rejects_empty_or_truncated_mp4() {
    let mut empty = Cursor::new(Vec::<u8>::new());
    assert!(matches!(
        Mp4Index::parse(&mut empty),
        Err(Mp4Error::NoVideoTrack)
    ));

    let mut truncated = Cursor::new(vec![0, 0, 0, 32, b'f', b't', b'y', b'p', 0, 0]);
    assert!(matches!(
        Mp4Index::parse(&mut truncated),
        Err(Mp4Error::Malformed(_))
    ));
}

#[test]
fn rejects_inflated_sample_table_counts_and_deep_esds_recursion() {
    // Inflated stco count in a tiny box must fail before reserving 2M entries.
    let mut bad_stco = Vec::new();
    bad_stco.extend_from_slice(&1_500_000u32.to_be_bytes());
    let stco = full_box(*b"stco", 0, 0, &bad_stco);
    let stbl = box_of(*b"stbl", &stco);
    let minf = box_of(*b"minf", &stbl);
    let mdhd = full_box(*b"mdhd", 0, 0, &[0u8; 16]);
    let mut hdlr = vec![0u8; 4];
    hdlr.extend_from_slice(b"vide");
    hdlr.extend_from_slice(&[0u8; 12]);
    let hdlr = full_box(*b"hdlr", 0, 0, &hdlr);
    let mdia = box_of(*b"mdia", &[mdhd, hdlr, minf].concat());
    let identity = [0x0001_0000, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000];
    let trak = box_of(
        *b"trak",
        &[tkhd_with_matrix(1, identity, 640, 480), mdia].concat(),
    );
    let moov = box_of(*b"moov", &trak);
    assert!(matches!(
        Mp4Index::parse(&mut Cursor::new(moov)),
        Err(Mp4Error::Malformed(_))
    ));

    // Deeply nested esds descriptors must hit the recursion limit instead of overflowing stack.
    let mut nested = vec![0x05u8, 2, 0x11, 0x90];
    for _ in 0..32 {
        let mut outer = vec![0x04u8, 0x80 | ((nested.len() + 13) >> 7) as u8];
        let payload_len = nested.len() + 13;
        outer.clear();
        outer.push(0x04);
        // Multi-byte descriptor length.
        outer.push(0x80 | ((payload_len >> 14) & 0x7f) as u8);
        outer.push(0x80 | ((payload_len >> 7) & 0x7f) as u8);
        outer.push((payload_len & 0x7f) as u8);
        outer.extend_from_slice(&[0u8; 13]);
        outer.extend_from_slice(&nested);
        nested = outer;
    }
    let esds = full_box(*b"esds", 0, 0, &nested);
    let mut mp4a = vec![0u8; 16];
    mp4a.extend_from_slice(&2u16.to_be_bytes());
    mp4a.extend_from_slice(&16u16.to_be_bytes());
    mp4a.extend_from_slice(&0u32.to_be_bytes());
    mp4a.extend_from_slice(&(48_000u32 << 16).to_be_bytes());
    mp4a.extend_from_slice(&esds);
    let stsd = full_box(
        *b"stsd",
        0,
        0,
        &[1u32.to_be_bytes().as_slice(), &box_of(*b"mp4a", &mp4a)].concat(),
    );
    let stbl = box_of(*b"stbl", &stsd);
    let minf = box_of(*b"minf", &stbl);
    let mdhd = full_box(*b"mdhd", 0, 0, &[0u8; 16]);
    let mut hdlr = vec![0u8; 4];
    hdlr.extend_from_slice(b"soun");
    hdlr.extend_from_slice(&[0u8; 12]);
    let hdlr = full_box(*b"hdlr", 0, 0, &hdlr);
    let mdia = box_of(*b"mdia", &[mdhd, hdlr, minf].concat());
    let trak = box_of(
        *b"trak",
        &[tkhd_with_matrix(2, identity, 0, 0), mdia].concat(),
    );
    let moov = box_of(*b"moov", &trak);
    assert!(matches!(
        Mp4Index::parse(&mut Cursor::new(moov)),
        Err(Mp4Error::Limit(_))
    ));
}

#[test]
fn keyframe_lookup_handles_out_of_order_pts_and_length_prefix_rejects_truncation() {
    let track = VideoTrack {
        codec: VideoCodec::H264,
        width: 640,
        height: 480,
        orientation: Orientation::Normal,
        nal_length_size: 4,
        parameter_sets: ParameterSets::default(),
        parameter_sets_annex_b: Vec::new(),
        timescale: 1000,
        duration: Duration::from_millis(200),
        samples: vec![
            VideoSample {
                offset: 0,
                size: 4,
                dts: Duration::from_millis(0),
                pts: Duration::from_millis(0),
                duration: Duration::from_millis(33),
                keyframe: true,
            },
            VideoSample {
                offset: 4,
                size: 4,
                dts: Duration::from_millis(33),
                pts: Duration::from_millis(120),
                duration: Duration::from_millis(33),
                keyframe: false,
            },
            VideoSample {
                offset: 8,
                size: 4,
                dts: Duration::from_millis(66),
                pts: Duration::from_millis(90),
                duration: Duration::from_millis(33),
                keyframe: true,
            },
        ],
    };
    assert_eq!(track.keyframe_index_at(Duration::from_millis(100)), Some(2));

    let mut out = Vec::new();
    assert!(matches!(
        length_prefixed_to_annex_b(&[0, 0, 0, 10, 0x65, 0x01], 4, &mut out),
        Err(Mp4Error::Malformed(_))
    ));
    out.clear();
    length_prefixed_to_annex_b(&[0, 0, 0, 0, 0, 0, 0, 2, 0x65, 0x01], 4, &mut out)
        .expect("zero-length padding skipped");
    assert_eq!(out, [0, 0, 0, 1, 0x65, 0x01]);
}

#[test]
fn rejects_excessive_track_count_in_moov() {
    let identity = [0x0001_0000, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000];
    let mut moov_children = build_uniform_stsz_video_track(1, 4, 0);
    for id in 2..=65u32 {
        let mdhd = full_box(*b"mdhd", 0, 0, &[0u8; 16]);
        let mut hdlr = vec![0u8; 4];
        hdlr.extend_from_slice(b"meta");
        hdlr.extend_from_slice(&[0u8; 12]);
        let mdia = box_of(*b"mdia", &[mdhd, full_box(*b"hdlr", 0, 0, &hdlr)].concat());
        let trak = box_of(
            *b"trak",
            &[tkhd_with_matrix(id, identity, 0, 0), mdia].concat(),
        );
        moov_children.extend_from_slice(&trak);
    }
    let moov = box_of(*b"moov", &moov_children);
    assert!(matches!(
        Mp4Index::parse(&mut Cursor::new(moov)),
        Err(Mp4Error::Limit(_))
    ));
}

#[test]
fn rejects_uniform_stsz_exceeding_file_length() {
    let ftyp = box_of(*b"ftyp", b"isom\0\0\x02\0isom");
    let moov = box_of(*b"moov", &build_uniform_stsz_video_track(1, 1024, 10_000));
    let bytes = [ftyp, moov].concat();
    assert!(matches!(
        Mp4Index::parse(&mut Cursor::new(bytes)),
        Err(Mp4Error::Malformed(_))
    ));
}

#[test]
fn rejects_flagless_trun_amplifying_samples_beyond_file() {
    let ftyp = box_of(*b"ftyp", b"iso5\0\0\x02\0iso5");
    let moov = build_fragmented_moov();

    let tfhd_zero = full_box(*b"tfhd", 0, 0, &1u32.to_be_bytes());
    let trun_zero = full_box(*b"trun", 0, 0, &10_000u32.to_be_bytes());
    let moof_zero = box_of(
        *b"moof",
        &box_of(*b"traf", &[tfhd_zero, trun_zero].concat()),
    );
    let zero_bytes = [ftyp.clone(), moov.clone(), moof_zero].concat();
    assert!(matches!(
        Mp4Index::parse(&mut Cursor::new(zero_bytes)),
        Err(Mp4Error::Malformed(_))
    ));

    let tfhd_sized = full_box(
        *b"tfhd",
        0,
        0x0010,
        &[1u32.to_be_bytes(), 64u32.to_be_bytes()].concat(),
    );
    let trun_sized = full_box(*b"trun", 0, 0, &10_000u32.to_be_bytes());
    let moof_sized = box_of(
        *b"moof",
        &box_of(*b"traf", &[tfhd_sized, trun_sized].concat()),
    );
    let sized_bytes = [ftyp, moov, moof_sized].concat();
    assert!(matches!(
        Mp4Index::parse(&mut Cursor::new(sized_bytes)),
        Err(Mp4Error::Malformed(_))
    ));
}

#[test]
fn skips_sample_materialization_for_non_media_tracks() {
    let identity = [0x0001_0000, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000];
    let video_trak = build_uniform_stsz_video_track(1, 4, 0);
    let size_box = full_box(
        *b"stsz",
        0,
        0,
        &[1024u32.to_be_bytes(), 1_000_000u32.to_be_bytes()].concat(),
    );
    let chunk_map = full_box(
        *b"stsc",
        0,
        0,
        &[
            1u32.to_be_bytes(),
            1u32.to_be_bytes(),
            1_000_000u32.to_be_bytes(),
            1u32.to_be_bytes(),
        ]
        .concat(),
    );
    let offset_box = full_box(
        *b"stco",
        0,
        0,
        &[1u32.to_be_bytes(), 0u32.to_be_bytes()].concat(),
    );
    let stbl = box_of(*b"stbl", &[chunk_map, size_box, offset_box].concat());
    let minf = box_of(*b"minf", &stbl);
    let mdhd = full_box(*b"mdhd", 0, 0, &[0u8; 16]);
    let mut hdlr = vec![0u8; 4];
    hdlr.extend_from_slice(b"meta");
    hdlr.extend_from_slice(&[0u8; 12]);
    let mdia = box_of(
        *b"mdia",
        &[mdhd, full_box(*b"hdlr", 0, 0, &hdlr), minf].concat(),
    );
    let other_trak = box_of(
        *b"trak",
        &[tkhd_with_matrix(2, identity, 0, 0), mdia].concat(),
    );
    let moov = box_of(*b"moov", &[video_trak, other_trak].concat());
    let index = Mp4Index::parse(&mut Cursor::new(moov)).expect("non-media track skipped");
    assert_eq!(index.video.samples.len(), 0);
    assert!(index.audio.is_empty());
}

#[test]
fn rejects_stco_offset_past_file_end_and_stsc_first_chunk_above_one() {
    let identity = [0x0001_0000, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000];
    let build_track = |stsc_first_chunk: u32, chunk_offset: u32| {
        let avcc_body = [
            1u8, 0x42, 0xc0, 0x1e, 0xff, 0xe1, 0, 4, 0x67, 0x42, 0xc0, 0x1e, 1, 0, 2, 0x68, 0xce,
        ];
        let mut avc1 = vec![0u8; 78];
        avc1[24..26].copy_from_slice(&128u16.to_be_bytes());
        avc1[26..28].copy_from_slice(&72u16.to_be_bytes());
        avc1.extend_from_slice(&box_of(*b"avcC", &avcc_body));
        let sample_desc = full_box(
            *b"stsd",
            0,
            0,
            &[1u32.to_be_bytes().as_slice(), &box_of(*b"avc1", &avc1)].concat(),
        );
        let time_to_sample = full_box(
            *b"stts",
            0,
            0,
            &[
                1u32.to_be_bytes(),
                1u32.to_be_bytes(),
                1000u32.to_be_bytes(),
            ]
            .concat(),
        );
        let chunk_map = full_box(
            *b"stsc",
            0,
            0,
            &[
                1u32.to_be_bytes(),
                stsc_first_chunk.to_be_bytes(),
                1u32.to_be_bytes(),
                1u32.to_be_bytes(),
            ]
            .concat(),
        );
        let size_box = full_box(
            *b"stsz",
            0,
            0,
            &[4u32.to_be_bytes(), 1u32.to_be_bytes()].concat(),
        );
        let offset_box = full_box(
            *b"stco",
            0,
            0,
            &[1u32.to_be_bytes(), chunk_offset.to_be_bytes()].concat(),
        );
        let stbl = box_of(
            *b"stbl",
            &[sample_desc, time_to_sample, chunk_map, size_box, offset_box].concat(),
        );
        let minf = box_of(*b"minf", &stbl);
        let mut mdhd = vec![0u8; 16];
        mdhd[8..12].copy_from_slice(&30_000u32.to_be_bytes());
        let mut hdlr = vec![0u8; 4];
        hdlr.extend_from_slice(b"vide");
        hdlr.extend_from_slice(&[0u8; 12]);
        let mdia = box_of(
            *b"mdia",
            &[
                full_box(*b"mdhd", 0, 0, &mdhd),
                full_box(*b"hdlr", 0, 0, &hdlr),
                minf,
            ]
            .concat(),
        );
        box_of(
            *b"moov",
            &box_of(
                *b"trak",
                &[tkhd_with_matrix(1, identity, 128, 72), mdia].concat(),
            ),
        )
    };

    let past_eof = build_track(1, 999_999);
    assert!(
        matches!(
            Mp4Index::parse(&mut Cursor::new(past_eof)),
            Err(Mp4Error::Malformed(_))
        ),
        "stco offset past file end must be rejected at parse time"
    );

    let bad_stsc = build_track(2, 0);
    assert!(
        matches!(
            Mp4Index::parse(&mut Cursor::new(bad_stsc)),
            Err(Mp4Error::Malformed(_))
        ),
        "stsc with first_chunk > 1 must be rejected"
    );
}

#[test]
fn parse_audio_entry_preserves_high_sample_rates() {
    use crate::mp4::parse::{TrackKind, codecs::parse_audio_entry};

    // QuickTime SoundDescription v2 carrying 96 kHz f64 rate and 6 channels.
    let mut v2 = vec![0u8; 64];
    v2[8..10].copy_from_slice(&2u16.to_be_bytes());
    v2[16..18].copy_from_slice(&3u16.to_be_bytes());
    v2[24..28].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    v2[32..40].copy_from_slice(&96_000.0f64.to_bits().to_be_bytes());
    v2[40..44].copy_from_slice(&6u32.to_be_bytes());
    let TrackKind::Audio(v2_desc) = parse_audio_entry(*b"sowt", &v2).expect("v2 PCM") else {
        panic!("expected audio");
    };
    assert_eq!(v2_desc.sample_rate, 96_000);
    assert_eq!(v2_desc.channels, 6);

    // v0 fLaC with 16.16 wrapped sample rate (96_000 & 0xffff = 30_464) and 96 kHz STREAMINFO.
    let mut flac_body = vec![0u8; 28];
    flac_body[16..18].copy_from_slice(&2u16.to_be_bytes());
    flac_body[24..28].copy_from_slice(&(u32::from(96_000u32 as u16) << 16).to_be_bytes());
    let mut stream_info = vec![0u8; 34];
    let packed = (96_000u64 << 44) | (1 << 41) | (23 << 36);
    stream_info[10..18].copy_from_slice(&packed.to_be_bytes());
    let mut dfla_payload = vec![0x80, 0x00, 0x00, 0x22];
    dfla_payload.extend_from_slice(&stream_info);
    flac_body.extend_from_slice(&full_box(*b"dfLa", 0, 0, &dfla_payload));
    let TrackKind::Audio(flac_desc) = parse_audio_entry(*b"fLaC", &flac_body).expect("v0 fLaC")
    else {
        panic!("expected audio");
    };
    assert_eq!(flac_desc.sample_rate, 96_000);

    // v0 mp4a with wrapped 16.16 header and 96 kHz AAC AudioSpecificConfig (sf_idx = 0).
    let mut mp4a_body = vec![0u8; 28];
    mp4a_body[16..18].copy_from_slice(&2u16.to_be_bytes());
    mp4a_body[24..28].copy_from_slice(&(u32::from(96_000u32 as u16) << 16).to_be_bytes());
    let esds_payload = [
        0x03, 0x19, 0x00, 0x01, 0x00, 0x04, 0x11, 0x40, 0x15, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x05, 0x02, 0x10, 0x10,
    ];
    mp4a_body.extend_from_slice(&full_box(*b"esds", 0, 0, &esds_payload));
    let TrackKind::Audio(mp4a_desc) = parse_audio_entry(*b"mp4a", &mp4a_body).expect("v0 mp4a")
    else {
        panic!("expected audio");
    };
    assert_eq!(mp4a_desc.sample_rate, 96_000);

    // v0 alac with 192 kHz sample rate in 24-byte ALACSpecificConfig.
    let mut lossless_body = vec![0u8; 28];
    lossless_body[16..18].copy_from_slice(&2u16.to_be_bytes());
    lossless_body[24..28].copy_from_slice(&(u32::from(192_000u32 as u16) << 16).to_be_bytes());
    let mut alac_cfg = vec![0u8; 24];
    alac_cfg[20..24].copy_from_slice(&192_000u32.to_be_bytes());
    lossless_body.extend_from_slice(&full_box(*b"alac", 0, 0, &alac_cfg));
    let TrackKind::Audio(lossless_desc) =
        parse_audio_entry(*b"alac", &lossless_body).expect("v0 alac")
    else {
        panic!("expected audio");
    };
    assert_eq!(lossless_desc.sample_rate, 192_000);
}
