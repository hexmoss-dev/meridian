use std::io::Cursor;

use super::*;

fn push_id(out: &mut Vec<u8>, id: u32) {
    let bytes = id.to_be_bytes();
    let start = bytes.iter().position(|&b| b != 0).unwrap_or(3);
    out.extend_from_slice(&bytes[start..]);
}

fn push_vint_size(out: &mut Vec<u8>, size: usize) {
    if size < 0x7F {
        out.push((size as u8) | 0x80);
    } else if size < 0x3FFF {
        let val = (size as u16) | 0x4000;
        out.extend_from_slice(&val.to_be_bytes());
    } else {
        let val = (size as u32) | 0x1000_0000;
        out.extend_from_slice(&val.to_be_bytes());
    }
}

fn elem(id: u32, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    push_id(&mut out, id);
    push_vint_size(&mut out, payload.len());
    out.extend_from_slice(payload);
    out
}

fn uint_elem(id: u32, val: u64) -> Vec<u8> {
    let bytes = val.to_be_bytes();
    let start = bytes.iter().position(|&b| b != 0).unwrap_or(7);
    elem(id, &bytes[start..])
}

#[test]
fn parses_webm_vp8_and_opus_with_lacing() {
    let ebml = elem(ID_EBML, &elem(0x4282, b"webm"));

    let mut info_body = Vec::new();
    info_body.extend_from_slice(&uint_elem(ID_TIMESTAMP_SCALE, 1_000_000));
    info_body.extend_from_slice(&elem(ID_DURATION, &1000.0f64.to_be_bytes()));
    let info = elem(ID_INFO, &info_body);

    let mut v_settings = Vec::new();
    v_settings.extend_from_slice(&uint_elem(ID_PIXEL_WIDTH, 640));
    v_settings.extend_from_slice(&uint_elem(ID_PIXEL_HEIGHT, 360));
    let mut v_entry = Vec::new();
    v_entry.extend_from_slice(&uint_elem(ID_TRACK_NUMBER, 1));
    v_entry.extend_from_slice(&uint_elem(ID_TRACK_TYPE, 1));
    v_entry.extend_from_slice(&elem(ID_CODEC_ID, b"V_VP8"));
    v_entry.extend_from_slice(&elem(ID_VIDEO, &v_settings));

    let mut a_settings = Vec::new();
    a_settings.extend_from_slice(&elem(ID_SAMPLING_FREQUENCY, &48_000.0f64.to_be_bytes()));
    a_settings.extend_from_slice(&uint_elem(ID_CHANNELS, 2));
    let mut a_entry = Vec::new();
    a_entry.extend_from_slice(&uint_elem(ID_TRACK_NUMBER, 2));
    a_entry.extend_from_slice(&uint_elem(ID_TRACK_TYPE, 2));
    a_entry.extend_from_slice(&elem(ID_CODEC_ID, b"A_OPUS"));
    a_entry.extend_from_slice(&uint_elem(ID_CODEC_DELAY, 6_500_000));
    a_entry.extend_from_slice(&elem(ID_AUDIO, &a_settings));

    let mut tracks_body = Vec::new();
    tracks_body.extend_from_slice(&elem(ID_TRACK_ENTRY, &v_entry));
    tracks_body.extend_from_slice(&elem(ID_TRACK_ENTRY, &a_entry));
    let tracks = elem(ID_TRACKS, &tracks_body);

    // SimpleBlock video keyframe at t=0ms
    let mut sb_video = vec![0x81, 0x00, 0x00, 0x80];
    sb_video.extend_from_slice(b"VP8_FRAME_0");
    // SimpleBlock video delta at t=33ms
    let mut sb_video2 = vec![0x81, 0x00, 33, 0x00];
    sb_video2.extend_from_slice(b"VP8_FRAME_1");
    // Xiph-laced audio block (2 frames: 3 bytes + 4 bytes) at t=0ms
    let mut sb_audio = vec![0x82, 0x00, 0x00, 0x02, 1, 3];
    sb_audio.extend_from_slice(b"AAA");
    sb_audio.extend_from_slice(b"BBBB");

    let mut cluster_body = Vec::new();
    cluster_body.extend_from_slice(&uint_elem(ID_TIMESTAMP, 0));
    cluster_body.extend_from_slice(&elem(ID_SIMPLE_BLOCK, &sb_video));
    cluster_body.extend_from_slice(&elem(ID_SIMPLE_BLOCK, &sb_video2));
    cluster_body.extend_from_slice(&elem(ID_SIMPLE_BLOCK, &sb_audio));
    let cluster = elem(ID_CLUSTER, &cluster_body);

    let mut seg_body = Vec::new();
    seg_body.extend_from_slice(&info);
    seg_body.extend_from_slice(&tracks);
    seg_body.extend_from_slice(&cluster);
    let mut file_bytes = ebml;
    file_bytes.extend_from_slice(&elem(ID_SEGMENT, &seg_body));

    let mut cursor = Cursor::new(&file_bytes);
    let index = MkvIndex::parse(&mut cursor).expect("valid WebM");
    assert_eq!(index.video.codec, VideoCodec::Vp8);
    assert_eq!((index.video.width, index.video.height), (640, 360));
    assert_eq!(index.video.duration, Duration::from_secs(1));
    assert_eq!(index.video.samples.len(), 2);
    assert!(index.video.samples[0].keyframe);
    assert!(!index.video.samples[1].keyframe);
    assert_eq!(index.video.samples[1].pts, Duration::from_millis(33));

    let audio = index.audio.into_iter().next().expect("opus track");
    assert_eq!(audio.codec, AudioCodec::Opus);
    assert_eq!(audio.pre_skip, 312);
    assert_eq!(audio.samples.len(), 2);
    assert_eq!(audio.samples[0].size, 3);
    assert_eq!(audio.samples[1].size, 4);
}

