use std::io::Cursor;

use meridian_media::mp4::Mp4Index;

use super::*;

fn boxes(bytes: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut found = Vec::new();
    let mut at = 0;
    while at + 8 <= bytes.len() {
        let size = u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
        let kind = bytes[at + 4..at + 8].try_into().unwrap();
        found.push((kind, &bytes[at + 8..at + size]));
        at += size;
    }
    assert_eq!(at, bytes.len(), "the boxes fill the file exactly");
    found
}

fn child(bytes: &[u8], kind: [u8; 4]) -> Option<&[u8]> {
    boxes(bytes)
        .into_iter()
        .find(|(found, _)| *found == kind)
        .map(|(_, body)| body)
}

fn kinds(bytes: &[u8]) -> Vec<String> {
    boxes(bytes)
        .iter()
        .map(|(kind, _)| String::from_utf8_lossy(kind).into_owned())
        .collect()
}

fn video() -> Video {
    Video {
        codec: VideoCodec::H264,
        width: 320,
        height: 240,
        config: vec![1, 66, 0, 30, 0xff, 0xe1, 0, 1, 0x67, 1, 0, 1, 0x68],
    }
}

fn picture(byte: u8) -> Vec<u8> {
    vec![0, 0, 0, 2, 0x65, byte]
}

