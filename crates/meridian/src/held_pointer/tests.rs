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
    wp::{
        pointer_constraints::zv1::client::{
            zwp_locked_pointer_v1::{self, ZwpLockedPointerV1},
            zwp_pointer_constraints_v1::{Lifetime, ZwpPointerConstraintsV1},
        },
        relative_pointer::zv1::client::{
            zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1,
            zwp_relative_pointer_v1::{self, ZwpRelativePointerV1},
        },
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
    relative: Vec<(f64, f64)>,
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
    ZwpRelativePointerManagerV1,
);

impl Dispatch<ZwpRelativePointerV1, ()> for HintClient {
    fn event(
        state: &mut Self,
        _: &ZwpRelativePointerV1,
        event: zwp_relative_pointer_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwp_relative_pointer_v1::Event::RelativeMotion { dx, dy, .. } = event {
            state.relative.push((dx, dy));
        }
    }
}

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
    Lock,
    TakeRelative(mpsc::Sender<Vec<(f64, f64)>>),
    Quit,
}

fn turn_until<T>(
    event_loop: &mut EventLoop<'static, State>,
    state: &mut State,
    rx: &mpsc::Receiver<T>,
) -> T {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(value) = rx.try_recv() {
            return value;
        }
        assert!(Instant::now() < deadline, "timed out waiting for client");
        state
            .turn(event_loop, Some(Duration::from_millis(5)))
            .expect("turn");
    }
}

fn join_client(
    event_loop: &mut EventLoop<'static, State>,
    state: &mut State,
    cmd_tx: &mpsc::Sender<HintCommand>,
    thread: std::thread::JoinHandle<()>,
) {
    let _ = cmd_tx.send(HintCommand::Quit);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !thread.is_finished() {
        assert!(Instant::now() < deadline, "timed out joining client");
        state
            .turn(event_loop, Some(Duration::from_millis(5)))
            .expect("turn");
    }
    thread.join().expect("client thread");
}

fn attach_shm_buffer(
    shm: &WlShm,
    surface: &ClientSurface,
    qh: &QueueHandle<HintClient>,
) -> (WlShmPool, WlBuffer, std::fs::File) {
    let (width, height) = (400_i32, 300_i32);
    let bytes = (width * height * 4) as u64;
    let file = tempfile::tempfile().expect("shm file");
    file.set_len(bytes).expect("set len");
    let pool = shm.create_pool(file.as_fd(), bytes as i32, qh, ());
    let buffer = pool.create_buffer(0, width, height, width * 4, Format::Argb8888, qh, ());
    surface.attach(Some(&buffer), 0, 0);
    surface.commit();
    (pool, buffer, file)
}

fn run_hint_commands(
    queue: &mut wayland_client::EventQueue<HintClient>,
    client: &mut HintClient,
    surface: &ClientSurface,
    pointer: &WlPointer,
    constraints: &ZwpPointerConstraintsV1,
    hinted_tx: &mpsc::Sender<()>,
    cmd_rx: mpsc::Receiver<HintCommand>,
) {
    let qh = queue.handle();
    let mut locked = None;
    for cmd in cmd_rx {
        match cmd {
            HintCommand::LockWithHint(x, y) => {
                let lock =
                    constraints.lock_pointer(surface, pointer, None, Lifetime::Persistent, &qh, ());
                lock.set_cursor_position_hint(x, y);
                surface.commit();
                queue.roundtrip(client).expect("hinted");
                locked = Some(lock);
                hinted_tx.send(()).expect("hinted");
            }
            HintCommand::Lock => {
                let lock =
                    constraints.lock_pointer(surface, pointer, None, Lifetime::Persistent, &qh, ());
                queue.roundtrip(client).expect("locked");
                locked = Some(lock);
                hinted_tx.send(()).expect("locked");
            }
            HintCommand::TakeRelative(reply) => {
                queue.roundtrip(client).expect("relative roundtrip");
                let _ = reply.send(std::mem::take(&mut client.relative));
            }
            HintCommand::Quit => break,
        }
    }
    drop(locked);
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
        let relative_mgr: ZwpRelativePointerManagerV1 =
            globals.bind(&qh, 1..=1, ()).expect("relative_pointer");
        let pointer = seat.get_pointer(&qh, ());
        let _relative = relative_mgr.get_relative_pointer(&pointer, &qh, ());

        let surface = compositor.create_surface(&qh, ());
        let xdg_surface = wm.get_xdg_surface(&surface, &qh, ());
        let _toplevel = xdg_surface.get_toplevel(&qh, ());
        surface.commit();

        let mut client = HintClient::default();
        while !client.configured {
            queue.blocking_dispatch(&mut client).expect("configure");
        }
        let _shm = attach_shm_buffer(&shm, &surface, &qh);
        queue.roundtrip(&mut client).expect("mapped");
        mapped_tx.send(()).expect("mapped");
        run_hint_commands(
            &mut queue,
            &mut client,
            &surface,
            &pointer,
            &constraints,
            &hinted_tx,
            cmd_rx,
        );
    })
}

