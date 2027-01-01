use std::{
    os::{fd::OwnedFd, unix::net::UnixStream},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use calloop::EventLoop;
use meridian_protocols::eis::client::{
    meridian_eis_session_v1::{self, MeridianEisSessionV1},
    meridian_eis_v1::{Capability as ClientCapability, MeridianEisV1},
};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::wl_registry::WlRegistry,
};

use crate::{outputs::tests::headless_state_with, state::State};

const SESSION_LIMIT: usize = 64;
const TARGET_LIMIT: usize = 64;
const TARGET_BYTE_LIMIT: usize = 256;
const CONNECTIONS_PER_SESSION: usize = 8;
const TOTAL_CONNECTIONS: usize = 64;

#[derive(Default)]
struct EisPeerData {
    connections: Vec<OwnedFd>,
    failed: usize,
}

impl Dispatch<WlRegistry, GlobalListContents> for EisPeerData {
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

impl Dispatch<MeridianEisV1, ()> for EisPeerData {
    fn event(
        _: &mut Self,
        _: &MeridianEisV1,
        _: <MeridianEisV1 as Proxy>::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<MeridianEisSessionV1, ()> for EisPeerData {
    fn event(
        data: &mut Self,
        _: &MeridianEisSessionV1,
        event: meridian_eis_session_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            meridian_eis_session_v1::Event::Connection { fd } => data.connections.push(fd),
            meridian_eis_session_v1::Event::Failed => data.failed += 1,
            _ => {}
        }
    }
}

struct EisPeer {
    queue: EventQueue<EisPeerData>,
    data: EisPeerData,
    manager: MeridianEisV1,
}

impl EisPeer {
    fn connect(stream: UnixStream) -> Self {
        let conn = Connection::from_socket(stream).expect("connection");
        let (globals, queue) = registry_queue_init::<EisPeerData>(&conn).expect("registry");
        let qh = queue.handle();
        let manager = globals.bind(&qh, 1..=1, ()).expect("meridian_eis_v1");
        Self {
            queue,
            data: EisPeerData::default(),
            manager,
        }
    }

    fn create_session(&self, capabilities: ClientCapability) -> MeridianEisSessionV1 {
        self.manager
            .create_session(capabilities, &self.queue.handle(), ())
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
        assert!(Instant::now() < deadline, "timed out waiting on EIS test");
        state
            .turn(event_loop, Some(Duration::from_millis(5)))
            .expect("turn");
    }
}

fn step<T>(step_tx: &mpsc::Sender<T>, go_rx: &mpsc::Receiver<()>, value: T) -> bool {
    step_tx.send(value).is_ok() && go_rx.recv().is_ok()
}

fn connection_count(state: &State) -> usize {
    state
        .protocols
        .eis
        .sessions
        .values()
        .map(|session| session.connections.len())
        .sum()
}

fn drive_session_caps(
    client_end: UnixStream,
    step_tx: &mpsc::Sender<(usize, usize)>,
    go_rx: &mpsc::Receiver<()>,
) {
    let mut peer = EisPeer::connect(client_end);
    let mut sessions: Vec<_> = (0..SESSION_LIMIT + 2)
        .map(|_| peer.create_session(ClientCapability::Touchscreen))
        .collect();
    peer.roundtrip("fill sessions");
    if !step(
        step_tx,
        go_rx,
        (peer.data.connections.len(), peer.data.failed),
    ) {
        return;
    }
    let overflow = sessions.pop().expect("overflow");
    overflow.connect();
    peer.roundtrip("inert connect");
    if !step(
        step_tx,
        go_rx,
        (peer.data.connections.len(), peer.data.failed),
    ) {
        return;
    }
    overflow.destroy();
    sessions.pop().expect("overflow 1").destroy();
    sessions.pop().expect("active").destroy();
    peer.roundtrip("destroy");
    let recovered = peer.create_session(ClientCapability::Pointer);
    recovered.connect();
    peer.roundtrip("recover");
    let _ = step(
        step_tx,
        go_rx,
        (peer.data.connections.len(), peer.data.failed),
    );
    drop((recovered, sessions, peer));
}

#[test]
fn sessions_are_capped_and_inert_sessions_fail_connect() {
    let (mut event_loop, mut state) = headless_state_with(1, (128, 128), false);
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);
    let (step_tx, step_rx) = mpsc::channel();
    let (go_tx, go_rx) = mpsc::channel();
    let worker = thread::spawn(move || drive_session_caps(client_end, &step_tx, &go_rx));

    let _ = recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!(state.protocols.eis.sessions.len(), SESSION_LIMIT);
    go_tx.send(()).expect("continue");

