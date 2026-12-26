use std::time::Instant;

use super::*;
use crate::stream::loopback::{Loopback, Reply};

/// Long enough to span several blocks, with a pattern that differs at
/// every block boundary.
fn media(len: usize) -> Arc<[u8]> {
    (0..len).map(|index| (index % 251) as u8).collect()
}

fn read_at(reader: &mut HttpReader, position: u64, len: usize) -> Vec<u8> {
    reader.seek(SeekFrom::Start(position)).expect("seeks");
    let mut bytes = vec![0; len];
    reader.read_exact(&mut bytes).expect("reads");
    bytes
}

fn expected(body: &[u8], position: u64, len: usize) -> &[u8] {
    &body[position as usize..position as usize + len]
}

#[test]
fn range_reads_seek_forward_back_and_to_the_end() {
    // Past the prefetch window, so the far read needs a range request.
    let body = media((PREFETCH_BLOCKS + 4) as usize * BLOCK_BYTES as usize + 1234);
    let shared_body = Arc::clone(&body);
    let server = Loopback::serve(move |_| Reply::Bytes {
        body: Arc::clone(&shared_body),
        ranges: true,
    });
    let mut reader = HttpReader::open(StreamSource::new(server.url("/media"))).expect("opens");
    assert_eq!(read_at(&mut reader, 0, 10), expected(&body, 0, 10));
    let far = (PREFETCH_BLOCKS + 2) * BLOCK_BYTES + 77;
    assert_eq!(read_at(&mut reader, far, 5000), expected(&body, far, 5000));
    assert_eq!(read_at(&mut reader, 3, 4), expected(&body, 3, 4));

    let end = reader.seek(SeekFrom::End(-3)).expect("seeks from the end");
    assert_eq!(end, body.len() as u64 - 3);
    let mut tail = Vec::new();
    reader.read_to_end(&mut tail).expect("reads to the end");
    assert_eq!(tail, &body[body.len() - 3..]);
    assert_eq!(reader.read(&mut [0; 8]).expect("end of stream"), 0);

    let buffering = reader.buffering();
    assert!(buffering.ranges);
    assert_eq!(buffering.length, Some(body.len() as u64));
    assert!(
        server
            .seen()
            .iter()
            .any(|seen| seen.headers.get("range") == Some(&format!("bytes={}-", far - 77)))
    );
}

#[test]
fn a_resumed_stream_starts_at_its_position_and_prefetches_ahead() {
    let body = media(2 * BLOCK_BYTES as usize);
    let shared_body = Arc::clone(&body);
    let server = Loopback::serve(move |_| Reply::Bytes {
        body: Arc::clone(&shared_body),
        ranges: true,
    });
    let mut source = StreamSource::new(server.url("/media"));
    source.start = BLOCK_BYTES + 5;
    let mut reader = HttpReader::open(source).expect("opens");
    let mut bytes = [0; 4];
    reader.read_exact(&mut bytes).expect("reads");
    assert_eq!(bytes, expected(&body, BLOCK_BYTES + 5, 4));
    assert_eq!(reader.buffering().ahead, BLOCK_BYTES - 9);
}

#[test]
fn referer_user_agent_and_custom_headers_survive_redirects() {
    let body = media(1000);
    let shared_body = Arc::clone(&body);
    let server = Loopback::serve(move |seen| match seen.path.as_str() {
        "/old" => Reply::Redirect("/new".to_owned()),
        _ => Reply::Bytes {
            body: Arc::clone(&shared_body),
            ranges: true,
        },
    });
    let mut source = StreamSource::new(server.url("/old"));
    source.headers = StreamHeaders {
        referer: Some("https://example.org/page".to_owned()),
        user_agent: Some("Player/1.0".to_owned()),
        custom: vec![("X-Token".to_owned(), "abc".to_owned())],
    };
    let mut reader = HttpReader::open(source).expect("follows the redirect");
    assert_eq!(read_at(&mut reader, 990, 10), expected(&body, 990, 10));
    let seen = server.seen();
    let landed = seen
        .iter()
        .find(|seen| seen.path == "/new")
        .expect("redirected");
    assert_eq!(landed.headers["referer"], "https://example.org/page");
    assert_eq!(landed.headers["user-agent"], "Player/1.0");
    assert_eq!(landed.headers["x-token"], "abc");
    assert!(!landed.headers.contains_key("accept-encoding"));
}

