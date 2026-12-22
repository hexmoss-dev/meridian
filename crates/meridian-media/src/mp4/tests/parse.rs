use super::*;

#[test]
fn parses_standard_mp4_orientation_samples_and_aac_config() {
    // 90-degree clockwise tkhd rotation matrix.
    let rotate90 = [0, 0x0001_0000, 0, -0x0001_0000, 0, 0, 0, 0, 0x4000_0000];
    let bytes = build_standard_mp4(rotate90);
    let mut cursor = Cursor::new(bytes);
    let index = Mp4Index::parse(&mut cursor).expect("parses standard MP4");

    assert_eq!(index.video.codec, VideoCodec::H264);
    assert_eq!((index.video.width, index.video.height), (1280, 720));
    assert_eq!(index.video.orientation, Orientation::Rotate90);
    assert_eq!(index.video.orientation.transform_wire(), 1);
    assert_eq!(index.video.samples.len(), 2);
    assert!(index.video.samples[0].keyframe);
    assert!(!index.video.samples[1].keyframe);
    assert_eq!(
        index.video.keyframe_index_at(Duration::from_millis(50)),
        Some(0)
    );

    let mut annex_b = Vec::new();
    index
        .read_video_annex_b(&mut cursor, 0, true, &mut annex_b)
        .expect("reads keyframe with parameter sets");
    let units: Vec<&[u8]> = crate::nal::units(&annex_b).collect();
    assert_eq!(units.len(), 3);
    assert_eq!(units[0][0], 0x67);
    assert_eq!(units[1][0], 0x68);
    assert_eq!(units[2], &[0x65, 0xaa, 0xbb]);

    let [audio] = index.audio.as_slice() else {
        panic!("one AAC audio track expected");
    };
    assert_eq!(audio.sample_rate, 48_000);
    assert_eq!(audio.channels, 2);
    assert_eq!(
        audio.codec,
        AudioCodec::Aac {
            config: vec![0x11, 0x90]
        }
    );
}

#[test]
fn every_audio_track_is_listed_with_its_language_and_name() {
    let standard = build_standard_mp4([0x0001_0000, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000]);
    let moov_at = standard
        .windows(4)
        .position(|kind| kind == b"moov")
        .expect("moov")
        - 4;
    let (head, moov) = standard.split_at(moov_at);
    // "fra" packed as three 5-bit letters offset from 0x60.
    let french = (6u16 << 10) | (18 << 5) | 1;
    let extra = [
        build_labeled_aac_track(
            0,
            0,
            &AacLabels {
                track_id: 3,
                packed_language: french,
                ..AacLabels::default()
            },
        ),
        build_labeled_aac_track(
            0,
            0,
            &AacLabels {
                track_id: 4,
                packed_language: french,
                extended_language: Some("en-US"),
                name: Some("Director"),
            },
        ),
    ]
    .concat();
    let moov = box_of(*b"moov", &[&moov[8..], &extra].concat());
    let index = Mp4Index::parse(&mut Cursor::new([head, &moov].concat())).expect("parses");

    let labels: Vec<_> = index
        .audio
        .iter()
        .map(|track| (track.language.as_deref(), track.title.as_deref()))
        .collect();
    assert_eq!(
        labels,
        [
            (None, None),
            (Some("fra"), None),
            (Some("en-US"), Some("Director")),
        ]
    );
    assert!(matches!(
        index.read_audio_packet(&mut Cursor::new(Vec::new()), 3, 0, &mut Vec::new()),
        Err(Mp4Error::Malformed(_))
    ));
}

#[test]
fn flac_stream_info_is_found_among_metadata_blocks() {
    let stream_info = [3u8; 34];
    let padding_then_info = [&[0x01, 0, 0, 2, 0, 0, 0x80, 0, 0, 34][..], &stream_info].concat();
    assert_eq!(
        flac_stream_info(&padding_then_info),
        Some(stream_info.to_vec())
    );
    assert_eq!(
        flac_stream_info(&[&b"fLaC"[..], &padding_then_info].concat()),
        Some(stream_info.to_vec())
    );
    assert_eq!(flac_stream_info(&[0x81, 0, 0, 0]), None);
    assert_eq!(flac_stream_info(&[0x80, 0, 0, 2, 0, 0]), None);
    assert_eq!(flac_stream_info(&[0x80, 0, 0, 34, 0]), None);
}

