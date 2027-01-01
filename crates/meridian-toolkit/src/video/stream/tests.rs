use std::{collections::VecDeque, sync::atomic::Ordering, time::Instant};

use meridian_media::stream::hls::MediaPacket;

use super::{
    hls::{
        MAX_AUDIO_QUEUE_PACKETS, enqueue_audio_packets, enqueue_filtered_audio,
        enqueue_muxed_audio, hls_audio_renditions, open_rendition_at, resync_hls_audio_queue,
    },
    *,
};

#[test]
fn hls_detection_matches_url_and_manifest_magic() {
    assert!(url_looks_like_hls("https://cdn.example/live/master.m3u8"));
    assert!(url_looks_like_hls(
        "https://cdn.example/video.M3U8?token=abc#frag"
    ));
    assert!(!url_looks_like_hls("https://cdn.example/movie.mp4"));
    assert!(bytes_look_like_hls(b"#EXTM3U\n#EXT-X-VERSION:7\n"));
    assert!(bytes_look_like_hls(b"\xef\xbb\xbf#EXTM3U\n"));
    assert!(!bytes_look_like_hls(b"\x00\x00\x00\x18ftypisom"));
}

#[test]
fn variant_labels_format_name_resolution_and_bandwidth() {
    let named = Variant {
        name: Some("High".to_owned()),
        bandwidth: 5_000_000,
        ..Variant::default()
    };
    let res = Variant {
        resolution: Some((1280, 720)),
        bandwidth: 2_500_000,
        ..Variant::default()
    };
    let bw = Variant {
        bandwidth: 1_500_000,
        ..Variant::default()
    };
    assert_eq!(variant_label(&named, 0), "High");
    assert_eq!(variant_label(&res, 1), "720p");
    assert_eq!(variant_label(&bw, 2), "1.5 Mbps");
}

#[test]
fn stream_options_builder_populates_headers_mirrors_and_qualities() {
    let opts = StreamOptions::new()
        .audio_url("https://media.example/audio.m4a")
        .referer("https://media.example/")
        .user_agent("TestAgent/1.0")
        .header("X-Token", "abc")
        .mirrors(["https://mirror.example/v.mp4"])
        .start_at(Duration::from_secs(30))
        .qualities(
            [
                QualityOption::new("720p", "https://media.example/720.mp4")
                    .audio_url("https://media.example/720-audio.m4a")
                    .resolution(1280, 720)
                    .bandwidth(2_500_000),
                QualityOption::new("1080p", "https://media.example/1080.mp4")
                    .resolution(1920, 1080)
                    .bandwidth(5_000_000),
            ],
            1,
        );
    assert_eq!(
        opts.audio_url.as_deref(),
        Some("https://media.example/audio.m4a")
    );
    assert_eq!(
        opts.headers.referer.as_deref(),
        Some("https://media.example/")
    );
    assert_eq!(opts.headers.user_agent.as_deref(), Some("TestAgent/1.0"));
    assert_eq!(
        opts.headers.custom,
        vec![("X-Token".to_owned(), "abc".to_owned())]
    );
    assert_eq!(opts.mirrors, vec!["https://mirror.example/v.mp4"]);
    assert_eq!(opts.start_at, Duration::from_secs(30));
    assert_eq!(opts.qualities.len(), 2);
    assert_eq!(
        opts.qualities[0].audio_url.as_deref(),
        Some("https://media.example/720-audio.m4a")
    );
    assert_eq!(opts.qualities[1].audio_url, None);
    assert_eq!(opts.initial_quality, 1);
}

fn audio_packet(pts_ms: u64) -> MediaPacket {
    let pts = Duration::from_millis(pts_ms);
    MediaPacket {
        pts,
        dts: pts,
        keyframe: true,
        data: vec![0xaa],
    }
}

fn serve_hls_routes(
    entry: &str,
    max_requests: usize,
    body_for: impl Fn(&str) -> &'static [u8] + Send + 'static,
) -> (String, std::thread::JoinHandle<()>) {
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
    };

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");
    let handle = std::thread::spawn(move || {
        for stream in listener.incoming().take(max_requests).flatten() {
            let mut reader = BufReader::new(&stream);
            let mut req_line = String::new();
            if reader.read_line(&mut req_line).is_err() {
                continue;
            }
            let path = req_line.split_whitespace().nth(1).unwrap_or("/");
            let body = body_for(path);
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let mut writer = &stream;
            let _ = writer.write_all(resp.as_bytes());
            let _ = writer.write_all(body);
        }
    });
    (format!("http://{addr}{entry}"), handle)
}

fn serve_hls_audio_playlist() -> GatedHlsServer {
    const PLAYLIST: &[u8] = b"\
#EXTM3U\n\
#EXT-X-VERSION:3\n\
#EXT-X-TARGETDURATION:2\n\
#EXT-X-MEDIA-SEQUENCE:0\n\
#EXTINF:2.0,\n\
seg0.bin\n\
#EXTINF:2.0,\n\
seg1.bin\n\
#EXTINF:2.0,\n\
seg2.bin\n\
#EXTINF:2.0,\n\
seg3.bin\n\
#EXT-X-ENDLIST\n";
    GatedHlsServer::start(|path| match path {
        "/audio.m3u8" => PLAYLIST.to_vec(),
        "/seg0.bin" => b"SEG0".to_vec(),
        "/seg1.bin" => b"SEG1".to_vec(),
        "/seg2.bin" => b"SEG2".to_vec(),
        "/seg3.bin" => b"SEG3".to_vec(),
        _ => Vec::new(),
    })
}

