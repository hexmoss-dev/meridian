use std::{
    os::{fd::OwnedFd, unix::net::UnixStream},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use calloop::EventLoop;
use meridian_protocols::input_capture::client::{
    meridian_input_capture_session_v1::{self, MeridianInputCaptureSessionV1},
    meridian_input_capture_v1::{Capability as ClientCapability, MeridianInputCaptureV1},
};
use wayland_client::{
    Connection, Dispatch, EventQueue, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::wl_registry::WlRegistry,
};

use super::*;
use crate::outputs::tests::headless_state_with;

const SESSION_LIMIT: usize = 64;
const BARRIER_LIMIT: usize = 64;
const RECEIVERS_PER_SESSION: usize = 8;
const TOTAL_RECEIVERS: usize = 64;

fn outputs() -> Vec<Rectangle<i32, Logical>> {
    vec![
        Rectangle::new((0, 0).into(), (1920, 1080).into()),
        Rectangle::new((1920, 0).into(), (1920, 1080).into()),
    ]
}

fn valid(a: (i32, i32), b: (i32, i32)) -> bool {
    barrier(1, a.into(), b.into(), &outputs()).is_some()
}

#[test]
fn barriers_lie_on_the_outer_edges_of_one_output() {
    assert!(valid((0, 0), (1919, 0)));
    assert!(valid((0, 1080), (1919, 1080)));
    assert!(valid((1920, 0), (3839, 0)));
    assert!(valid((0, 0), (0, 1079)));
    assert!(valid((3840, 0), (3840, 1079)));
}

#[test]
fn barriers_between_outputs_across_them_or_off_them_are_refused() {
    assert!(!valid((1920, 0), (1920, 1079)));
    assert!(!valid((0, 0), (3839, 0)));
    assert!(!valid((0, 0), (0, 1080)));
    assert!(!valid((0, 500), (1919, 500)));
    assert!(!valid((0, 0), (10, 10)));
}

#[test]
fn crossing_the_right_edge_crosses_its_barrier() {
    let edge = barrier(1, (3840, 0).into(), (3840, 1079).into(), &outputs()).unwrap();
    assert!(edge.crossed((3839.0, 500.0).into(), (3845.0, 502.0).into()));
    assert!(!edge.crossed((3839.0, 500.0).into(), (3830.0, 502.0).into()));
    let short = barrier(1, (3840, 0).into(), (3840, 99).into(), &outputs()).unwrap();
    assert!(!short.crossed((3839.0, 500.0).into(), (3845.0, 502.0).into()));
}

#[test]
fn barriers_with_extreme_coordinates_are_refused_without_overflow() {
    assert!(!valid((0, i32::MIN), (0, i32::MAX)));
    assert!(!valid((i32::MIN, 0), (i32::MAX, 0)));
    assert!(!valid((0, 0), (0, i32::MAX)));
    assert!(!valid((i32::MIN, 0), (i32::MIN, 100)));
    assert!(!valid((i32::MAX, 0), (i32::MAX, 100)));
}

#[derive(Default)]
struct CapturePeerData {
    refused: Vec<u32>,
    barriers_done: usize,
    connections: Vec<OwnedFd>,
    activated: Vec<(u32, u32, f64, f64)>,
    deactivated: Vec<(u32, f64, f64)>,
    failed: usize,
}

impl Dispatch<WlRegistry, GlobalListContents> for CapturePeerData {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wayland_client::protocol::wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<MeridianInputCaptureV1, ()> for CapturePeerData {
    fn event(
        _: &mut Self,
        _: &MeridianInputCaptureV1,
        _: meridian_protocols::input_capture::client::meridian_input_capture_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<MeridianInputCaptureSessionV1, ()> for CapturePeerData {
    fn event(
        data: &mut Self,
        _: &MeridianInputCaptureSessionV1,
        event: meridian_input_capture_session_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use meridian_input_capture_session_v1::Event;
        match event {
            Event::BarrierRefused { barrier_id } => data.refused.push(barrier_id),
            Event::BarriersDone => data.barriers_done += 1,
            Event::Connection { fd } => data.connections.push(fd),
            Event::Activated {
                activation_id,
                barrier_id,
                x,
                y,
            } => data.activated.push((activation_id, barrier_id, x, y)),
            Event::Deactivated {
                activation_id,
                x,
                y,
            } => data.deactivated.push((activation_id, x, y)),
            Event::Failed => data.failed += 1,
            _ => {}
        }
    }
}

struct CapturePeer {
    queue: EventQueue<CapturePeerData>,
    data: CapturePeerData,
    manager: MeridianInputCaptureV1,
}

impl CapturePeer {
    fn connect(stream: UnixStream) -> Self {
        let conn = Connection::from_socket(stream).expect("connection");
        let (globals, queue) = registry_queue_init::<CapturePeerData>(&conn).expect("registry");
        let qh = queue.handle();
        let manager = globals
            .bind(&qh, 1..=1, ())
            .expect("meridian_input_capture_v1");
        Self {
            queue,
            data: CapturePeerData::default(),
            manager,
        }
    }

    fn create_session(&self) -> MeridianInputCaptureSessionV1 {
        self.manager
            .create_session(ClientCapability::all(), &self.queue.handle(), ())
    }

    fn roundtrip(&mut self, label: &str) {
        self.queue.roundtrip(&mut self.data).expect(label);
    }
}

fn recv_turn<T>(
    state: &mut State,
    event_loop: &mut EventLoop<'static, State>,
    rx: &mpsc::Receiver<T>,
) -> T {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(value) = rx.try_recv() {
            return value;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting on input capture test"
        );
        state
            .turn(event_loop, Some(Duration::from_millis(5)))
            .expect("turn");
    }
}

fn step<T>(step_tx: &mpsc::Sender<T>, go_rx: &mpsc::Receiver<()>, value: T) -> bool {
    step_tx.send(value).is_ok() && go_rx.recv().is_ok()
}

fn receiver_count(state: &State) -> usize {
    state
        .protocols
        .input_capture
        .sessions
        .values()
        .map(|session| session.receivers.len())
        .sum()
}

fn drive_session_caps(
    client_end: UnixStream,
    step_tx: &mpsc::Sender<(usize, usize, Vec<u32>)>,
    go_rx: &mpsc::Receiver<()>,
) {
    let mut peer = CapturePeer::connect(client_end);
    let mut sessions: Vec<_> = (0..SESSION_LIMIT + 2)
        .map(|_| peer.create_session())
        .collect();
    peer.roundtrip("fill sessions");
    if !step(
        step_tx,
        go_rx,
        (
            peer.data.failed,
            peer.data.barriers_done,
            peer.data.refused.clone(),
        ),
    ) {
        return;
    }
    let overflow = sessions.pop().expect("overflow");
    overflow.barrier(7, 128, 0, 128, 127);
    overflow.commit_barriers();
    overflow.connect();
    peer.roundtrip("inert ops");
    if !step(
        step_tx,
        go_rx,
        (
            peer.data.failed,
            peer.data.barriers_done,
            peer.data.refused.clone(),
        ),
    ) {
        return;
    }
    overflow.destroy();
    sessions.pop().expect("overflow 1").destroy();
    sessions.pop().expect("active").destroy();
    peer.roundtrip("destroy");
    let recovered = peer.create_session();
    peer.roundtrip("recover");
    let _ = step(
        step_tx,
        go_rx,
        (
            peer.data.failed,
            peer.data.barriers_done,
            peer.data.refused.clone(),
        ),
    );
    drop((recovered, sessions, peer));
}

#[test]
fn sessions_are_capped_and_inert_sessions_fail_cleanly() {
    let (mut event_loop, mut state) = headless_state_with(1, (128, 128), false);
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);
    let (step_tx, step_rx) = mpsc::channel();
    let (go_tx, go_rx) = mpsc::channel();
    let worker = thread::spawn(move || drive_session_caps(client_end, &step_tx, &go_rx));

    let _ = recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!(state.protocols.input_capture.sessions.len(), SESSION_LIMIT);
    go_tx.send(()).expect("continue");

    let (failed, done, refused) = recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!(state.protocols.input_capture.sessions.len(), SESSION_LIMIT);
    assert_eq!((failed, done, refused), (1, 1, vec![7]));
    go_tx.send(()).expect("continue");

    let _ = recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!(state.protocols.input_capture.sessions.len(), SESSION_LIMIT);
    let _ = go_tx.send(());
    worker.join().expect("worker");
}

#[test]
fn pending_barriers_are_capped_and_excess_barriers_are_refused() {
    let (mut event_loop, mut state) = headless_state_with(1, (128, 128), false);
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);
    let (step_tx, step_rx) = mpsc::channel();
    let (go_tx, go_rx) = mpsc::channel();
    let worker = thread::spawn(move || {
        let mut peer = CapturePeer::connect(client_end);
        let session = peer.create_session();
        for id in 1..=(u32::try_from(BARRIER_LIMIT).expect("fits u32") + 3) {
            session.barrier(id, 128, 0, 128, 127);
        }
        peer.roundtrip("queue barriers");
        if !step(
            &step_tx,
            &go_rx,
            (peer.data.barriers_done, peer.data.refused.clone()),
        ) {
            return;
        }
        session.commit_barriers();
        peer.roundtrip("commit");
        if !step(
            &step_tx,
            &go_rx,
            (peer.data.barriers_done, peer.data.refused.clone()),
        ) {
            return;
        }
        peer.data.refused.clear();
        session.barrier(99, 128, 0, 128, 127);
        session.commit_barriers();
        peer.roundtrip("recommit");
        let _ = step(
            &step_tx,
            &go_rx,
            (peer.data.barriers_done, peer.data.refused.clone()),
        );
        drop((session, peer));
    });

    let _ = recv_turn(&mut state, &mut event_loop, &step_rx);
    let session = state
        .protocols
        .input_capture
        .sessions
        .values()
        .next()
        .expect("session");
    assert_eq!(session.pending.len(), BARRIER_LIMIT);
    go_tx.send(()).expect("continue");

    let (done, refused) = recv_turn(&mut state, &mut event_loop, &step_rx);
    let session = state
        .protocols
        .input_capture
        .sessions
        .values()
        .next()
        .expect("session");
    assert_eq!(done, 1);
    assert_eq!(refused, vec![65, 66, 67]);
    assert_eq!(session.barriers.len(), BARRIER_LIMIT);
    assert_eq!(session.pending, [] as [Asked; 0]);
    go_tx.send(()).expect("continue");

    let (done, refused) = recv_turn(&mut state, &mut event_loop, &step_rx);
    let session = state
        .protocols
        .input_capture
        .sessions
        .values()
        .next()
        .expect("session");
    assert_eq!(done, 2);
    assert_eq!(refused, [] as [u32; 0]);
    assert_eq!(session.barriers.len(), 1);
    let _ = go_tx.send(());
    worker.join().expect("worker");
}

fn drive_receiver_caps(
    client_end: UnixStream,
    step_tx: &mpsc::Sender<(usize, usize)>,
    go_rx: &mpsc::Receiver<()>,
) {
    let mut peer = CapturePeer::connect(client_end);
    let first = peer.create_session();
    for _ in 0..RECEIVERS_PER_SESSION + 2 {
        first.connect();
    }
    peer.roundtrip("fill receivers");
    if !step(
        step_tx,
        go_rx,
        (peer.data.connections.len(), peer.data.failed),
    ) {
        return;
    }
    drop(peer.data.connections.pop());
    if !step(
        step_tx,
        go_rx,
        (peer.data.connections.len(), peer.data.failed),
    ) {
        return;
    }
    first.connect();
    peer.roundtrip("recover receiver");
    if !step(
        step_tx,
        go_rx,
        (peer.data.connections.len(), peer.data.failed),
    ) {
        return;
    }
    let mut extra_sessions: Vec<_> = (0..7).map(|_| peer.create_session()).collect();
    for session in &extra_sessions {
        for _ in 0..RECEIVERS_PER_SESSION {
            session.connect();
        }
    }
    let ninth = peer.create_session();
    ninth.connect();
    peer.roundtrip("global cap");
    if !step(
        step_tx,
        go_rx,
        (peer.data.connections.len(), peer.data.failed),
    ) {
        return;
    }
    extra_sessions.pop().expect("full session").destroy();
    peer.roundtrip("drop session");
    ninth.connect();
    peer.roundtrip("recover global");
    let _ = step(
        step_tx,
        go_rx,
        (peer.data.connections.len(), peer.data.failed),
    );
    drop((ninth, extra_sessions, first, peer));
}

#[test]
fn receivers_are_capped_per_session_and_globally_without_leaking_fds() {
    let (mut event_loop, mut state) = headless_state_with(1, (128, 128), false);
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);
    let (step_tx, step_rx) = mpsc::channel();
    let (go_tx, go_rx) = mpsc::channel();
    let worker = thread::spawn(move || drive_receiver_caps(client_end, &step_tx, &go_rx));

    let (conns, failed) = recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!((conns, failed), (RECEIVERS_PER_SESSION, 2));
    assert_eq!(receiver_count(&state), RECEIVERS_PER_SESSION);
    go_tx.send(()).expect("continue");

    let _ = recv_turn(&mut state, &mut event_loop, &step_rx);
    for _ in 0..3 {
        state
            .turn(&mut event_loop, Some(Duration::from_millis(10)))
            .expect("turn");
    }
    go_tx.send(()).expect("continue");

    let (conns, failed) = recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!((conns, failed), (RECEIVERS_PER_SESSION, 2));
    go_tx.send(()).expect("continue");

    let (conns, failed) = recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!((conns, failed), (TOTAL_RECEIVERS, 3));
    assert_eq!(receiver_count(&state), TOTAL_RECEIVERS);
    go_tx.send(()).expect("continue");

    let (conns, failed) = recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!((conns, failed), (TOTAL_RECEIVERS + 1, 3));
    assert_eq!(
        receiver_count(&state),
        TOTAL_RECEIVERS - RECEIVERS_PER_SESSION + 1
    );
    let _ = go_tx.send(());
    worker.join().expect("worker");
}
fn drive_active_capture(
    client_end: UnixStream,
    connect_receiver: bool,
    step_tx: &mpsc::Sender<usize>,
    go_rx: &mpsc::Receiver<()>,
) {
    let mut peer = CapturePeer::connect(client_end);
    let session = peer.create_session();
    session.barrier(1, 128, 0, 128, 127);
    session.commit_barriers();
    session.enable();
    if connect_receiver {
        session.connect();
    }
    peer.roundtrip("ready");
    let receiver = if connect_receiver {
        let fd = peer.data.connections.pop().expect("eis connection");
        let context = reis::ei::Context::new(UnixStream::from(fd)).expect("ei context");
        let _handshake = reis::handshake::ei_handshake_blocking(
            &context,
            "meridian-test",
            reis::ei::handshake::ContextType::Receiver,
        )
        .expect("ei handshake");
        Some(context)
    } else {
        None
    };
    if !step(step_tx, go_rx, peer.data.deactivated.len()) {
        return;
    }
    drop(receiver);
    if !step(step_tx, go_rx, peer.data.deactivated.len()) {
        return;
    }
    peer.roundtrip("deactivated");
    let _ = step(step_tx, go_rx, peer.data.deactivated.len());
    drop((session, peer));
}

