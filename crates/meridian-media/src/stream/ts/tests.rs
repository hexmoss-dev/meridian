use super::*;

pub(crate) const VIDEO_PID: u16 = 0x100;
pub(crate) const AUDIO_PID: u16 = 0x101;
const PMT_PID: u16 = 0x1000;

/// Packets one PSI section or PES fills, with continuity counters.
fn packets(pid: u16, data: &[u8], counter: &mut u8) -> Vec<u8> {
    let mut out = Vec::new();
    for (index, chunk) in data.chunks(PACKET_BYTES - 4).enumerate() {
        let start = if index == 0 { 0x40 } else { 0 };
        let mut packet = vec![SYNC, start | (pid >> 8) as u8, pid as u8];
        let stuffing = PACKET_BYTES - 4 - chunk.len();
        if stuffing == 0 {
            packet.push(0x10 | *counter);
        } else {
            packet.push(0x30 | *counter);
            packet.push((stuffing - 1) as u8);
            if stuffing > 1 {
                packet.push(0);
                packet.resize(packet.len() + stuffing - 2, 0xff);
            }
        }
        packet.extend_from_slice(chunk);
        *counter = (*counter + 1) & 0x0f;
        out.extend_from_slice(&packet);
    }
    out
}

fn section(table_id: u8, body: &[u8]) -> Vec<u8> {
    let length = body.len() + 5 + 4;
    let mut section = vec![
        0,
        table_id,
        0xb0 | (length >> 8) as u8,
        length as u8,
        0,
        1,
        0xc1,
        0,
        0,
    ];
    section.extend_from_slice(body);
    section.extend_from_slice(&[0; 4]);
    section
}

fn timestamp(prefix: u8, ticks: u64) -> [u8; 5] {
    let ticks = ticks % PTS_WRAP;
    [
        (prefix << 4) | (((ticks >> 30) as u8 & 0x07) << 1) | 1,
        (ticks >> 22) as u8,
        (((ticks >> 15) as u8) << 1) | 1,
        (ticks >> 7) as u8,
        ((ticks as u8) << 1) | 1,
    ]
}

fn pes(stream_id: u8, pts: u64, dts: Option<u64>, payload: &[u8]) -> Vec<u8> {
    let mut header = match dts {
        Some(dts) => [
            &[0x80, 0xc0, 10][..],
            &timestamp(3, pts),
            &timestamp(1, dts),
        ]
        .concat(),
        None => [&[0x80, 0x80, 5][..], &timestamp(2, pts)].concat(),
    };
    header.extend_from_slice(payload);
    [&[0, 0, 1, stream_id, 0, 0][..], &header].concat()
}

pub(crate) fn adts(payload: &[u8]) -> Vec<u8> {
    let len = 7 + payload.len();
    // AAC-LC, 44.1 kHz, mono.
    let header = [
        0xff,
        0xf1,
        0x50,
        0x40 | (len >> 11) as u8,
        (len >> 3) as u8,
        ((len as u8 & 0x07) << 5) | 0x1f,
        0xfc,
    ];
    [&header[..], payload].concat()
}

pub(crate) const IDR_UNIT: [u8; 12] = [0, 0, 0, 1, 0x67, 0x42, 0, 0, 0, 0, 1, 0x65];
pub(crate) const P_UNIT: [u8; 5] = [0, 0, 0, 1, 0x41];

