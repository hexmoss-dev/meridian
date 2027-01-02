use std::io::ErrorKind;

use super::*;

struct FlakyWriter {
    written: Vec<u8>,
    max_chunk: usize,
    fail_next: Option<ErrorKind>,
}

impl FlakyWriter {
    fn new(max_chunk: usize) -> Self {
        Self {
            written: Vec::new(),
            max_chunk,
            fail_next: None,
        }
    }
}

impl Write for FlakyWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if let Some(kind) = self.fail_next.take() {
            return Err(io::Error::from(kind));
        }
        if self.max_chunk == 0 {
            return Err(io::Error::from(ErrorKind::WouldBlock));
        }
        let take = buf.len().min(self.max_chunk);
        self.written.extend_from_slice(&buf[..take]);
        Ok(take)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn write_queue_buffers_partial_and_wouldblock_writes_without_truncation() {
    let mut queue = WriteQueue::default();
    let mut writer = FlakyWriter::new(0);

    assert_eq!(
        queue.enqueue(&mut writer, b"{\"ok\":true}\n"),
        QueueState::Pending
    );
    assert_eq!(
        queue.enqueue(&mut writer, b"{\"event\":\"one\"}\n"),
        QueueState::Pending
    );
    assert_eq!(writer.written, b"");

    writer.max_chunk = 5;
    writer.fail_next = Some(ErrorKind::Interrupted);
    assert_eq!(queue.flush(&mut writer), QueueState::Drained);
    assert_eq!(writer.written, b"{\"ok\":true}\n{\"event\":\"one\"}\n");
}

#[test]
fn write_queue_closes_on_cap_overflow_and_hard_error() {
    let mut capped = WriteQueue::default();
    let mut blocked = FlakyWriter::new(0);
    let chunk = vec![b'a'; MAX_OUTBOUND];
    assert_eq!(capped.enqueue(&mut blocked, &chunk), QueueState::Pending);
    assert_eq!(capped.enqueue(&mut blocked, b"x"), QueueState::Closed);
    assert!(capped.buf.is_empty());
    assert_eq!(capped.enqueue(&mut blocked, b"y"), QueueState::Closed);

    let mut errored = WriteQueue::default();
    let mut broken = FlakyWriter::new(16);
    broken.fail_next = Some(ErrorKind::BrokenPipe);
    assert_eq!(errored.enqueue(&mut broken, b"hello"), QueueState::Closed);
}

#[test]
fn nonblocking_socket_drains_large_burst_via_write_queue() {
    let (mut server, mut client) = UnixStream::pair().expect("socket pair");
    server.set_nonblocking(true).expect("nonblocking server");
    client.set_nonblocking(true).expect("nonblocking client");

    let mut queue = WriteQueue::default();
    let line = format!("{{\"event\":\"burst\",\"pad\":\"{}\"}}\n", "z".repeat(4096));
    let mut expected = Vec::new();
    let mut hit_pending = false;
    for _ in 0..256 {
        expected.extend_from_slice(line.as_bytes());
        match queue.enqueue(&mut server, line.as_bytes()) {
            QueueState::Pending => hit_pending = true,
            QueueState::Drained => {}
            QueueState::Closed => panic!("queue closed unexpectedly"),
        }
    }
    assert!(hit_pending, "burst should exercise WouldBlock buffering");

    let mut received = Vec::new();
    let mut buf = [0_u8; 8192];
    while received.len() < expected.len() {
        match client.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => received.extend_from_slice(&buf[..n]),
            Err(error) if error.kind() == ErrorKind::WouldBlock => {}
            Err(error) => panic!("read failed: {error}"),
        }
        assert_ne!(queue.flush(&mut server), QueueState::Closed);
    }
    assert_eq!(received, expected);
}