    let (conns, failed) = recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!(state.protocols.eis.sessions.len(), SESSION_LIMIT);
    assert_eq!((conns, failed), (0, 1));
    go_tx.send(()).expect("continue");

    let (conns, failed) = recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!(state.protocols.eis.sessions.len(), SESSION_LIMIT);
    assert_eq!((conns, failed), (1, 1));
    let _ = go_tx.send(());
    worker.join().expect("worker");
}

#[test]
fn session_targets_and_target_strings_are_capped() {
    let (mut event_loop, mut state) = headless_state_with(1, (128, 128), false);
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);
    let (step_tx, step_rx) = mpsc::channel();
    let (go_tx, go_rx) = mpsc::channel();
    let worker = thread::spawn(move || {
        let mut peer = EisPeer::connect(client_end);
        let session = peer.create_session(ClientCapability::Pointer);
        let over = "x".repeat(TARGET_BYTE_LIMIT + 1);
        session.add_output(over.clone(), "ok".to_owned());
        session.add_output("DP-1".to_owned(), over.clone());
        session.add_toplevel(over.clone(), "ok".to_owned());
        session.add_toplevel("win-1".to_owned(), over);
        peer.roundtrip("oversized");
        if !step(&step_tx, &go_rx, ()) {
            return;
        }
        for index in 0..TARGET_LIMIT + 3 {
            if index % 2 == 0 {
                session.add_output(format!("DP-{index}"), format!("map-{index}"));
            } else {
                session.add_toplevel(format!("win-{index}"), format!("map-{index}"));
            }
        }
        peer.roundtrip("fill targets");
        let _ = step(&step_tx, &go_rx, ());
        drop((session, peer));
    });

    recv_turn(&mut state, &mut event_loop, &step_rx);
    let session = state
        .protocols
        .eis
        .sessions
        .values()
        .next()
        .expect("session");
    assert!(
        session.targets.is_empty(),
        "oversized target strings must be ignored"
    );
    go_tx.send(()).expect("continue");

    recv_turn(&mut state, &mut event_loop, &step_rx);
    let session = state
        .protocols
        .eis
        .sessions
        .values()
        .next()
        .expect("session");
    assert_eq!(session.targets.len(), TARGET_LIMIT);
    let _ = go_tx.send(());
    worker.join().expect("worker");
}

fn drive_connection_caps(
    client_end: UnixStream,
    step_tx: &mpsc::Sender<(usize, usize)>,
    go_rx: &mpsc::Receiver<()>,
) {
    let mut peer = EisPeer::connect(client_end);
    let first = peer.create_session(ClientCapability::Pointer);
    for _ in 0..CONNECTIONS_PER_SESSION + 2 {
        first.connect();
    }
    peer.roundtrip("fill connections");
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
    peer.roundtrip("recover connection");
    if !step(
        step_tx,
        go_rx,
        (peer.data.connections.len(), peer.data.failed),
    ) {
        return;
    }
    let mut extra_sessions: Vec<_> = (0..7)
        .map(|_| peer.create_session(ClientCapability::Pointer))
        .collect();
    for session in &extra_sessions {
        for _ in 0..CONNECTIONS_PER_SESSION {
            session.connect();
        }
    }
    let ninth = peer.create_session(ClientCapability::Pointer);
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
fn connections_are_capped_per_session_and_globally_without_leaking_fds() {
    let (mut event_loop, mut state) = headless_state_with(1, (128, 128), false);
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);
    let (step_tx, step_rx) = mpsc::channel();
    let (go_tx, go_rx) = mpsc::channel();
    let worker = thread::spawn(move || drive_connection_caps(client_end, &step_tx, &go_rx));

    let (conns, failed) = recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!((conns, failed), (CONNECTIONS_PER_SESSION, 2));
    assert_eq!(connection_count(&state), CONNECTIONS_PER_SESSION);
    go_tx.send(()).expect("continue");

    let _ = recv_turn(&mut state, &mut event_loop, &step_rx);
    for _ in 0..3 {
        state
            .turn(&mut event_loop, Some(Duration::from_millis(10)))
            .expect("turn");
    }
    go_tx.send(()).expect("continue");

    let (conns, failed) = recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!((conns, failed), (CONNECTIONS_PER_SESSION, 2));
    go_tx.send(()).expect("continue");

    let (conns, failed) = recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!((conns, failed), (TOTAL_CONNECTIONS, 3));
    assert_eq!(connection_count(&state), TOTAL_CONNECTIONS);
    go_tx.send(()).expect("continue");

    let (conns, failed) = recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!((conns, failed), (TOTAL_CONNECTIONS + 1, 3));
    assert_eq!(
        connection_count(&state),
        TOTAL_CONNECTIONS - CONNECTIONS_PER_SESSION + 1
    );
    let _ = go_tx.send(());
    worker.join().expect("worker");
}