fn at_ms(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

#[test]
fn nothing_is_written_before_the_video_is_described() {
    let mut mp4 = Mp4::new(Vec::new(), None);
    mp4.add_video(at_ms(0), picture(1), true).unwrap();
    mp4.add_video(at_ms(3000), picture(2), true).unwrap();
    assert_eq!(mp4.out, b"");
}

#[test]
fn each_key_picture_starts_a_fragment() {
    let mut mp4 = Mp4::new(Vec::new(), None);
    mp4.describe_video(video());
    mp4.add_video(at_ms(0), picture(1), true).unwrap();
    mp4.add_video(at_ms(16), picture(2), false).unwrap();
    mp4.add_video(at_ms(500), picture(3), true).unwrap();
    let file = mp4.finish(at_ms(600)).unwrap();
    assert_eq!(
        kinds(&file),
        ["ftyp", "moov", "moof", "mdat", "moof", "mdat"]
    );
}

#[test]
fn a_picture_lasts_until_the_next_and_the_last_until_the_end() {
    let mut mp4 = Mp4::new(Vec::new(), None);
    mp4.describe_video(video());
    mp4.add_video(at_ms(10), picture(1), true).unwrap();
    mp4.add_video(at_ms(110), picture(2), false).unwrap();
    let file = mp4.finish(at_ms(1010)).unwrap();
    let found = boxes(&file);
    let moof = boxes(found[2].1);
    let traf = boxes(moof[1].1);
    let tfdt = traf[1].1;
    assert_eq!(u64::from_be_bytes(tfdt[4..12].try_into().unwrap()), 900);
    let trun = traf[2].1;
    let duration = |index: usize| {
        let at = 12 + index * 12;
        u32::from_be_bytes(trun[at..at + 4].try_into().unwrap())
    };
    assert_eq!((duration(0), duration(1)), (9000, 81000));
}

#[test]
fn data_offsets_point_at_each_tracks_samples() {
    let mut mp4 = Mp4::new(
        Vec::new(),
        Some(Audio {
            channels: 2,
            pre_skip: 312,
        }),
    );
    mp4.describe_video(video());
    mp4.add_video(at_ms(0), picture(7), true).unwrap();
    mp4.add_audio(at_ms(0), vec![0xa1, 0xa2, 0xa3], 960)
        .unwrap();
    let file = mp4.finish(at_ms(20)).unwrap();
    let header_length: usize = boxes(&file)[..2]
        .iter()
        .map(|(_, body)| body.len() + 8)
        .sum();
    let fragment = &file[header_length..];
    let moof = boxes(fragment)[0].1;
    let offset = |traf: usize| {
        let traf = boxes(boxes(moof)[traf].1);
        let trun = traf[2].1;
        u32::from_be_bytes(trun[8..12].try_into().unwrap()) as usize
    };
    assert_eq!(fragment[offset(1)..offset(1) + 6], picture(7));
    assert_eq!(fragment[offset(2)..offset(2) + 3], [0xa1, 0xa2, 0xa3]);
}

#[test]
fn a_still_screen_still_gets_its_sound_written() {
    let mut mp4 = Mp4::new(
        Vec::new(),
        Some(Audio {
            channels: 2,
            pre_skip: 312,
        }),
    );
    mp4.describe_video(video());
    mp4.add_video(at_ms(0), picture(1), true).unwrap();
    for packet in 0..101 {
        mp4.add_audio(at_ms(packet * 20), vec![0], 960).unwrap();
    }
    assert_eq!(kinds(&mp4.out), ["ftyp", "moov", "moof", "mdat"]);
}

#[test]
fn duplicate_and_reversed_video_timestamps_stay_monotonic() {
    let mut mp4 = Mp4::new(Vec::new(), None);
    mp4.describe_video(video());
    mp4.add_video(at_ms(100), picture(1), true).unwrap();
    mp4.add_video(at_ms(100), picture(2), true).unwrap();
    mp4.add_video(at_ms(90), picture(3), true).unwrap();
    mp4.add_video(at_ms(150), picture(4), false).unwrap();
    let file = mp4.finish(at_ms(200)).unwrap();

    let mut fragments = Vec::new();
    for (kind, body) in boxes(&file) {
        if &kind != b"moof" {
            continue;
        }
        let traf = child(body, *b"traf").expect("traf box");
        let tfdt = child(traf, *b"tfdt").expect("tfdt box");
        let start = u64::from_be_bytes(tfdt[4..12].try_into().unwrap());
        let trun = child(traf, *b"trun").expect("trun box");
        let count = u32::from_be_bytes(trun[4..8].try_into().unwrap()) as usize;
        let durations: Vec<u32> = (0..count)
            .map(|i| {
                let at = 12 + i * 12;
                u32::from_be_bytes(trun[at..at + 4].try_into().unwrap())
            })
            .collect();
        fragments.push((start, durations));
    }

    assert_eq!(fragments.len(), 3);
    let mut prev_end = None;
    for &(start, ref durations) in &fragments {
        if let Some(end) = prev_end {
            assert!(
                start >= end,
                "fragment tfdt {start} went backward below previous fragment end {end}"
            );
        }
        let span: u64 = durations.iter().map(|&d| u64::from(d)).sum();
        prev_end = Some(start + span);
    }
    assert_eq!(fragments[0], (9000, vec![1]));
    assert_eq!(fragments[1], (9001, vec![1]));
    assert_eq!(fragments[2], (9002, vec![4498, 4500]));
}

#[test]
fn audio_suspension_gap_advances_presentation_timestamp() {
    let mut mp4 = Mp4::new(
        Vec::new(),
        Some(Audio {
            channels: 2,
            pre_skip: 312,
        }),
    );
    mp4.describe_video(video());
    mp4.add_video(at_ms(0), picture(1), true).unwrap();
    mp4.add_audio(at_ms(0), vec![0xaa, 0xbb], 960).unwrap();
    mp4.add_audio(at_ms(2000), vec![0xcc, 0xdd], 960).unwrap();
    mp4.add_video(at_ms(2500), picture(2), false).unwrap();
    let file = mp4.finish(at_ms(2600)).unwrap();

    let index = Mp4Index::parse(&mut Cursor::new(&file)).expect("valid mp4");
    assert_eq!(index.audio.len(), 1);
    assert_eq!(index.audio[0].samples.len(), 2);
    assert!(
        index.audio[0].samples[1].pts >= Duration::from_millis(2000),
        "second audio burst pts {:?} shifted across 2s suspension gap",
        index.audio[0].samples[1].pts
    );
}

#[test]
fn finish_populates_mvhd_and_mehd_duration() {
    let mut mp4 = Mp4::new(Vec::new(), None);
    mp4.describe_video(video());
    mp4.add_video(at_ms(0), picture(1), true).unwrap();
    mp4.add_video(at_ms(500), picture(2), false).unwrap();
    let file = mp4.finish(at_ms(1000)).unwrap();

    let moov = child(&file, *b"moov").expect("moov box");
    let movie_header = child(moov, *b"mvhd").expect("mvhd box");
    let movie_duration = u32::from_be_bytes(movie_header[16..20].try_into().unwrap());
    assert_eq!(
        movie_duration, 1000,
        "mvhd duration must reflect recording length"
    );

    let mvex = child(moov, *b"mvex").expect("mvex box");
    let extends_header = child(mvex, *b"mehd").expect("mehd box in mvex");
    let fragment_duration = if extends_header[0] == 1 {
        u64::from_be_bytes(extends_header[4..12].try_into().unwrap())
    } else {
        u64::from(u32::from_be_bytes(extends_header[4..8].try_into().unwrap()))
    };
    assert_eq!(
        fragment_duration, 1000,
        "mehd duration must reflect recording length"
    );
}

#[test]
fn pre_video_audio_packets_are_bounded_when_video_never_arrives() {
    let mut mp4 = Mp4::new(
        Vec::new(),
        Some(Audio {
            channels: 2,
            pre_skip: 312,
        }),
    );
    for packet in 0_u64..1_000 {
        mp4.add_audio(at_ms(packet * 20), vec![0xaa, 0xbb], 960)
            .unwrap();
    }
    // Insert a gap so pending_audio_runs is also exercised before video starts.
    for packet in 0_u64..1_000 {
        mp4.add_audio(at_ms(25_000 + packet * 20), vec![0xcc, 0xdd], 960)
            .unwrap();
    }
    let buffered: usize = mp4
        .pending_audio_runs
        .iter()
        .map(|run| run.samples.len())
        .sum::<usize>()
        + mp4.audio_run.samples.len();
    assert!(
        buffered <= 500,
        "pre-video audio queue grew unboundedly to {buffered} packets"
    );

    mp4.describe_video(video());
    mp4.add_video(at_ms(45_000), picture(1), true).unwrap();
    let file = mp4.finish(at_ms(45_500)).unwrap();
    let index = Mp4Index::parse(&mut Cursor::new(&file)).expect("valid mp4");
    assert_eq!(index.audio.len(), 1);
    assert_eq!(index.audio[0].samples.len(), buffered);
}