fn build_minimal_mkv(tracks_body: &[u8], clusters: &[u8]) -> Vec<u8> {
    let ebml = elem(ID_EBML, &elem(0x4282, b"matroska"));
    let info = elem(ID_INFO, &uint_elem(ID_TIMESTAMP_SCALE, 1_000_000));
    let tracks = elem(ID_TRACKS, tracks_body);
    let mut seg_body = Vec::new();
    seg_body.extend_from_slice(&info);
    seg_body.extend_from_slice(&tracks);
    seg_body.extend_from_slice(clusters);
    let mut file_bytes = ebml;
    file_bytes.extend_from_slice(&elem(ID_SEGMENT, &seg_body));
    file_bytes
}

fn vp8_track_entry(track_num: u64, default_dur_ns: Option<u64>) -> Vec<u8> {
    let mut v_settings = Vec::new();
    v_settings.extend_from_slice(&uint_elem(ID_PIXEL_WIDTH, 320));
    v_settings.extend_from_slice(&uint_elem(ID_PIXEL_HEIGHT, 240));
    let mut entry = Vec::new();
    entry.extend_from_slice(&uint_elem(ID_TRACK_NUMBER, track_num));
    entry.extend_from_slice(&uint_elem(ID_TRACK_TYPE, 1));
    entry.extend_from_slice(&elem(ID_CODEC_ID, b"V_VP8"));
    if let Some(dur) = default_dur_ns {
        entry.extend_from_slice(&uint_elem(ID_DEFAULT_DURATION, dur));
    }
    entry.extend_from_slice(&elem(ID_VIDEO, &v_settings));
    elem(ID_TRACK_ENTRY, &entry)
}

fn opus_track_entry(track_num: u64, default_dur_ns: u64) -> Vec<u8> {
    labeled_opus_track_entry(track_num, default_dur_ns, &[])
}