/// A segment with an H.264 stream (IDR then P picture) and an ADTS AAC
/// stream of two frames, timed from `pts`.
pub(crate) fn segment(pts: u64) -> Vec<u8> {
    let mut counters = [0u8; 4];
    let pat = section(0x00, &[0, 1, 0xe0 | (PMT_PID >> 8) as u8, PMT_PID as u8]);
    let mut pmt_body = vec![0xe1, 0x00, 0xf0, 0x00];
    pmt_body.extend_from_slice(&[0x1b, 0xe1, 0x00, 0xf0, 0x00]);
    let language = [0x0a, 4, b'e', b'n', b'g', 0];
    pmt_body.extend_from_slice(&[0x0f, 0xe1, 0x01, 0xf0, language.len() as u8]);
    pmt_body.extend_from_slice(&language);
    let pmt = section(0x02, &pmt_body);
    let audio = [
        adts(&[0x01, 0x40, 0x20, 0x07]),
        adts(&[0x01, 0x40, 0x20, 0x07]),
    ]
    .concat();
    [
        vec![0x00; 5],
        packets(PAT_PID, &pat, &mut counters[0]),
        packets(PMT_PID, &pmt, &mut counters[1]),
        packets(
            VIDEO_PID,
            &pes(0xe0, pts + 3000, Some(pts), &IDR_UNIT),
            &mut counters[2],
        ),
        packets(AUDIO_PID, &pes(0xc0, pts, None, &audio), &mut counters[3]),
        packets(
            VIDEO_PID,
            &pes(0xe0, pts + 6000, Some(pts + 3000), &P_UNIT),
            &mut counters[2],
        ),
    ]
    .concat()
}

#[test]
fn h264_and_adts_streams_demux_into_timed_access_units() {
    let streams = demux(&segment(900_000)).expect("demuxes");
    assert_eq!(streams.len(), 2);
    let video = &streams[0];
    assert_eq!((video.pid, video.kind), (VIDEO_PID, StreamKind::H264));
    let times: Vec<_> = video
        .units
        .iter()
        .map(|unit| (unit.pts, unit.dts, unit.keyframe))
        .collect();
    let up = PTS_WRAP;
    assert_eq!(
        times,
        [
            (up + 903_000, up + 900_000, true),
            (up + 906_000, up + 903_000, false)
        ]
    );
    assert_eq!(video.units[0].data, IDR_UNIT);

    let audio = &streams[1];
    assert_eq!(audio.kind, StreamKind::Aac);
    assert_eq!(audio.language.as_deref(), Some("eng"));
    let track = audio.audio.as_ref().expect("audio setup");
    assert_eq!(
        (track.codec.clone(), track.sample_rate, track.channels),
        (
            AudioCodec::Aac {
                config: vec![0x12, 0x08]
            },
            44_100,
            1
        )
    );
    let pts: Vec<_> = audio.units.iter().map(|unit| unit.pts).collect();
    assert_eq!(pts, [up + 900_000, up + 900_000 + 1024 * 90_000 / 44_100]);
    assert_eq!(audio.units[0].data, [0x01, 0x40, 0x20, 0x07]);
}

#[test]
fn timestamps_unwrap_across_the_33_bit_range() {
    let near_wrap = PTS_WRAP - 1500;
    let streams =
        demux(&[segment(near_wrap), segment(near_wrap + 4500)].concat()).expect("demuxes");
    let pts: Vec<_> = streams[0].units.iter().map(|unit| unit.pts).collect();
    assert_eq!(
        pts,
        [
            near_wrap + 3000,
            near_wrap + 6000,
            near_wrap + 7500,
            near_wrap + 10_500
        ]
    );
}

#[test]
fn garbage_without_a_program_is_rejected() {
    assert!(matches!(demux(&[0u8; 1000]), Err(TsError::NoSync)));
    let mut counter = 0;
    let lone = packets(VIDEO_PID, &[0, 0, 1, 0xe0, 0, 0, 0x80, 0, 0], &mut counter);
    assert!(matches!(demux(&lone), Err(TsError::NoProgram)));
}

#[test]
fn mp3_and_opus_frames_carry_their_own_timing() {
    let mut mp3 = vec![0xff, 0xfb, 0x90, 0xc0];
    mp3.resize(417, 0);
    let frame = mp3_frame(&mp3).expect("an MP3 frame");
    assert_eq!(
        (
            frame.sample_rate,
            frame.channels,
            frame.samples,
            frame.consumed
        ),
        (44_100, 1, 1152, 417)
    );
    assert!(mp3_frame(&mp3[..100]).is_none());

    // Control header with a 3-byte access unit holding one 20 ms CELT frame.
    let opus = [0x7f, 0xe0, 3, 0xf8, 0xaa, 0xbb];
    let frame = opus_frame(&opus).expect("parses").expect("an Opus frame");
    assert_eq!(
        (frame.payload, frame.samples, frame.consumed),
        (&opus[3..], 960, 6)
    );
    assert!(matches!(
        opus_frame(&[0x12, 0x34, 0]),
        Err(TsError::Malformed(_))
    ));
}

