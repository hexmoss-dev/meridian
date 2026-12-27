use std::{
    cell::RefCell,
    io::{ErrorKind, Read, Write},
    os::unix::net::UnixStream,
    rc::Rc,
    thread,
    time::{Duration, Instant},
};

use wayland_client::{
    Connection, Dispatch, DispatchError, QueueHandle,
    backend::WaylandError,
    protocol::wl_callback::{self, WlCallback},
};

use super::{
    CANVAS_MAX_VERSION, CANVAS_MIN_VERSION, dispatch_lost, dispatch_until, flush_or_arm,
    negotiated_canvas_version,
};

struct SyncState {
    done: bool,
}

impl Dispatch<WlCallback, bool> for SyncState {
    fn event(
        state: &mut Self,
        _: &WlCallback,
        event: wl_callback::Event,
        is_last: &bool,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_callback::Event::Done { .. } = event
            && *is_last
        {
            state.done = true;
        }
    }
}

fn sync_done_reply(cb_id: u32) -> [u8; 24] {
    let mut reply = [0u8; 24];
    // wl_callback@cb_id.done(0)
    reply[0..4].copy_from_slice(&cb_id.to_ne_bytes());
    reply[4..8].copy_from_slice(&(12u32 << 16).to_ne_bytes());
    // wl_display@1.delete_id(cb_id)
    reply[12..16].copy_from_slice(&1u32.to_ne_bytes());
    reply[16..20].copy_from_slice(&((12u32 << 16) | 1).to_ne_bytes());
    reply[20..24].copy_from_slice(&cb_id.to_ne_bytes());
    reply
}

#[test]
fn dispatch_until_retries_flush_on_would_block() {
    let (client, mut server) = UnixStream::pair().expect("socketpair");
    let connection = Connection::from_socket(client).expect("wayland connection");
    let mut queue = connection.new_event_queue::<SyncState>();
    let handle = queue.handle();
    let display = connection.display();

    // Fill the client->server Unix socket buffer until flush hits WouldBlock.
    let mut blocked = false;
    let mut sent = 0usize;
    for _ in 0..400 {
        for _ in 0..256 {
            display.sync(&handle, false);
            sent += 1;
        }
        match connection.flush() {
            Ok(()) => {}
            Err(WaylandError::Io(io)) if io.kind() == ErrorKind::WouldBlock => {
                blocked = true;
                break;
            }
            Err(error) => panic!("unexpected flush error: {error}"),
        }
    }
    assert!(
        blocked,
        "expected socket buffer to fill and return WouldBlock"
    );

    // Queue one final sync whose callback id we will answer after draining.
    display.sync(&handle, true);
    sent += 1;
    let expected_bytes = sent * 12;

    let responder = thread::spawn(move || {
        thread::sleep(Duration::from_millis(15));
        let mut received = Vec::with_capacity(expected_bytes);
        let mut chunk = [0u8; 8192];
        while received.len() < expected_bytes {
            let n = server.read(&mut chunk).expect("server read");
            if n == 0 {
                return;
            }
            received.extend_from_slice(&chunk[..n]);
        }
        let last_offset = expected_bytes - 12;
        let last_cb_id = u32::from_ne_bytes(
            received[last_offset + 8..last_offset + 12]
                .try_into()
                .unwrap(),
        );
        let reply = sync_done_reply(last_cb_id);
        let _ = server.write_all(&reply);
        // Keep the peer open until the client finishes dispatching and drops its socket.
        let _ = server.read(&mut [0u8; 1]);
    });

    let mut state = SyncState { done: false };
    let result = dispatch_until(&connection, &mut queue, &mut state, |s| s.done);
    drop(display);
    drop(handle);
    drop(queue);
    drop(connection);
    responder.join().expect("responder thread");
    result.expect("dispatch_until must retry flush on WouldBlock");
    assert!(state.done);
}

#[test]
fn dispatch_until_reads_buffered_event_on_peer_hup() {
    let (client, mut server) = UnixStream::pair().expect("socketpair");
    let connection = Connection::from_socket(client).expect("wayland connection");
    let mut queue = connection.new_event_queue::<SyncState>();
    let handle = queue.handle();
    let display = connection.display();

    display.sync(&handle, true);
    connection.flush().expect("initial sync flushes");
    let mut request = [0u8; 12];
    server.read_exact(&mut request).expect("server reads sync");
    let cb_id = u32::from_ne_bytes(request[8..12].try_into().unwrap());

    let reply = sync_done_reply(cb_id);
    server.write_all(&reply).expect("server writes reply");
    drop(server);

    let mut state = SyncState { done: false };
    dispatch_until(&connection, &mut queue, &mut state, |s| s.done)
        .expect("dispatch_until should read the buffered event even after peer HUP");
    assert!(state.done);
}