fn labeled_opus_track_entry(track_num: u64, default_dur_ns: u64, labels: &[u8]) -> Vec<u8> {
    let mut a_settings = Vec::new();
    a_settings.extend_from_slice(&elem(ID_SAMPLING_FREQUENCY, &48_000.0f64.to_be_bytes()));
    a_settings.extend_from_slice(&uint_elem(ID_CHANNELS, 2));
    let mut entry = Vec::new();
    entry.extend_from_slice(&uint_elem(ID_TRACK_NUMBER, track_num));
    entry.extend_from_slice(&uint_elem(ID_TRACK_TYPE, 2));
    entry.extend_from_slice(&elem(ID_CODEC_ID, b"A_OPUS"));
    entry.extend_from_slice(&uint_elem(ID_DEFAULT_DURATION, default_dur_ns));
    entry.extend_from_slice(&elem(ID_AUDIO, &a_settings));
    entry.extend_from_slice(labels);
    elem(ID_TRACK_ENTRY, &entry)
}

#[test]
fn ebml_lacing_handles_single_frame_and_multi_frame_and_advances_audio_pts() {
    let mut tracks = vp8_track_entry(1, Some(33_000_000));
    tracks.extend_from_slice(&opus_track_entry(2, 20_000_000));

    // Video SimpleBlock with EBML lacing (flags 0x86 = keyframe + lacing 3) and count=1 (lace_minus_one=0).
    let mut sb_ebml_one = vec![0x81, 0x00, 0x00, 0x86, 0x00];
    sb_ebml_one.extend_from_slice(b"SINGLE_VP8");

    // Audio SimpleBlock with EBML lacing (flags 0x06) and 3 frames: sizes 4, 2, 5.
    // first = 4 -> 0x84; delta = -2 -> unsigned = -2 + 63 = 61 -> 0xBD; last = remainder (5).
    let mut sb_ebml_three = vec![0x82, 0x00, 0x00, 0x06, 2, 0x84, 0xBD];
    sb_ebml_three.extend_from_slice(b"AAAA");
    sb_ebml_three.extend_from_slice(b"BB");
    sb_ebml_three.extend_from_slice(b"CCCCC");

    let mut cluster_body = Vec::new();
    cluster_body.extend_from_slice(&uint_elem(ID_TIMESTAMP, 100));
    cluster_body.extend_from_slice(&elem(ID_SIMPLE_BLOCK, &sb_ebml_one));
    cluster_body.extend_from_slice(&elem(ID_SIMPLE_BLOCK, &sb_ebml_three));
    let file_bytes = build_minimal_mkv(&tracks, &elem(ID_CLUSTER, &cluster_body));

    let mut cursor = Cursor::new(&file_bytes);
    let index = MkvIndex::parse(&mut cursor).expect("valid EBML laced MKV");
    assert_eq!(index.video.samples.len(), 1);
    assert_eq!(index.video.samples[0].size, 10);
    assert!(index.video.samples[0].keyframe);
    assert_eq!(index.video.samples[0].duration, Duration::from_millis(33));

    let audio = index.audio.into_iter().next().expect("audio");
    assert_eq!(audio.samples.len(), 3);
    assert_eq!(audio.samples[0].size, 4);
    assert_eq!(audio.samples[1].size, 2);
    assert_eq!(audio.samples[2].size, 5);
    assert_eq!(audio.samples[0].pts, Duration::from_millis(100));
    assert_eq!(audio.samples[1].pts, Duration::from_millis(120));
    assert_eq!(audio.samples[2].pts, Duration::from_millis(140));
}

