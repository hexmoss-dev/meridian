use std::fmt::Write;

use super::*;
use crate::{
    mp4::{
        AudioCodec,
        tests::{build_fragmented_mp4, split_at_moof},
    },
    stream::{
        loopback::{Loopback, Reply},
        ts::tests::{IDR_UNIT, P_UNIT, segment as ts_segment},
    },
};

const BASE: &str = "https://media.example/show/master.m3u8";

fn media(text: &str) -> MediaPlaylist {
    match parse_playlist(text, BASE).expect("parses") {
        Playlist::Media(media) => media,
        Playlist::Master(_) => panic!("a media playlist expected"),
    }
}

#[test]
fn master_playlists_list_variants_and_renditions_with_resolved_addresses() {
    let text = "\u{feff}#EXTM3U\n\
        #EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"aud\",NAME=\"English, stereo\",LANGUAGE=\"en\",DEFAULT=YES,AUTOSELECT=YES,URI=\"audio/en.m3u8\"\n\
        #EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID=\"subs\",NAME=\"Deutsch\",LANGUAGE=\"de\",URI=\"https://cdn.example/de.m3u8\"\n\
        #EXT-X-STREAM-INF:BANDWIDTH=1280000,AVERAGE-BANDWIDTH=1000000,RESOLUTION=640x360,CODECS=\"avc1.4d401e,mp4a.40.2\",FRAME-RATE=29.970,AUDIO=\"aud\",SUBTITLES=\"subs\",NAME=\"360p\"\n\
        low/index.m3u8\n\
        \n\
        #EXT-X-STREAM-INF:BANDWIDTH=5000000,RESOLUTION=1920x1080\n\
        /abs/high.m3u8\n";
    let Playlist::Master(master) = parse_playlist(text, BASE).expect("parses") else {
        panic!("a master playlist expected");
    };
    assert_eq!(master.variants.len(), 2);
    let low = &master.variants[0];
    assert_eq!(low.uri, "https://media.example/show/low/index.m3u8");
    assert_eq!(
        (low.bandwidth, low.average_bandwidth),
        (1_280_000, Some(1_000_000))
    );
    assert_eq!(low.resolution, Some((640, 360)));
    assert_eq!(low.codecs.as_deref(), Some("avc1.4d401e,mp4a.40.2"));
    assert_eq!(low.name.as_deref(), Some("360p"));
    assert_eq!(low.audio.as_deref(), Some("aud"));
    assert_eq!(
        master.variants[1].uri,
        "https://media.example/abs/high.m3u8"
    );

    let audio = &master.renditions[0];
    assert_eq!(audio.kind, RenditionKind::Audio);
    assert_eq!(audio.name, "English, stereo");
    assert_eq!(audio.language.as_deref(), Some("en"));
    assert!(audio.default && audio.autoselect);
    assert_eq!(
        audio.uri.as_deref(),
        Some("https://media.example/show/audio/en.m3u8")
    );
    assert_eq!(master.renditions[1].kind, RenditionKind::Subtitles);
    assert_eq!(
        master.renditions[1].uri.as_deref(),
        Some("https://cdn.example/de.m3u8")
    );
}