#[test]
fn hls_audio_queue_drops_oldest_packets_past_bound() {
    let mut queue = VecDeque::new();
    for batch in 0..3u64 {
        let start = batch * 1000;
        enqueue_audio_packets(
            &mut queue,
            (start..start + 1000).map(|idx| audio_packet(idx * 20)),
        );
        assert!(
            queue.len() <= MAX_AUDIO_QUEUE_PACKETS,
            "audio_queue grew to {}",
            queue.len()
        );
    }
    assert_eq!(queue.len(), MAX_AUDIO_QUEUE_PACKETS);
    let expected_first = (3000 - MAX_AUDIO_QUEUE_PACKETS as u64) * 20;
    assert_eq!(
        queue.front().map(|p| p.pts),
        Some(Duration::from_millis(expected_first))
    );
    assert_eq!(
        queue.back().map(|p| p.pts),
        Some(Duration::from_millis(2999 * 20))
    );
}

#[test]
fn separate_audio_rendition_resync_seeks_stream_and_handles_muxed_queue() {
    let mut muxed = VecDeque::from([audio_packet(1000), audio_packet(3000), audio_packet(5000)]);
    assert_eq!(
        resync_hls_audio_queue(&mut muxed, None, Duration::from_secs(3)),
        None
    );
    assert_eq!(
        muxed.iter().map(|p| p.pts).collect::<Vec<_>>(),
        vec![Duration::from_secs(3), Duration::from_secs(5)]
    );

    let server = serve_hls_audio_playlist();
    let mut stream = HlsStream::open(StreamSource::new(server.url("/audio.m3u8")))
        .expect("open audio rendition");
    let seg0 = stream
        .next_segment()
        .expect("seg0 ok")
        .expect("seg0 present");
    assert_eq!(seg0.bytes, b"SEG0");

    let mut separate = VecDeque::from([audio_packet(500), audio_packet(1500)]);
    assert_eq!(
        resync_hls_audio_queue(
            &mut separate,
            Some(&mut stream),
            Duration::from_millis(6500),
        ),
        Some(Duration::from_millis(6500))
    );
    assert!(separate.is_empty());
    let jumped = stream
        .next_segment()
        .expect("seg3 ok")
        .expect("seg3 present");
    assert_eq!(jumped.start, Duration::from_secs(6));
    assert_eq!(jumped.bytes, b"SEG3");

    separate.push_back(audio_packet(7500));
    assert_eq!(
        resync_hls_audio_queue(
            &mut separate,
            Some(&mut stream),
            Duration::from_millis(2500),
        ),
        Some(Duration::from_millis(2500))
    );
    assert!(separate.is_empty());
    let rewound = stream
        .next_segment()
        .expect("seg1 ok")
        .expect("seg1 present");
    assert_eq!(rewound.start, Duration::from_secs(2));
    assert_eq!(rewound.bytes, b"SEG1");
    drop(stream);
}

#[test]
fn muxed_hls_skips_first_audio_packet_only_when_consumed_during_init() {
    let mut queue = VecDeque::new();
    let mut probed = Vec::new();
    enqueue_muxed_audio(
        &mut queue,
        vec![audio_packet(0), audio_packet(21), audio_packet(42)],
        |first| {
            probed.push(first.map(<[u8]>::to_vec));
            true
        },
    );
    assert_eq!(probed, vec![Some(vec![0xaa])]);
    assert_eq!(
        queue.iter().map(|p| p.pts).collect::<Vec<_>>(),
        vec![Duration::from_millis(21), Duration::from_millis(42)]
    );

    enqueue_muxed_audio(&mut queue, vec![audio_packet(63), audio_packet(84)], |_| {
        false
    });
    assert_eq!(
        queue.iter().map(|p| p.pts).collect::<Vec<_>>(),
        vec![
            Duration::from_millis(21),
            Duration::from_millis(42),
            Duration::from_millis(63),
            Duration::from_millis(84),
        ]
    );

    let before = queue.len();
    enqueue_muxed_audio(&mut queue, Vec::new(), |first| {
        assert!(first.is_none());
        false
    });
    assert_eq!(queue.len(), before);
}

fn serve_hls_master_with_audio_renditions() -> (String, std::thread::JoinHandle<()>) {
    const MASTER: &[u8] = b"\
#EXTM3U\n\
#EXT-X-VERSION:3\n\
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"English\",DEFAULT=YES,URI=\"en.m3u8\"\n\
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"Spanish\",URI=\"es.m3u8\"\n\
#EXT-X-STREAM-INF:BANDWIDTH=1000000,AUDIO=\"a\"\n\
video.m3u8\n";
    const MEDIA: &[u8] = b"\
#EXTM3U\n\
#EXT-X-VERSION:3\n\
#EXT-X-TARGETDURATION:2\n\
#EXT-X-MEDIA-SEQUENCE:0\n\
#EXTINF:2.0,\n\
seg0.bin\n\
#EXTINF:2.0,\n\
seg1.bin\n\
#EXTINF:2.0,\n\
seg2.bin\n\
#EXT-X-ENDLIST\n";
    serve_hls_routes("/master.m3u8", 4, |path| match path {
        "/master.m3u8" => MASTER,
        "/video.m3u8" | "/en.m3u8" | "/es.m3u8" => MEDIA,
        "/seg2.bin" => b"ES_SEG2",
        _ => b"SEG",
    })
}