#[test]
fn xiph_lace_header_over_512_bytes_parses_without_truncation() {
    let mut tracks = vp8_track_entry(1, None);
    tracks.extend_from_slice(&opus_track_entry(2, 20_000_000));

    let mut sb_video = vec![0x81, 0x00, 0x00, 0x80];
    sb_video.extend_from_slice(b"KEY");

    // 200 Xiph-laced frames each 765 bytes (3x 0xFF + 0x00 = 4 bytes/frame -> 796-byte lace header).
    let frame_count = 200usize;
    let frame_size = 765usize;
    let mut sb_audio = vec![0x82, 0x00, 0x00, 0x02, (frame_count - 1) as u8];
    for _ in 0..(frame_count - 1) {
        sb_audio.extend_from_slice(&[255, 255, 255, 0]);
    }
    sb_audio.resize(sb_audio.len() + frame_count * frame_size, 0x55);

    let mut cluster_body = Vec::new();
    cluster_body.extend_from_slice(&uint_elem(ID_TIMESTAMP, 0));
    cluster_body.extend_from_slice(&elem(ID_SIMPLE_BLOCK, &sb_video));
    cluster_body.extend_from_slice(&elem(ID_SIMPLE_BLOCK, &sb_audio));
    let file_bytes = build_minimal_mkv(&tracks, &elem(ID_CLUSTER, &cluster_body));

    let mut cursor = Cursor::new(&file_bytes);
    let index = MkvIndex::parse(&mut cursor).expect("parses >512B Xiph lace header");
    let audio = index.audio.into_iter().next().expect("audio");
    assert_eq!(audio.samples.len(), frame_count);
    assert!(audio.samples.iter().all(|s| s.size == frame_size as u32));
}

#[test]
fn fixed_lacing_rejects_non_divisible_payload_and_skips_content_encoded_tracks() {
    // Track 1 has ContentEncodings -> skipped; Track 2 is plain VP8 -> selected.
    let mut encoded_track = Vec::new();
    encoded_track.extend_from_slice(&uint_elem(ID_TRACK_NUMBER, 1));
    encoded_track.extend_from_slice(&uint_elem(ID_TRACK_TYPE, 1));
    encoded_track.extend_from_slice(&elem(ID_CODEC_ID, b"V_VP8"));
    encoded_track.extend_from_slice(&elem(ID_CONTENT_ENCODINGS, &[0x62, 0x40, 0x80]));
    let mut tracks = elem(ID_TRACK_ENTRY, &encoded_track);
    tracks.extend_from_slice(&vp8_track_entry(2, None));

    // Fixed-size lacing (flags 0x84) with 2 frames and 5 bytes payload -> invalid!
    let mut bad_fixed = vec![0x82, 0x00, 0x00, 0x84, 1];
    bad_fixed.extend_from_slice(b"12345");
    let mut cluster_body = Vec::new();
    cluster_body.extend_from_slice(&uint_elem(ID_TIMESTAMP, 0));
    cluster_body.extend_from_slice(&elem(ID_SIMPLE_BLOCK, &bad_fixed));
    let bad_file = build_minimal_mkv(&tracks, &elem(ID_CLUSTER, &cluster_body));
    let mut cursor = Cursor::new(&bad_file);
    assert!(matches!(
        MkvIndex::parse(&mut cursor),
        Err(MkvError::Malformed(_))
    ));

    // Valid BlockGroup with ReferenceBlock (delta) + unknown-size Cluster ended by Cues.
    let mut bg_key = Vec::new();
    let mut blk0 = vec![0x82, 0x00, 0x00, 0x00];
    blk0.extend_from_slice(b"FRAME0");
    bg_key.extend_from_slice(&elem(ID_BLOCK, &blk0));
    bg_key.extend_from_slice(&uint_elem(ID_BLOCK_DURATION, 40));

    let mut bg_delta = Vec::new();
    let mut blk1 = vec![0x82, 0x00, 40, 0x00];
    blk1.extend_from_slice(b"FRAME1");
    bg_delta.extend_from_slice(&elem(ID_BLOCK, &blk1));
    bg_delta.extend_from_slice(&elem(ID_REFERENCE_BLOCK, &[0xD8]));

    let mut unknown_cluster = Vec::new();
    push_id(&mut unknown_cluster, ID_CLUSTER);
    unknown_cluster.push(0xFF); // unknown size
    unknown_cluster.extend_from_slice(&uint_elem(ID_TIMESTAMP, 0));
    unknown_cluster.extend_from_slice(&elem(ID_BLOCK_GROUP, &bg_key));
    unknown_cluster.extend_from_slice(&elem(ID_BLOCK_GROUP, &bg_delta));
    unknown_cluster.extend_from_slice(&elem(ID_CUES, &[]));

    let ok_file = build_minimal_mkv(&tracks, &unknown_cluster);
    let mut cursor = Cursor::new(&ok_file);
    let index = MkvIndex::parse(&mut cursor).expect("parses BlockGroup and unknown cluster");
    assert_eq!(index.video.samples.len(), 2);
    assert!(index.video.samples[0].keyframe);
    assert_eq!(index.video.samples[0].duration, Duration::from_millis(40));
    assert!(!index.video.samples[1].keyframe);
}