#[test]
fn media_playlists_place_segments_with_maps_and_byte_ranges() {
    let playlist = media(
        "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:4\n#EXT-X-MEDIA-SEQUENCE:10\n\
         #EXT-X-MAP:URI=\"init.mp4\",BYTERANGE=\"720@0\"\n\
         #EXTINF:4.000,\n#EXT-X-BYTERANGE:1000@720\nmedia.mp4\n\
         #EXTINF:3.5,title\n#EXT-X-BYTERANGE:2000\nmedia.mp4\n\
         #EXT-X-DISCONTINUITY\n#EXT-X-KEY:METHOD=NONE\n#EXTINF:2,\nnext.ts\n#EXT-X-ENDLIST\n",
    );
    assert!(playlist.ended);
    assert_eq!(playlist.target_duration, Duration::from_secs(4));
    let summary: Vec<_> = playlist
        .segments
        .iter()
        .map(|segment| {
            (
                segment.sequence,
                segment.start,
                segment.range,
                segment.discontinuity,
            )
        })
        .collect();
    let range = |offset, length| Some(ByteRange { offset, length });
    assert_eq!(
        summary,
        [
            (10, Duration::ZERO, range(720, 1000), false),
            (11, Duration::from_secs(4), range(1720, 2000), false),
            (12, Duration::from_millis(7500), None, true),
        ]
    );
    let init = playlist.segments[0].init.as_ref().expect("a map");
    assert_eq!(init.uri, "https://media.example/show/init.mp4");
    assert_eq!(init.range, range(0, 720));
    assert_eq!(playlist.duration(), Duration::from_millis(9500));
    assert_eq!(playlist.segment_at(Duration::from_secs(5)), Some(1));
    assert_eq!(playlist.segment_at(Duration::from_secs(100)), Some(2));
}

#[test]
fn encrypted_and_malformed_playlists_are_rejected() {
    let parse = |text: &str| parse_playlist(text, BASE);
    assert!(matches!(
        parse("#EXTINF:4,\na.ts\n"),
        Err(HlsError::NotPlaylist)
    ));
    assert!(matches!(
        parse("#EXTM3U\n#EXT-X-KEY:METHOD=AES-128,URI=\"key\"\n#EXTINF:4,\na.ts\n"),
        Err(HlsError::Encrypted { method }) if method == "AES-128"
    ));
    assert!(matches!(
        parse(
            "#EXTM3U\n#EXT-X-SESSION-KEY:METHOD=SAMPLE-AES,URI=\"k\"\n#EXT-X-STREAM-INF:BANDWIDTH=1\nv.m3u8\n"
        ),
        Err(HlsError::Encrypted { .. })
    ));
    assert!(matches!(
        parse("#EXTM3U\n#EXTINF:soon,\na.ts\n"),
        Err(HlsError::Malformed { line: 2, .. })
    ));
    assert!(matches!(
        parse("#EXTM3U\n#EXTINF:4,\n#EXT-X-BYTERANGE:100\na.ts\n"),
        Err(HlsError::Malformed { line: 4, .. })
    ));
    assert!(matches!(
        parse("#EXTM3U\na.ts\n"),
        Err(HlsError::Malformed { line: 2, .. })
    ));
    assert!(matches!(
        parse("#EXTM3U\n#EXT-X-STREAM-INF:RESOLUTION=1x1\nv.m3u8\n"),
        Err(HlsError::Malformed { .. })
    ));
    assert!(matches!(
        parse("#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1,CODECS=\"avc1\nv.m3u8\n"),
        Err(HlsError::Malformed { .. })
    ));
}

fn ts_media_playlist(prefix: &str) -> String {
    let mut text = String::from("#EXTM3U\n#EXT-X-TARGETDURATION:4\n");
    for index in 0..3 {
        writeln!(text, "#EXTINF:4,\n{prefix}seg{index}.ts").expect("writes to a String");
    }
    text + "#EXT-X-ENDLIST\n"
}

fn ts_server() -> Loopback {
    Loopback::serve(|seen| {
        let text = |text: String| Reply::Bytes {
            body: text.into_bytes().into(),
            ranges: false,
        };
        match seen.path.as_str() {
            "/master.m3u8" => text(
                "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=800000\nlow/index.m3u8\n\
                 #EXT-X-STREAM-INF:BANDWIDTH=3000000\nhigh/index.m3u8\n"
                    .to_owned(),
            ),
            "/low/index.m3u8" => text(ts_media_playlist("")),
            "/high/index.m3u8" => text(ts_media_playlist("/high/")),
            "/live.m3u8" => text("#EXTM3U\n#EXTINF:4,\nseg0.ts\n".to_owned()),
            "/locked.m3u8" => text("#EXTM3U\n#EXT-X-KEY:METHOD=AES-128,URI=\"k\"\n".to_owned()),
            path => {
                let index: u64 = path
                    .trim_end_matches(".ts")
                    .rsplit("seg")
                    .next()
                    .and_then(|index| index.parse().ok())
                    .unwrap_or(0);
                Reply::Bytes {
                    body: ts_segment(index * 4 * PTS_HZ).into(),
                    ranges: false,
                }
            }
        }
    })
}