#[test]
fn mirrors_take_over_after_server_errors_and_resets() {
    let body = media(5000);
    let shared_body = Arc::clone(&body);
    let server = Loopback::serve(move |seen| match seen.path.as_str() {
        "/busy" => Reply::Status(503),
        "/reset" => Reply::Reset,
        _ => Reply::Bytes {
            body: Arc::clone(&shared_body),
            ranges: true,
        },
    });
    let mut source = StreamSource::new(server.url("/busy"));
    source.mirrors = vec![server.url("/reset"), server.url("/mirror")];
    let mut reader = HttpReader::open(source).expect("a mirror answers");
    assert_eq!(
        read_at(&mut reader, 4000, 1000),
        expected(&body, 4000, 1000)
    );
    let paths: Vec<String> = server.seen().into_iter().map(|seen| seen.path).collect();
    assert_eq!(paths[..3], ["/busy", "/reset", "/mirror"]);
}

#[test]
fn servers_without_ranges_are_read_in_sequence() {
    let body = media(2 * BLOCK_BYTES as usize + 99);
    let shared_body = Arc::clone(&body);
    let server = Loopback::serve(move |_| Reply::Bytes {
        body: Arc::clone(&shared_body),
        ranges: false,
    });
    let mut reader = HttpReader::open(StreamSource::new(server.url("/media"))).expect("opens");
    let far = 2 * BLOCK_BYTES + 50;
    assert_eq!(read_at(&mut reader, far, 49), expected(&body, far, 49));
    assert_eq!(read_at(&mut reader, 7, 3), expected(&body, 7, 3));
    assert!(!reader.buffering().ranges);
}

#[test]
fn refusals_and_invalid_sources_fail_to_open() {
    let server = Loopback::serve(|_| Reply::Status(404));
    assert!(matches!(
        HttpReader::open(StreamSource::new(server.url("/gone"))),
        Err(HttpError::Status { status: 404, .. })
    ));

    let mut source = StreamSource::new(server.url("/gone"));
    source.mirrors = vec![String::new(); MAX_MIRRORS + 1];
    assert!(matches!(
        source.validate(),
        Err(HttpError::TooManyMirrors(_))
    ));
    source.mirrors.clear();
    source.headers.custom = vec![("Bad Name".to_owned(), "x".to_owned())];
    assert!(matches!(
        source.validate(),
        Err(HttpError::InvalidHeader(_))
    ));
    source.headers.custom = vec![("X".to_owned(), String::new()); MAX_HEADERS + 1];
    assert!(matches!(
        source.validate(),
        Err(HttpError::TooManyHeaders(_))
    ));
    source.headers.custom.clear();
    source.headers.user_agent = Some("line\nbreak".to_owned());
    assert!(matches!(
        source.validate(),
        Err(HttpError::InvalidHeader(_))
    ));
}

#[test]
fn fetch_reads_a_byte_range_and_refuses_oversized_bodies() {
    let body = media(4096);
    let shared_body = Arc::clone(&body);
    let server = Loopback::serve(move |_| Reply::Bytes {
        body: Arc::clone(&shared_body),
        ranges: true,
    });
    let source = StreamSource::new(server.url("/media"));
    let agent = source.agent();
    let (bytes, landed) = source
        .fetch(&agent, &source.url, Some((100, 50)), 4096)
        .expect("fetches");
    assert_eq!(bytes, expected(&body, 100, 50));
    assert_eq!(landed, source.url);
    assert!(matches!(
        source.fetch(&agent, &source.url, None, 100),
        Err(HttpError::TooLarge { .. })
    ));
}