fn test_state() -> (calloop::EventLoop<'static, State>, State) {
    let mut event_loop = calloop::EventLoop::try_new().expect("event loop");
    let config = crate::config::Config {
        backend: crate::config::BackendKind::Headless { outputs: 1 },
        output_size: Some(crate::geometry::Size::from((64, 48))),
        settings: crate::config::SettingsSource::Fixed,
        ..crate::config::Config::default()
    };
    let state = State::new(&config, &mut event_loop, false).expect("headless state");
    (event_loop, state)
}

fn dispatch_rounds(
    event_loop: &mut calloop::EventLoop<'static, State>,
    state: &mut State,
    rounds: usize,
) {
    for _ in 0..rounds {
        event_loop
            .dispatch(Some(std::time::Duration::from_millis(2)), state)
            .expect("dispatch");
    }
}

fn drain_client_now(stream: &mut UnixStream) -> (Vec<u8>, bool) {
    let mut out = Vec::new();
    let mut buf = [0_u8; 4096];
    let mut closed = false;
    loop {
        match stream.read(&mut buf) {
            Ok(0) => {
                closed = true;
                break;
            }
            Ok(n) => out.extend_from_slice(&buf[..n]),
            Err(error) if error.kind() == ErrorKind::WouldBlock => break,
            Err(error)
                if matches!(
                    error.kind(),
                    ErrorKind::ConnectionReset | ErrorKind::BrokenPipe
                ) =>
            {
                closed = true;
                break;
            }
            Err(error) => panic!("read failed: {error}"),
        }
    }
    (out, closed)
}

fn read_available(
    stream: &mut UnixStream,
    event_loop: &mut calloop::EventLoop<'static, State>,
    state: &mut State,
) -> (Vec<u8>, bool) {
    let mut out = Vec::new();
    let mut closed = false;
    for _ in 0..20 {
        dispatch_rounds(event_loop, state, 1);
        let (chunk, chunk_closed) = drain_client_now(stream);
        out.extend_from_slice(&chunk);
        closed |= chunk_closed;
        if closed || out.ends_with(b"\n") {
            break;
        }
    }
    (out, closed)
}

#[test]
fn listen_sets_socket_permissions_to_0600() {
    rustix::process::umask(rustix::fs::Mode::from_raw_mode(0o022));
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("control.sock");
    let (event_loop, _state) = test_state();
    let _socket = ControlSocket::listen(&path, &event_loop.handle()).expect("listen");

    let mode = std::fs::metadata(&path)
        .expect("socket metadata")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600, "control socket must have 0o600 permissions");
}

#[test]
fn newline_terminated_oversized_line_is_rejected_without_running() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("control.sock");
    let (mut event_loop, mut state) = test_state();
    let _socket = ControlSocket::listen(&path, &event_loop.handle()).expect("listen");

    let mut client = UnixStream::connect(&path).expect("connect");
    client.set_nonblocking(true).expect("nonblocking");
    let mut oversized = b"version".to_vec();
    oversized.resize(MAX_LINE + 1, b' ');
    oversized.push(b'\n');

    let mut written = 0;
    while written < oversized.len() {
        match client.write(&oversized[written..]) {
            Ok(0) => break,
            Ok(n) => written += n,
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                dispatch_rounds(&mut event_loop, &mut state, 1);
            }
            Err(error) if error.kind() == ErrorKind::BrokenPipe => break,
            Err(error) => panic!("write failed: {error}"),
        }
    }
    let (reply, closed) = read_available(&mut client, &mut event_loop, &mut state);
    assert!(
        closed && reply.is_empty(),
        "oversized line must close connection without running, closed={closed} reply={:?}",
        String::from_utf8_lossy(&reply)
    );
}