fn pointer_test_state() -> (EventLoop<'static, State>, State) {
    let mut event_loop = EventLoop::try_new().expect("event loop");
    let config = Config {
        backend: BackendKind::Headless { outputs: 1 },
        output_size: Some(Size::from((960, 640))),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    let state = State::new(&config, &mut event_loop, false).expect("headless state");
    (event_loop, state)
}

struct MappedClient {
    id: crate::window::WindowId,
    surface: wayland_server::protocol::wl_surface::WlSurface,
    cmd_tx: mpsc::Sender<HintCommand>,
    hinted_rx: mpsc::Receiver<()>,
    thread: std::thread::JoinHandle<()>,
}

fn spawn_mapped_window(
    event_loop: &mut EventLoop<'static, State>,
    state: &mut State,
    at: Point<i32, Logical>,
) -> MappedClient {
    let before = state.shell.windows.len();
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);
    let (mapped_tx, mapped_rx) = mpsc::channel();
    let (hinted_tx, hinted_rx) = mpsc::channel();
    let (cmd_tx, cmd_rx) = mpsc::channel();
    let thread = spawn_hint_client(client_end, mapped_tx, hinted_tx, cmd_rx);
    turn_until(event_loop, state, &mapped_rx);
    let id = state.shell.windows[before].id;
    let surface = state.shell.window(id).expect("window").wl_surface().clone();
    state.move_to(id, at);
    MappedClient {
        id,
        surface,
        cmd_tx,
        hinted_rx,
        thread,
    }
}

fn window_content_origin(state: &State, id: crate::window::WindowId) -> Point<f64, Logical> {
    let window = state.shell.window(id).expect("window");
    (window.content_origin() - window.geometry().loc).to_f64()
}

fn take_relative(
    event_loop: &mut EventLoop<'static, State>,
    state: &mut State,
    client: &MappedClient,
) -> Vec<(f64, f64)> {
    let (tx, rx) = mpsc::channel();
    client
        .cmd_tx
        .send(HintCommand::TakeRelative(tx))
        .expect("take relative");
    turn_until(event_loop, state, &rx)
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

    join_client(&mut event_loop, &mut state, &cmd_tx, thread);
}

#[test]
fn relative_motion_does_not_leak_to_unfocused_surfaces_during_grabs() {
    use crate::{
        pointer::BTN_LEFT,
        seat::{events::ButtonState, pointer::PointerGrab},
        serial::Serial,
    };

    let (mut event_loop, mut state) = pointer_test_state();
    let left = spawn_mapped_window(&mut event_loop, &mut state, Point::from((20, 40)));
    let right = spawn_mapped_window(&mut event_loop, &mut state, Point::from((460, 40)));
    let left_pt = window_content_origin(&state, left.id) + Point::from((50.0, 50.0));
    let right_pt = window_content_origin(&state, right.id) + Point::from((50.0, 50.0));

    // Hold a Click grab on `left`, move over `right`, then send relative motion.
    state.pointer_moved(left_pt, InputTime::now());
    state.pointer_button(BTN_LEFT, ButtonState::Pressed, InputTime::now());
    state.pointer_moved(right_pt, InputTime::now());
    let _ = take_relative(&mut event_loop, &mut state, &left);
    let _ = take_relative(&mut event_loop, &mut state, &right);
    state.pointer_moved_by(
        Point::from((12.0, -4.0)),
        Point::from((12.0, -4.0)),
        InputTime::now(),
    );
    assert_eq!(
        take_relative(&mut event_loop, &mut state, &left),
        vec![(12.0, -4.0)],
        "Click-grabbed focused surface must receive relative motion"
    );
    assert!(
        take_relative(&mut event_loop, &mut state, &right).is_empty(),
        "unfocused surface under cursor must not receive relative motion during Click grab"
    );
    state.pointer_button(BTN_LEFT, ButtonState::Released, InputTime::now());

    // During a compositor Move grab over `right`, neither client may receive relative motion.
    let grab = state
        .move_grab(left.id, right_pt, false)
        .expect("move grab");
    state.set_pointer_grab(PointerGrab::Move(grab), Serial::next(), true);
    state.pointer_moved_by(
        Point::from((8.0, 5.0)),
        Point::from((8.0, 5.0)),
        InputTime::now(),
    );
    assert!(
        take_relative(&mut event_loop, &mut state, &right).is_empty(),
        "unfocused surface must not receive relative motion during Move grab"
    );

    join_client(&mut event_loop, &mut state, &right.cmd_tx, right.thread);
    join_client(&mut event_loop, &mut state, &left.cmd_tx, left.thread);
}