#[test]
fn content_ranges_parse_first_byte_and_total() {
    assert_eq!(
        parse_content_range("bytes 5-9/10"),
        Some((Some(5), Some(10)))
    );
    assert_eq!(parse_content_range("bytes */10"), Some((None, Some(10))));
    assert_eq!(parse_content_range("bytes 0-9/*"), Some((Some(0), None)));
    assert_eq!(parse_content_range("items 0-9/10"), None);
}

#[test]
fn cancel_handle_wakes_blocked_read_immediately() {
    use std::io::Write;
    use std::net::TcpListener;

    let body = media((PREFETCH_BLOCKS + 4) as usize * BLOCK_BYTES as usize);
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let body_srv = Arc::clone(&body);
    let server = thread::spawn(move || {
        for idx in 0..2 {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let mut req = [0u8; 2048];
            let _ = stream.read(&mut req);
            if idx == 0 {
                let head = format!(
                    "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nContent-Range: bytes 0-{}/{}\r\nContent-Length: {}\r\n\r\n",
                    BLOCK_BYTES - 1,
                    body_srv.len(),
                    BLOCK_BYTES
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&body_srv[..BLOCK_BYTES as usize]);
            } else {
                thread::sleep(Duration::from_millis(800));
            }
        }
    });

    let mut source = StreamSource::new(format!("http://127.0.0.1:{port}/media"));
    source.read_timeout = Duration::from_millis(600);
    let mut reader = HttpReader::open(source).expect("opens");
    let cancel = reader.cancel_handle();
    let far = (PREFETCH_BLOCKS + 2) * BLOCK_BYTES;
    reader.seek(SeekFrom::Start(far)).expect("seek");

    let canceller = thread::spawn(move || {
        thread::sleep(Duration::from_millis(30));
        cancel.cancel();
    });
    let started = Instant::now();
    let mut buf = [0u8; 16];
    let err = reader.read(&mut buf).expect_err("canceled read errors");
    canceller.join().expect("canceller");
    let elapsed = started.elapsed();
    drop(reader);
    let _ = server.join();
    assert_eq!(err.kind(), io::ErrorKind::Interrupted);
    assert!(
        elapsed < Duration::from_millis(300),
        "cancel took {elapsed:?}"
    );
}

