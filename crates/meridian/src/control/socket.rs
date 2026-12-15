use std::{
    cell::RefCell,
    collections::VecDeque,
    io::{self, Read, Write},
    os::unix::net::{UnixListener, UnixStream},
    path::{Path, PathBuf},
    rc::Rc,
    thread,
};

use calloop::{Interest, LoopHandle, Mode, PostAction, channel, generic::Generic};
use tracing::{debug, warn};

use super::{EVENT_KINDS, Reply, Response, Subscriber, text};
use crate::state::State;

/// The longest request line taken: a connection sending a longer one is
/// closed so the compositor bounds memory per connection.
const MAX_LINE: usize = 1 << 20;
/// The most read from a connection at a time, so one whose writer keeps
/// it full lets the rest of the session go on between reads.
const READ_AT_A_TIME: usize = 64 << 10;
/// Maximum queued outbound bytes per control connection before dropping a
/// stalled reader (4 MiB covers large `--state` snapshots and event bursts
/// without letting a wedged client grow memory unboundedly).
const MAX_OUTBOUND: usize = 4 << 20;

#[derive(Debug)]
pub(crate) struct ControlSocket {
    path: PathBuf,
}

impl ControlSocket {
    pub fn listen(path: &Path, handle: &LoopHandle<'static, State>) -> io::Result<Self> {
        // One left behind by a Meridian that crashed would refuse the bind.
        let _ = std::fs::remove_file(path);
        let listener = UnixListener::bind(path)?;
        listener.set_nonblocking(true)?;
        handle
            .insert_source(
                Generic::new(listener, Interest::READ, Mode::Level),
                // Uses the state's loop handle instead of owning one: a handle
                // held by a source of its loop would keep the loop alive.
                |_, listener, state: &mut State| {
                    loop {
                        match listener.accept() {
                            Ok((stream, _)) => accept(stream, &state.loop_handle),
                            Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                            Err(error) => return Err(error),
                        }
                    }
                    Ok(PostAction::Continue)
                },
            )
            .map_err(|error| io::Error::other(error.to_string()))?;
        Ok(Self {
            path: path.to_owned(),
        })
    }
}