#[test]
fn parses_fragmented_mp4_trun_samples_and_opus_dops() {
    let v_sample = [0, 0, 0, 3, 0x26, 0x01, 0xaf];
    let a_sample = [0xf8, 0xff, 0xfe];
    let file_bytes = build_fragmented_mp4(&v_sample, &a_sample);
    let mut cursor = Cursor::new(file_bytes);
    let index = Mp4Index::parse(&mut cursor).expect("parses fragmented MP4");

    assert_eq!(index.video.codec, VideoCodec::H265);
    assert_eq!(index.video.samples.len(), 1);
    assert!(index.video.samples[0].keyframe);
    let mut packet = Vec::new();
    index
        .read_video_annex_b(&mut cursor, 0, false, &mut packet)
        .expect("reads fragmented video sample");
    assert_eq!(packet, [0, 0, 0, 1, 0x26, 0x01, 0xaf]);

    let audio = index.audio.first().expect("Opus audio track present");
    assert_eq!(audio.codec, AudioCodec::Opus);
    assert_eq!(audio.pre_skip, 312);
    assert_eq!(audio.samples.len(), 1);
    let mut audio_pkt = Vec::new();
    index
        .read_audio_packet(&mut cursor, 0, 0, &mut audio_pkt)
        .expect("reads fragmented audio packet");
    assert_eq!(audio_pkt, a_sample);
}

/// `bytes` split before its first `moof`: the initialization segment and
/// the media segment.

#[test]
fn a_media_segment_parses_against_its_init_segment_with_stated_times() {
    let v_sample = [0, 0, 0, 3, 0x26, 0x01, 0xaf];
    let a_sample = [0xf8, 0xff, 0xfe];
    let file = build_fragmented_mp4(&v_sample, &a_sample);
    let (init, segment) = split_at_moof(&file);
    let fragment = Fragment::parse(init, segment).expect("parses");
    let video = fragment.video.as_ref().expect("video track");
    assert_eq!(video.codec, VideoCodec::H265);
    assert_eq!(video.samples.len(), 1);
    let mut annex_b = Vec::new();
    fragment
        .video_annex_b(0, false, &mut annex_b)
        .expect("video sample");
    assert_eq!(annex_b, [0, 0, 0, 1, 0x26, 0x01, 0xaf]);
    assert_eq!(fragment.audio_packet(0, 0).expect("audio packet"), a_sample);
    assert!(matches!(
        fragment.audio_packet(0, 1),
        Err(Mp4Error::Malformed(_))
    ));

    let audio_only = Fragment::parse(&[], &[]).expect("nothing to parse");
    assert!(audio_only.video.is_none());
    assert!(matches!(
        audio_only.video_annex_b(0, false, &mut annex_b),
        Err(Mp4Error::NoVideoTrack)
    ));
}

#[test]
fn parses_mp4_av01_vp09_and_vp08_video_entries_as_raw_samples() {
    for (fourcc, expected) in [
        (*b"av01", VideoCodec::Av1),
        (*b"vp09", VideoCodec::Vp9),
        (*b"vp08", VideoCodec::Vp8),
    ] {
        let payload = [0x12, 0x00, 0x0a, 0x0b, 0x0c];
        let bytes = build_non_nal_video_mp4(fourcc, &payload);
        let mut cursor = Cursor::new(bytes);
        let index = Mp4Index::parse(&mut cursor).expect("parses non-NAL MP4");
        assert_eq!(index.video.codec, expected);
        assert_eq!((index.video.width, index.video.height), (1920, 1080));
        assert_eq!(index.video.nal_length_size, 0);
        assert_eq!(index.video.samples.len(), 1);
        let mut out = Vec::new();
        index
            .read_video_annex_b(&mut cursor, 0, true, &mut out)
            .expect("reads raw packet");
        assert_eq!(out, payload);
    }
}