#[test]
fn last_receiver_disconnect_while_active_releases_capture() {
    let (mut event_loop, mut state) = headless_state_with(1, (128, 128), false);
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);
    let (step_tx, step_rx) = mpsc::channel();
    let (go_tx, go_rx) = mpsc::channel();
    let worker = thread::spawn(move || drive_active_capture(client_end, true, &step_tx, &go_rx));

    let _ = recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!(receiver_count(&state), 1);
    assert!(state.cross_barriers((120.0, 64.0).into(), (135.0, 64.0).into()));
    assert!(state.protocols.input_capture.taken());
    assert_eq!(
        state.shell.cursor.shown(),
        crate::cursor::CursorImage::Hidden
    );
    go_tx.send(()).expect("drop receiver");

    let _ = recv_turn(&mut state, &mut event_loop, &step_rx);
    let deadline = Instant::now() + Duration::from_secs(5);
    while receiver_count(&state) > 0 {
        assert!(
            Instant::now() < deadline,
            "receiver disconnect not processed"
        );
        state
            .turn(&mut event_loop, Some(Duration::from_millis(5)))
            .expect("turn");
    }
    assert!(!state.protocols.input_capture.taken());
    assert_ne!(
        state.shell.cursor.shown(),
        crate::cursor::CursorImage::Hidden
    );
    go_tx.send(()).expect("roundtrip");

    let deactivated = recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!(deactivated, 1);
    let _ = go_tx.send(());
    worker.join().expect("worker");
}

