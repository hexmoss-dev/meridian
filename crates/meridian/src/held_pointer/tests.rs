use std::{
    os::{fd::AsFd, unix::net::UnixStream},
    sync::mpsc,
    time::{Duration, Instant},
};

use calloop::EventLoop;
use wayland_client::{
    Connection, Dispatch, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer::WlBuffer,
        wl_compositor::WlCompositor,
        wl_pointer::WlPointer,
        wl_registry::WlRegistry,
        wl_seat::WlSeat,
        wl_shm::{Format, WlShm},
        wl_shm_pool::WlShmPool,
        wl_surface::WlSurface as ClientSurface,
    },
};
use wayland_protocols::{
    wp::pointer_constraints::zv1::client::{
        zwp_locked_pointer_v1::{self, ZwpLockedPointerV1},
        zwp_pointer_constraints_v1::{Lifetime, ZwpPointerConstraintsV1},
    },
    xdg::shell::client::{
        xdg_surface::{self, XdgSurface},
        xdg_toplevel::XdgToplevel,
        xdg_wm_base::{self, XdgWmBase},
    },
};
use wayland_server::Resource;

use super::clamp_confined_delta;
use crate::{
    compositor::RegionAttributes,
    config::{BackendKind, Config, SettingsSource},
    geometry::{Logical, Point, Rectangle, Size},
    seat::events::InputTime,
    state::{ClientState, State},
};

#[test]
fn confined_fast_motion_clamps_flush_to_region_edge() {
    let region = RegionAttributes::from_rects([Rectangle::new((0, 0).into(), (100, 100).into())]);
    let inside = |to: Point<f64, Logical>| {
        to.x >= 0.0
            && to.y >= 0.0
            && to.x < 100.0
            && to.y < 100.0
            && region.contains(to.to_i32_round())
    };

    let from = Point::from((90.0, 50.0));
    let clamped = clamp_confined_delta(from, Point::from((50.0, 0.0)), inside);
    let to = from + clamped;
    assert!(inside(to), "clamped point {to:?} must remain inside region");
    assert!(
        to.x >= 99.0,
        "fast rightward motion should clamp flush to right edge, got {to:?}"
    );

    let from_left = Point::from((10.0, 50.0));
    let clamped_left = clamp_confined_delta(from_left, Point::from((-50.0, 0.0)), inside);
    let to_left = from_left + clamped_left;
    assert!(
        inside(to_left),
        "clamped point {to_left:?} must remain inside region"
    );
    assert!(
        to_left.x <= 0.1,
        "fast leftward motion should clamp flush to left edge, got {to_left:?}"
    );

    let from_diag = Point::from((90.0, 40.0));
    let clamped_diag = clamp_confined_delta(from_diag, Point::from((50.0, 20.0)), inside);
    let to_diag = from_diag + clamped_diag;
    assert!(
        inside(to_diag),
        "diagonal wall-slide point {to_diag:?} must remain inside region"
    );
    assert!(to_diag.x >= 99.0, "X should clamp to wall, got {to_diag:?}");
    assert!(
        (to_diag.y - 60.0).abs() < 1e-3,
        "Y should preserve motion along wall, got {to_diag:?}"
    );
}

#[test]
fn confined_diagonal_motion_into_concave_cutout_stays_inside_region() {
    let l_shape = RegionAttributes::from_rects([
        Rectangle::new((0, 0).into(), (100, 50).into()),
        Rectangle::new((0, 50).into(), (50, 50).into()),
    ]);
    let inside = |to: Point<f64, Logical>| {
        to.x >= 0.0
            && to.y >= 0.0
            && to.x < 100.0
            && to.y < 100.0
            && l_shape.contains(to.to_i32_round())
    };

    let from = Point::from((45.0, 45.0));
    let equal = clamp_confined_delta(from, Point::from((20.0, 20.0)), inside);
    let to_equal = from + equal;
    assert!(
        inside(to_equal),
        "diagonal move into L-shape cutout escaped to {to_equal:?}"
    );
    assert!(
        equal.x.abs() > 1.0 || equal.y.abs() > 1.0,
        "concave corner fallback should keep a valid single-axis move, got {equal:?}"
    );

    let prefer_y = clamp_confined_delta(from, Point::from((10.0, 25.0)), inside);
    let to_y = from + prefer_y;
    assert!(
        inside(to_y),
        "asymmetric diagonal move into cutout escaped to {to_y:?}"
    );
    assert!(
        prefer_y.x.abs() < 1e-6 && (prefer_y.y - 25.0).abs() < 1e-3,
        "expected longer valid Y move (0, 25), got {prefer_y:?}"
    );
}

#[derive(Default)]
struct HintClient {
    configured: bool,
    locked: bool,
    unlocked: bool,
}