#[test]
fn ts_segments_demux_onto_the_timeline_and_survive_seeks_and_switches() {
    let server = ts_server();
    let mut stream = HlsStream::open(StreamSource::new(server.url("/master.m3u8"))).expect("opens");
    assert_eq!(stream.variants().len(), 2);
    assert_eq!(stream.variant(), 0);
    assert_eq!(stream.duration(), Duration::from_secs(12));

    let first = stream.next_segment().expect("fetches").expect("a segment");
    assert_eq!((first.sequence, first.start), (0, Duration::ZERO));
    let demuxed = first.demux().expect("demuxes");
    let video = demuxed.video.expect("video");
    assert_eq!(video.codec, VideoCodec::H264);
    let frame = ticks_to_duration(3000);
    let timing: Vec<_> = video
        .packets
        .iter()
        .map(|packet| (packet.pts, packet.dts, packet.keyframe))
        .collect();
    assert_eq!(
        timing,
        [(frame, Duration::ZERO, true), (frame * 2, frame, false)]
    );
    assert_eq!(video.packets[0].data, IDR_UNIT);
    assert_eq!(video.packets[1].data, P_UNIT);
    let audio = demuxed.audio.expect("audio");
    assert_eq!(
        audio.track.codec,
        AudioCodec::Aac {
            config: vec![0x12, 0x08]
        }
    );
    assert_eq!(audio.track.language.as_deref(), Some("eng"));
    assert_eq!(audio.packets.len(), 2);

    assert_eq!(stream.seek(Duration::from_secs(5)), Duration::from_secs(4));
    let second = stream.next_segment().expect("fetches").expect("a segment");
    assert_eq!(second.sequence, 1);
    let video = second.demux().expect("demuxes").video.expect("video");
    assert_eq!(video.packets[0].dts, Duration::from_secs(4));

    assert_eq!(
        stream.select_variant(1).expect("switches"),
        Duration::from_secs(8)
    );
    assert_eq!(stream.variant(), 1);
    let third = stream.next_segment().expect("fetches").expect("a segment");
    assert_eq!(third.start, Duration::from_secs(8));
    assert!(stream.next_segment().expect("fetches").is_none());
    assert!(
        server
            .seen()
            .iter()
            .any(|seen| seen.path == "/high/seg2.ts")
    );
    assert!(matches!(
        stream.select_variant(2),
        Err(HlsError::NoVariant(2))
    ));
}

#[test]
fn live_and_encrypted_streams_fail_to_open() {
    let server = ts_server();
    assert!(matches!(
        HlsStream::open(StreamSource::new(server.url("/live.m3u8"))),
        Err(HlsError::Live)
    ));
    assert!(matches!(
        HlsStream::open(StreamSource::new(server.url("/locked.m3u8"))),
        Err(HlsError::Encrypted { .. })
    ));
}