#[test]
fn short_pmt_section_is_rejected_without_panicking() {
    let mut pat_cc = 0;
    let mut map_cc = 0;
    let pat_bytes = section(0x00, &[0, 1, 0xe0 | (PMT_PID >> 8) as u8, PMT_PID as u8]);
    let pat = packets(PAT_PID, &pat_bytes, &mut pat_cc);
    // Pointer field 0, table_id 0x02 (PMT), section_length 9..=12 leaves
    // 8..=11 bytes after stripping the 4-byte CRC, shorter than the 12-byte
    // PMT header.
    for section_length in 9u16..=12 {
        let mut pmt_payload = vec![
            0x00,
            0x02,
            0xb0 | ((section_length >> 8) as u8),
            section_length as u8,
        ];
        pmt_payload.resize(1 + 3 + usize::from(section_length), 0);
        let pmt = packets(PMT_PID, &pmt_payload, &mut map_cc);
        let mut input = pat.clone();
        input.extend_from_slice(&pmt);
        assert!(
            matches!(demux(&input), Err(TsError::Malformed(_))),
            "section_length={section_length}"
        );
    }
}

#[test]
fn repeated_backward_pts_steps_do_not_underflow() {
    let mut demuxer = Demuxer::default();
    let step = (PTS_WRAP / 2) - 10;
    let mut pts = 100u64;
    for _ in 0..8 {
        let unwrapped = demuxer.unwrap_pts(pts);
        assert!(unwrapped < u64::MAX / 2, "unwrapped={unwrapped}");
        pts = pts.wrapping_sub(step) & (PTS_WRAP - 1);
    }
}

#[test]
fn truncated_opus_length_run_is_rejected() {
    assert!(matches!(
        opus_frame(&[0x7f, 0xe0]),
        Err(TsError::Malformed(_))
    ));
    assert!(matches!(
        opus_frame(&[0x7f, 0xe0, 0xff, 0xff]),
        Err(TsError::Malformed(_))
    ));
}

#[test]
fn parse_pes_rejects_header_shorter_than_timestamp_fields() {
    // PTS-only flag (0b10) with PES_header_data_length = 0 must fail instead of reading payload.
    let mut pts_only = vec![0, 0, 1, 0xe0, 0, 0, 0x80, 0x80, 0];
    pts_only.extend_from_slice(&[0x21, 0x00, 0x01, 0x00, 0x01, 0xaa]);
    assert!(matches!(parse_pes(&pts_only), Err(TsError::Malformed(_))));

    // PTS+DTS flag (0b11) with PES_header_data_length = 5 must fail (< 10 required).
    let mut both_stamps = vec![0, 0, 1, 0xe0, 0, 0, 0x80, 0xc0, 5];
    both_stamps.extend_from_slice(&[0x31, 0x00, 0x01, 0x00, 0x01, 0x11, 0, 1, 0, 1]);
    assert!(matches!(
        parse_pes(&both_stamps),
        Err(TsError::Malformed(_))
    ));
}

#[test]
fn adts_channel_config_seven_maps_to_eight_channels() {
    // 7-byte ADTS header: AAC-LC, 48 kHz (idx 3), channel_configuration = 7 (7.1 = 8 ch), frame_len = 11.
    let frame_len = 11usize;
    let bytes = [
        0xff,
        0xf1,
        (1 << 6) | (3 << 2) | 1,
        (3 << 6) | ((frame_len >> 11) as u8 & 0x03),
        (frame_len >> 3) as u8,
        ((frame_len as u8 & 0x07) << 5) | 0x1f,
        0xfc,
        0x01,
        0x40,
        0x20,
        0x07,
    ];
    let frame = adts_frame(&bytes)
        .expect("valid ADTS")
        .expect("frame present");
    assert_eq!(frame.channels, 8);
    assert_eq!(frame.sample_rate, 48_000);
}