macro_rules! ignore_hint_dispatch {
    ($($ty:ty),+ $(,)?) => {
        $(
            impl Dispatch<$ty, ()> for HintClient {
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

ignore_hint_dispatch!(
    WlCompositor,
    WlShm,
    WlShmPool,
    WlBuffer,
    ClientSurface,
    WlSeat,
    WlPointer,
    XdgToplevel,
    ZwpPointerConstraintsV1,
);

impl Dispatch<WlRegistry, GlobalListContents> for HintClient {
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

impl Dispatch<XdgWmBase, ()> for HintClient {
    fn event(
        _: &mut Self,
        wm: &XdgWmBase,
        event: xdg_wm_base::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            wm.pong(serial);
        }
    }
}

impl Dispatch<XdgSurface, ()> for HintClient {
    fn event(
        state: &mut Self,
        surface: &XdgSurface,
        event: xdg_surface::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            surface.ack_configure(serial);
            state.configured = true;
        }
    }
}

impl Dispatch<ZwpLockedPointerV1, ()> for HintClient {
    fn event(
        state: &mut Self,
        _: &ZwpLockedPointerV1,
        event: zwp_locked_pointer_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwp_locked_pointer_v1::Event::Locked => state.locked = true,
            zwp_locked_pointer_v1::Event::Unlocked => state.unlocked = true,
            _ => {}
        }
    }
}

enum HintCommand {
    LockWithHint(f64, f64),
    Quit,
}

fn turn_until(
    event_loop: &mut EventLoop<'static, State>,
    state: &mut State,
    rx: &mpsc::Receiver<()>,
) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while rx.try_recv().is_err() {
        assert!(Instant::now() < deadline, "timed out waiting for client");
        state
            .turn(event_loop, Some(Duration::from_millis(5)))
            .expect("turn");
    }
}

fn spawn_hint_client(
    client_end: UnixStream,
    mapped_tx: mpsc::Sender<()>,
    hinted_tx: mpsc::Sender<()>,
    cmd_rx: mpsc::Receiver<HintCommand>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let conn = Connection::from_socket(client_end).expect("wayland connection");
        let (globals, mut queue) = registry_queue_init::<HintClient>(&conn).expect("registry");
        let qh = queue.handle();
        let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("wl_compositor");
        let shm: WlShm = globals.bind(&qh, 1..=1, ()).expect("wl_shm");
        let wm: XdgWmBase = globals.bind(&qh, 1..=7, ()).expect("xdg_wm_base");
        let seat: WlSeat = globals.bind(&qh, 1..=7, ()).expect("wl_seat");
        let constraints: ZwpPointerConstraintsV1 =
            globals.bind(&qh, 1..=1, ()).expect("pointer_constraints");
        let pointer = seat.get_pointer(&qh, ());

        let surface = compositor.create_surface(&qh, ());
        let xdg_surface = wm.get_xdg_surface(&surface, &qh, ());
        let _toplevel = xdg_surface.get_toplevel(&qh, ());
        surface.commit();

        let mut client = HintClient::default();
        while !client.configured {
            queue.blocking_dispatch(&mut client).expect("configure");
        }
        let (width, height) = (400_i32, 300_i32);
        let bytes = (width * height * 4) as u64;
        let file = tempfile::tempfile().expect("shm file");
        file.set_len(bytes).expect("set len");
        let pool = shm.create_pool(file.as_fd(), bytes as i32, &qh, ());
        let buffer = pool.create_buffer(0, width, height, width * 4, Format::Argb8888, &qh, ());
        surface.attach(Some(&buffer), 0, 0);
        surface.commit();
        queue.roundtrip(&mut client).expect("mapped");
        mapped_tx.send(()).expect("mapped");

        let mut locked = None;
        for cmd in cmd_rx {
            match cmd {
                HintCommand::LockWithHint(x, y) => {
                    let lock = constraints.lock_pointer(
                        &surface,
                        &pointer,
                        None,
                        Lifetime::Persistent,
                        &qh,
                        (),
                    );
                    lock.set_cursor_position_hint(x, y);
                    surface.commit();
                    queue.roundtrip(&mut client).expect("hinted");
                    locked = Some(lock);
                    hinted_tx.send(()).expect("hinted");
                }
                HintCommand::Quit => break,
            }
        }
        drop(locked);
    })
}

#[test]
fn cursor_position_hint_scales_down_by_client_scale() {
    let mut event_loop = EventLoop::try_new().expect("event loop");
    let config = Config {
        backend: BackendKind::Headless { outputs: 1 },
        output_size: Some(Size::from((800, 600))),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    let mut state = State::new(&config, &mut event_loop, false).expect("headless state");
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);

    let (mapped_tx, mapped_rx) = mpsc::channel();
    let (hinted_tx, hinted_rx) = mpsc::channel();
    let (cmd_tx, cmd_rx) = mpsc::channel();
    let thread = spawn_hint_client(client_end, mapped_tx, hinted_tx, cmd_rx);

    turn_until(&mut event_loop, &mut state, &mapped_rx);
    let id = state.shell.windows[0].id;
    let surface = state.shell.window(id).expect("window").wl_surface().clone();
    surface
        .client()
        .expect("client")
        .get_data::<ClientState>()
        .expect("client state")
        .compositor
        .set_client_scale(2.0);
    state.move_to(id, Point::from((100, 100)));
    state.focus(Some(id));

    let origin = {
        let window = state.shell.window(id).expect("window");
        (window.content_origin() - window.geometry().loc).to_f64()
    };
    state.pointer_moved(origin + Point::from((50.0, 50.0)), InputTime::now());

    cmd_tx
        .send(HintCommand::LockWithHint(120.0, 80.0))
        .expect("send lock");
    turn_until(&mut event_loop, &mut state, &hinted_rx);
    assert!(
        state
            .constraint_of(&surface)
            .is_some_and(crate::seat::constraints::Constraint::is_active),
        "lock must activate over focused window"
    );

    state.focus(None);
    let expected = origin + Point::from((60.0, 40.0));
    assert!(
        (state.shell.pointer.x - expected.x).abs() < 1e-6
            && (state.shell.pointer.y - expected.y).abs() < 1e-6,
        "client-scale 2.0 hint (120, 80) must warp to {expected:?}, got {:?}",
        state.shell.pointer
    );

    let _ = cmd_tx.send(HintCommand::Quit);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !thread.is_finished() {
        assert!(Instant::now() < deadline, "timed out joining client");
        state
            .turn(&mut event_loop, Some(Duration::from_millis(5)))
            .expect("turn");
    }
    thread.join().expect("client thread");
}