#[test]
fn fragmented_mp4_segments_demux_against_their_byte_ranged_init() {
    let v_sample = [0, 0, 0, 3, 0x26, 0x01, 0xaf];
    let a_sample = [0xf8, 0xff, 0xfe];
    let file = build_fragmented_mp4(&v_sample, &a_sample);
    let (init, segment) = split_at_moof(&file);
    let playlist = format!(
        "#EXTM3U\n#EXT-X-TARGETDURATION:1\n#EXT-X-MAP:URI=\"all.mp4\",BYTERANGE=\"{}@0\"\n\
         #EXTINF:0.04,\n#EXT-X-BYTERANGE:{}@{}\nall.mp4\n#EXT-X-ENDLIST\n",
        init.len(),
        segment.len(),
        init.len()
    );
    let body: Arc<[u8]> = file.clone().into();
    let server = Loopback::serve(move |seen| match seen.path.as_str() {
        "/index.m3u8" => Reply::Bytes {
            body: playlist.clone().into_bytes().into(),
            ranges: false,
        },
        _ => Reply::Bytes {
            body: Arc::clone(&body),
            ranges: true,
        },
    });
    let mut stream = HlsStream::open(StreamSource::new(server.url("/index.m3u8"))).expect("opens");
    let fetched = stream.next_segment().expect("fetches").expect("a segment");
    assert_eq!(fetched.bytes, segment);
    let demuxed = fetched.demux().expect("demuxes");
    let video = demuxed.video.expect("video");
    assert_eq!(video.codec, VideoCodec::H265);
    assert!(video.packets[0].keyframe);
    assert!(
        video.packets[0]
            .data
            .ends_with(&[0, 0, 0, 1, 0x26, 0x01, 0xaf])
    );
    let audio = demuxed.audio.expect("audio");
    assert_eq!(audio.track.codec, AudioCodec::Opus);
    assert_eq!(audio.packets[0].data, a_sample);
    assert_eq!(audio.packets[0].pts, Duration::ZERO);
}

#[test]
fn rejects_overflowing_byte_range_and_media_sequence() {
    let range_overflow = format!(
        "#EXTM3U\n#EXT-X-TARGETDURATION:1\n#EXTINF:1.0,\n#EXT-X-BYTERANGE:10@{}\nseg.ts\n#EXT-X-ENDLIST\n",
        u64::MAX - 5
    );
    assert!(matches!(
        parse_playlist(&range_overflow, BASE),
        Err(HlsError::Malformed { .. })
    ));

    let seq_overflow = format!(
        "#EXTM3U\n#EXT-X-TARGETDURATION:1\n#EXT-X-MEDIA-SEQUENCE:{}\n#EXTINF:1.0,\na.ts\n#EXTINF:1.0,\nb.ts\n#EXT-X-ENDLIST\n",
        u64::MAX
    );
    assert!(matches!(
        parse_playlist(&seq_overflow, BASE),
        Err(HlsError::Malformed { .. })
    ));
}

#[test]
fn session_key_between_stream_inf_and_uri_and_non_http_uris_are_rejected() {
    let interleaved = "#EXTM3U\n\
        #EXT-X-STREAM-INF:BANDWIDTH=1000000\n\
        #EXT-X-SESSION-KEY:METHOD=AES-128,URI=\"https://media.example/key\"\n\
        low.m3u8\n";
    assert!(matches!(
        parse_playlist(interleaved, BASE),
        Err(HlsError::Encrypted { method }) if method == "AES-128"
    ));

    let file_segment =
        "#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4.0,\nfile:///etc/passwd\n#EXT-X-ENDLIST\n";
    assert!(matches!(
        parse_playlist(file_segment, BASE),
        Err(HlsError::Url { .. })
    ));

    let file_variant = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1000000\nfile:///etc/passwd\n";
    assert!(matches!(
        parse_playlist(file_variant, BASE),
        Err(HlsError::Url { .. })
    ));

    let relative_on_file_base =
        "#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4.0,\nseg.ts\n#EXT-X-ENDLIST\n";
    assert!(matches!(
        parse_playlist(relative_on_file_base, "file:///tmp/master.m3u8"),
        Err(HlsError::Url { .. })
    ));
}