#[test]
fn take_hold_requires_pointer_focus_and_blocks_during_grabs() {
    use crate::{seat::pointer::PointerGrab, serial::Serial};

    let (mut event_loop, mut state) = pointer_test_state();
    let game = spawn_mapped_window(&mut event_loop, &mut state, Point::from((100, 100)));
    state.focus(Some(game.id));
    let inside = window_content_origin(&state, game.id) + Point::from((50.0, 50.0));
    state.pointer_moved(inside, InputTime::now());

    // Start a Move grab (clearing pointer focus) before requesting a lock constraint.
    let grab = state.move_grab(game.id, inside, false).expect("move grab");
    state.set_pointer_grab(PointerGrab::Move(grab), Serial::next(), true);
    game.cmd_tx.send(HintCommand::Lock).expect("request lock");
    turn_until(&mut event_loop, &mut state, &game.hinted_rx);
    assert!(
        !state
            .constraint_of(&game.surface)
            .is_some_and(crate::seat::constraints::Constraint::is_active),
        "pointer constraint must not activate without wl_pointer focus during Move grab"
    );

    // A Menus grab also blocks activation even while pointer sits over the focused window.
    state.set_pointer_grab(PointerGrab::Menus, Serial::next(), false);
    state.take_hold();
    assert!(
        !state
            .constraint_of(&game.surface)
            .is_some_and(crate::seat::constraints::Constraint::is_active),
        "pointer constraint must not activate during Menus grab"
    );

    // Once the grab ends and pointer focus returns, the constraint activates.
    state.unset_pointer_grab(InputTime::now());
    state.repoint(InputTime::now());
    assert!(
        state
            .constraint_of(&game.surface)
            .is_some_and(crate::seat::constraints::Constraint::is_active),
        "pointer constraint should activate once focus returns without a blocking grab"
    );

    join_client(&mut event_loop, &mut state, &game.cmd_tx, game.thread);
}

#[test]
fn pointer_moved_absolute_respects_active_pointer_lock_under_covering_surface() {
    let (mut event_loop, mut state) = pointer_test_state();
    let cover = spawn_mapped_window(&mut event_loop, &mut state, Point::from((520, 100)));
    let game = spawn_mapped_window(&mut event_loop, &mut state, Point::from((100, 100)));
    state.focus(Some(game.id));
    let locked_at = window_content_origin(&state, game.id) + Point::from((50.0, 50.0));
    state.pointer_moved(locked_at, InputTime::now());
    game.cmd_tx.send(HintCommand::Lock).expect("lock");
    turn_until(&mut event_loop, &mut state, &game.hinted_rx);

    // Slide the unfocused window on top at the locked coordinates so `surface_under` hits `cover`
    // while `game` keeps its active pointer lock.
    state.move_to(cover.id, Point::from((100, 100)));
    if let Some(pos) = state.shell.windows.iter().position(|w| w.id == cover.id) {
        let win = state.shell.windows.remove(pos);
        state.shell.windows.push(win);
    }
    assert_eq!(
        state.surface_under(locked_at).map(|(s, _)| s),
        Some(cover.surface.clone())
    );
    assert!(
        state.active_locked_hit().is_some(),
        "locked surface must remain active_locked_hit"
    );

    state.pointer_moved_absolute(Point::from((800.0, 500.0)), InputTime::now());
    assert_eq!(
        state.shell.pointer, locked_at,
        "absolute pointer motion must not escape active pointer lock"
    );
    assert_eq!(
        state.seat.pointer.current_focus(),
        Some(&game.surface),
        "absolute pointer motion must not change pointer focus while locked"
    );

    join_client(&mut event_loop, &mut state, &cover.cmd_tx, cover.thread);
    join_client(&mut event_loop, &mut state, &game.cmd_tx, game.thread);
}
