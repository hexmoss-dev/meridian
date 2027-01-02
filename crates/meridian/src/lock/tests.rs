use std::{
    os::unix::net::UnixStream,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use calloop::EventLoop;
use wayland_client::{
    Connection, Dispatch, DispatchError, EventQueue, Proxy, QueueHandle,
    backend::WaylandError,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_compositor::WlCompositor, wl_output::WlOutput, wl_registry::WlRegistry,
        wl_surface::WlSurface,
    },
};
use wayland_protocols::ext::session_lock::v1::client::{
    ext_session_lock_manager_v1::ExtSessionLockManagerV1,
    ext_session_lock_surface_v1::ExtSessionLockSurfaceV1,
    ext_session_lock_v1::{self, ExtSessionLockV1},
};

use crate::{
    config::{BackendKind, Config, SettingsSource},
    geometry::Size,
    state::State,
};

#[derive(Default)]
struct LockPeer {
    finished_events: usize,
}

impl Dispatch<WlRegistry, GlobalListContents> for LockPeer {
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

macro_rules! noop_lock_dispatch {
    ($($ty:ty),+ $(,)?) => {
        $(
            impl Dispatch<$ty, ()> for LockPeer {
                fn event(
                    _: &mut Self,
                    _: &$ty,
                    _: <$ty as Proxy>::Event,
                    (): &(),
                    _: &Connection,
                    _: &QueueHandle<Self>,
                ) {
                }
            }
        )+
    };
}

noop_lock_dispatch!(
    WlCompositor,
    WlOutput,
    WlSurface,
    ExtSessionLockManagerV1,
    ExtSessionLockSurfaceV1,
);

impl Dispatch<ExtSessionLockV1, ()> for LockPeer {
    fn event(
        peer: &mut Self,
        _: &ExtSessionLockV1,
        event: ext_session_lock_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if matches!(event, ext_session_lock_v1::Event::Finished) {
            peer.finished_events += 1;
        }
    }
}

struct LockClient {
    queue: EventQueue<LockPeer>,
    peer: LockPeer,
    compositor: WlCompositor,
    output: WlOutput,
    lock: ExtSessionLockV1,
}

impl LockClient {
    fn connect_and_lock(stream: UnixStream) -> Self {
        let conn = Connection::from_socket(stream).expect("connection");
        let (globals, mut queue) = registry_queue_init::<LockPeer>(&conn).expect("registry");
        let qh = queue.handle();
        let mut peer = LockPeer::default();
        let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("wl_compositor");
        let output: WlOutput = globals.bind(&qh, 1..=4, ()).expect("wl_output");
        let manager: ExtSessionLockManagerV1 = globals
            .bind(&qh, 1..=1, ())
            .expect("ext_session_lock_manager_v1");
        let lock = manager.lock(&qh, ());
        queue.roundtrip(&mut peer).expect("lock roundtrip");
        Self {
            queue,
            peer,
            compositor,
            output,
            lock,
        }
    }
}

fn lock_state(animated: bool) -> (EventLoop<'static, State>, State) {
    let mut event_loop = EventLoop::try_new().expect("event loop");
    let mut config = Config {
        backend: BackendKind::Headless { outputs: 1 },
        output_size: Some(Size::from((128, 128))),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    config.desktop.animations.enabled = animated;
    let state = State::new(&config, &mut event_loop, false).expect("headless state");
    (event_loop, state)
}

fn connect_stream(state: &mut State) -> UnixStream {
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);
    client_end
}

fn turn_until<T>(
    state: &mut State,
    event_loop: &mut EventLoop<'static, State>,
    mut ready: impl FnMut(&State) -> Option<T>,
) -> T {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(value) = ready(state) {
            return value;
        }
        assert!(Instant::now() < deadline, "timed out waiting on lock test");
        state
            .turn(event_loop, Some(Duration::from_millis(5)))
            .expect("turn");
    }
}