#[test]
fn selecting_audio_rendition_mid_segment_sets_drop_floor_and_drops_stale_packets() {
    let (url, server) = serve_hls_master_with_audio_renditions();
    let stream = HlsStream::open(StreamSource::new(&url)).expect("open master playlist");
    let renditions = hls_audio_renditions(&stream);
    assert_eq!(renditions.len(), 2);

    let pos = Duration::from_millis(4500);
    let (audio_stream, mut drop_before) = open_rendition_at(&stream, &renditions, 1, pos);
    assert_eq!(drop_before, Some(pos));

    let mut audio_stream = audio_stream.expect("audio rendition stream opens");
    let seg = audio_stream
        .next_segment()
        .expect("seg2 ok")
        .expect("seg2 present");
    assert_eq!(seg.start, Duration::from_secs(4));
    assert_eq!(seg.bytes, b"ES_SEG2");

    let mut queue = VecDeque::new();
    // Segment wholly before drop floor keeps drop_before armed for the next segment.
    enqueue_filtered_audio(
        &mut queue,
        &mut drop_before,
        [audio_packet(4000), audio_packet(4400)],
    );
    assert!(queue.is_empty());
    assert_eq!(drop_before, Some(pos));

    // Packets at or after pos are kept and clear drop_before.
    enqueue_filtered_audio(
        &mut queue,
        &mut drop_before,
        [
            audio_packet(4200),
            audio_packet(4499),
            audio_packet(4500),
            audio_packet(4800),
        ],
    );
    assert_eq!(
        queue.iter().map(|p| p.pts).collect::<Vec<_>>(),
        vec![Duration::from_millis(4500), Duration::from_millis(4800)]
    );
    assert_eq!(drop_before, None);

    server.join().expect("server thread");
}

struct RangeServer {
    base_url: String,
    stop: Arc<std::sync::atomic::AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl Drop for RangeServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(addr) = self.base_url.strip_prefix("http://") {
            let _ = std::net::TcpStream::connect(addr);
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn serve_range_files(files: Vec<(String, Vec<u8>)>) -> RangeServer {
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        sync::atomic::AtomicBool,
    };

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind range server");
    let addr = listener.local_addr().expect("local addr");
    let stop = Arc::new(AtomicBool::new(false));
    let stop_flag = Arc::clone(&stop);
    let files = Arc::new(files);
    let handle = std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            if stop_flag.load(Ordering::Acquire) {
                break;
            }
            let files = Arc::clone(&files);
            std::thread::spawn(move || {
                let mut reader = BufReader::new(&stream);
                let mut req_line = String::new();
                if reader.read_line(&mut req_line).is_err() {
                    return;
                }
                let path = req_line.split_whitespace().nth(1).unwrap_or("/");
                let mut range_start = None::<u64>;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).is_err() || line.trim().is_empty() {
                        break;
                    }
                    if let Some((name, value)) = line.split_once(':')
                        && name.trim().eq_ignore_ascii_case("range")
                        && let Some(spec) = value.trim().strip_prefix("bytes=")
                        && let Some((start, _)) = spec.split_once('-')
                    {
                        range_start = start.trim().parse().ok();
                    }
                }
                let mut writer = &stream;
                let Some((_, body)) = files.iter().find(|(p, _)| p == path) else {
                    let _ = writer.write_all(
                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                    return;
                };
                let total = body.len() as u64;
                if let Some(start) = range_start {
                    if start >= total {
                        let hdr = format!(
                            "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{total}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        );
                        let _ = writer.write_all(hdr.as_bytes());
                        return;
                    }
                    let slice = &body[start as usize..];
                    let last = total - 1;
                    let hdr = format!(
                        "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {start}-{last}/{total}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        slice.len()
                    );
                    let _ = writer.write_all(hdr.as_bytes());
                    let _ = writer.write_all(slice);
                } else {
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nAccept-Ranges: bytes\r\nContent-Length: {total}\r\nConnection: close\r\n\r\n"
                    );
                    let _ = writer.write_all(hdr.as_bytes());
                    let _ = writer.write_all(body);
                }
            });
        }
    });
    RangeServer {
        base_url: format!("http://{addr}"),
        stop,
        handle: Some(handle),
    }
}

fn turn_until(
    event_loop: &mut meridian_loop::Loop,
    timeout: Duration,
    mut pred: impl FnMut() -> bool,
) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if pred() {
            return true;
        }
        event_loop
            .turn(Some(Duration::from_millis(10)))
            .expect("loop turn");
    }
    pred()
}

fn build_dual_stream_fixtures(dir: &std::path::Path) -> Option<Vec<(String, Vec<u8>)>> {
    let v_only = dir.join("video_96.mp4");
    let a_only = dir.join("audio.m4a");
    let muxed = dir.join("muxed_64.mp4");
    let avi = dir.join("fallback_80.avi");
    let ok = super::super::fallback::ffmpeg_clip(
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=0.6:size=96x64:rate=25",
            "-an",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-movflags",
            "+faststart",
        ],
        &v_only,
    ) && super::super::fallback::ffmpeg_clip(
        &[
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=0.6",
            "-vn",
            "-c:a",
            "aac",
            "-movflags",
            "+faststart",
        ],
        &a_only,
    ) && super::super::fallback::ffmpeg_clip(
        &[
            "-f",
            "lavfi",
            "-i",
            "color=c=red:s=64x48:d=0.6:r=25",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=0.6",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-movflags",
            "+faststart",
        ],
        &muxed,
    ) && super::super::fallback::ffmpeg_clip(
        &[
            "-f",
            "lavfi",
            "-i",
            "color=c=green:s=80x48:d=0.6:r=25",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=0.6",
            "-c:v",
            "mpeg4",
            "-c:a",
            "mp2",
        ],
        &avi,
    );
    ok.then(|| {
        vec![
            (
                "/v96.mp4".to_owned(),
                std::fs::read(&v_only).expect("read v96"),
            ),
            (
                "/audio.m4a".to_owned(),
                std::fs::read(&a_only).expect("read audio"),
            ),
            (
                "/muxed.mp4".to_owned(),
                std::fs::read(&muxed).expect("read muxed"),
            ),
            (
                "/clip.avi".to_owned(),
                std::fs::read(&avi).expect("read avi"),
            ),
        ]
    })
}