#[test]
fn barrier_crossing_blocked_while_button_held_and_pre_capture_release_passes_through() {
    let (mut event_loop, mut state) = headless_state_with(1, (128, 128), false);
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);
    let (step_tx, step_rx) = mpsc::channel();
    let (go_tx, go_rx) = mpsc::channel();
    let worker = thread::spawn(move || drive_active_capture(client_end, false, &step_tx, &go_rx));

    let _ = recv_turn(&mut state, &mut event_loop, &step_rx);
    let time = InputTime::now();
    state.pointer_button_motion(
        crate::pointer::BTN_LEFT,
        crate::seat::events::ButtonState::Pressed,
        crate::serial::Serial::next(),
        time,
    );
    assert!(!state.cross_barriers((120.0, 64.0).into(), (135.0, 64.0).into()));
    assert!(!state.protocols.input_capture.taken());

    state.pointer_button_motion(
        crate::pointer::BTN_LEFT,
        crate::seat::events::ButtonState::Released,
        crate::serial::Serial::next(),
        time,
    );
    assert!(state.cross_barriers((120.0, 64.0).into(), (135.0, 64.0).into()));
    assert!(state.protocols.input_capture.taken());
    assert!(!state.capture_button(crate::pointer::BTN_LEFT, false, time));
    assert!(state.capture_button(crate::pointer::BTN_LEFT, true, time));
    assert!(state.capture_button(crate::pointer::BTN_LEFT, false, time));

    let _ = go_tx.send(());
    let _ = recv_turn(&mut state, &mut event_loop, &step_rx);
    let _ = go_tx.send(());
    let _ = recv_turn(&mut state, &mut event_loop, &step_rx);
    let _ = go_tx.send(());
    worker.join().expect("worker");
}