#[test]
fn parse_audio_reads_audio_only_mp4_without_video_track() {
    let ftyp = box_of(*b"ftyp", b"M4A \0\0\x02\0M4A isom");
    let audio_payload = [0xde, 0xad, 0xbe, 0xef];
    let mdat = box_of(*b"mdat", &audio_payload);
    let offset = (ftyp.len() + 8) as u32;
    let sample_desc = full_box(
        *b"stsd",
        0,
        0,
        &[1u32.to_be_bytes().as_slice(), &build_aac_mp4a_box()].concat(),
    );
    let time_to_sample = full_box(
        *b"stts",
        0,
        0,
        &[
            1u32.to_be_bytes(),
            1u32.to_be_bytes(),
            1024u32.to_be_bytes(),
        ]
        .concat(),
    );
    let chunk_map = full_box(*b"stsc", 0, 0, &[1u32.to_be_bytes(); 4].concat());
    let sample_sizes = full_box(
        *b"stsz",
        0,
        0,
        &[0u32, 1, audio_payload.len() as u32]
            .map(u32::to_be_bytes)
            .concat(),
    );
    let chunk_offsets = full_box(
        *b"stco",
        0,
        0,
        &[1u32, offset].map(u32::to_be_bytes).concat(),
    );
    let stbl = box_of(
        *b"stbl",
        &[
            sample_desc,
            time_to_sample,
            chunk_map,
            sample_sizes,
            chunk_offsets,
        ]
        .concat(),
    );
    let mut mdhd = vec![0u8; 8];
    mdhd.extend_from_slice(&48_000u32.to_be_bytes());
    mdhd.extend_from_slice(&1024u32.to_be_bytes());
    mdhd.extend_from_slice(&[0u8; 4]);
    let mut hdlr = vec![0u8; 4];
    hdlr.extend_from_slice(b"soun");
    hdlr.extend_from_slice(&[0u8; 12]);
    let identity = [0x0001_0000, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000];
    let mdia = box_of(
        *b"mdia",
        &[
            full_box(*b"mdhd", 0, 0, &mdhd),
            full_box(*b"hdlr", 0, 0, &hdlr),
            box_of(*b"minf", &stbl),
        ]
        .concat(),
    );
    let trak = box_of(
        *b"trak",
        &[tkhd_with_matrix(1, identity, 0, 0), mdia].concat(),
    );
    let bytes = [ftyp, mdat, box_of(*b"moov", &trak)].concat();
    let mut cursor = Cursor::new(bytes);
    assert!(matches!(
        Mp4Index::parse(&mut cursor),
        Err(Mp4Error::NoVideoTrack)
    ));
    cursor.set_position(0);
    let tracks = Mp4Index::parse_audio(&mut cursor).expect("audio-only M4A parses");
    assert_eq!(tracks.len(), 1);
    assert_eq!(tracks[0].samples.len(), 1);
    assert_eq!(tracks[0].samples[0].size, 4);
}

#[test]
fn mp4_mpeg_audio_layer2_frame_header_switches_mp3_to_mp2() {
    assert!(is_mpeg_layer2_header([0xff, 0xfc])); // MPEG-1 Layer II
    assert!(is_mpeg_layer2_header([0xff, 0xf4])); // MPEG-2 Layer II
    assert!(!is_mpeg_layer2_header([0xff, 0xfb])); // MPEG-1 Layer III
    assert!(!is_mpeg_layer2_header([0x00, 0xfc])); // not frame sync

    let mut track = AudioTrack {
        codec: AudioCodec::Mp3,
        sample_rate: 48_000,
        channels: 2,
        pre_skip: 0,
        timescale: 48_000,
        samples: vec![AudioSample {
            offset: 4,
            size: 4,
            pts: Duration::ZERO,
            duration: Duration::from_millis(24),
        }],
        language: None,
        title: None,
    };
    let mut cursor = Cursor::new(vec![0, 0, 0, 0, 0xff, 0xfc, 0x80, 0x00]);
    refine_mpeg_audio_layers(&mut cursor, std::slice::from_mut(&mut track));
    assert_eq!(track.codec, AudioCodec::Mp2);
}