fn open_url_blocking(
    event_loop: &mut meridian_loop::Loop,
    url: String,
    options: StreamOptions,
    sink: crate::FrameSink,
) -> super::super::VideoPlayer {
    let opened: std::rc::Rc<
        std::cell::RefCell<Option<Result<super::super::VideoPlayer, VideoError>>>,
    > = std::rc::Rc::new(std::cell::RefCell::new(None));
    let slot = std::rc::Rc::clone(&opened);
    meridian_loop::spawn(async move {
        let res = super::super::VideoPlayer::open_url(url, options, sink).await;
        *slot.borrow_mut() = Some(res);
    });
    assert!(
        turn_until(event_loop, Duration::from_secs(5), || {
            opened.borrow().is_some()
        }),
        "open_url timed out"
    );
    opened
        .borrow_mut()
        .take()
        .expect("result")
        .expect("open_url succeeds")
}

#[test]
fn dual_stream_http_playback_syncs_and_switches_between_split_muxed_and_fallback() {
    let dir = tempfile::tempdir().expect("tempdir");
    let Some(files) = build_dual_stream_fixtures(dir.path()) else {
        return;
    };
    let server = serve_range_files(files);
    let v_url = format!("{}/v96.mp4", server.base_url);
    let a_url = format!("{}/audio.m4a", server.base_url);
    let m_url = format!("{}/muxed.mp4", server.base_url);
    let avi_url = format!("{}/clip.avi", server.base_url);

    let mut event_loop = meridian_loop::Loop::new().expect("event loop");
    let sink = crate::FrameSink::headless();
    let options = StreamOptions::new().title("Dual Stream Test").qualities(
        [
            QualityOption::new("96x64 Split", &v_url)
                .audio_url(&a_url)
                .resolution(96, 64),
            QualityOption::new("64x48 Muxed", &m_url).resolution(64, 48),
            QualityOption::new("80x48 AVI", &avi_url).resolution(80, 48),
        ],
        0,
    );
    let player = open_url_blocking(&mut event_loop, v_url, options, sink.clone());

    assert!(
        turn_until(&mut event_loop, Duration::from_secs(3), || {
            sink.size() == Some((96, 64))
        }),
        "initial split-stream frame not delivered"
    );
    let state = player.state();
    assert_eq!(state.error, None);
    assert_eq!(state.audio_tracks.len(), 1);
    assert_eq!(state.audio_tracks[0].codec, "AAC");
    assert_eq!(state.active_quality, Some(0));

    // Scrub, seek, rate, volume, mute, play, and pause on dual-stream.
    player.scrub(Duration::from_millis(200));
    assert_eq!(player.state().position, Duration::from_millis(200));
    player.seek(Duration::from_millis(250));
    player.set_rate(1.5);
    player.set_volume(0.6);
    player.set_muted(true);
    player.play();
    assert!(turn_until(&mut event_loop, Duration::from_secs(2), || {
        player.state().playing && player.state().position >= Duration::from_millis(200)
    }));
    player.pause();
    assert!(turn_until(&mut event_loop, Duration::from_secs(2), || {
        !player.state().playing
    }));
    assert_eq!(player.state().error, None);

    // Switch from split dual-stream -> muxed MP4.
    player.select_quality(1);
    assert!(
        turn_until(&mut event_loop, Duration::from_secs(5), || {
            sink.size() == Some((64, 48)) && player.state().active_quality == Some(1)
        }),
        "switch to muxed quality failed: state={:?}",
        player.state()
    );
    assert_eq!(player.state().error, None);
    assert_eq!(player.state().audio_tracks.len(), 1);

    // Switch from muxed MP4 -> HTTP libavformat fallback AVI.
    if meridian_media::avformat::available() {
        player.select_quality(2);
        assert!(
            turn_until(&mut event_loop, Duration::from_secs(5), || {
                sink.size() == Some((80, 48)) && player.state().active_quality == Some(2)
            }),
            "switch to fallback AVI quality failed: state={:?}",
            player.state()
        );
        assert_eq!(player.state().error, None);
        assert_eq!(player.state().audio_tracks.len(), 1);
        assert_eq!(player.state().audio_tracks[0].codec, "MP2");
    }

    // Switch back -> split dual-stream quality.
    player.select_quality(0);
    assert!(
        turn_until(&mut event_loop, Duration::from_secs(5), || {
            sink.size() == Some((96, 64)) && player.state().active_quality == Some(0)
        }),
        "switch back to split quality failed: state={:?}",
        player.state()
    );
    assert_eq!(player.state().error, None);
    assert_eq!(player.state().audio_tracks.len(), 1);
    assert_eq!(player.state().audio_tracks[0].codec, "AAC");
}

#[test]
fn open_remote_source_fails_fast_when_companion_audio_returns_404() {
    let dir = tempfile::tempdir().expect("tempdir");
    let v_only = dir.path().join("video_only.mp4");
    if !super::super::fallback::ffmpeg_clip(
        &[
            "-f",
            "lavfi",
            "-i",
            "color=c=blue:s=64x48:d=0.2:r=25",
            "-an",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-movflags",
            "+faststart",
        ],
        &v_only,
    ) {
        return;
    }
    let server = serve_range_files(vec![(
        "/video.mp4".to_owned(),
        std::fs::read(&v_only).expect("read video"),
    )]);
    let video_src = StreamSource::new(format!("{}/video.mp4", server.base_url));
    let missing_audio = StreamSource::new(format!("{}/missing.m4a", server.base_url));
    let err = open_remote_source(video_src, Some(missing_audio), None);
    assert!(matches!(err, Err(VideoError::Media(_))));
}