#[test]
fn select_variant_rejects_live_playlist() {
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
    };

    let master = b"\
#EXTM3U\n\
#EXT-X-VERSION:3\n\
#EXT-X-STREAM-INF:BANDWIDTH=1000000\n\
vod.m3u8\n\
#EXT-X-STREAM-INF:BANDWIDTH=2000000\n\
live.m3u8\n";
    let vod = b"\
#EXTM3U\n\
#EXT-X-TARGETDURATION:2\n\
#EXTINF:2.0,\n\
seg0.ts\n\
#EXT-X-ENDLIST\n";
    let live = b"\
#EXTM3U\n\
#EXT-X-TARGETDURATION:2\n\
#EXTINF:2.0,\n\
seg0.ts\n";

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().expect("addr");
    let server = std::thread::spawn(move || {
        for stream in listener.incoming().flatten().take(3) {
            let mut reader = BufReader::new(&stream);
            let mut request_line = String::new();
            let _ = reader.read_line(&mut request_line);
            let path = request_line.split_whitespace().nth(1).unwrap_or("/");
            let body: &[u8] = match path {
                "/master.m3u8" => master,
                "/vod.m3u8" => vod,
                "/live.m3u8" => live,
                _ => b"",
            };
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let mut writer = &stream;
            let _ = writer.write_all(resp.as_bytes());
            let _ = writer.write_all(body);
        }
    });

    let mut hls =
        HlsStream::open(StreamSource::new(format!("http://{addr}/master.m3u8"))).expect("open");
    let err = hls
        .select_variant(1)
        .expect_err("switching to live playlist without EXT-X-ENDLIST must fail");
    server.join().expect("server");
    assert!(matches!(err, HlsError::Live), "got {err:?}");
}

fn multi_segment_playlist(prefix: &str, count: usize) -> String {
    let mut text = String::from("#EXTM3U\n#EXT-X-TARGETDURATION:4\n");
    for index in 0..count {
        writeln!(text, "#EXTINF:4,\n{prefix}seg{index}.ts").expect("writes to a String");
    }
    text + "#EXT-X-ENDLIST\n"
}

