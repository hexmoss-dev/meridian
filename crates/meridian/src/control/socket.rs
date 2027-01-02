use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    io::{self, Read, Write},
    net::Shutdown,
    os::unix::{
        fs::PermissionsExt as _,
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use calloop::{
    Interest, LoopHandle, Mode, PostAction, RegistrationToken, channel,
    generic::Generic,
    timer::{TimeoutAction, Timer},
};
use rustix::event::{PollFd, PollFlags, Timespec};
use tracing::{debug, warn};

use super::{EVENT_KINDS, Image, Reply, Response, Subscriber, text};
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
// Bounds concurrent control-socket connections so client floods cannot exhaust
// fds or per-connection buffers (up to MAX_LINE + MAX_OUTBOUND each).
const MAX_CONNECTIONS: usize = 64;
// Caps total active event subscribers so main-loop broadcast fanout stays bounded.
const MAX_SUBSCRIBERS: usize = 64;
// Prevents one connection from exhausting the global subscriber cap.
const MAX_SUBSCRIBERS_PER_CONNECTION: usize = 4;
// Caps concurrent PNG encoder threads and in-flight full-output RGBA buffers.
const MAX_SCREENSHOT_WORKERS: usize = 4;
// Bounds how long a non-subscribing connection may sit idle or stalled
// mid-line so wedged peers cannot hold MAX_CONNECTIONS slots indefinitely.
const IDLE_TIMEOUT: Duration = Duration::from_secs(5);
// Caps lines executed per main-loop turn so pipelined bursts yield to
// rendering between batches instead of starving frames.
const MAX_LINES_PER_TURN: usize = 16;

struct CountedSlot(Rc<Cell<usize>>);

impl CountedSlot {
    fn try_acquire(active: &Rc<Cell<usize>>, limit: usize) -> Option<Self> {
        let count = active.get();
        if count >= limit {
            return None;
        }
        active.set(count + 1);
        Some(Self(Rc::clone(active)))
    }
}

impl Drop for CountedSlot {
    fn drop(&mut self) {
        self.0.set(self.0.get().saturating_sub(1));
    }
}

struct ScreenshotSlot(Arc<AtomicUsize>);

impl ScreenshotSlot {
    fn try_acquire(active: &Arc<AtomicUsize>) -> Option<Self> {
        let mut count = active.load(Ordering::Acquire);
        loop {
            if count >= MAX_SCREENSHOT_WORKERS {
                return None;
            }
            match active.compare_exchange_weak(
                count,
                count + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return Some(Self(Arc::clone(active))),
                Err(observed) => count = observed,
            }
        }
    }
}

impl Drop for ScreenshotSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

#[derive(Debug)]
pub(crate) struct ControlSocket {
    path: PathBuf,
}

impl ControlSocket {
    pub fn listen(path: &Path, handle: &LoopHandle<'static, State>) -> io::Result<Self> {
        // One left behind by a Meridian that crashed would refuse the bind.
        let _ = std::fs::remove_file(path);
        let listener = UnixListener::bind(path)?;
        if let Err(error) = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)) {
            let _ = std::fs::remove_file(path);
            return Err(error);
        }
        listener.set_nonblocking(true)?;
        let connections = Rc::new(Cell::new(0_usize));
        let screenshots = Arc::new(AtomicUsize::new(0));
        handle
            .insert_source(
                Generic::new(listener, Interest::READ, Mode::Level),
                // Uses the state's loop handle instead of owning one: a handle
                // held by a source of its loop would keep the loop alive.
                move |_, listener, state: &mut State| {
                    loop {
                        match listener.accept() {
                            Ok((stream, _)) => {
                                accept(stream, &state.loop_handle, &connections, &screenshots);
                            }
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

const fn peer_decision(peer_uid: u32, own_uid: u32, is_sandboxed: bool) -> bool {
    peer_uid == own_uid && !is_sandboxed
}

fn peer_allowed(stream: &UnixStream) -> bool {
    let Ok(cred) = rustix::net::sockopt::socket_peercred(stream) else {
        return false;
    };
    let peer_uid = cred.uid.as_raw();
    let own_uid = rustix::process::geteuid().as_raw();
    let pid = cred.pid.as_raw_nonzero().get().cast_unsigned();
    peer_decision(peer_uid, own_uid, meridian_desktop::access::sandboxed(pid))
}

fn accept(
    stream: UnixStream,
    handle: &LoopHandle<'static, State>,
    connections: &Rc<Cell<usize>>,
    screenshots: &Arc<AtomicUsize>,
) {
    accept_with(stream, handle, connections, screenshots, peer_allowed);
}

struct ControlConnection {
    writer: ConnectionWriter,
    subscriptions: Rc<Cell<usize>>,
    in_flight: Rc<Cell<usize>>,
    screenshots: Arc<AtomicUsize>,
    slot: Option<CountedSlot>,
    pending: Vec<u8>,
    // How much of `pending` is known to hold no end of line.
    searched: usize,
    hung_up: bool,
    draining: bool,
    closed: bool,
    idle_timeout: Duration,
    deadline: Instant,
    read_token: Option<RegistrationToken>,
    idle_token: Option<RegistrationToken>,
    drain_token: Option<RegistrationToken>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DrainOutcome {
    Idle,
    More,
    Close { kick: bool },
}

struct PendingLine {
    line: String,
    writer: ConnectionWriter,
    subscriptions: Rc<Cell<usize>>,
    in_flight: Rc<Cell<usize>>,
    screenshots: Arc<AtomicUsize>,
}

enum LineStep {
    Line(PendingLine),
    Done(DrainOutcome),
}

fn accept_with(
    stream: UnixStream,
    handle: &LoopHandle<'static, State>,
    connections: &Rc<Cell<usize>>,
    screenshots: &Arc<AtomicUsize>,
    allowed: impl FnOnce(&UnixStream) -> bool,
) {
    accept_with_timeout(
        stream,
        handle,
        connections,
        screenshots,
        IDLE_TIMEOUT,
        allowed,
    );
}

fn accept_with_timeout(
    stream: UnixStream,
    handle: &LoopHandle<'static, State>,
    connections: &Rc<Cell<usize>>,
    screenshots: &Arc<AtomicUsize>,
    idle_timeout: Duration,
    allowed: impl FnOnce(&UnixStream) -> bool,
) {
    if !allowed(&stream) {
        warn!("control connection refused: unauthorized peer");
        return;
    }
    let Some(connection_slot) = CountedSlot::try_acquire(connections, MAX_CONNECTIONS) else {
        warn!("control connection refused: reached limit of {MAX_CONNECTIONS} connections");
        return;
    };
    if let Err(error) = stream.set_nonblocking(true) {
        warn!("control connection refused: {error}");
        return;
    }
    let Ok(writer_stream) = stream.try_clone() else {
        warn!("control connection refused: could not clone stream");
        return;
    };
    let conn = Rc::new(RefCell::new(ControlConnection {
        writer: ConnectionWriter::new(writer_stream),
        subscriptions: Rc::new(Cell::new(0_usize)),
        in_flight: Rc::new(Cell::new(0_usize)),
        screenshots: Arc::clone(screenshots),
        slot: Some(connection_slot),
        pending: Vec::new(),
        searched: 0,
        hung_up: false,
        draining: false,
        closed: false,
        idle_timeout,
        deadline: Instant::now() + idle_timeout,
        read_token: None,
        idle_token: None,
        drain_token: None,
    }));
    let read_conn = Rc::clone(&conn);
    let read_token = match handle.insert_source(
        Generic::new(stream, Interest::READ, Mode::Level),
        move |_, stream, state| Ok(on_readable(&read_conn, stream, state)),
    ) {
        Ok(token) => token,
        Err(error) => {
            warn!("control connection refused: {error}");
            return;
        }
    };
    conn.borrow_mut().read_token = Some(read_token);
    if let Some(idle_token) = arm_idle_timer(&conn, handle, idle_timeout) {
        conn.borrow_mut().idle_token = Some(idle_token);
    } else {
        close_connection(&conn, handle, true);
    }
}

fn on_readable(
    conn: &Rc<RefCell<ControlConnection>>,
    stream: &UnixStream,
    state: &mut State,
) -> PostAction {
    let mut chunk = [0; 4096];
    let mut reader: &UnixStream = stream;
    let mut read = 0;
    // A client may write its requests and hang up at once, and those are still run.
    let hung_up = loop {
        if read >= READ_AT_A_TIME {
            break false;
        }
        match reader.read(&mut chunk) {
            Ok(0) => break true,
            Ok(count) => {
                conn.borrow_mut().pending.extend_from_slice(&chunk[..count]);
                read += count;
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => break false,
            Err(_) => break true,
        }
    };
    if hung_up {
        conn.borrow_mut().hung_up = true;
    }
    match drain_turn(conn, state) {
        DrainOutcome::Idle => PostAction::Continue,
        DrainOutcome::More => {
            if schedule_drain(conn, &state.loop_handle) {
                PostAction::Disable
            } else {
                conn.borrow_mut().read_token = None;
                close_connection(conn, &state.loop_handle, true);
                PostAction::Remove
            }
        }
        DrainOutcome::Close { kick } => {
            conn.borrow_mut().read_token = None;
            close_connection(conn, &state.loop_handle, kick);
            PostAction::Remove
        }
    }
}

fn unfinished_outcome(state: &mut ControlConnection) -> DrainOutcome {
    state.searched = state.pending.len();
    if state.pending.len() > MAX_LINE {
        warn!(
            "control connection closed: a request over {MAX_LINE} bytes, {} so far",
            state.pending.len()
        );
        return DrainOutcome::Close { kick: true };
    }
    if state.hung_up {
        DrainOutcome::Close { kick: false }
    } else {
        DrainOutcome::Idle
    }
}

fn next_pending_line(conn: &Rc<RefCell<ControlConnection>>) -> LineStep {
    let mut state = conn.borrow_mut();
    if state.closed {
        return LineStep::Done(DrainOutcome::Close { kick: false });
    }
    if let Some(end) = state.pending[state.searched..]
        .iter()
        .position(|&byte| byte == b'\n')
        .map(|at| state.searched + at)
    {
        state.searched = 0;
        if end > MAX_LINE {
            warn!("control connection closed: a request over {MAX_LINE} bytes ({end})");
            return LineStep::Done(DrainOutcome::Close { kick: true });
        }
        let raw: Vec<u8> = state.pending.drain(..=end).collect();
        let line = String::from_utf8_lossy(&raw[..end]).into_owned();
        state.deadline = Instant::now() + state.idle_timeout;
        return LineStep::Line(PendingLine {
            line,
            writer: state.writer.clone(),
            subscriptions: Rc::clone(&state.subscriptions),
            in_flight: Rc::clone(&state.in_flight),
            screenshots: Arc::clone(&state.screenshots),
        });
    }
    LineStep::Done(unfinished_outcome(&mut state))
}

fn drain_turn(conn: &Rc<RefCell<ControlConnection>>, state: &mut State) -> DrainOutcome {
    for _ in 0..MAX_LINES_PER_TURN {
        match next_pending_line(conn) {
            LineStep::Line(next) => {
                debug!(request = next.line.as_str(), "control");
                run_line(
                    state,
                    &next.line,
                    &next.writer,
                    &next.subscriptions,
                    &next.in_flight,
                    &next.screenshots,
                );
            }
            LineStep::Done(outcome) => return outcome,
        }
    }
    let mut inner = conn.borrow_mut();
    if inner.closed {
        return DrainOutcome::Close { kick: false };
    }
    if inner.pending[inner.searched..].contains(&b'\n') {
        return DrainOutcome::More;
    }
    unfinished_outcome(&mut inner)
}

fn schedule_drain(
    conn: &Rc<RefCell<ControlConnection>>,
    handle: &LoopHandle<'static, State>,
) -> bool {
    let drain_conn = Rc::clone(conn);
    let Ok(token) =
        handle.insert_source(Timer::immediate(), move |_, (), state| {
            match drain_turn(&drain_conn, state) {
                DrainOutcome::More => TimeoutAction::ToDuration(Duration::ZERO),
                DrainOutcome::Idle => {
                    let read_token = {
                        let mut inner = drain_conn.borrow_mut();
                        inner.draining = false;
                        inner.drain_token = None;
                        inner.read_token
                    };
                    if let Some(token) = read_token
                        && let Err(error) = state.loop_handle.enable(&token)
                    {
                        warn!("control connection closed: could not re-enable reads: {error}");
                        close_connection(&drain_conn, &state.loop_handle, true);
                    }
                    TimeoutAction::Drop
                }
                DrainOutcome::Close { kick } => {
                    drain_conn.borrow_mut().drain_token = None;
                    close_connection(&drain_conn, &state.loop_handle, kick);
                    TimeoutAction::Drop
                }
            }
        })
    else {
        warn!("control connection closed: could not schedule line drain");
        return false;
    };
    let mut inner = conn.borrow_mut();
    inner.draining = true;
    inner.drain_token = Some(token);
    true
}

fn arm_idle_timer(
    conn: &Rc<RefCell<ControlConnection>>,
    handle: &LoopHandle<'static, State>,
    idle_timeout: Duration,
) -> Option<RegistrationToken> {
    let idle_conn = Rc::clone(conn);
    handle
        .insert_source(Timer::from_duration(idle_timeout), move |now, (), state| {
            let action = {
                let mut inner = idle_conn.borrow_mut();
                if inner.closed || inner.subscriptions.get() > 0 {
                    inner.idle_token = None;
                    Some(TimeoutAction::Drop)
                } else if inner.draining || (inner.in_flight.get() > 0 && inner.pending.is_empty())
                {
                    inner.deadline = now + inner.idle_timeout;
                    Some(TimeoutAction::ToInstant(inner.deadline))
                } else if inner.deadline > now {
                    Some(TimeoutAction::ToInstant(inner.deadline))
                } else {
                    inner.idle_token = None;
                    None
                }
            };
            if let Some(action) = action {
                return action;
            }
            warn!("control connection closed: idle or incomplete request timed out");
            close_connection(&idle_conn, &state.loop_handle, true);
            TimeoutAction::Drop
        })
        .inspect_err(|error| warn!("control connection refused: {error}"))
        .ok()
}

fn close_connection(
    conn: &Rc<RefCell<ControlConnection>>,
    handle: &LoopHandle<'static, State>,
    kick: bool,
) {
    let (read_token, idle_token, drain_token, writer) = {
        let mut inner = conn.borrow_mut();
        if inner.closed {
            return;
        }
        inner.closed = true;
        inner.draining = false;
        inner.pending.clear();
        inner.slot = None;
        (
            inner.read_token.take(),
            inner.idle_token.take(),
            inner.drain_token.take(),
            kick.then(|| inner.writer.clone()),
        )
    };
    if let Some(token) = read_token {
        handle.remove(token);
    }
    if let Some(token) = idle_token {
        handle.remove(token);
    }
    if let Some(token) = drain_token {
        handle.remove(token);
    }
    if let Some(writer) = writer {
        writer.close();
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

    fn try_clone_stream(&self) -> io::Result<UnixStream> {
        self.0.borrow().stream.try_clone()
    }

    fn close(&self) {
        let mut outbound = self.0.borrow_mut();
        outbound.queue.closed = true;
        outbound.queue.buf.clear();
        let _ = outbound.stream.shutdown(Shutdown::Both);
    }

    fn is_open(&self) -> bool {
        let mut outbound = self.0.borrow_mut();
        if outbound.queue.closed {
            return false;
        }
        let mut fds = [PollFd::new(&outbound.stream, PollFlags::empty())];
        if rustix::event::poll(&mut fds, Some(&Timespec::default())).is_ok() {
            let revents = fds[0].revents();
            if revents.intersects(PollFlags::HUP | PollFlags::ERR) {
                outbound.queue.closed = true;
                outbound.queue.buf.clear();
                return false;
            }
        }
        true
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

fn subscribe(
    state: &mut State,
    kinds: &[&str],
    writer: &ConnectionWriter,
    subscriptions: &Rc<Cell<usize>>,
) {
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
    state.control_state.subscribers.retain(Subscriber::is_open);
    let Some(subscription_slot) =
        CountedSlot::try_acquire(subscriptions, MAX_SUBSCRIBERS_PER_CONNECTION)
    else {
        writer.send(
            &text::encode(&Response::error(format!(
                "too many event subscriptions on one connection (limit {MAX_SUBSCRIBERS_PER_CONNECTION})"
            ))),
            &state.loop_handle,
        );
        return;
    };
    if state.control_state.subscribers.len() >= MAX_SUBSCRIBERS {
        writer.send(
            &text::encode(&Response::error(format!(
                "too many event subscribers (limit {MAX_SUBSCRIBERS})"
            ))),
            &state.loop_handle,
        );
        return;
    }
    let open_writer = writer.clone();
    let event_writer = writer.clone();
    let handle = state.loop_handle.clone();
    let mut subscriber = Subscriber::with_open(
        kinds,
        move || open_writer.is_open(),
        move |event| {
            let _slot = &subscription_slot;
            let mut line = serde_json::to_vec(event).unwrap_or_default();
            line.push(b'\n');
            event_writer.send_bytes(&line, &handle)
        },
    );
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
        state.control_state.subscribers.push(subscriber);
    }
}

fn send_error(
    reply_writer: &ConnectionWriter,
    loop_handle: &LoopHandle<'static, State>,
    message: String,
) {
    reply_writer.send(&text::encode(&Response::Error(message)), loop_handle);
}

fn start_screenshot_job(
    reply_writer: &ConnectionWriter,
    loop_handle: &LoopHandle<'static, State>,
    screenshots: &Arc<AtomicUsize>,
    register: impl FnOnce(
        channel::Channel<serde_json::Value>,
        ConnectionWriter,
    ) -> Option<RegistrationToken>,
    spawn: impl FnOnce(Box<dyn FnOnce() + Send>) -> io::Result<()>,
    run: impl FnOnce() -> serde_json::Value + Send + 'static,
) {
    let Some(slot) = ScreenshotSlot::try_acquire(screenshots) else {
        send_error(
            reply_writer,
            loop_handle,
            format!("too many screenshots in progress (limit {MAX_SCREENSHOT_WORKERS})"),
        );
        return;
    };
    let (tx, rx) = channel::channel::<serde_json::Value>();
    let Some(token) = register(rx, reply_writer.clone()) else {
        warn!("cannot register screenshot reply channel");
        send_error(
            reply_writer,
            loop_handle,
            "cannot register screenshot reply channel".to_owned(),
        );
        return;
    };
    let written = spawn(Box::new(move || {
        let _slot = slot;
        let _ = tx.send(run());
    }));
    if let Err(error) = written {
        loop_handle.remove(token);
        warn!("cannot write a screenshot: {error}");
        send_error(
            reply_writer,
            loop_handle,
            format!("cannot start screenshot worker: {error}"),
        );
    }
}

fn spawn_screenshot(
    image: Image,
    frame: Option<[i32; 4]>,
    png: text::Png,
    reply_writer: &ConnectionWriter,
    loop_handle: &LoopHandle<'static, State>,
    screenshots: &Arc<AtomicUsize>,
    in_flight: Option<CountedSlot>,
) {
    let text::Png { path, small } = png;
    start_screenshot_job(
        reply_writer,
        loop_handle,
        screenshots,
        |rx, writer_for_reply| {
            let mut in_flight = in_flight;
            loop_handle
                .insert_source(rx, move |event, (), state| {
                    if let channel::Event::Msg(answer) = event {
                        writer_for_reply.send(&answer, &state.loop_handle);
                    }
                    drop(in_flight.take());
                })
                .ok()
        },
        |job| {
            thread::Builder::new()
                .name("screenshot".to_owned())
                .spawn(job)
                .map(drop)
        },
        move || {
            let written = if small {
                image.write_small_png(&path)
            } else {
                image.write_png(&path)
            };
            match written {
                Ok(()) => serde_json::json!({ "ok": true, "path": path, "frame": frame }),
                Err(error) => {
                    text::encode(&Response::Error(format!("{}: {error}", path.display())))
                }
            }
        },
    );
}

fn dispatch_final_request(
    state: &mut State,
    request: super::Request,
    png: Option<text::Png>,
    writer: &ConnectionWriter,
    in_flight: &Rc<Cell<usize>>,
    screenshots: &Arc<AtomicUsize>,
) {
    let Ok(peer) = writer.try_clone_stream() else {
        return;
    };
    let reply_writer = writer.clone();
    let loop_handle = state.loop_handle.clone();
    let screenshots = Arc::clone(screenshots);
    let reply_slot = CountedSlot::try_acquire(in_flight, usize::MAX);
    state.handle_request(
        request,
        Reply::on(peer, move |response| match (response, png) {
            // Encoding a picture of a large display takes long
            // enough to hold everything else up.
            (Response::Screenshot { image, frame }, Some(png)) => {
                spawn_screenshot(
                    image,
                    frame,
                    png,
                    &reply_writer,
                    &loop_handle,
                    &screenshots,
                    reply_slot,
                );
            }
            (response, _) => {
                drop(reply_slot);
                reply_writer.send(&text::encode(&response), &loop_handle);
            }
        }),
    );
}

fn run_line(
    state: &mut State,
    line: &str,
    writer: &ConnectionWriter,
    subscriptions: &Rc<Cell<usize>>,
    in_flight: &Rc<Cell<usize>>,
    screenshots: &Arc<AtomicUsize>,
) {
    let line = line.replace(text::NEWLINE, "\n");
    let words = text::split(&line);
    if let Some((&"event", kinds)) = words.split_first() {
        subscribe(state, kinds, writer, subscriptions);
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
    let mut png = line.png;
    let mut requests = line.requests.into_iter().peekable();
    while let Some(request) = requests.next() {
        if requests.peek().is_some() {
            state.handle_request(request, Reply::new(|_| {}));
        } else {
            dispatch_final_request(state, request, png.take(), writer, in_flight, screenshots);
        }
    }
}

#[cfg(test)]
mod tests;