#[test]
fn abandoned_lock_during_draw_wait_snaps_opaque_immediately() {
    let (mut event_loop, mut state) = lock_state(true);
    let stream = connect_stream(&mut state);
    let (locked_tx, locked_rx) = mpsc::channel();
    let (drop_tx, drop_rx) = mpsc::channel();
    let worker = thread::spawn(move || {
        let client = LockClient::connect_and_lock(stream);
        let _ = locked_tx.send(());
        let _ = drop_rx.recv();
        drop(client);
    });

    turn_until(&mut state, &mut event_loop, |_| locked_rx.try_recv().ok());
    let output = state.shell.outputs[0].clone();
    let before = Instant::now();
    let locked = state.shell.locked.as_ref().expect("active lock");
    assert!(
        locked.coming(before),
        "animated lock should start waiting in DRAW_WAIT before covering"
    );

    drop_tx.send(()).expect("drop client");
    turn_until(&mut state, &mut event_loop, |state| {
        state
            .shell
            .locked
            .as_ref()
            .is_some_and(super::Locked::abandoned)
            .then_some(())
    });

    let now = Instant::now();
    let locked = state.shell.locked.as_ref().expect("abandoned lock kept");
    assert!(!locked.coming(now), "abandoned lock must cover immediately");
    assert_eq!(locked.shown(now), 1.0);
    assert_eq!(state.shell.opaque_lock_on(&output, now), Some(locked.id));
    worker.join().expect("worker");
}

#[test]
fn give_up_sends_finished_at_most_once() {
    let (mut event_loop, mut state) = lock_state(false);
    let stream = connect_stream(&mut state);
    let (locked_tx, locked_rx) = mpsc::channel();
    let (go_tx, go_rx) = mpsc::channel();
    let (done_tx, done_rx) = mpsc::channel();
    let worker = thread::spawn(move || {
        let mut client = LockClient::connect_and_lock(stream);
        let _ = locked_tx.send(());
        let _ = go_rx.recv();
        client.queue.roundtrip(&mut client.peer).expect("roundtrip");
        let _ = done_tx.send(client.peer.finished_events);
    });

    turn_until(&mut state, &mut event_loop, |_| locked_rx.try_recv().ok());
    let locked = state.shell.locked.as_ref().expect("active lock");
    locked.give_up();
    locked.give_up();
    go_tx.send(()).expect("continue");

    let finished = turn_until(&mut state, &mut event_loop, |_| done_rx.try_recv().ok());
    assert_eq!(finished, 1, "finished must be emitted at most once");
    worker.join().expect("worker");
}

#[test]
fn reusing_destroyed_uncommitted_lock_surface_posts_role_error() {
    let (mut event_loop, mut state) = lock_state(false);
    let stream = connect_stream(&mut state);
    let (done_tx, done_rx) = mpsc::channel();
    let worker = thread::spawn(move || {
        let mut client = LockClient::connect_and_lock(stream);
        let qh = client.queue.handle();
        let surface = client.compositor.create_surface(&qh, ());
        let first = client
            .lock
            .get_lock_surface(&surface, &client.output, &qh, ());
        first.destroy();
        client
            .queue
            .roundtrip(&mut client.peer)
            .expect("destroy first lock surface");
        let _second = client
            .lock
            .get_lock_surface(&surface, &client.output, &qh, ());
        let outcome = client.queue.roundtrip(&mut client.peer);
        let _ = done_tx.send(outcome);
    });

    let outcome = turn_until(&mut state, &mut event_loop, |_| done_rx.try_recv().ok());
    match outcome {
        Err(DispatchError::Backend(WaylandError::Protocol(error))) => {
            assert_eq!(error.object_interface, "ext_session_lock_v1");
            assert_eq!(error.code, 2, "expected Error::Role (2), got {error:?}");
        }
        other => panic!("expected ext_session_lock_v1::Error::Role, got {other:?}"),
    }
    worker.join().expect("worker");
}