#[test]
fn vt_pause_releases_active_input_capture() {
    let (mut event_loop, mut state) = headless_state_with(1, (128, 128), false);
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);
    let (step_tx, step_rx) = mpsc::channel();
    let (go_tx, go_rx) = mpsc::channel();
    let worker = thread::spawn(move || drive_active_capture(client_end, false, &step_tx, &go_rx));

    let _ = recv_turn(&mut state, &mut event_loop, &step_rx);
    assert!(state.cross_barriers((120.0, 64.0).into(), (135.0, 64.0).into()));
    assert!(state.protocols.input_capture.taken());

    state.pause_session_input();
    assert!(!state.protocols.input_capture.taken());
    assert_ne!(
        state.shell.cursor.shown(),
        crate::cursor::CursorImage::Hidden
    );

    go_tx.send(()).expect("step");
    let _ = recv_turn(&mut state, &mut event_loop, &step_rx);
    go_tx.send(()).expect("roundtrip");
    let deactivated = recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!(deactivated, 1);
    let _ = go_tx.send(());
    worker.join().expect("worker");
}

fn read_capture_keymap(device: &reis::event::Device) -> String {
    use std::io::{Read, Seek, SeekFrom};
    let keymap = device.keymap().expect("keyboard device has keymap");
    let mut file = std::fs::File::from(keymap.fd.try_clone().expect("clone keymap fd"));
    file.seek(SeekFrom::Start(0)).expect("seek keymap");
    let mut text = String::new();
    file.read_to_string(&mut text).expect("read keymap");
    text
}