#[test]
fn should_fallback_to_avformat_rejects_transport_io_errors() {
    use meridian_media::container::MediaError;
    assert!(!should_fallback_to_avformat(&MediaError::Io(
        io::Error::new(io::ErrorKind::Interrupted, "canceled")
    )));
    assert!(!should_fallback_to_avformat(&MediaError::Io(
        io::Error::new(io::ErrorKind::TimedOut, "timeout")
    )));
    assert!(!should_fallback_to_avformat(&MediaError::Io(
        io::Error::new(io::ErrorKind::ConnectionReset, "reset")
    )));
    assert!(should_fallback_to_avformat(&MediaError::Io(
        io::Error::new(io::ErrorKind::UnexpectedEof, "short probe")
    )));
    assert!(should_fallback_to_avformat(&MediaError::Invalid(
        "unsupported"
    )));
}

fn minimal_h264_ts_segment() -> Vec<u8> {
    fn ts_packet(pid: u16, payload: &[u8]) -> [u8; 188] {
        let mut packet = [0xff; 188];
        let stuffing = 184 - payload.len();
        packet[0] = 0x47;
        packet[1] = 0x40 | ((pid >> 8) as u8 & 0x1f);
        packet[2] = pid as u8;
        if stuffing == 0 {
            packet[3] = 0x10;
            packet[4..].copy_from_slice(payload);
        } else {
            packet[3] = 0x30;
            packet[4] = (stuffing - 1) as u8;
            if stuffing > 1 {
                packet[5] = 0;
            }
            packet[4 + stuffing..].copy_from_slice(payload);
        }
        packet
    }

    fn psi_section(table_id: u8, body: &[u8]) -> Vec<u8> {
        let length = body.len() + 5 + 4;
        let mut sec = vec![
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
        sec.extend_from_slice(body);
        sec.extend_from_slice(&[0; 4]);
        sec
    }

    let pat = psi_section(0x00, &[0, 1, 0xf0, 0x00]);
    let pmt = psi_section(
        0x02,
        &[0xe1, 0x00, 0xf0, 0x00, 0x1b, 0xe1, 0x00, 0xf0, 0x00],
    );
    let pes = [
        0x00, 0x00, 0x01, 0xe0, 0x00, 0x00, 0x80, 0x80, 0x05, 0x21, 0x00, 0x01, 0x00, 0x01, 0x00,
        0x00, 0x00, 0x01, 0x67, 0x42, 0x00, 0x00, 0x00, 0x01, 0x65,
    ];
    let mut segment_bytes = Vec::with_capacity(188 * 3);
    segment_bytes.extend_from_slice(&ts_packet(0x0000, &pat));
    segment_bytes.extend_from_slice(&ts_packet(0x1000, &pmt));
    segment_bytes.extend_from_slice(&ts_packet(0x0100, &pes));
    segment_bytes
}

#[test]
fn hls_stops_fetching_segments_when_decoder_open_fails() {
    use std::sync::{Arc, Mutex, mpsc};

    use crate::video::{
        stream::hls::HlsBackend,
        worker::{PlaybackCore, PlaybackRunner, SharedState},
    };

    let segment_bytes = Arc::new(minimal_h264_ts_segment());
    let master = b"\
#EXTM3U\n\
#EXT-X-VERSION:3\n\
#EXT-X-STREAM-INF:BANDWIDTH=1000000,RESOLUTION=99999x99999\n\
media.m3u8\n";
    let media = b"\
#EXTM3U\n\
#EXT-X-VERSION:3\n\
#EXT-X-TARGETDURATION:2\n\
#EXT-X-MEDIA-SEQUENCE:0\n\
#EXTINF:2.0,\n\
seg0.ts\n\
#EXTINF:2.0,\n\
seg1.ts\n\
#EXTINF:2.0,\n\
seg2.ts\n\
#EXTINF:2.0,\n\
seg3.ts\n\
#EXTINF:2.0,\n\
seg4.ts\n\
#EXTINF:2.0,\n\
seg5.ts\n\
#EXT-X-ENDLIST\n";

    let requested = Arc::new(Mutex::new(Vec::<String>::new()));
    let requested_srv = Arc::clone(&requested);
    let server = GatedHlsServer::start(move |path| {
        requested_srv.lock().expect("lock").push(path.to_owned());
        match path {
            "/master.m3u8" => master.to_vec(),
            "/media.m3u8" => media.to_vec(),
            p if p.starts_with("/seg") => segment_bytes.as_ref().clone(),
            _ => Vec::new(),
        }
    });

    let _event_loop = meridian_loop::Loop::new().expect("event loop");
    let stream =
        HlsStream::open(StreamSource::new(server.url("/master.m3u8"))).expect("open HLS playlist");
    let sink = crate::FrameSink::headless();
    let shared = Arc::new(SharedState::new(
        (99_999, 99_999),
        stream.duration(),
        Vec::new(),
        Vec::new(),
        None,
    ));
    let (_tx, rx) = mpsc::channel();
    let core = PlaybackCore::new(
        "hls-fail-test".to_owned(),
        sink.pusher(),
        Arc::clone(&shared),
        rx,
        1,
        Duration::ZERO,
    );
    let backend = HlsBackend::new(stream, None, Vec::new(), None, Duration::ZERO);
    let mut runner = PlaybackRunner::new(core, backend);
    assert!(runner.decode_next_frame().is_none());
    drop(runner);
    drop(server);

    assert!(
        shared.has_error(),
        "decoder open failure must record an HLS error"
    );
    let paths = requested.lock().expect("lock");
    assert!(
        paths.iter().any(|p| p == "/seg0.ts"),
        "segment 0 must be fetched first: {paths:?}"
    );
    assert!(
        !paths.iter().any(|p| p == "/seg4.ts" || p == "/seg5.ts"),
        "HLS backend must stop after decoder open failure without advancing past initial prefetch: {paths:?}"
    );
}

struct StubHwDecoder {
    fail_feed: bool,
    fed: Arc<std::sync::Mutex<Vec<Vec<u8>>>>,
}

impl meridian_media::decode::Decoder for StubHwDecoder {
    fn ready_on(&self) -> Option<std::os::fd::BorrowedFd<'_>> {
        None
    }

    fn ready_for(&self) -> rustix::event::PollFlags {
        rustix::event::PollFlags::empty()
    }

    fn feed(
        &mut self,
        _: u64,
        data: &[u8],
    ) -> Result<meridian_media::decode::Fed, meridian_media::decode::DecodeError> {
        self.fed.lock().expect("fed").push(data.to_vec());
        if self.fail_feed {
            return Err(meridian_media::decode::DecodeError::NoDecoder);
        }
        Ok(meridian_media::decode::Fed::Accepted)
    }

    fn buffers(&self) -> meridian_media::decode::DecodeBuffers<'_> {
        meridian_media::decode::DecodeBuffers::Dmabuf(&[])
    }

    fn take(&mut self) -> Result<Option<(usize, u64)>, meridian_media::decode::DecodeError> {
        Ok(None)
    }

    fn give_back(&mut self, _: usize) -> Result<(), meridian_media::decode::DecodeError> {
        Ok(())
    }
}