fn wait_until(timeout: Duration, mut condition: impl FnMut() -> bool) -> bool {
    let deadline = std::time::Instant::now() + timeout;
    while std::time::Instant::now() < deadline {
        if condition() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    condition()
}

#[test]
fn prefetches_upcoming_segments_ahead_of_consumption() {
    let server = Loopback::serve(|seen| {
        let text = |text: String| Reply::Bytes {
            body: text.into_bytes().into(),
            ranges: false,
        };
        match seen.path.as_str() {
            "/index.m3u8" => text(multi_segment_playlist("", 6)),
            path => {
                let index: u64 = path
                    .trim_end_matches(".ts")
                    .rsplit("seg")
                    .next()
                    .and_then(|value| value.parse().ok())
                    .unwrap_or(0);
                Reply::Bytes {
                    body: ts_segment(index * 4 * PTS_HZ).into(),
                    ranges: false,
                }
            }
        }
    });
    let mut stream = HlsStream::open(StreamSource::new(server.url("/index.m3u8"))).expect("opens");
    assert!(!stream.is_next_ready());
    let first = stream.next_segment().expect("seg0 ok").expect("seg0");
    assert_eq!(first.sequence, 0);

    // Worker fills the full prefetch window (seg1..=seg3) without fetching seg4 yet.
    assert!(
        wait_until(Duration::from_secs(2), || {
            stream.buffered_until() == Some(Duration::from_secs(16))
        }),
        "background prefetcher must fill PREFETCH_SEGMENTS ahead of consumption, saw {:?}",
        server
            .seen()
            .into_iter()
            .map(|seen| seen.path)
            .collect::<Vec<_>>()
    );
    assert!(stream.is_next_ready());
    let seen_before_consume: Vec<String> = server.seen().into_iter().map(|s| s.path).collect();
    assert_eq!(
        seen_before_consume
            .iter()
            .filter(|p| p.as_str() == "/seg1.ts")
            .count(),
        1
    );
    assert!(
        !seen_before_consume.iter().any(|p| p == "/seg4.ts"),
        "prefetch must stay bounded by PREFETCH_SEGMENTS: {seen_before_consume:?}"
    );

    // Consuming seg1 pops from memory without re-fetching /seg1.ts and opens the window for seg4.
    let second = stream.next_segment().expect("seg1 ok").expect("seg1");
    assert_eq!((second.sequence, second.start), (1, Duration::from_secs(4)));
    assert!(
        wait_until(Duration::from_secs(2), || {
            stream.buffered_until() == Some(Duration::from_secs(20))
        }),
        "consuming seg1 must advance prefetch window to seg4"
    );
    assert_eq!(
        server
            .seen()
            .iter()
            .filter(|seen| seen.path == "/seg1.ts")
            .count(),
        1,
        "prefetched seg1 must not be fetched twice"
    );
}

#[test]
fn prefetch_respects_memory_cap_while_allowing_oversized_next_segment() {
    use super::prefetch::{MAX_PREFETCH_BYTES, PrefetchState};

    let segments: Arc<[Segment]> = (0..4u64)
        .map(|index| Segment {
            uri: format!("https://media.example/seg{index}.ts"),
            range: None,
            sequence: index,
            start: Duration::from_secs(index * 4),
            duration: Duration::from_secs(4),
            discontinuity: false,
            init: None,
        })
        .collect();
    let mut state = PrefetchState::new_for_test(segments, true);

    // Empty queue always schedules the immediate next segment even if large.
    let first_job = state.next_job().expect("schedules seg0 when empty");
    assert_eq!(first_job.index, 0);

    // Once queued bytes reach MAX_PREFETCH_BYTES, no further segments are prefetched.
    state.push_ready_for_test(
        0,
        HlsSegment {
            sequence: 0,
            start: Duration::ZERO,
            duration: Duration::from_secs(4),
            discontinuity: false,
            bytes: vec![0u8; MAX_PREFETCH_BYTES],
            init: None,
        },
    );
    assert!(
        state.next_job().is_none(),
        "prefetch must pause once queued bytes reach MAX_PREFETCH_BYTES"
    );
}

#[test]
fn seek_and_variant_switch_invalidate_stale_prefetched_segments() {
    let server = Loopback::serve(|seen| {
        let text = |text: String| Reply::Bytes {
            body: text.into_bytes().into(),
            ranges: false,
        };
        match seen.path.as_str() {
            "/master.m3u8" => text(
                "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=800000\nlow/index.m3u8\n\
                 #EXT-X-STREAM-INF:BANDWIDTH=3000000\nhigh/index.m3u8\n"
                    .to_owned(),
            ),
            "/low/index.m3u8" => text(multi_segment_playlist("", 6)),
            "/high/index.m3u8" => text(multi_segment_playlist("/high/", 6)),
            path => Reply::Bytes {
                body: path.as_bytes().to_vec().into(),
                ranges: false,
            },
        }
    });
    let mut stream = HlsStream::open(StreamSource::new(server.url("/master.m3u8"))).expect("opens");
    let seg0 = stream.next_segment().expect("seg0 ok").expect("seg0");
    assert_eq!(seg0.bytes, b"/low/seg0.ts");

    assert!(wait_until(Duration::from_secs(2), || {
        stream.buffered_until() == Some(Duration::from_secs(16))
    }));

    // Seek past the prefetched low/seg1..=seg3 window to seg4 (16s).
    assert_eq!(
        stream.seek(Duration::from_secs(16)),
        Duration::from_secs(16)
    );
    assert!(!stream.is_next_ready());
    let seg4 = stream.next_segment().expect("seg4 ok").expect("seg4");
    assert_eq!(seg4.sequence, 4);
    assert_eq!(seg4.bytes, b"/low/seg4.ts");

    // Wait for low/seg5 to prefetch, then switch variant to high.
    assert!(wait_until(Duration::from_secs(2), || stream.is_next_ready()));
    assert_eq!(
        stream.select_variant(1).expect("variant switch"),
        Duration::from_secs(20)
    );
    let high5 = stream.next_segment().expect("high seg5 ok").expect("seg5");
    assert_eq!(high5.sequence, 5);
    assert_eq!(
        high5.bytes, b"/high/seg5.ts",
        "variant switch must discard stale low-variant prefetched segment"
    );
    assert!(stream.next_segment().expect("eof").is_none());
}

#[test]
fn dropping_stream_stops_prefetch_thread_promptly() {
    let server = Loopback::serve(|seen| match seen.path.as_str() {
        "/index.m3u8" => Reply::Bytes {
            body: multi_segment_playlist("", 4).into_bytes().into(),
            ranges: false,
        },
        "/seg0.ts" => Reply::Bytes {
            body: ts_segment(0).into(),
            ranges: false,
        },
        // Transient 503 forces retry backoff so Drop must cancel it promptly.
        _ => Reply::Status(503),
    });
    let mut stream = HlsStream::open(StreamSource::new(server.url("/index.m3u8"))).expect("opens");
    let first = stream.next_segment().expect("seg0 ok").expect("seg0");
    assert_eq!(first.sequence, 0);
    assert!(wait_until(Duration::from_secs(2), || {
        server.seen().iter().any(|seen| seen.path == "/seg1.ts")
    }));

    let shared = Arc::downgrade(&stream.prefetch);
    let started = std::time::Instant::now();
    drop(stream);
    assert!(
        wait_until(Duration::from_secs(2), || shared.upgrade().is_none()),
        "prefetch worker thread did not exit after Drop"
    );
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "Drop took {:?} to cancel retry backoff and stop worker",
        started.elapsed()
    );
}