fn drain_receiver_events(
    context: &reis::ei::Context,
    converter: &mut reis::event::EiEventConverter,
    wait: Duration,
) -> Vec<reis::event::EiEvent> {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    let mut fds = [PollFd::new(context, PollFlags::IN)];
    let timeout = Timespec {
        tv_sec: 0,
        tv_nsec: i64::try_from(wait.as_nanos()).expect("short wait"),
    };
    if poll(&mut fds, Some(&timeout)).unwrap_or(0) > 0 {
        let _ = context.read();
    }
    while let Some(reis::PendingRequestResult::Request(ev)) = context.pending_event() {
        converter.handle_event(ev).expect("handle ei event");
    }
    let mut out = Vec::new();
    while let Some(ev) = converter.next_event() {
        out.push(ev);
    }
    let _ = context.flush();
    out
}

struct ReceiverClient {
    context: reis::ei::Context,
    converter: reis::event::EiEventConverter,
    keyboard: Option<reis::event::Device>,
}

impl ReceiverClient {
    fn connect(fd: OwnedFd) -> (Self, String) {
        use reis::{
            ei::{self, handshake::ContextType},
            enumflags2::BitFlags,
            event::{DeviceCapability, EiEvent, EiEventConverter},
        };
        let context = ei::Context::new(UnixStream::from(fd)).expect("ei context");
        let handshake =
            reis::handshake::ei_handshake_blocking(&context, "test", ContextType::Receiver)
                .expect("handshake");
        let mut converter = EiEventConverter::new(&context, handshake);
        let mut keymap = String::new();
        let mut keyboard = None;
        let deadline = Instant::now() + Duration::from_secs(3);
        while keymap.is_empty() && Instant::now() < deadline {
            for ev in drain_receiver_events(&context, &mut converter, Duration::from_millis(20)) {
                match ev {
                    EiEvent::SeatAdded(added) => added.seat.bind_capabilities(BitFlags::all()),
                    EiEvent::DeviceAdded(added)
                        if added.device.has_capability(DeviceCapability::Keyboard) =>
                    {
                        keymap = read_capture_keymap(&added.device);
                        keyboard = Some(added.device);
                    }
                    _ => {}
                }
            }
        }
        (
            Self {
                context,
                converter,
                keyboard,
            },
            keymap,
        )
    }