#[test]
fn every_audio_track_is_indexed_with_its_language_and_name() {
    let labeled = |number: u64, labels: &[u8]| labeled_opus_track_entry(number, 20_000_000, labels);
    let mut tracks = vp8_track_entry(1, None);
    tracks.extend_from_slice(&labeled(3, &elem(ID_LANGUAGE, b"jpn")));
    tracks.extend_from_slice(&labeled(
        2,
        &[
            elem(ID_LANGUAGE, b"por"),
            elem(ID_LANGUAGE_BCP47, b"pt-BR"),
            elem(ID_NAME, b"Commentary"),
        ]
        .concat(),
    ));
    tracks.extend_from_slice(&labeled(4, &elem(ID_LANGUAGE, b"und")));

    let mut cluster_body = uint_elem(ID_TIMESTAMP, 0);
    let mut video = vec![0x81, 0x00, 0x00, 0x80];
    video.extend_from_slice(b"KEY");
    cluster_body.extend_from_slice(&elem(ID_SIMPLE_BLOCK, &video));
    for (track, payload) in [(0x83u8, &b"JPN"[..]), (0x82, b"PT"), (0x82, b"PT2")] {
        let mut block = vec![track, 0x00, 0x00, 0x80];
        block.extend_from_slice(payload);
        cluster_body.extend_from_slice(&elem(ID_SIMPLE_BLOCK, &block));
    }
    let file_bytes = build_minimal_mkv(&tracks, &elem(ID_CLUSTER, &cluster_body));
    let index = MkvIndex::parse(&mut Cursor::new(&file_bytes)).expect("three audio tracks");

    let labels: Vec<_> = index
        .audio
        .iter()
        .map(|track| (track.language.as_deref(), track.title.as_deref()))
        .collect();
    assert_eq!(
        labels,
        [
            (Some("pt-BR"), Some("Commentary")),
            (Some("jpn"), None),
            (None, None),
        ]
    );
    let sizes: Vec<Vec<u32>> = index
        .audio
        .iter()
        .map(|track| track.samples.iter().map(|sample| sample.size).collect())
        .collect();
    assert_eq!(sizes, [vec![2, 3], vec![3], vec![]]);
}

#[test]
fn audio_codec_ids_map_to_codecs_and_reject_incomplete_setups() {
    let raw = |codec_id: &str, codec_private: &[u8], bit_depth: u8| RawTrack {
        codec_id: codec_id.to_owned(),
        codec_private: codec_private.to_vec(),
        bit_depth,
        ..RawTrack::default()
    };
    let codec = |track: RawTrack| audio_codec(&track).expect("parses");
    assert_eq!(codec(raw("A_MPEG/L3", &[], 0)), Some(AudioCodec::Mp3));
    assert_eq!(codec(raw("A_EAC3", &[], 0)), Some(AudioCodec::Eac3));
    assert_eq!(
        codec(raw("A_PCM/INT/BIG", &[], 24)),
        Some(AudioCodec::Pcm {
            bits: 24,
            float: false,
            big_endian: true,
        })
    );
    assert_eq!(codec(raw("A_PCM/INT/LIT", &[], 0)), None);
    assert_eq!(codec(raw("A_DTS", &[], 0)), Some(AudioCodec::Dts));
    assert_eq!(codec(raw("A_TRUEHD", &[], 0)), Some(AudioCodec::TrueHd));
    assert_eq!(codec(raw("A_MPEG/L2", &[], 0)), Some(AudioCodec::Mp2));
    assert_eq!(codec(raw("A_UNKNOWN_CODEC", &[], 0)), None);

    let mut flac_private = b"fLaC\x80\x00\x00\x22".to_vec();
    flac_private.extend_from_slice(&[7; 34]);
    assert_eq!(
        codec(raw("A_FLAC", &flac_private, 0)),
        Some(AudioCodec::Flac {
            stream_info: vec![7; 34],
        })
    );
    assert!(matches!(
        audio_codec(&raw("A_FLAC", b"fLaC", 0)),
        Err(MkvError::Malformed(_))
    ));
}