struct HlsUnitHarness {
    _event_loop: meridian_loop::Loop,
    _sink: crate::FrameSink,
    _tx: std::sync::mpsc::Sender<crate::video::worker::Command>,
    core: crate::video::worker::PlaybackCore,
    backend: crate::video::stream::hls::HlsBackend,
    server: std::thread::JoinHandle<()>,
}

fn make_hls_unit_harness(name: &str) -> HlsUnitHarness {
    const MEDIA: &[u8] = b"\
#EXTM3U\n\
#EXT-X-VERSION:3\n\
#EXT-X-TARGETDURATION:2\n\
#EXT-X-MEDIA-SEQUENCE:0\n\
#EXTINF:2.0,\n\
seg0.ts\n\
#EXT-X-ENDLIST\n";
    let (url, server) = serve_hls_routes("/playlist.m3u8", 1, |_| MEDIA);
    let stream = HlsStream::open(StreamSource::new(&url)).expect("open playlist");
    let event_loop = meridian_loop::Loop::new().expect("event loop");
    let sink = crate::FrameSink::headless();
    let shared = Arc::new(crate::video::worker::SharedState::new(
        (64, 48),
        stream.duration(),
        Vec::new(),
        Vec::new(),
        None,
    ));
    let (tx, rx) = std::sync::mpsc::channel();
    let core = crate::video::worker::PlaybackCore::new(
        name.to_owned(),
        sink.pusher(),
        shared,
        rx,
        1,
        Duration::ZERO,
    );
    let backend =
        crate::video::stream::hls::HlsBackend::new(stream, None, Vec::new(), None, Duration::ZERO);
    HlsUnitHarness {
        _event_loop: event_loop,
        _sink: sink,
        _tx: tx,
        core,
        backend,
        server,
    }
}

#[test]
fn hls_ensure_decoder_prefers_hardware_before_cpu_and_replays_on_fallback() {
    use meridian_media::container::VideoCodec;

    use crate::video::worker::{ActiveDecoder, PlaybackBackend};

    let mut harness = make_hls_unit_harness("hls-hw-order");
    let hw_codecs = Arc::new(std::sync::Mutex::new(Vec::new()));
    let hw_fed = Arc::new(std::sync::Mutex::new(Vec::new()));
    let codecs_seen = Arc::clone(&hw_codecs);
    let fed_seen = Arc::clone(&hw_fed);
    assert!(harness.backend.ensure_decoder_with(
        &mut harness.core,
        VideoCodec::Vp9,
        b"vp9-keyframe",
        move |codec, _, _, _, _| {
            codecs_seen.lock().expect("codecs").push(codec);
            Ok(ActiveDecoder::Hardware(Box::new(StubHwDecoder {
                fail_feed: false,
                fed: fed_seen,
            })))
        },
    ));
    assert_eq!(
        *hw_codecs.lock().expect("codecs"),
        vec![VideoCodec::Vp9],
        "HLS must invoke hardware-first selection directly on VideoCodec before CPU"
    );

    assert!(harness.backend.fallback_to_cpu(&mut harness.core));
    assert!(
        !harness.backend.fallback_to_cpu(&mut harness.core),
        "fallback_to_cpu is one-shot once hw_disabled is set"
    );

    let hw_called_after_disable = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = Arc::clone(&hw_called_after_disable);
    assert!(harness.backend.ensure_decoder_with(
        &mut harness.core,
        VideoCodec::H264,
        b"h264-keyframe",
        move |_, _, _, _, _| {
            flag.store(true, Ordering::SeqCst);
            unreachable!("hardware probe must be skipped once hw_disabled is set")
        },
    ));
    assert!(!hw_called_after_disable.load(Ordering::SeqCst));
    harness.server.join().expect("server thread");
}