fn read_ei_keymap(device: &reis::event::Device) -> String {
    use std::io::{Read, Seek, SeekFrom};
    let keymap = device.keymap().expect("keyboard device has keymap");
    let mut file = std::fs::File::from(keymap.fd.try_clone().expect("clone keymap fd"));
    file.seek(SeekFrom::Start(0)).expect("seek keymap");
    let mut text = String::new();
    file.read_to_string(&mut text).expect("read keymap");
    text
}

fn drain_ei_events(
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

fn drive_eis_keymap_client(
    client_end: UnixStream,
    step_tx: &mpsc::Sender<(usize, usize, String)>,
    go_rx: &mpsc::Receiver<()>,
) {
    use reis::{
        ei::{self, handshake::ContextType},
        enumflags2::BitFlags,
        event::{DeviceCapability, EiEvent, EiEventConverter},
    };
    let mut peer = EisPeer::connect(client_end);
    let session = peer.create_session(ClientCapability::Keyboard | ClientCapability::Pointer);
    session.connect();
    peer.roundtrip("connect eis");
    let fd = peer.data.connections.pop().expect("eis fd");
    let context = ei::Context::new(UnixStream::from(fd)).expect("ei context");
    let handshake = reis::handshake::ei_handshake_blocking(&context, "test", ContextType::Sender)
        .expect("handshake");
    let mut converter = EiEventConverter::new(&context, handshake);
    let mut keyboard_device = None;
    let mut keyboard_keymap = String::new();
    let mut pointer_devices = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(3);
    while (keyboard_keymap.is_empty() || pointer_devices.is_empty()) && Instant::now() < deadline {
        for ev in drain_ei_events(&context, &mut converter, Duration::from_millis(20)) {
            match ev {
                EiEvent::SeatAdded(added) => added.seat.bind_capabilities(BitFlags::all()),
                EiEvent::DeviceAdded(added) => {
                    if added.device.has_capability(DeviceCapability::Keyboard) {
                        keyboard_keymap = read_ei_keymap(&added.device);
                        keyboard_device = Some(added.device);
                    } else if added.device.has_capability(DeviceCapability::Pointer) {
                        pointer_devices.push(added.device);
                    }
                }
                _ => {}
            }
        }
    }
    if !step(step_tx, go_rx, (0, pointer_devices.len(), keyboard_keymap)) {
        return;
    }
    let mut removed_keyboards = 0usize;
    let mut removed_pointers = 0usize;
    let mut updated_keymap = String::new();
    let deadline = Instant::now() + Duration::from_millis(800);
    while (removed_keyboards == 0 || updated_keymap.is_empty()) && Instant::now() < deadline {
        for ev in drain_ei_events(&context, &mut converter, Duration::from_millis(20)) {
            match ev {
                EiEvent::DeviceRemoved(removed) => {
                    if keyboard_device.as_ref() == Some(&removed.device) {
                        removed_keyboards += 1;
                    } else if pointer_devices.contains(&removed.device) {
                        removed_pointers += 1;
                    }
                }
                EiEvent::DeviceAdded(added)
                    if added.device.has_capability(DeviceCapability::Keyboard) =>
                {
                    updated_keymap = read_ei_keymap(&added.device);
                }
                _ => {}
            }
        }
    }
    let _ = step(
        step_tx,
        go_rx,
        (removed_keyboards, removed_pointers, updated_keymap),
    );
    drop((session, peer));
}

#[test]
fn set_xkb_config_replaces_eis_keyboard_device_with_new_keymap() {
    let (mut event_loop, mut state) = headless_state_with(1, (128, 128), false);
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);
    let (step_tx, step_rx) = mpsc::channel();
    let (go_tx, go_rx) = mpsc::channel();
    let worker = thread::spawn(move || drive_eis_keymap_client(client_end, &step_tx, &go_rx));

    let (_, pointer_count, initial_keymap) = recv_turn(&mut state, &mut event_loop, &step_rx);
    assert!(pointer_count >= 1);
    assert_ne!(initial_keymap, "");

    state
        .set_xkb_config(crate::seat::keyboard::XkbConfig {
            layout: "de",
            ..crate::seat::keyboard::XkbConfig::default()
        })
        .expect("set de keymap");
    go_tx.send(()).expect("continue");

    let (removed_keyboards, removed_pointers, updated_keymap) =
        recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!(removed_keyboards, 1);
    assert_eq!(removed_pointers, 0);
    assert_ne!(updated_keymap, "");
    assert_ne!(initial_keymap, updated_keymap);
    let _ = go_tx.send(());
    worker.join().expect("worker");
}