    fn wait_modifiers(&mut self, timeout: Duration) -> Option<u32> {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            for ev in drain_receiver_events(
                &self.context,
                &mut self.converter,
                Duration::from_millis(20),
            ) {
                if let reis::event::EiEvent::KeyboardModifiers(mods) = ev {
                    return Some(mods.locked);
                }
            }
        }
        None
    }

    fn wait_keymap_replace(&mut self, timeout: Duration) -> (usize, String) {
        use reis::event::{DeviceCapability, EiEvent};
        let mut removed = 0usize;
        let mut keymap = String::new();
        let deadline = Instant::now() + timeout;
        while (removed == 0 || keymap.is_empty()) && Instant::now() < deadline {
            for ev in drain_receiver_events(
                &self.context,
                &mut self.converter,
                Duration::from_millis(20),
            ) {
                match ev {
                    EiEvent::DeviceRemoved(ev) if self.keyboard.as_ref() == Some(&ev.device) => {
                        removed += 1;
                    }
                    EiEvent::DeviceAdded(ev)
                        if ev.device.has_capability(DeviceCapability::Keyboard) =>
                    {
                        keymap = read_capture_keymap(&ev.device);
                    }
                    _ => {}
                }
            }
        }
        (removed, keymap)
    }
}

#[test]
fn keymap_change_and_modifiers_propagate_to_capture_receiver() {
    let (mut event_loop, mut state) = headless_state_with(1, (128, 128), false);
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);
    let (step_tx, step_rx) = mpsc::channel();
    let (go_tx, go_rx) = mpsc::channel();
    let worker = thread::spawn(move || {
        let mut peer = CapturePeer::connect(client_end);
        let session = peer.create_session();
        session.barrier(1, 128, 0, 128, 127);
        session.commit_barriers();
        session.enable();
        session.connect();
        peer.roundtrip("setup capture");
        let (mut receiver, initial_keymap) =
            ReceiverClient::connect(peer.data.connections.pop().expect("receiver fd"));
        if !step(&step_tx, &go_rx, (0usize, None, initial_keymap)) {
            return;
        }
        let locked_on_activate = receiver.wait_modifiers(Duration::from_millis(800));
        if !step(
            &step_tx,
            &go_rx,
            (0usize, locked_on_activate, String::new()),
        ) {
            return;
        }
        let locked_after_clear = receiver.wait_modifiers(Duration::from_millis(800));
        if !step(
            &step_tx,
            &go_rx,
            (0usize, locked_after_clear, String::new()),
        ) {
            return;
        }
        let (removed, updated_keymap) = receiver.wait_keymap_replace(Duration::from_millis(800));
        let _ = step(&step_tx, &go_rx, (removed, None, updated_keymap));
        drop((receiver, session, peer));
    });

    let (_, _, initial_keymap) = recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_ne!(initial_keymap, "");

    state.set_lock_modifiers(false, true);
    assert!(state.cross_barriers((120.0, 50.0).into(), (135.0, 50.0).into()));
    go_tx.send(()).expect("continue");

    let (_, locked_on_activate, _) = recv_turn(&mut state, &mut event_loop, &step_rx);
    assert!(
        locked_on_activate.is_some_and(|locked| locked != 0),
        "expected non-zero locked modifiers on activation, got {locked_on_activate:?}"
    );

    state.set_lock_modifiers(false, false);
    go_tx.send(()).expect("continue");

    let (_, locked_after_clear, _) = recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!(locked_after_clear, Some(0));

    state
        .set_xkb_config(crate::seat::keyboard::XkbConfig {
            layout: "de",
            ..crate::seat::keyboard::XkbConfig::default()
        })
        .expect("set de keymap");
    go_tx.send(()).expect("continue");

    let (removed, _, updated_keymap) = recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!(removed, 1);
    assert_ne!(updated_keymap, "");
    assert_ne!(initial_keymap, updated_keymap);
    let _ = go_tx.send(());
    worker.join().expect("worker");
}