impl Drop for ControlSocket {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn accept(stream: UnixStream, handle: &LoopHandle<'static, State>) {
    if let Err(error) = stream.set_nonblocking(true) {
        warn!("control connection refused: {error}");
        return;
    }
    let Ok(writer_stream) = stream.try_clone() else {
        warn!("control connection refused: could not clone stream");
        return;
    };
    let writer = ConnectionWriter::new(writer_stream);
    let mut pending = Vec::new();
    // How much of `pending` is known to hold no end of line.
    let mut searched = 0;
    let inserted = handle.insert_source(
        Generic::new(stream, Interest::READ, Mode::Level),
        move |_, stream, state| {
            let mut chunk = [0; 4096];
            let mut reader: &UnixStream = stream;
            let mut read = 0;
            // A client may write its requests and hang up at once, and
            // those are still run.
            let hung_up = loop {
                if read >= READ_AT_A_TIME {
                    break false;
                }
                match reader.read(&mut chunk) {
                    Ok(0) => break true,
                    Ok(count) => {
                        pending.extend_from_slice(&chunk[..count]);
                        read += count;
                    }
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => break false,
                    Err(_) => break true,
                }
            };
            while let Some(end) = pending[searched..]
                .iter()
                .position(|&byte| byte == b'\n')
                .map(|at| searched + at)
            {
                searched = 0;
                let line: Vec<u8> = pending.drain(..=end).collect();
                let line = String::from_utf8_lossy(&line[..end]).into_owned();
                debug!(request = line.as_str(), "control");
                run_line(state, &line, reader, &writer);
            }
            searched = pending.len();
            if pending.len() > MAX_LINE {
                warn!(
                    "control connection closed: a request over {MAX_LINE} bytes, {} so far",
                    pending.len()
                );
                return Ok(PostAction::Remove);
            }
            Ok(if hung_up {
                PostAction::Remove
            } else {
                PostAction::Continue
            })
        },
    );
    if let Err(error) = inserted {
        warn!("control connection refused: {error}");
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QueueState {
    Drained,
    Pending,
    Closed,
}

#[derive(Default)]
struct WriteQueue {
    buf: VecDeque<u8>,
    closed: bool,
}

impl WriteQueue {
    fn enqueue(&mut self, stream: &mut impl Write, bytes: &[u8]) -> QueueState {
        if self.closed {
            return QueueState::Closed;
        }
        if self.buf.len().saturating_add(bytes.len()) > MAX_OUTBOUND {
            self.closed = true;
            self.buf.clear();
            return QueueState::Closed;
        }
        if self.buf.is_empty() {
            let mut written = 0;
            while written < bytes.len() {
                match stream.write(&bytes[written..]) {
                    Ok(0) => {
                        self.closed = true;
                        return QueueState::Closed;
                    }
                    Ok(count) => written += count,
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                        self.buf.extend(&bytes[written..]);
                        return QueueState::Pending;
                    }
                    Err(_) => {
                        self.closed = true;
                        return QueueState::Closed;
                    }
                }
            }
            return QueueState::Drained;
        }
        self.buf.extend(bytes);
        self.flush(stream)
    }

    fn flush(&mut self, stream: &mut impl Write) -> QueueState {
        if self.closed {
            return QueueState::Closed;
        }
        while !self.buf.is_empty() {
            let (head, _) = self.buf.as_slices();
            match stream.write(head) {
                Ok(0) => {
                    self.closed = true;
                    self.buf.clear();
                    return QueueState::Closed;
                }
                Ok(count) => {
                    self.buf.drain(..count);
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    return QueueState::Pending;
                }
                Err(_) => {
                    self.closed = true;
                    self.buf.clear();
                    return QueueState::Closed;
                }
            }
        }
        QueueState::Drained
    }
}

struct Outbound {
    stream: UnixStream,
    queue: WriteQueue,
    flushing: bool,
}

#[derive(Clone)]
struct ConnectionWriter(Rc<RefCell<Outbound>>);

impl ConnectionWriter {
    fn new(stream: UnixStream) -> Self {
        Self(Rc::new(RefCell::new(Outbound {
            stream,
            queue: WriteQueue::default(),
            flushing: false,
        })))
    }

    fn send(&self, response: &serde_json::Value, handle: &LoopHandle<'static, State>) -> bool {
        let mut bytes = response.to_string().into_bytes();
        bytes.push(b'\n');
        self.send_bytes(&bytes, handle)
    }

    fn send_bytes(&self, bytes: &[u8], handle: &LoopHandle<'static, State>) -> bool {
        let (state, stream_clone) = {
            let mut outbound = self.0.borrow_mut();
            let Outbound {
                stream,
                queue,
                flushing,
            } = &mut *outbound;
            let state = queue.enqueue(stream, bytes);
            let clone = if state == QueueState::Pending && !*flushing {
                let Ok(clone) = stream.try_clone() else {
                    queue.closed = true;
                    queue.buf.clear();
                    return false;
                };
                *flushing = true;
                Some(clone)
            } else {
                None
            };
            (state, clone)
        };
        if let Some(clone) = stream_clone
            && !self.register_flush(clone, handle)
        {
            return false;
        }
        state != QueueState::Closed
    }

    fn register_flush(&self, clone: UnixStream, handle: &LoopHandle<'static, State>) -> bool {
        let shared = Rc::clone(&self.0);
        let registered = handle.insert_source(
            Generic::new(clone, Interest::WRITE, Mode::Level),
            move |_, _, _| {
                let mut outbound = shared.borrow_mut();
                let Outbound {
                    stream,
                    queue,
                    flushing,
                } = &mut *outbound;
                match queue.flush(stream) {
                    QueueState::Pending => Ok(PostAction::Continue),
                    QueueState::Drained | QueueState::Closed => {
                        *flushing = false;
                        Ok(PostAction::Remove)
                    }
                }
            },
        );
        if registered.is_err() {
            let mut outbound = self.0.borrow_mut();
            outbound.flushing = false;
            outbound.queue.closed = true;
            outbound.queue.buf.clear();
            return false;
        }
        true
    }
}

fn subscribe(state: &mut State, kinds: &[&str], writer: &ConnectionWriter) {
    let (with_state, kinds): (Vec<&str>, Vec<&str>) =
        kinds.iter().partition(|&&kind| kind == "--state");
    let kinds: Vec<String> = kinds.into_iter().map(str::to_owned).collect();
    if let Some(unknown) = kinds
        .iter()
        .find(|kind| !EVENT_KINDS.contains(&kind.split(':').next().unwrap_or_default()))
    {
        let known = EVENT_KINDS.join(", ");
        writer.send(
            &text::encode(&Response::error(format!(
                "no events {unknown}: there are {known}"
            ))),
            &state.loop_handle,
        );
        return;
    }
    let event_writer = writer.clone();
    let handle = state.loop_handle.clone();
    let mut subscriber = Subscriber::new(kinds, move |event| {
        let mut line = serde_json::to_vec(event).unwrap_or_default();
        line.push(b'\n');
        event_writer.send_bytes(&line, &handle)
    });
    let mut ok = writer.send(&text::encode(&Response::Done), &state.loop_handle);
    if ok && !with_state.is_empty() {
        for event in state.events_of_now() {
            if !subscriber.tell(&event) {
                ok = false;
                break;
            }
        }
    }
    if ok {
        state.subscribers.push(subscriber);
    }
}

fn run_line(state: &mut State, line: &str, asker: &UnixStream, writer: &ConnectionWriter) {
    let line = line.replace(text::NEWLINE, "\n");
    let words = text::split(&line);
    if let Some((&"event", kinds)) = words.split_first() {
        subscribe(state, kinds, writer);
        return;
    }
    let parsed = text::parse(&words, &|matching| state.windows_matching(matching));
    let line = match parsed {
        Ok(line) => line,
        Err(error) => {
            writer.send(
                &text::encode(&Response::Error(error.to_string())),
                &state.loop_handle,
            );
            return;
        }
    };
    let png = line.png;
    let mut requests = line.requests.into_iter().peekable();
    while let Some(request) = requests.next() {
        if requests.peek().is_some() {
            state.handle_request(request, Reply::new(|_| {}));
            continue;
        }
        let png = png.clone();
        let Ok(peer) = asker.try_clone() else {
            return;
        };
        let reply_writer = writer.clone();
        let loop_handle = state.loop_handle.clone();
        state.handle_request(
            request,
            Reply::on(peer, move |response| match (response, png) {
                // Encoding a picture of a large display takes long
                // enough to hold everything else up.
                (Response::Screenshot { image, frame }, Some(text::Png { path, small })) => {
                    let (tx, rx) = channel::channel::<serde_json::Value>();
                    let writer_for_reply = reply_writer.clone();
                    if loop_handle
                        .insert_source(rx, move |event, (), state| {
                            if let channel::Event::Msg(answer) = event {
                                writer_for_reply.send(&answer, &state.loop_handle);
                            }
                        })
                        .is_err()
                    {
                        warn!("cannot register screenshot reply channel");
                        return;
                    }
                    let written = thread::Builder::new().name("screenshot".to_owned()).spawn(
                        move || {
                            let written = if small {
                                image.write_small_png(&path)
                            } else {
                                image.write_png(&path)
                            };
                            let answer = match written {
                                Ok(()) => {
                                    serde_json::json!({ "ok": true, "path": path, "frame": frame })
                                }
                                Err(error) => text::encode(&Response::Error(format!(
                                    "{}: {error}",
                                    path.display()
                                ))),
                            };
                            let _ = tx.send(answer);
                        },
                    );
                    if let Err(error) = written {
                        warn!("cannot write a screenshot: {error}");
                    }
                }
                (response, _) => {
                    reply_writer.send(&text::encode(&response), &loop_handle);
                }
            }),
        );
    }
}

#[cfg(test)]
mod tests {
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
}