#[test]
fn flush_or_arm_retries_on_writable_after_would_block() {
    let mut main_loop = meridian_loop::Loop::new().expect("event loop");
    let (client, mut server) = UnixStream::pair().expect("socketpair");
    let connection = Connection::from_socket(client).expect("wayland connection");
    let queue = connection.new_event_queue::<SyncState>();
    let handle = queue.handle();
    let display = connection.display();

    let writing = Rc::new(RefCell::new(None));
    let mut sent = 0usize;
    for _ in 0..400 {
        for _ in 0..256 {
            display.sync(&handle, false);
            sent += 1;
        }
        flush_or_arm(&connection, &writing, || {});
        if writing.borrow().is_some() {
            break;
        }
    }
    assert!(
        writing.borrow().is_some(),
        "expected flush_or_arm to register writable retry source on WouldBlock"
    );

    let expected_bytes = sent * 12;
    let reader = thread::spawn(move || {
        let mut total = 0usize;
        let mut chunk = [0u8; 8192];
        while total < expected_bytes {
            let n = server.read(&mut chunk).expect("server read");
            if n == 0 {
                break;
            }
            total += n;
        }
        total
    });

    let deadline = Instant::now() + Duration::from_secs(2);
    while writing.borrow().is_some() && Instant::now() < deadline {
        main_loop
            .turn(Some(Duration::from_millis(20)))
            .expect("loop turn");
    }
    assert!(
        writing.borrow().is_none(),
        "writable callback must clear writing slot after flushing"
    );
    drop(display);
    drop(handle);
    drop(queue);
    drop(connection);
    let received = reader.join().expect("reader thread");
    assert_eq!(received, expected_bytes);
}

#[test]
fn canvas_manager_version_check_rejects_older_wire_and_clamps_newer() {
    const {
        assert!(CANVAS_MIN_VERSION >= 15);
        assert!(CANVAS_MAX_VERSION >= 15);
        assert!(CANVAS_MAX_VERSION >= CANVAS_MIN_VERSION);
    }
    assert_eq!(negotiated_canvas_version(0), None);
    assert_eq!(negotiated_canvas_version(CANVAS_MIN_VERSION - 1), None);
    assert_eq!(
        negotiated_canvas_version(CANVAS_MIN_VERSION),
        Some(CANVAS_MIN_VERSION)
    );
    assert_eq!(
        negotiated_canvas_version(CANVAS_MAX_VERSION),
        Some(CANVAS_MAX_VERSION)
    );
    assert_eq!(
        negotiated_canvas_version(CANVAS_MAX_VERSION + 5),
        Some(CANVAS_MAX_VERSION)
    );
}

#[test]
fn dispatch_lost_recognizes_protocol_and_disconnect_errors() {
    let (client, mut server) = UnixStream::pair().expect("socketpair");
    let connection = Connection::from_socket(client).expect("wayland connection");
    let mut error_msg = [0u8; 24];
    // wl_display@1.error(object_id=1, code=1, message="bad\0")
    error_msg[0..4].copy_from_slice(&1u32.to_ne_bytes());
    error_msg[4..8].copy_from_slice(&(24u32 << 16).to_ne_bytes());
    error_msg[8..12].copy_from_slice(&1u32.to_ne_bytes());
    error_msg[12..16].copy_from_slice(&1u32.to_ne_bytes());
    error_msg[16..20].copy_from_slice(&4u32.to_ne_bytes());
    error_msg[20..24].copy_from_slice(b"bad\0");
    server.write_all(&error_msg).expect("server writes error");
    let backend_error = connection
        .prepare_read()
        .expect("read guard")
        .read()
        .expect_err("protocol error must fail read");
    let protocol = DispatchError::Backend(backend_error);
    assert!(dispatch_lost(&protocol));

    let eof = DispatchError::Backend(WaylandError::Io(std::io::Error::new(
        ErrorKind::UnexpectedEof,
        "peer closed",
    )));
    assert!(dispatch_lost(&eof));

    let would_block = DispatchError::Backend(WaylandError::Io(std::io::Error::new(
        ErrorKind::WouldBlock,
        "try again",
    )));
    assert!(!dispatch_lost(&would_block));
}