#[test]
fn orientation_from_roll_handles_non_finite_and_quadrants() {
    assert_eq!(orientation_from_roll(f64::NAN), Orientation::Normal);
    assert_eq!(orientation_from_roll(f64::INFINITY), Orientation::Normal);
    assert_eq!(orientation_from_roll(90.0), Orientation::Rotate90);
    assert_eq!(orientation_from_roll(-90.0), Orientation::Rotate270);
    assert_eq!(orientation_from_roll(180.0), Orientation::Rotate180);
}

fn header_strip_encodings(settings: &[u8]) -> Vec<u8> {
    let mut comp = Vec::new();
    comp.extend_from_slice(&uint_elem(ID_CONTENT_COMP_ALGO, 3));
    comp.extend_from_slice(&elem(ID_CONTENT_COMP_SETTINGS, settings));
    let mut enc = Vec::new();
    enc.extend_from_slice(&uint_elem(ID_CONTENT_ENCODING_TYPE, 0));
    enc.extend_from_slice(&elem(ID_CONTENT_COMPRESSION, &comp));
    elem(ID_CONTENT_ENCODINGS, &elem(ID_CONTENT_ENCODING, &enc))
}

#[test]
fn content_encodings_supports_header_removal_and_skips_encrypted_or_zlib() {
    // Track 1: encrypted (ContentEncodingType = 1) -> must be skipped.
    let mut enc_encrypted = Vec::new();
    enc_encrypted.extend_from_slice(&uint_elem(ID_CONTENT_ENCODING_TYPE, 1));
    let mut t1 = Vec::new();
    t1.extend_from_slice(&uint_elem(ID_TRACK_NUMBER, 1));
    t1.extend_from_slice(&uint_elem(ID_TRACK_TYPE, 1));
    t1.extend_from_slice(&elem(ID_CODEC_ID, b"V_VP8"));
    t1.extend_from_slice(&elem(
        ID_CONTENT_ENCODINGS,
        &elem(ID_CONTENT_ENCODING, &enc_encrypted),
    ));

    // Track 2: zlib (ContentCompAlgo = 0) -> skipped so libavformat fallback handles it.
    let mut comp_zlib = Vec::new();
    comp_zlib.extend_from_slice(&uint_elem(ID_CONTENT_COMP_ALGO, 0));
    let mut enc_zlib = Vec::new();
    enc_zlib.extend_from_slice(&uint_elem(ID_CONTENT_ENCODING_TYPE, 0));
    enc_zlib.extend_from_slice(&elem(ID_CONTENT_COMPRESSION, &comp_zlib));
    let mut t2 = Vec::new();
    t2.extend_from_slice(&uint_elem(ID_TRACK_NUMBER, 2));
    t2.extend_from_slice(&uint_elem(ID_TRACK_TYPE, 1));
    t2.extend_from_slice(&elem(ID_CODEC_ID, b"V_VP8"));
    t2.extend_from_slice(&elem(
        ID_CONTENT_ENCODINGS,
        &elem(ID_CONTENT_ENCODING, &enc_zlib),
    ));

    // Track 3: H.264 video with CompAlgo = 3 stripping leading [0x00, 0x00] of 4-byte NAL length.
    let sps = [0x67u8, 0x42, 0xc0, 0x1e, 0xd9];
    let pps = [0x68u8, 0xce, 0x38, 0x80];
    let mut avcc = vec![1, 0x42, 0xc0, 0x1e, 0xff, 0xe1];
    avcc.extend_from_slice(&(sps.len() as u16).to_be_bytes());
    avcc.extend_from_slice(&sps);
    avcc.push(1);
    avcc.extend_from_slice(&(pps.len() as u16).to_be_bytes());
    avcc.extend_from_slice(&pps);
    let mut v_settings = Vec::new();
    v_settings.extend_from_slice(&uint_elem(ID_PIXEL_WIDTH, 640));
    v_settings.extend_from_slice(&uint_elem(ID_PIXEL_HEIGHT, 360));
    let mut t3 = Vec::new();
    t3.extend_from_slice(&uint_elem(ID_TRACK_NUMBER, 3));
    t3.extend_from_slice(&uint_elem(ID_TRACK_TYPE, 1));
    t3.extend_from_slice(&elem(ID_CODEC_ID, b"V_MPEG4/ISO/AVC"));
    t3.extend_from_slice(&elem(ID_CODEC_PRIVATE, &avcc));
    t3.extend_from_slice(&elem(ID_VIDEO, &v_settings));
    t3.extend_from_slice(&header_strip_encodings(&[0x00, 0x00]));

    // Track 4: AC-3 audio with CompAlgo = 3 stripping [0x0b, 0x77] sync word.
    let mut a_settings = Vec::new();
    a_settings.extend_from_slice(&elem(ID_SAMPLING_FREQUENCY, &48_000.0f64.to_be_bytes()));
    a_settings.extend_from_slice(&uint_elem(ID_CHANNELS, 2));
    let mut t4 = Vec::new();
    t4.extend_from_slice(&uint_elem(ID_TRACK_NUMBER, 4));
    t4.extend_from_slice(&uint_elem(ID_TRACK_TYPE, 2));
    t4.extend_from_slice(&elem(ID_CODEC_ID, b"A_AC3"));
    t4.extend_from_slice(&elem(ID_AUDIO, &a_settings));
    t4.extend_from_slice(&header_strip_encodings(&[0x0b, 0x77]));

    let tracks = [
        elem(ID_TRACK_ENTRY, &t1),
        elem(ID_TRACK_ENTRY, &t2),
        elem(ID_TRACK_ENTRY, &t3),
        elem(ID_TRACK_ENTRY, &t4),
    ]
    .concat();

    // Video block has 2-byte suffix [0x00, 0x03] + 3-byte IDR NAL; prepending [0x00, 0x00] restores 4-byte length = 3.
    let mut sb_video = vec![0x83, 0x00, 0x00, 0x80];
    sb_video.extend_from_slice(&[0x00, 0x03, 0x65, 0xaa, 0xbb]);
    // Audio block omits [0x0b, 0x77] sync word.
    let mut sb_audio = vec![0x84, 0x00, 0x00, 0x80];
    sb_audio.extend_from_slice(&[0x11, 0x22, 0x33]);

    let mut cluster = uint_elem(ID_TIMESTAMP, 0);
    cluster.extend_from_slice(&elem(ID_SIMPLE_BLOCK, &sb_video));
    cluster.extend_from_slice(&elem(ID_SIMPLE_BLOCK, &sb_audio));
    let bytes = build_minimal_mkv(&tracks, &elem(ID_CLUSTER, &cluster));

    let mut cursor = Cursor::new(&bytes);
    let mkv = MkvIndex::parse(&mut cursor).expect("selects header-stripped tracks");
    assert_eq!(mkv.video.codec, VideoCodec::H264);
    assert_eq!(mkv.video_header_prefix(), &[0x00, 0x00]);
    assert_eq!(mkv.audio.len(), 1);
    assert_eq!(mkv.audio[0].codec, AudioCodec::Ac3);
    assert_eq!(mkv.audio_header_prefix(0), &[0x0b, 0x77]);

    // Verify MediaIndex restores both video NAL length prefix and audio sync word.
    cursor.set_position(0);
    let media = crate::container::MediaIndex::parse(&mut cursor).expect("MediaIndex parses");
    let mut v_out = Vec::new();
    media
        .read_video_packet(&mut cursor, 0, false, &mut v_out)
        .expect("reads header-stripped video");
    assert_eq!(v_out, &[0, 0, 0, 1, 0x65, 0xaa, 0xbb]);
    let mut a_out = Vec::new();
    media
        .read_audio_packet(&mut cursor, 0, 0, &mut a_out)
        .expect("reads header-stripped audio");
    assert_eq!(a_out, &[0x0b, 0x77, 0x11, 0x22, 0x33]);

    // Verify MediaAudioIndex works on audio-only MKV too.
    let audio_only = build_minimal_mkv(&elem(ID_TRACK_ENTRY, &t4), &elem(ID_CLUSTER, &cluster));
    let mut a_cursor = Cursor::new(&audio_only);
    assert!(matches!(
        MkvIndex::parse(&mut a_cursor),
        Err(MkvError::NoVideoTrack)
    ));
    let audio_index =
        crate::container::MediaAudioIndex::parse(&mut a_cursor).expect("audio-only MKV");
    assert_eq!(audio_index.audio.len(), 1);
    a_out.clear();
    audio_index
        .read_audio_packet(&mut a_cursor, 0, 0, &mut a_out)
        .expect("reads audio-only MKV packet with prefix");
    assert_eq!(a_out, &[0x0b, 0x77, 0x11, 0x22, 0x33]);
}

