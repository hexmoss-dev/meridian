use std::{
    os::unix::net::UnixStream,
    time::{Duration, Instant},
};

use calloop::EventLoop;
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_compositor::WlCompositor, wl_registry::WlRegistry, wl_seat::WlSeat,
        wl_surface::WlSurface as ClientSurface, wl_touch::WlTouch as ClientTouch,
    },
};

use super::*;
use crate::{
    config::{BackendKind, Config, SettingsSource},
    geometry::Size,
    grabs::{FingerGrab, MoveGrab},
    selection::drag::DragGrab,
    touch::Finger,
    window::WindowId,
};

#[derive(Default)]
struct TouchClient {
    frames: usize,
}

impl Dispatch<WlRegistry, GlobalListContents> for TouchClient {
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

macro_rules! ignore_touch_dispatch {
        ($($ty:ty),+ $(,)?) => {
            $(
                impl Dispatch<$ty, ()> for TouchClient {
                    fn event(
                        _: &mut Self,
                        _: &$ty,
                        _: <$ty as wayland_client::Proxy>::Event,
                        (): &(),
                        _: &Connection,
                        _: &QueueHandle<Self>,
                    ) {}
                }
            )+
        };
    }

ignore_touch_dispatch!(WlCompositor, ClientSurface, WlSeat);

impl Dispatch<ClientTouch, ()> for TouchClient {
    fn event(
        client: &mut Self,
        _: &ClientTouch,
        event: wayland_client::protocol::wl_touch::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if matches!(event, wayland_client::protocol::wl_touch::Event::Frame) {
            client.frames += 1;
        }
    }
}

struct ClientHandle {
    surfaces: Vec<WlSurface>,
    done_tx: std::sync::mpsc::Sender<()>,
    handle: std::thread::JoinHandle<usize>,
}

fn attach_touch_client(
    event_loop: &mut EventLoop<'static, State>,
    state: &mut State,
    surface_count: usize,
) -> ClientHandle {
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    let before = state.seat.touch.resources.len();
    state.add_client(server_end);

    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let handle = std::thread::spawn(move || {
        let conn = Connection::from_socket(client_end).expect("wayland connection");
        let (globals, mut queue) = registry_queue_init::<TouchClient>(&conn).expect("registry");
        let qh = queue.handle();
        let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("wl_compositor");
        let seat: WlSeat = globals.bind(&qh, 1..=7, ()).expect("wl_seat");
        let _touch = seat.get_touch(&qh, ());
        let surfaces: Vec<_> = (0..surface_count)
            .map(|_| {
                let surf = compositor.create_surface(&qh, ());
                surf.commit();
                surf
            })
            .collect();
        let mut client = TouchClient::default();
        queue.roundtrip(&mut client).expect("roundtrip");
        let ids: Vec<_> = surfaces.iter().map(|s| s.id().protocol_id()).collect();
        ready_tx.send(ids).expect("ready");
        let _ = done_rx.recv();
        let _ = queue.roundtrip(&mut client);
        client.frames
    });

    let deadline = Instant::now() + Duration::from_secs(5);
    let surface_ids = loop {
        if let Ok(ids) = ready_rx.try_recv() {
            break ids;
        }
        assert!(Instant::now() < deadline, "timed out waiting for client");
        state
            .turn(event_loop, Some(Duration::from_millis(5)))
            .expect("turn");
    };
    let client = state.seat.touch.resources[before].client().expect("client");
    let surfaces = surface_ids
        .into_iter()
        .map(|id| {
            client
                .object_from_protocol_id::<WlSurface>(&state.display, id)
                .expect("client surface")
        })
        .collect();
    ClientHandle {
        surfaces,
        done_tx,
        handle,
    }
}

fn state_with_touch_surface() -> (
    EventLoop<'static, State>,
    State,
    WlSurface,
    std::sync::mpsc::Sender<()>,
    std::thread::JoinHandle<usize>,
) {
    let mut event_loop = EventLoop::try_new().expect("event loop");
    let config = Config {
        backend: BackendKind::Headless { outputs: 1 },
        output_size: Some(Size::from((800, 600))),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    let mut state = State::new(&config, &mut event_loop, false).expect("headless state");
    state.add_touchscreen();
    let mut client = attach_touch_client(&mut event_loop, &mut state, 1);
    let surface = client.surfaces.remove(0);
    (event_loop, state, surface, client.done_tx, client.handle)
}

fn finish_touch_client(
    event_loop: &mut EventLoop<'static, State>,
    state: &mut State,
    done_tx: &std::sync::mpsc::Sender<()>,
    handle: std::thread::JoinHandle<usize>,
) -> usize {
    let _ = done_tx.send(());
    let deadline = Instant::now() + Duration::from_secs(5);
    while !handle.is_finished() {
        assert!(Instant::now() < deadline, "timed out waiting for client");
        state
            .turn(event_loop, Some(Duration::from_millis(5)))
            .expect("turn");
    }
    handle.join().expect("client thread")
}

#[test]
fn multi_touch_tracks_serial_per_slot_and_unset_touch_grab_clears_press() {
    let (mut event_loop, mut state, surface, done_tx, handle) = state_with_touch_surface();
    let hit: SurfaceHit = (surface.clone(), (0.0, 0.0).into());
    let now = InputTime::now();

    state.touch_down_on(0, hit.clone(), (100.0, 100.0).into(), now);
    let serial0 = state.seat.touch.last_down().expect("slot 0 serial").0;

    state.touch_down_on(1, hit, (200.0, 140.0).into(), now);
    let serial1 = state.seat.touch.last_down().expect("slot 1 serial").0;
    assert_ne!(serial0, serial1);

    // Both held slots resolve through held_press simultaneously.
    assert_eq!(
        state.seat.touch.held_press(serial0).map(|p| p.slot),
        Some(0)
    );
    assert_eq!(
        state.seat.touch.held_press(serial1).map(|p| p.slot),
        Some(1)
    );

    // Lifting slot 0 invalidates serial0 while slot 1 stays valid.
    state.touch_up_of(0, now);
    assert!(state.seat.touch.held_press(serial0).is_none());
    assert_eq!(
        state.seat.touch.held_press(serial1).map(|p| p.slot),
        Some(1)
    );

    // Cancelling a touch drag mid-flight via unset_touch_grab leaves no stale press.
    state.set_touch_grab(DragGrab::new(99, surface, None, Some(1)));
    state.unset_touch_grab();
    assert!(state.seat.touch.grab().is_none());
    assert!(state.seat.touch.press().is_none());
    assert!(state.seat.touch.held_press(serial1).is_none());

    let _ = finish_touch_client(&mut event_loop, &mut state, &done_tx, handle);
}

#[test]
fn cancelling_sibling_slot_preserves_window_grab() {
    let mut event_loop = EventLoop::try_new().expect("event loop");
    let config = Config {
        backend: BackendKind::Headless { outputs: 1 },
        output_size: Some(Size::from((800, 600))),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    let mut state = State::new(&config, &mut event_loop, false).expect("headless state");
    state.add_touchscreen();
    let client_a = attach_touch_client(&mut event_loop, &mut state, 2);
    let (surf_a1, surf_a2) = (&client_a.surfaces[0], &client_a.surfaces[1]);
    let now = InputTime::now();

    let place = |x, y| Point::from((x, y));
    let hit_a1: SurfaceHit = (surf_a1.clone(), (0.0, 0.0).into());
    let hit_a2: SurfaceHit = (surf_a2.clone(), (0.0, 0.0).into());
    state.touch.finger_places.insert(0, place(100.0, 100.0));
    state
        .touch
        .touches
        .insert(0, Finger::Surface(hit_a1.clone(), place(100.0, 100.0)));
    state.touch_down_on(0, hit_a1, place(100.0, 100.0), now);
    state.hold_window_by_finger(
        0,
        FingerGrab::Move(MoveGrab {
            start: place(100.0, 100.0),
            window: WindowId(1),
            origin: (50, 50).into(),
            unfill: false,
            by_touch: true,
        }),
    );
    state.touch.finger_places.insert(1, place(200.0, 100.0));
    state
        .touch
        .touches
        .insert(1, Finger::Surface(hit_a2.clone(), place(200.0, 100.0)));
    state.touch_down_on(1, hit_a2, place(200.0, 100.0), now);

    state.touch_cancelled(1);
    assert_eq!(state.seat.touch.window_slot(), Some(0));
    assert!(state.touch.touches.contains_key(&0));
    assert!(!state.touch.touches.contains_key(&1));

    state.touch_cancelled(0);
    assert!(state.seat.touch.window_slot().is_none());
    assert!(!state.touch.touches.contains_key(&0));

    let _ = finish_touch_client(
        &mut event_loop,
        &mut state,
        &client_a.done_tx,
        client_a.handle,
    );
}

#[test]
fn flush_touch_segment_emits_frame_on_reused_slot_boundary() {
    let (mut event_loop, mut state, surface, done_tx, handle) = state_with_touch_surface();
    let hit: SurfaceHit = (surface.clone(), (0.0, 0.0).into());
    let now = InputTime::now();

    state.touch.finger_places.insert(0, (100.0, 100.0).into());
    state
        .touch
        .touches
        .insert(0, Finger::Surface(hit.clone(), (100.0, 100.0).into()));
    state.touch_down_on(0, hit.clone(), (100.0, 100.0).into(), now);
    state.touch.finger_places.insert(1, (200.0, 100.0).into());
    state
        .touch
        .touches
        .insert(1, Finger::Surface(hit.clone(), (200.0, 100.0).into()));
    state.touch_down_on(1, hit, (200.0, 100.0).into(), now);
    state.touch_frame_end();

    // Up(1) splits into segment 1, then Down(1) + Up(0) run in segment 2;
    // each segment must end with its own wl_touch.frame (3 frames total).
    state.touch_up(1, now);
    state.touch_down(1, (220.0, 120.0).into(), now);
    state.touch_up(0, now);
    state.touch_frame();
    assert_eq!(state.seat.touch.unframed, Vec::<WlSurface>::new());

    let frames = finish_touch_client(&mut event_loop, &mut state, &done_tx, handle);
    assert_eq!(
        frames, 3,
        "reused-slot Up segment did not emit wl_touch.frame"
    );
}

#[derive(Debug, PartialEq)]
enum Received {
    Down(i32),
    Shape(i32, i32, i32),
    Orientation(i32, i32),
    Frame,
}

#[derive(Default)]
struct MetricClient {
    events: Vec<Received>,
}

impl Dispatch<WlRegistry, GlobalListContents> for MetricClient {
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

macro_rules! ignore_metric_dispatch {
    ($($ty:ty),+ $(,)?) => {
        $(
            impl Dispatch<$ty, ()> for MetricClient {
                fn event(
                    _: &mut Self,
                    _: &$ty,
                    _: <$ty as wayland_client::Proxy>::Event,
                    (): &(),
                    _: &Connection,
                    _: &QueueHandle<Self>,
                ) {}
            }
        )+
    };
}

ignore_metric_dispatch!(WlCompositor, ClientSurface, WlSeat);

impl Dispatch<ClientTouch, ()> for MetricClient {
    fn event(
        client: &mut Self,
        _: &ClientTouch,
        event: wayland_client::protocol::wl_touch::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wayland_client::protocol::wl_touch::Event::Down { id, .. } => {
                client.events.push(Received::Down(id));
            }
            wayland_client::protocol::wl_touch::Event::Shape { id, major, minor } => {
                client.events.push(Received::Shape(
                    id,
                    major.round() as i32,
                    minor.round() as i32,
                ));
            }
            wayland_client::protocol::wl_touch::Event::Orientation { id, orientation } => {
                client
                    .events
                    .push(Received::Orientation(id, orientation.round() as i32));
            }
            wayland_client::protocol::wl_touch::Event::Frame => {
                client.events.push(Received::Frame);
            }
            _ => {}
        }
    }
}

fn spawn_metric_client(
    event_loop: &mut EventLoop<'static, State>,
    state: &mut State,
    seat_version: u32,
) -> (
    WlSurface,
    std::sync::mpsc::Sender<()>,
    std::thread::JoinHandle<Vec<Received>>,
) {
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    let before = state.seat.touch.resources.len();
    state.add_client(server_end);
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let handle = std::thread::spawn(move || {
        let conn = Connection::from_socket(client_end).expect("wayland connection");
        let (globals, mut queue) = registry_queue_init::<MetricClient>(&conn).expect("registry");
        let qh = queue.handle();
        let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("wl_compositor");
        let seat: WlSeat = globals
            .bind(&qh, seat_version..=seat_version, ())
            .expect("wl_seat");
        let _touch = seat.get_touch(&qh, ());
        let surf = compositor.create_surface(&qh, ());
        surf.commit();
        let mut client = MetricClient::default();
        queue.roundtrip(&mut client).expect("roundtrip");
        ready_tx.send(surf.id().protocol_id()).expect("ready");
        let _ = done_rx.recv();
        let _ = queue.roundtrip(&mut client);
        client.events
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    let surface_id = loop {
        if let Ok(id) = ready_rx.try_recv() {
            break id;
        }
        assert!(Instant::now() < deadline, "timed out waiting for client");
        state
            .turn(event_loop, Some(Duration::from_millis(5)))
            .expect("turn");
    };
    let client = state.seat.touch.resources[before].client().expect("client");
    let surface = client
        .object_from_protocol_id::<WlSurface>(&state.display, surface_id)
        .expect("client surface");
    (surface, done_tx, handle)
}

#[test]
fn touch_shape_and_orientation_emit_before_frame_only_for_v6_clients() {
    let mut event_loop = EventLoop::try_new().expect("event loop");
    let config = Config {
        backend: BackendKind::Headless { outputs: 1 },
        output_size: Some(Size::from((800, 600))),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    let mut state = State::new(&config, &mut event_loop, false).expect("headless state");
    state.add_touchscreen();

    let (surf_v6, done_v6, handle_v6) = spawn_metric_client(&mut event_loop, &mut state, 7);
    let (surf_v5, done_v5, handle_v5) = spawn_metric_client(&mut event_loop, &mut state, 5);
    let now = InputTime::now();

    state.touch_shape_of(0, 14.0, 9.0);
    state.touch_orientation_of(0, 35.0);
    state.touch_down_on(0, (surf_v6, (0.0, 0.0).into()), (100.0, 100.0).into(), now);
    state.touch_shape_of(0, 0.0, 9.0);
    state.touch_shape_of(0, f64::NAN, 9.0);
    state.touch_orientation_of(0, f64::INFINITY);
    state.touch_frame_end();

    state.touch_shape_of(0, 18.0, 11.0);
    state.touch_orientation_of(0, -15.0);
    state.touch_frame_end();

    state.touch_shape_of(1, 12.0, 8.0);
    state.touch_orientation_of(1, 20.0);
    state.touch_down_on(1, (surf_v5, (0.0, 0.0).into()), (100.0, 100.0).into(), now);
    state.touch_frame_end();

    let finish = |event_loop: &mut EventLoop<'static, State>,
                  state: &mut State,
                  done_tx: std::sync::mpsc::Sender<()>,
                  handle: std::thread::JoinHandle<Vec<Received>>| {
        done_tx.send(()).expect("done");
        let deadline = Instant::now() + Duration::from_secs(5);
        while !handle.is_finished() {
            assert!(Instant::now() < deadline, "timed out finishing client");
            state
                .turn(event_loop, Some(Duration::from_millis(5)))
                .expect("turn");
        }
        handle.join().expect("join")
    };

    let v6_events = finish(&mut event_loop, &mut state, done_v6, handle_v6);
    let v5_events = finish(&mut event_loop, &mut state, done_v5, handle_v5);

    assert_eq!(
        v6_events,
        vec![
            Received::Down(0),
            Received::Shape(0, 14, 9),
            Received::Orientation(0, 35),
            Received::Frame,
            Received::Shape(0, 18, 11),
            Received::Orientation(0, -15),
            Received::Frame,
        ]
    );
    assert_eq!(v5_events, vec![Received::Down(1), Received::Frame]);
}