#[test]
fn hls_feed_error_on_hardware_requeues_keyframe_for_cpu_fallback() {
    use meridian_media::{container::VideoCodec, stream::hls::MediaPacket};

    use crate::video::worker::{ActiveDecoder, FeedOutcome, PlaybackBackend};

    let mut harness = make_hls_unit_harness("hls-hw-feed-err");
    let hw_fed = Arc::new(std::sync::Mutex::new(Vec::new()));
    let fed_seen = Arc::clone(&hw_fed);
    assert!(harness.backend.ensure_decoder_with(
        &mut harness.core,
        VideoCodec::H264,
        b"keyframe",
        move |_, _, _, _, _| {
            Ok(ActiveDecoder::Hardware(Box::new(StubHwDecoder {
                fail_feed: true,
                fed: fed_seen,
            })))
        },
    ));

    let failing_keyframe = MediaPacket {
        pts: Duration::from_millis(100),
        dts: Duration::from_millis(100),
        keyframe: true,
        data: vec![0, 0, 0, 1, 0x67],
    };
    assert!(matches!(
        harness
            .backend
            .feed_packet(&mut harness.core, failing_keyframe),
        FeedOutcome::DecodeFailed(_)
    ));
    assert!(
        !harness.core.shared.has_error(),
        "hardware feed failure must not publish a transient error before CPU fallback"
    );
    assert!(harness.backend.fallback_to_cpu(&mut harness.core));
    assert_eq!(
        harness.backend.queued_video_len(),
        1,
        "failing hardware keyframe must remain queued for CPU fallback replay"
    );
    harness.server.join().expect("server thread");
}

struct GatedHlsServer {
    base_url: String,
    stop: Arc<std::sync::atomic::AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl GatedHlsServer {
    fn start(route: impl Fn(&str) -> Vec<u8> + Send + Sync + 'static) -> Self {
        use std::{
            io::{BufRead, BufReader, Write},
            net::TcpListener,
            sync::atomic::AtomicBool,
        };

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind gated hls server");
        let addr = listener.local_addr().expect("local addr");
        let stop = Arc::new(AtomicBool::new(false));
        let stop_srv = Arc::clone(&stop);
        let route = Arc::new(route);
        let handle = std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                if stop_srv.load(Ordering::Acquire) {
                    break;
                }
                let route_req = Arc::clone(&route);
                std::thread::spawn(move || {
                    let mut reader = BufReader::new(&stream);
                    let mut req_line = String::new();
                    if reader.read_line(&mut req_line).is_err() {
                        return;
                    }
                    let path = req_line.split_whitespace().nth(1).unwrap_or("/");
                    let body = route_req(path);
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let mut writer = &stream;
                    let _ = writer.write_all(resp.as_bytes());
                    let _ = writer.write_all(&body);
                });
            }
        });
        Self {
            base_url: format!("http://{addr}"),
            stop,
            handle: Some(handle),
        }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base_url)
    }
}

impl Drop for GatedHlsServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(addr) = self.base_url.strip_prefix("http://") {
            let _ = std::net::TcpStream::connect(addr);
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn recording_shared_state(
    duration: Duration,
) -> (
    Arc<crate::video::worker::SharedState>,
    Arc<std::sync::Mutex<Vec<bool>>>,
) {
    use std::sync::{Mutex, OnceLock, Weak};

    let shared_ref: Arc<OnceLock<Weak<crate::video::worker::SharedState>>> =
        Arc::new(OnceLock::new());
    let transitions: Arc<Mutex<Vec<bool>>> = Arc::new(Mutex::new(Vec::new()));
    let shared_ref_cb = Arc::clone(&shared_ref);
    let transitions_cb = Arc::clone(&transitions);
    let shared = Arc::new(crate::video::worker::SharedState::new(
        (64, 48),
        duration,
        Vec::new(),
        Vec::new(),
        Some(Box::new(move || {
            if let Some(state) = shared_ref_cb.get().and_then(Weak::upgrade) {
                transitions_cb
                    .lock()
                    .expect("transitions")
                    .push(state.buffering.load(Ordering::Acquire));
            }
        })),
    ));
    let _ = shared_ref.set(Arc::downgrade(&shared));
    (shared, transitions)
}

fn spawn_gate_releaser(
    shared: &Arc<crate::video::worker::SharedState>,
    gate: &Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
) -> std::thread::JoinHandle<()> {
    let shared_watch = Arc::clone(shared);
    let gate_release = Arc::clone(gate);
    std::thread::spawn(move || {
        let wait_deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < wait_deadline && !shared_watch.buffering.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_millis(5));
        }
        let (lock, cvar) = &*gate_release;
        *lock.lock().expect("gate lock") = true;
        cvar.notify_all();
    })
}

fn start_gated_segment_server(
    playlist_paths: &'static [&'static str],
    playlist: &'static [u8],
) -> (
    GatedHlsServer,
    Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
) {
    use std::sync::{Condvar, Mutex};

    let seg_bytes = Arc::new(minimal_h264_ts_segment());
    let seg2_gate = Arc::new((Mutex::new(false), Condvar::new()));
    let seg2_gate_srv = Arc::clone(&seg2_gate);
    let server = GatedHlsServer::start(move |path| {
        if playlist_paths.contains(&path) {
            return playlist.to_vec();
        }
        if path == "/seg2.ts" {
            let (lock, cvar) = &*seg2_gate_srv;
            let guard = lock.lock().expect("gate lock");
            let _guard = cvar
                .wait_while(guard, |released| !*released)
                .expect("gate wait");
        }
        seg_bytes.as_ref().clone()
    });
    (server, seg2_gate)
}

const THREE_SEGMENT_MEDIA: &[u8] = b"\
#EXTM3U\n\
#EXT-X-VERSION:3\n\
#EXT-X-TARGETDURATION:2\n\
#EXT-X-MEDIA-SEQUENCE:0\n\
#EXTINF:2.0,\n\
seg0.ts\n\
#EXTINF:2.0,\n\
seg1.ts\n\
#EXTINF:2.0,\n\
seg2.ts\n\
#EXT-X-ENDLIST\n";