#[test]
fn dropping_the_reader_ends_its_fetch_thread() {
    let server = Loopback::serve(|_| Reply::Bytes {
        body: media(4 * BLOCK_BYTES as usize),
        ranges: true,
    });
    let reader = HttpReader::open(StreamSource::new(server.url("/media"))).expect("opens");
    let shared = Arc::downgrade(&reader.shared);
    drop(reader);
    let started = Instant::now();
    while shared.upgrade().is_some() {
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "fetch thread still running"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn fetch_rejects_overflowing_byte_range() {
    let source = StreamSource::new("http://127.0.0.1:1/media");
    let agent = source.agent();
    assert!(matches!(
        source.fetch(&agent, &source.url, Some((u64::MAX - 2, 10)), 1024),
        Err(HttpError::Range { .. })
    ));
}

#[test]
fn custom_headers_skip_transport_managed_names() {
    let seen = Arc::new(Mutex::new(String::new()));
    let seen_srv = Arc::clone(&seen);
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let server = thread::spawn(move || {
        use std::io::Write;
        if let Ok((mut stream, _)) = listener.accept() {
            let mut req = [0u8; 4096];
            let n = stream.read(&mut req).unwrap_or(0);
            *seen_srv.lock().unwrap() = String::from_utf8_lossy(&req[..n]).into_owned();
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\ndata",
            );
        }
    });
    let mut source = StreamSource::new(format!("http://127.0.0.1:{port}/clip"));
    source.headers.custom = vec![
        ("Accept-Encoding".to_owned(), "gzip, br".to_owned()),
        ("Range".to_owned(), "bytes=99-100".to_owned()),
        ("Host".to_owned(), "spoofed.invalid".to_owned()),
        ("X-Auth".to_owned(), "ok".to_owned()),
    ];
    let agent = source.agent();
    let (body, _) = source
        .fetch(&agent, &source.url, None, 1024)
        .expect("fetches");
    let _ = server.join();
    assert_eq!(body, b"data");
    let raw = seen.lock().unwrap().to_ascii_lowercase();
    assert!(raw.contains("x-auth: ok"), "got {raw}");
    assert!(
        !raw.contains("gzip"),
        "managed Accept-Encoding leaked: {raw}"
    );
    assert!(!raw.contains("bytes=99-100"), "managed Range leaked: {raw}");
    assert!(
        !raw.contains("spoofed.invalid"),
        "managed Host leaked: {raw}"
    );
}

#[test]
fn open_with_cancel_aborts_stalled_handshake_immediately() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let server = thread::spawn(move || {
        if let Ok((_stream, _)) = listener.accept() {
            thread::sleep(Duration::from_millis(800));
        }
    });
    let mut source = StreamSource::new(format!("http://127.0.0.1:{port}/slow"));
    source.read_timeout = Duration::from_millis(700);
    let flag = CancelFlag::new();
    let trigger = flag.clone();
    let canceller = thread::spawn(move || {
        thread::sleep(Duration::from_millis(30));
        trigger.cancel();
    });
    let started = Instant::now();
    let res = HttpReader::open_with_cancel(source, &flag);
    canceller.join().expect("canceller");
    let elapsed = started.elapsed();
    let _ = server.join();
    assert!(matches!(res, Err(HttpError::Canceled)));
    assert!(
        elapsed < Duration::from_millis(300),
        "open cancel took {elapsed:?}"
    );
}

#[test]
fn non_http_urls_and_overflowing_seeks_are_rejected() {
    for bad in [
        "file:///etc/passwd",
        "ftp://example.com/video.mp4",
        "data:text/plain,hi",
    ] {
        assert!(
            matches!(
                StreamSource::new(bad).validate(),
                Err(HttpError::InvalidUrl(_))
            ),
            "expected InvalidUrl for {bad}"
        );
    }

    let mut mirrored = StreamSource::new("https://example.com/video.mp4");
    mirrored.mirrors.push("file:///etc/shadow".to_owned());
    assert!(matches!(mirrored.validate(), Err(HttpError::InvalidUrl(_))));

    let server = Loopback::serve(|_| Reply::Bytes {
        body: media(1024),
        ranges: true,
    });
    let mut reader = HttpReader::open(StreamSource::new(server.url("/media"))).expect("opens");
    let err = reader
        .seek(SeekFrom::Start(u64::MAX))
        .expect_err("u64::MAX seek must fail");
    assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
}

#[test]
fn fetch_with_cancel_aborts_retry_backoff_immediately() {
    use std::io::Write;

    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let server = thread::spawn(move || {
        for mut stream in listener.incoming().flatten().take(6) {
            let mut buf = [0u8; 512];
            let _ = stream.read(&mut buf);
            let _ = stream.write_all(
                b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
        }
    });

    let source = StreamSource::new(format!("http://127.0.0.1:{port}/retry"));
    let agent = source.agent();
    let flag = CancelFlag::new();
    let trigger = flag.clone();
    let canceller = thread::spawn(move || {
        thread::sleep(Duration::from_millis(50));
        trigger.cancel();
    });
    let started = Instant::now();
    let err = source
        .fetch_with_cancel(&agent, &source.url, None, 1024, Some(&flag))
        .expect_err("canceled fetch must error");
    canceller.join().expect("canceller");
    let elapsed = started.elapsed();
    // Unblock server accept loop if it exited early.
    let _ = std::net::TcpStream::connect(("127.0.0.1", port));
    drop(server);

    assert!(matches!(err, HttpError::Canceled), "got {err:?}");
    assert!(
        elapsed < Duration::from_millis(400),
        "canceled retry backoff took {elapsed:?}"
    );
}