#[test]
fn xiph_lace_reader_avoids_per_byte_syscalls_and_rejects_oversized_lace() {
    struct CountingCursor {
        inner: Cursor<Vec<u8>>,
        ops: usize,
    }

    impl Read for CountingCursor {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.ops += 1;
            self.inner.read(buf)
        }
    }

    impl Seek for CountingCursor {
        fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
            self.ops += 1;
            self.inner.seek(pos)
        }
    }

    let data = vec![0xffu8; 64 * 1024];
    let len = data.len() as u64;
    let mut reader = CountingCursor {
        inner: Cursor::new(data),
        ops: 0,
    };
    let err = read_xiph_size_reader(&mut reader, len)
        .expect_err("all-0xFF Xiph lace must fail as exceeding block");
    assert!(matches!(err, MkvError::Malformed(_)), "got {err:?}");
    assert!(
        reader.ops < 64,
        "expected chunked reading without per-byte syscalls, performed {} ops",
        reader.ops
    );
}

#[test]
fn enforces_aggregate_sample_limit_across_multiple_tracks() {
    let mut track_entries = Vec::new();
    for track_num in 1u64..=4 {
        let mut a_settings = Vec::new();
        a_settings.extend_from_slice(&elem(ID_SAMPLING_FREQUENCY, &48_000.0f64.to_be_bytes()));
        a_settings.extend_from_slice(&uint_elem(ID_CHANNELS, 2));
        let mut entry = Vec::new();
        entry.extend_from_slice(&uint_elem(ID_TRACK_NUMBER, track_num));
        entry.extend_from_slice(&uint_elem(ID_TRACK_TYPE, 2));
        entry.extend_from_slice(&elem(ID_CODEC_ID, b"A_OPUS"));
        entry.extend_from_slice(&elem(ID_AUDIO, &a_settings));
        track_entries.extend_from_slice(&elem(ID_TRACK_ENTRY, &entry));
    }

    let mut cluster = uint_elem(ID_TIMESTAMP, 0);
    for track_num in 1u8..=4 {
        for _ in 0..30 {
            let block = [0x80 | track_num, 0x00, 0x00, 0x80, 0xaa, 0xbb];
            cluster.extend_from_slice(&elem(ID_SIMPLE_BLOCK, &block));
        }
    }
    let bytes = build_minimal_mkv(&track_entries, &elem(ID_CLUSTER, &cluster));
    let mut cursor = Cursor::new(&bytes);
    let seg_end = open_segment(&mut cursor).expect("segment header");
    let Err(err) = parse_segment_with_limit(&mut cursor, seg_end, 100) else {
        panic!("120 aggregate samples across 4 tracks must hit 100-sample aggregate limit");
    };
    assert!(matches!(err, MkvError::Limit(_)), "got {err:?}");
}