#[test]
fn prefetch_error_preserves_ready_segments_and_recovers_after_seek() {
    let server = Loopback::serve(|seen| match seen.path.as_str() {
        "/index.m3u8" => Reply::Bytes {
            body: multi_segment_playlist("", 4).into_bytes().into(),
            ranges: false,
        },
        "/seg2.ts" => Reply::Status(404),
        path => Reply::Bytes {
            body: path.as_bytes().to_vec().into(),
            ranges: false,
        },
    });
    let mut stream = HlsStream::open(StreamSource::new(server.url("/index.m3u8"))).expect("opens");
    let seg0 = stream.next_segment().expect("seg0 ok").expect("seg0");
    assert_eq!(seg0.bytes, b"/seg0.ts");

    assert!(wait_until(Duration::from_secs(2), || {
        server.seen().iter().any(|seen| seen.path == "/seg2.ts") && stream.is_next_ready()
    }));

    // Already-prefetched seg1 must still be delivered cleanly before seg2's 404.
    let seg1 = stream.next_segment().expect("seg1 ok").expect("seg1");
    assert_eq!(seg1.bytes, b"/seg1.ts");
    let err = stream
        .next_segment()
        .expect_err("seg2 404 must be returned at seg2");
    assert!(
        matches!(err, HlsError::Http(HttpError::Status { status: 404, .. })),
        "unexpected error: {err:?}"
    );

    // Seeking back to seg0 clears the latched failure and resumes cleanly.
    assert_eq!(stream.seek(Duration::ZERO), Duration::ZERO);
    let replayed = stream.next_segment().expect("replay seg0").expect("seg0");
    assert_eq!(replayed.bytes, b"/seg0.ts");
}

#[test]
fn cancel_prefetch_clears_queue_and_pauses_worker() {
    let server = Loopback::serve(|seen| match seen.path.as_str() {
        "/index.m3u8" => Reply::Bytes {
            body: multi_segment_playlist("", 4).into_bytes().into(),
            ranges: false,
        },
        path => Reply::Bytes {
            body: path.as_bytes().to_vec().into(),
            ranges: false,
        },
    });
    let mut stream = HlsStream::open(StreamSource::new(server.url("/index.m3u8"))).expect("opens");
    let seg0 = stream.next_segment().expect("seg0 ok").expect("seg0");
    assert_eq!(seg0.bytes, b"/seg0.ts");
    assert!(wait_until(Duration::from_secs(2), || stream.is_next_ready()));

    stream.cancel_prefetch();
    assert!(!stream.is_next_ready());
    assert_eq!(stream.buffered_until(), None);

    // Subsequent next_segment resumes cleanly from seg1.
    let seg1 = stream.next_segment().expect("seg1 ok").expect("seg1");
    assert_eq!(seg1.bytes, b"/seg1.ts");
}