#[test]
fn connections_past_cap_are_rejected_and_release_on_disconnect() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("control.sock");
    let (mut event_loop, mut state) = test_state();
    let _socket = ControlSocket::listen(&path, &event_loop.handle()).expect("listen");

    let mut held = Vec::new();
    for _ in 0..64 {
        let stream = UnixStream::connect(&path).expect("connect within cap");
        stream.set_nonblocking(true).expect("nonblocking");
        held.push(stream);
    }
    dispatch_rounds(&mut event_loop, &mut state, 4);

    let mut extra = UnixStream::connect(&path).expect("connect past cap");
    extra.set_nonblocking(true).expect("nonblocking");
    let _ = extra.write_all(b"version\n");
    let (reply, closed) = read_available(&mut extra, &mut event_loop, &mut state);
    assert!(
        closed && reply.is_empty(),
        "65th connection must be rejected, closed={closed} reply={:?}",
        String::from_utf8_lossy(&reply)
    );

    drop(held.pop());
    dispatch_rounds(&mut event_loop, &mut state, 4);

    let mut recovered = UnixStream::connect(&path).expect("connect after release");
    recovered.set_nonblocking(true).expect("nonblocking");
    recovered.write_all(b"version\n").expect("write");
    let (reply, _) = read_available(&mut recovered, &mut event_loop, &mut state);
    assert!(
        String::from_utf8_lossy(&reply).contains("\"ok\":true"),
        "connection slot must release on disconnect, got {:?}",
        String::from_utf8_lossy(&reply)
    );
}

#[test]
fn subscriptions_are_capped_per_connection_and_globally() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("control.sock");
    let (mut event_loop, mut state) = test_state();
    let _socket = ControlSocket::listen(&path, &event_loop.handle()).expect("listen");

    let mut first = UnixStream::connect(&path).expect("connect");
    first.set_nonblocking(true).expect("nonblocking");
    for index in 0..5 {
        first.write_all(b"event window\n").expect("subscribe");
        let (reply, _) = read_available(&mut first, &mut event_loop, &mut state);
        let text = String::from_utf8_lossy(&reply);
        if index < 4 {
            assert!(text.contains("\"ok\":true"), "sub {index}: {text}");
        } else {
            assert!(
                text.contains("\"ok\":false"),
                "5th subscription on one connection must fail: {text}"
            );
        }
    }
    assert_eq!(state.control_state.subscribers.len(), 4);

    let mut clients = vec![first];
    for _ in 1..16 {
        let mut client = UnixStream::connect(&path).expect("connect");
        client.set_nonblocking(true).expect("nonblocking");
        for _ in 0..4 {
            client.write_all(b"event window\n").expect("subscribe");
            let (reply, _) = read_available(&mut client, &mut event_loop, &mut state);
            assert!(String::from_utf8_lossy(&reply).contains("\"ok\":true"));
        }
        clients.push(client);
    }
    assert_eq!(state.control_state.subscribers.len(), 64);

    let mut overflow = UnixStream::connect(&path).expect("connect");
    overflow.set_nonblocking(true).expect("nonblocking");
    overflow.write_all(b"event window\n").expect("subscribe");
    let (reply, _) = read_available(&mut overflow, &mut event_loop, &mut state);
    assert!(
        String::from_utf8_lossy(&reply).contains("\"ok\":false"),
        "65th global subscriber must fail: {}",
        String::from_utf8_lossy(&reply)
    );
    assert_eq!(state.control_state.subscribers.len(), 64);

    // Dropping a client prunes its closed subscribers and frees slots.
    drop(clients.pop());
    dispatch_rounds(&mut event_loop, &mut state, 4);
    overflow.write_all(b"event window\n").expect("resubscribe");
    let (reply, _) = read_available(&mut overflow, &mut event_loop, &mut state);
    assert!(
        String::from_utf8_lossy(&reply).contains("\"ok\":true"),
        "pruned closed subscribers must free global slots: {}",
        String::from_utf8_lossy(&reply)
    );
}

