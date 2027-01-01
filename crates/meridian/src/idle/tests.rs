use std::{
    os::unix::net::UnixStream,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use calloop::EventLoop;
use meridian_protocols::idle_inhibit::client::{
    meridian_idle_inhibit_v1::MeridianIdleInhibitV1,
    meridian_idle_inhibitor_v1::MeridianIdleInhibitorV1,
};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_compositor::WlCompositor, wl_registry::WlRegistry, wl_seat::WlSeat,
        wl_surface::WlSurface,
    },
};
use wayland_protocols::{
    ext::idle_notify::v1::client::{
        ext_idle_notification_v1::ExtIdleNotificationV1, ext_idle_notifier_v1::ExtIdleNotifierV1,
    },
    wp::idle_inhibit::zv1::client::{
        zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1,
        zwp_idle_inhibitor_v1::ZwpIdleInhibitorV1,
    },
};

use crate::{outputs::tests::headless_state_with, state::State};

const INHIBITORS_PER_CLIENT: usize = 64;
const TOTAL_INHIBITORS: usize = 256;
const GLOBAL_INHIBITORS: usize = 64;
const NOTIFICATIONS: usize = 64;

#[derive(Default)]
struct IdleClientData;

impl Dispatch<WlRegistry, GlobalListContents> for IdleClientData {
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

macro_rules! noop_idle_dispatch {
    ($($ty:ty),+ $(,)?) => {
        $(
            impl Dispatch<$ty, ()> for IdleClientData {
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

noop_idle_dispatch!(
    WlCompositor,
    WlSurface,
    WlSeat,
    ZwpIdleInhibitManagerV1,
    ZwpIdleInhibitorV1,
    MeridianIdleInhibitV1,
    MeridianIdleInhibitorV1,
    ExtIdleNotifierV1,
    ExtIdleNotificationV1,
);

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
        assert!(Instant::now() < deadline, "timed out waiting on idle test");
        state
            .turn(event_loop, Some(Duration::from_millis(5)))
            .expect("turn");
    }
}

fn spawn_client_streams(state: &mut State, count: usize) -> Vec<UnixStream> {
    (0..count)
        .map(|_| {
            let (server_end, client_end) = UnixStream::pair().expect("socket pair");
            state.add_client(server_end);
            client_end
        })
        .collect()
}

struct SurfaceInhibitPeer {
    queue: EventQueue<IdleClientData>,
    data: IdleClientData,
    _compositor: WlCompositor,
    surface: WlSurface,
    manager: ZwpIdleInhibitManagerV1,
}

impl SurfaceInhibitPeer {
    fn connect(stream: UnixStream) -> Self {
        let conn = Connection::from_socket(stream).expect("connection");
        let (globals, queue) = registry_queue_init::<IdleClientData>(&conn).expect("registry");
        let qh = queue.handle();
        let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("wl_compositor");
        let surface = compositor.create_surface(&qh, ());
        let manager: ZwpIdleInhibitManagerV1 = globals
            .bind(&qh, 1..=1, ())
            .expect("zwp_idle_inhibit_manager_v1");
        Self {
            queue,
            data: IdleClientData,
            _compositor: compositor,
            surface,
            manager,
        }
    }

    fn create_many(&mut self, count: usize) -> Vec<ZwpIdleInhibitorV1> {
        let qh = self.queue.handle();
        let created = (0..count)
            .map(|_| self.manager.create_inhibitor(&self.surface, &qh, ()))
            .collect();
        self.roundtrip("roundtrip");
        created
    }

    fn roundtrip(&mut self, label: &str) {
        self.queue.roundtrip(&mut self.data).expect(label);
    }
}

fn step(step_tx: &mpsc::Sender<()>, go_rx: &mpsc::Receiver<()>) -> bool {
    step_tx.send(()).is_ok() && go_rx.recv().is_ok()
}

#[test]
fn surface_inhibitors_are_capped_per_client_and_globally() {
    let (mut event_loop, mut state) = headless_state_with(1, (128, 128), false);
    let streams = spawn_client_streams(&mut state, 5);
    let (step_tx, step_rx) = mpsc::channel();
    let (go_tx, go_rx) = mpsc::channel();
    let worker = thread::spawn(move || {
        let mut peers: Vec<_> = streams
            .into_iter()
            .map(SurfaceInhibitPeer::connect)
            .collect();
        let mut first = peers[0].create_many(INHIBITORS_PER_CLIENT + 2);
        if !step(&step_tx, &go_rx) {
            return;
        }
        first.pop().expect("overflow 2").destroy();
        first.pop().expect("overflow 1").destroy();
        peers[0].roundtrip("inert");
        if !step(&step_tx, &go_rx) {
            return;
        }
        first.pop().expect("active").destroy();
        peers[0].roundtrip("release");
        let replacement = peers[0].create_many(1);
        first.extend(replacement);
        if !step(&step_tx, &go_rx) {
            return;
        }
        let mut held = vec![first];
        for peer in &mut peers[1..4] {
            held.push(peer.create_many(INHIBITORS_PER_CLIENT));
        }
        let fifth_overflow = peers[4].create_many(1);
        if !step(&step_tx, &go_rx) {
            return;
        }
        held[3].pop().expect("fourth active").destroy();
        peers[3].roundtrip("free global");
        let fifth_ok = peers[4].create_many(1);
        let _ = step(&step_tx, &go_rx);
        drop((fifth_ok, fifth_overflow, held, peers));
    });

    recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!(state.protocols.idle.inhibitors.len(), INHIBITORS_PER_CLIENT);
    go_tx.send(()).expect("continue");

    recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!(state.protocols.idle.inhibitors.len(), INHIBITORS_PER_CLIENT);
    go_tx.send(()).expect("continue");

    recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!(state.protocols.idle.inhibitors.len(), INHIBITORS_PER_CLIENT);
    go_tx.send(()).expect("continue");

    recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!(state.protocols.idle.inhibitors.len(), TOTAL_INHIBITORS);
    go_tx.send(()).expect("continue");

    recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!(state.protocols.idle.inhibitors.len(), TOTAL_INHIBITORS);
    let _ = go_tx.send(());
    worker.join().expect("worker");
}

#[test]
fn global_inhibitors_are_capped_and_inert_destroy_does_not_extend_idle() {
    let (mut event_loop, mut state) = headless_state_with(1, (128, 128), false);
    let stream = spawn_client_streams(&mut state, 1).pop().expect("stream");
    let (step_tx, step_rx) = mpsc::channel();
    let (go_tx, go_rx) = mpsc::channel();
    let worker = thread::spawn(move || {
        let conn = Connection::from_socket(stream).expect("connection");
        let (globals, mut queue) = registry_queue_init::<IdleClientData>(&conn).expect("registry");
        let qh = queue.handle();
        let mut data = IdleClientData;
        let manager: MeridianIdleInhibitV1 = globals
            .bind(&qh, 1..=1, ())
            .expect("meridian_idle_inhibit_v1");
        let mut held: Vec<_> = (0..GLOBAL_INHIBITORS + 2)
            .map(|_| manager.inhibit(&qh, ()))
            .collect();
        queue.roundtrip(&mut data).expect("fill global");
        if !step(&step_tx, &go_rx) {
            return;
        }
        held.pop().expect("overflow 2").destroy();
        held.pop().expect("overflow 1").destroy();
        queue.roundtrip(&mut data).expect("destroy overflow");
        if !step(&step_tx, &go_rx) {
            return;
        }
        held.pop().expect("active").destroy();
        queue.roundtrip(&mut data).expect("destroy active");
        if !step(&step_tx, &go_rx) {
            return;
        }
        let recovered = manager.inhibit(&qh, ());
        queue.roundtrip(&mut data).expect("recovered");
        let _ = step(&step_tx, &go_rx);
        drop((recovered, held, manager));
    });

    recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!(
        state.protocols.idle.global_inhibitors.len(),
        GLOBAL_INHIBITORS
    );
    state.protocols.idle.held = None;
    go_tx.send(()).expect("continue");

    recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!(
        state.protocols.idle.global_inhibitors.len(),
        GLOBAL_INHIBITORS
    );
    assert!(
        state.protocols.idle.held.is_none(),
        "destroying a rejected global inhibitor must not extend idle"
    );
    go_tx.send(()).expect("continue");

    recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!(
        state.protocols.idle.global_inhibitors.len(),
        GLOBAL_INHIBITORS - 1
    );
    assert!(state.protocols.idle.held.is_some());
    go_tx.send(()).expect("continue");

    recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!(
        state.protocols.idle.global_inhibitors.len(),
        GLOBAL_INHIBITORS
    );
    let _ = go_tx.send(());
    worker.join().expect("worker");
}

#[test]
fn idle_notifications_are_capped() {
    let (mut event_loop, mut state) = headless_state_with(1, (128, 128), false);
    let stream = spawn_client_streams(&mut state, 1).pop().expect("stream");
    let (step_tx, step_rx) = mpsc::channel();
    let (go_tx, go_rx) = mpsc::channel();
    let worker = thread::spawn(move || {
        let conn = Connection::from_socket(stream).expect("connection");
        let (globals, mut queue) = registry_queue_init::<IdleClientData>(&conn).expect("registry");
        let qh = queue.handle();
        let mut data = IdleClientData;
        let notifier: ExtIdleNotifierV1 =
            globals.bind(&qh, 2..=2, ()).expect("ext_idle_notifier_v1");
        let seat: WlSeat = globals.bind(&qh, 1..=9, ()).expect("wl_seat");
        let mut held: Vec<_> = (0..NOTIFICATIONS + 2)
            .map(|index| {
                if index % 2 == 0 {
                    notifier.get_idle_notification(60_000, &seat, &qh, ())
                } else {
                    notifier.get_input_idle_notification(60_000, &seat, &qh, ())
                }
            })
            .collect();
        queue.roundtrip(&mut data).expect("fill notifications");
        if !step(&step_tx, &go_rx) {
            return;
        }
        held.pop().expect("overflow 2").destroy();
        held.pop().expect("overflow 1").destroy();
        queue.roundtrip(&mut data).expect("destroy overflow");
        if !step(&step_tx, &go_rx) {
            return;
        }
        held.pop().expect("active").destroy();
        queue.roundtrip(&mut data).expect("destroy active");
        let recovered = notifier.get_idle_notification(60_000, &seat, &qh, ());
        queue.roundtrip(&mut data).expect("recovered");
        let _ = step(&step_tx, &go_rx);
        drop((recovered, held, seat, notifier));
    });

    recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!(state.protocols.idle.notifications.len(), NOTIFICATIONS);
    go_tx.send(()).expect("continue");

    recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!(state.protocols.idle.notifications.len(), NOTIFICATIONS);
    go_tx.send(()).expect("continue");

    recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!(state.protocols.idle.notifications.len(), NOTIFICATIONS);
    let _ = go_tx.send(());
    worker.join().expect("worker");
}
