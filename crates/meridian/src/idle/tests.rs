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
        ext_idle_notification_v1::{self, ExtIdleNotificationV1},
        ext_idle_notifier_v1::ExtIdleNotifierV1,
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
struct IdleClientData {
    standard_idled: usize,
    standard_resumed: usize,
    input_only_idled: usize,
}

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
);

impl Dispatch<ExtIdleNotificationV1, ()> for IdleClientData {
    fn event(
        _: &mut Self,
        _: &ExtIdleNotificationV1,
        _: ext_idle_notification_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtIdleNotificationV1, bool> for IdleClientData {
    fn event(
        data: &mut Self,
        _: &ExtIdleNotificationV1,
        event: ext_idle_notification_v1::Event,
        &input_only: &bool,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match (input_only, event) {
            (false, ext_idle_notification_v1::Event::Idled) => data.standard_idled += 1,
            (false, ext_idle_notification_v1::Event::Resumed) => data.standard_resumed += 1,
            (true, ext_idle_notification_v1::Event::Idled) => data.input_only_idled += 1,
            _ => {}
        }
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
            data: IdleClientData::default(),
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
        let mut data = IdleClientData::default();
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
        let mut data = IdleClientData::default();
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

struct NotifyPeer {
    queue: EventQueue<IdleClientData>,
    data: IdleClientData,
    inhibit: MeridianIdleInhibitV1,
    notifier: ExtIdleNotifierV1,
    seat: WlSeat,
}

impl NotifyPeer {
    fn connect(stream: UnixStream) -> Self {
        let conn = Connection::from_socket(stream).expect("connection");
        let (globals, queue) = registry_queue_init::<IdleClientData>(&conn).expect("registry");
        let qh = queue.handle();
        Self {
            inhibit: globals
                .bind(&qh, 1..=1, ())
                .expect("meridian_idle_inhibit_v1"),
            notifier: globals.bind(&qh, 2..=2, ()).expect("ext_idle_notifier_v1"),
            seat: globals.bind(&qh, 1..=9, ()).expect("wl_seat"),
            queue,
            data: IdleClientData::default(),
        }
    }

    fn roundtrip(&mut self) {
        self.queue.roundtrip(&mut self.data).expect("roundtrip");
    }
}

#[test]
fn zero_timeout_idle_notification_stays_unidled_while_inhibited() {
    let (mut event_loop, mut state) = headless_state_with(1, (128, 128), false);
    let stream = spawn_client_streams(&mut state, 1).pop().expect("stream");
    let (step_tx, step_rx) = mpsc::channel();
    let (go_tx, go_rx) = mpsc::channel();
    let worker = thread::spawn(move || {
        let mut peer = NotifyPeer::connect(stream);
        let qh = peer.queue.handle();
        let inhibitor = peer.inhibit.inhibit(&qh, ());
        let standard = peer
            .notifier
            .get_idle_notification(0, &peer.seat, &qh, false);
        let input_only = peer
            .notifier
            .get_input_idle_notification(0, &peer.seat, &qh, true);
        peer.roundtrip();
        let first = (
            peer.data.standard_idled,
            peer.data.standard_resumed,
            peer.data.input_only_idled,
        );
        if step_tx.send(first).is_err() || go_rx.recv().is_err() {
            return;
        }
        inhibitor.destroy();
        peer.roundtrip();
        let second = (peer.data.standard_idled, peer.data.standard_resumed, 0);
        if step_tx.send(second).is_err() || go_rx.recv().is_err() {
            return;
        }
        let reinhibit = peer.inhibit.inhibit(&qh, ());
        peer.roundtrip();
        let third = (peer.data.standard_idled, peer.data.standard_resumed, 0);
        let _ = step_tx.send(third);
        drop((reinhibit, standard, input_only, peer));
    });

    let (idled, resumed, input_idled) = recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!((idled, resumed), (0, 0));
    assert_eq!(input_idled, 1);
    assert!(state.next_idle().is_none());
    go_tx.send(()).expect("continue");

    let (idled, resumed, _) = recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!((idled, resumed), (1, 0));
    go_tx.send(()).expect("continue");

    let (idled, resumed, _) = recv_turn(&mut state, &mut event_loop, &step_rx);
    assert_eq!((idled, resumed), (1, 1));
    worker.join().expect("worker");
}

#[test]
fn next_idle_skips_inhibited_standard_notifications_and_keeps_input_only() {
    let (mut event_loop, mut state) = headless_state_with(1, (128, 128), false);
    let stream = spawn_client_streams(&mut state, 1).pop().expect("stream");
    let (step_tx, step_rx) = mpsc::channel();
    let (go_tx, go_rx) = mpsc::channel();
    let worker = thread::spawn(move || {
        let mut peer = NotifyPeer::connect(stream);
        let qh = peer.queue.handle();
        let inhibitor = peer.inhibit.inhibit(&qh, ());
        let standard = peer
            .notifier
            .get_idle_notification(10, &peer.seat, &qh, false);
        peer.roundtrip();
        if !step(&step_tx, &go_rx) {
            return;
        }
        let input_only = peer
            .notifier
            .get_input_idle_notification(60_000, &peer.seat, &qh, true);
        peer.roundtrip();
        if !step(&step_tx, &go_rx) {
            return;
        }
        input_only.destroy();
        inhibitor.destroy();
        peer.roundtrip();
        let _ = step(&step_tx, &go_rx);
        drop((standard, peer));
    });

    recv_turn(&mut state, &mut event_loop, &step_rx);
    assert!(
        state.next_idle().is_none(),
        "inhibited standard notification must not schedule a wakeup"
    );
    go_tx.send(()).expect("continue");

    recv_turn(&mut state, &mut event_loop, &step_rx);
    assert!(
        state.next_idle().is_some(),
        "input-only notification must still schedule a wakeup while inhibited"
    );
    go_tx.send(()).expect("continue");

    recv_turn(&mut state, &mut event_loop, &step_rx);
    assert!(
        state.next_idle().is_some(),
        "standard notification must schedule a wakeup after uninhibiting"
    );
    let _ = go_tx.send(());
    worker.join().expect("worker");
}