#[test]
fn screenshot_slot_caps_concurrent_workers_and_releases_on_drop() {
    let active = Arc::new(AtomicUsize::new(0));
    let mut held = Vec::new();
    for _ in 0..MAX_SCREENSHOT_WORKERS {
        held.push(ScreenshotSlot::try_acquire(&active).expect("slot within cap"));
    }
    assert!(
        ScreenshotSlot::try_acquire(&active).is_none(),
        "screenshot worker past cap must be rejected"
    );
    drop(held.pop());
    let recovered = ScreenshotSlot::try_acquire(&active).expect("slot released on drop");
    drop(recovered);
    drop(held);
    assert_eq!(active.load(Ordering::Acquire), 0);
}

#[test]
fn screenshot_job_replies_with_error_when_channel_or_worker_start_fails() {
    let (mut event_loop, mut state) = test_state();
    let handle = event_loop.handle();
    let screenshots = Arc::new(AtomicUsize::new(0));

    let (server, mut client) = UnixStream::pair().expect("unix stream pair");
    server.set_nonblocking(true).expect("nonblocking");
    client.set_nonblocking(true).expect("nonblocking");
    let writer = ConnectionWriter::new(server);

    start_screenshot_job(
        &writer,
        &handle,
        &screenshots,
        |_, _| None,
        |_| Ok(()),
        || serde_json::json!({ "ok": true }),
    );
    let (reply, _) = read_available(&mut client, &mut event_loop, &mut state);
    let text = String::from_utf8_lossy(&reply);
    assert!(
        text.contains("\"ok\":false") && text.contains("reply channel"),
        "channel registration failure must send error reply: {text}"
    );
    assert_eq!(screenshots.load(Ordering::Acquire), 0);

    start_screenshot_job(
        &writer,
        &handle,
        &screenshots,
        |rx, writer_for_reply| {
            handle
                .insert_source(rx, move |event, (), state| {
                    if let channel::Event::Msg(answer) = event {
                        writer_for_reply.send(&answer, &state.loop_handle);
                    }
                })
                .ok()
        },
        |_| Err(io::Error::other("thread limit")),
        || serde_json::json!({ "ok": true }),
    );
    let (reply, _) = read_available(&mut client, &mut event_loop, &mut state);
    let text = String::from_utf8_lossy(&reply);
    assert!(
        text.contains("\"ok\":false") && text.contains("thread limit"),
        "worker spawn failure must send error reply: {text}"
    );
    assert_eq!(screenshots.load(Ordering::Acquire), 0);
}

#[test]
fn peer_gate_rejects_mismatched_uid_and_sandboxed_peers_and_closes_stream() {
    assert!(peer_decision(1000, 1000, false));
    assert!(!peer_decision(1001, 1000, false));
    assert!(!peer_decision(0, 1000, false));
    assert!(!peer_decision(1000, 1000, true));

    let (server, mut client) = UnixStream::pair().expect("socket pair");
    assert!(peer_allowed(&server));

    let event_loop: calloop::EventLoop<'static, State> =
        calloop::EventLoop::try_new().expect("event loop");
    let connections = Rc::new(Cell::new(0_usize));
    let screenshots = Arc::new(AtomicUsize::new(0));
    client.write_all(b"version\n").expect("write version");
    accept_with(
        server,
        &event_loop.handle(),
        &connections,
        &screenshots,
        |_| false,
    );
    assert_eq!(connections.get(), 0);

    let mut reply = Vec::new();
    let result = client.read_to_end(&mut reply);
    assert!(
        matches!(result, Ok(0))
            || matches!(&result, Err(err) if err.kind() == ErrorKind::ConnectionReset),
        "rejected peer must close without reply, got {result:?}"
    );
    assert_eq!(reply, b"");
}