#[test]
fn hls_backend_skips_buffering_pulse_for_prefetched_segments_and_buffers_on_stall() {
    use std::sync::{Mutex, mpsc};

    use meridian_media::container::VideoCodec;

    use crate::video::{
        stream::hls::HlsBackend,
        worker::{ActiveDecoder, FeedOutcome, PlaybackBackend, PlaybackCore},
    };

    let (server, seg2_gate) = start_gated_segment_server(&["/index.m3u8"], THREE_SEGMENT_MEDIA);
    let _event_loop = meridian_loop::Loop::new().expect("event loop");
    let sink = crate::FrameSink::headless();
    let stream =
        HlsStream::open(StreamSource::new(server.url("/index.m3u8"))).expect("open playlist");
    let (shared, transitions) = recording_shared_state(stream.duration());

    let (_tx, rx) = mpsc::channel();
    let mut core = PlaybackCore::new(
        "hls-prefetch-buffering".to_owned(),
        sink.pusher(),
        Arc::clone(&shared),
        rx,
        1,
        Duration::ZERO,
    );
    let mut backend = HlsBackend::new(stream, None, Vec::new(), None, Duration::ZERO);
    let fed = Arc::new(Mutex::new(Vec::new()));
    assert!(backend.ensure_decoder_with(
        &mut core,
        VideoCodec::H264,
        b"idr",
        move |_, _, _, _, _| {
            Ok(ActiveDecoder::Hardware(Box::new(StubHwDecoder {
                fail_feed: false,
                fed,
            })))
        },
    ));

    // Fetch seg0 and drain its queued packet so the next feed crosses into seg1.
    assert!(matches!(
        backend.feed_next_video(&mut core),
        FeedOutcome::Accepted
    ));
    while backend.queued_video_len() > 0 {
        assert!(matches!(
            backend.feed_next_video(&mut core),
            FeedOutcome::Accepted
        ));
    }

    // Wait on the real buffered_ms signal from prefetched seg1.
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        backend.update_buffering(&mut core);
        if shared.buffered_ms.load(Ordering::Acquire) >= 4_000 {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        shared.buffered_ms.load(Ordering::Acquire) >= 4_000,
        "prefetched seg1 must advance buffered_ms ahead of consumption"
    );

    transitions.lock().expect("transitions").clear();
    assert!(matches!(
        backend.feed_next_video(&mut core),
        FeedOutcome::Accepted
    ));
    assert_eq!(
        *transitions.lock().expect("transitions"),
        Vec::<bool>::new(),
        "prefetched segment boundary must not pulse set_buffering(true)"
    );

    // Drain seg1's packets; seg2 is held behind seg2_gate so fetching it genuinely waits.
    while backend.queued_video_len() > 0 {
        assert!(matches!(
            backend.feed_next_video(&mut core),
            FeedOutcome::Accepted
        ));
    }
    transitions.lock().expect("transitions").clear();
    let releaser = spawn_gate_releaser(&shared, &seg2_gate);
    assert!(matches!(
        backend.feed_next_video(&mut core),
        FeedOutcome::Accepted
    ));
    releaser.join().expect("releaser");
    assert_eq!(
        *transitions.lock().expect("transitions"),
        vec![true, false],
        "genuinely waiting on network fetch must enter and clear buffering"
    );
}

#[test]
fn hls_backend_audio_rendition_skips_buffering_pulse_when_prefetched() {
    use std::sync::mpsc;

    use crate::video::{
        stream::hls::HlsBackend,
        worker::{PlaybackBackend, PlaybackCore},
    };

    let (server, seg2_gate) =
        start_gated_segment_server(&["/video.m3u8", "/audio.m3u8"], THREE_SEGMENT_MEDIA);
    let _event_loop = meridian_loop::Loop::new().expect("event loop");
    let sink = crate::FrameSink::headless();
    let video_stream =
        HlsStream::open(StreamSource::new(server.url("/video.m3u8"))).expect("open video");
    let audio_stream =
        HlsStream::open(StreamSource::new(server.url("/audio.m3u8"))).expect("open audio");
    let (shared, transitions) = recording_shared_state(video_stream.duration());

    let (_tx, rx) = mpsc::channel();
    let mut core = PlaybackCore::new(
        "hls-audio-prefetch-buffering".to_owned(),
        sink.pusher(),
        Arc::clone(&shared),
        rx,
        1,
        Duration::ZERO,
    );
    let mut backend = HlsBackend::new(
        video_stream,
        Some(audio_stream),
        Vec::new(),
        None,
        Duration::ZERO,
    );

    // First pump fetches audio seg0 and starts background prefetch of seg1.
    backend.pump_audio(&mut core);
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline && !backend.is_audio_next_ready() {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(backend.is_audio_next_ready(), "audio seg1 must prefetch");

    transitions.lock().expect("transitions").clear();
    backend.pump_audio(&mut core);
    assert_eq!(
        *transitions.lock().expect("transitions"),
        Vec::<bool>::new(),
        "prefetched audio rendition segment must not pulse set_buffering(true)"
    );

    // seg2 is blocked on seg2_gate so pump_audio genuinely waits and sets buffering.
    transitions.lock().expect("transitions").clear();
    let releaser = spawn_gate_releaser(&shared, &seg2_gate);
    backend.pump_audio(&mut core);
    releaser.join().expect("releaser");
    assert_eq!(
        *transitions.lock().expect("transitions"),
        vec![true, false],
        "stalled audio rendition fetch must enter and clear buffering"
    );
}