#[test]
fn stalled_partial_line_connections_time_out_and_release_slots() {
    let (mut event_loop, mut state) = test_state();
    let handle = event_loop.handle();
    let connections = Rc::new(Cell::new(0_usize));
    let screenshots = Arc::new(AtomicUsize::new(0));
    let timeout = std::time::Duration::from_millis(60);

    let mut stalled = Vec::new();
    for index in 0..MAX_CONNECTIONS {
        let (server, mut client) = UnixStream::pair().expect("socket pair");
        client.set_nonblocking(true).expect("nonblocking");
        if index % 2 == 0 {
            client.write_all(b"window").expect("partial line");
        }
        accept_with_timeout(server, &handle, &connections, &screenshots, timeout, |_| {
            true
        });
        stalled.push(client);
    }
    dispatch_rounds(&mut event_loop, &mut state, 2);
    assert_eq!(connections.get(), MAX_CONNECTIONS);

    std::thread::sleep(std::time::Duration::from_millis(120));
    dispatch_rounds(&mut event_loop, &mut state, 4);
    assert_eq!(
        connections.get(),
        0,
        "stalled idle/partial-line connections must time out and release slots"
    );
    for client in &mut stalled {
        let (_, closed) = drain_client_now(client);
        assert!(closed, "timed-out client socket must be closed");
    }
}

#[test]
fn event_subscriber_stays_open_past_idle_timeout() {
    let (mut event_loop, mut state) = test_state();
    let handle = event_loop.handle();
    let connections = Rc::new(Cell::new(0_usize));
    let screenshots = Arc::new(AtomicUsize::new(0));
    let timeout = std::time::Duration::from_millis(60);

    let (server, mut client) = UnixStream::pair().expect("socket pair");
    client.set_nonblocking(true).expect("nonblocking");
    accept_with_timeout(server, &handle, &connections, &screenshots, timeout, |_| {
        true
    });
    client.write_all(b"event window\n").expect("subscribe");
    let (reply, closed) = read_available(&mut client, &mut event_loop, &mut state);
    assert!(!closed && String::from_utf8_lossy(&reply).contains("\"ok\":true"));

    std::thread::sleep(std::time::Duration::from_millis(120));
    dispatch_rounds(&mut event_loop, &mut state, 4);
    let (_, sub_closed) = drain_client_now(&mut client);
    assert!(
        !sub_closed,
        "active subscriber must stay connected past idle timeout"
    );
    assert_eq!(connections.get(), 1);
}

#[test]
fn pipelined_burst_caps_lines_per_turn_and_drains_remaining_lines() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("control.sock");
    let (mut event_loop, mut state) = test_state();
    let _socket = ControlSocket::listen(&path, &event_loop.handle()).expect("listen");

    let mut client = UnixStream::connect(&path).expect("connect");
    client.set_nonblocking(true).expect("nonblocking");
    dispatch_rounds(&mut event_loop, &mut state, 2);

    let total = MAX_LINES_PER_TURN * 2 + 8;
    let payload = "version\n".repeat(total);
    client.write_all(payload.as_bytes()).expect("write burst");

    // One event-loop turn must execute at most MAX_LINES_PER_TURN commands.
    event_loop
        .dispatch(Some(std::time::Duration::from_millis(10)), &mut state)
        .expect("single turn");
    let (first_chunk, closed) = drain_client_now(&mut client);
    assert!(!closed, "connection must stay open while draining burst");
    let first_lines = first_chunk.split(|&b| b == b'\n').count().saturating_sub(1);
    assert_eq!(
        first_lines, MAX_LINES_PER_TURN,
        "one turn must process exactly MAX_LINES_PER_TURN lines, got {first_lines}"
    );

    let mut all = first_chunk;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while all.split(|&b| b == b'\n').count().saturating_sub(1) < total {
        assert!(
            std::time::Instant::now() < deadline,
            "timed out draining remaining lines"
        );
        dispatch_rounds(&mut event_loop, &mut state, 1);
        let (more, _) = drain_client_now(&mut client);
        all.extend_from_slice(&more);
    }
    let text = String::from_utf8_lossy(&all);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), total);
    assert!(lines.iter().all(|line| line.contains("\"ok\":true")));
}
