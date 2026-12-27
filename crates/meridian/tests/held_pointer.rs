//! Windows holding the pointer, as games do: locked, the window told only
//! how it moves; confined, kept within the window; only while the window
//! is in use. And windows moving it within themselves.

use std::{
    os::{fd::AsFd, unix::net::UnixStream},
    sync::mpsc,
    time::{Duration, Instant},
};

use crate::support;
use meridian::control::{PointerAction, Request, Response, WindowInfo};
use wayland_client::{
    Connection, Dispatch, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer::WlBuffer,
        wl_compositor::WlCompositor,
        wl_pointer::WlPointer,
        wl_region::WlRegion,
        wl_registry::WlRegistry,
        wl_seat::WlSeat,
        wl_shm::{Format, WlShm},
        wl_shm_pool::WlShmPool,
        wl_subcompositor::WlSubcompositor,
        wl_subsurface::WlSubsurface,
        wl_surface::WlSurface,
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
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::Layer,
    zwlr_layer_surface_v1::{Anchor, KeyboardInteractivity},
};

use support::{
    Heard, Session, Solid,
    heard::Pointing,
    solid::{Holding, Layered, Running},
};

const BTN_LEFT: u32 = 0x110;
const HEIGHT: i32 = 200;

fn open(session: &Session, holding: Holding) -> (Running, WindowInfo) {
    let (client, window) = session.open_window(
        Solid::new("game", 0xFF0000)
            .size(300, HEIGHT)
            .holding_pointer(holding),
    );
    session.move_window(window.id, 200, 150);
    session.focus(window.id);
    session.settle();
    (client, session.window(window.id))
}

fn middle(window: &WindowInfo) -> (f64, f64) {
    (
        f64::from(window.x + window.width / 2),
        f64::from(window.y + window.height - HEIGHT / 2),
    )
}

fn pointer(session: &Session, action: PointerAction) {
    session.request(Request::Pointer(action));
}

fn held(client: &Running) {
    client.heard().wait_for("the pointer held", |heard| {
        matches!(heard, Heard::Held(true))
    });
}

#[test]
fn a_locked_pointer_stays_and_the_window_hears_how_it_moves() {
    let session = Session::start();
    let (client, window) = open(&session, Holding::Locked);
    let (x, y) = middle(&window);
    pointer(&session, PointerAction::MoveTo { x, y });
    held(&client);
    let mark = client.heard().mark();
    pointer(&session, PointerAction::MoveBy { dx: 40.0, dy: 0.0 });
    client.heard().wait_since(
        mark,
        "the motion",
        |heard| matches!(heard, Heard::Relative { dx, .. } if (dx - 40.0).abs() < 1e-6),
    );
    session.settle();
    let heard = client.heard().heard().split_off(mark);
    assert!(
        !heard
            .iter()
            .any(|heard| matches!(heard, Heard::Pointer(Pointing::Motion(..)))),
        "{heard:?}"
    );
}

#[test]
fn a_confined_pointer_stays_within_its_window() {
    let session = Session::start();
    let (client, window) = open(&session, Holding::Confined);
    let (x, y) = middle(&window);
    pointer(&session, PointerAction::MoveTo { x, y });
    held(&client);
    pointer(&session, PointerAction::MoveBy { dx: 600.0, dy: 0.0 });
    let mark = client.heard().mark();
    pointer(&session, PointerAction::Press(BTN_LEFT));
    pointer(&session, PointerAction::Release(BTN_LEFT));
    client
        .heard()
        .wait_since(mark, "a press on the window", |heard| {
            matches!(heard, Heard::Pressed { .. })
        });
}

#[test]
fn a_window_let_go_of_gives_the_pointer_back() {
    let session = Session::start();
    let (client, window) = open(&session, Holding::Locked);
    let (x, y) = middle(&window);
    pointer(&session, PointerAction::MoveTo { x, y });
    held(&client);
    let _other = session.open_window(Solid::new("other", 0x0000FF).size(200, 100));
    client.heard().wait_for("the pointer let go", |heard| {
        matches!(heard, Heard::Held(false))
    });
}

#[test]
fn a_window_let_go_of_puts_the_pointer_where_it_drew_it() {
    let session = Session::start();
    let (client, window) = open(&session, Holding::LockedDrawingAt(30.0, 40.0));
    let (x, y) = middle(&window);
    pointer(&session, PointerAction::MoveTo { x, y });
    held(&client);
    let (_other_client, other) = session.open_window(Solid::new("other", 0x0000FF).size(200, 100));
    session.move_window(other.id, 600, 400);
    client.heard().wait_for("the pointer let go", |heard| {
        matches!(heard, Heard::Held(false))
    });
    let drawn_at = (
        f64::from(window.x + 30),
        f64::from(window.y + window.height - HEIGHT + 40),
    );
    match session.request(Request::PointerPlace) {
        Response::PointerPlace { x, y, .. } => assert_eq!((x, y), drawn_at),
        other => panic!("pointer place: {other:?}"),
    }
}

#[test]
fn a_locked_pointer_hint_outside_the_layout_is_clamped_on_unlock() {
    let session = Session::start();
    let output = session.output("HEADLESS-1");
    let (client, window) = open(&session, Holding::LockedDrawingAt(50_000.0, -50_000.0));
    let (x, y) = middle(&window);
    pointer(&session, PointerAction::MoveTo { x, y });
    held(&client);
    let (_other_client, other) = session.open_window(Solid::new("other", 0x0000FF).size(200, 100));
    session.move_window(other.id, 600, 400);
    client.heard().wait_for("the pointer let go", |heard| {
        matches!(heard, Heard::Held(false))
    });
    match session.request(Request::PointerPlace) {
        Response::PointerPlace { x, y, .. } => {
            assert!(
                x >= 0.0
                    && x <= f64::from(output.width - 1)
                    && y >= 0.0
                    && y <= f64::from(output.height - 1),
                "pointer escaped layout: ({x}, {y}) outside {}x{}",
                output.width,
                output.height
            );
        }
        other => panic!("pointer place: {other:?}"),
    }
}

#[test]
fn a_window_not_in_use_does_not_hold_the_pointer() {
    let session = Session::start();
    let (client, window) = open(&session, Holding::Locked);
    let (_other_client, other) = session.open_window(Solid::new("other", 0x0000FF).size(200, 100));
    session.move_window(other.id, 600, 400);
    session.focus(other.id);
    let (x, y) = middle(&window);
    pointer(&session, PointerAction::MoveTo { x, y });
    pointer(&session, PointerAction::MoveBy { dx: 10.0, dy: 0.0 });
    session.settle();
    assert!(
        !client
            .heard()
            .heard()
            .iter()
            .any(|heard| matches!(heard, Heard::Held(true)))
    );
}

fn warping(session: &Session, to: (f64, f64)) -> Running {
    let (client, window) = session.open_window(
        Solid::new("drawing", 0xFF0000)
            .size(300, HEIGHT)
            .warping_pointer_to(to.0, to.1),
    );
    session.move_window(window.id, 200, 150);
    session.settle();
    let (x, y) = middle(&session.window(window.id));
    pointer(session, PointerAction::MoveTo { x, y });
    client
}

#[test]
fn a_window_moves_the_pointer_within_itself() {
    let session = Session::start();
    let client = warping(&session, (30.0, 40.0));
    client.heard().wait_for("the pointer moved there", |heard| {
        *heard == Heard::Pointer(Pointing::Motion(30.0, 40.0))
    });
    pointer(&session, PointerAction::MoveBy { dx: 10.0, dy: 0.0 });
    client
        .heard()
        .wait_for("the pointer moved on from there", |heard| {
            *heard == Heard::Pointer(Pointing::Motion(40.0, 40.0))
        });
}

#[test]
fn a_window_cannot_move_the_pointer_off_itself() {
    let session = Session::start();
    let client = warping(&session, (30.0, -60.0));
    client
        .heard()
        .wait_for("the warp taken up", |heard| *heard == Heard::Warped);
    pointer(&session, PointerAction::MoveBy { dx: 10.0, dy: 0.0 });
    client.heard().wait_for("the pointer moved on", |heard| {
        *heard == Heard::Pointer(Pointing::Motion(160.0, 100.0))
    });
}

#[test]
fn a_window_holding_the_pointer_before_it_came_hears_how_it_moves() {
    let session = Session::start();
    let (width, height) = session.size;
    let (x, y) = (f64::from(width / 2), f64::from(height / 2));
    pointer(&session, PointerAction::MoveTo { x, y });
    session.settle();
    // Opens under the pointer, which stays where it is.
    let (client, _) = session.open_window(
        Solid::new("game", 0xFF0000)
            .size(300, HEIGHT)
            .holding_pointer_at_once(Holding::Locked),
    );
    session.settle();
    let mark = client.heard().mark();
    pointer(&session, PointerAction::MoveBy { dx: 40.0, dy: 0.0 });
    pointer(&session, PointerAction::MoveBy { dx: 40.0, dy: 0.0 });
    client.heard().wait_since(
        mark,
        "the motion",
        |heard| matches!(heard, Heard::Relative { dx, .. } if (dx - 40.0).abs() < 1e-6),
    );
}

#[test]
fn a_confined_pointer_clamps_fast_motion_to_the_window_edge() {
    let session = Session::start();
    let (client, window) = open(&session, Holding::Confined);
    let (x, y) = middle(&window);
    pointer(&session, PointerAction::MoveTo { x, y });
    held(&client);
    pointer(&session, PointerAction::MoveBy { dx: 600.0, dy: 0.0 });
    session.settle();
    let right_edge = f64::from(window.x + window.width);
    match session.request(Request::PointerPlace) {
        Response::PointerPlace { x: placed_x, .. } => {
            assert!(
                placed_x >= right_edge - 2.0 && placed_x < right_edge,
                "fast motion must clamp flush to right edge {right_edge}, got {placed_x}"
            );
        }
        other => panic!("pointer place: {other:?}"),
    }
}

#[test]
fn a_non_focus_stealing_overlay_preserves_locked_pointer_relative_motion() {
    let session = Session::start();
    let (client, window) = open(&session, Holding::Locked);
    let (x, y) = middle(&window);
    pointer(&session, PointerAction::MoveTo { x, y });
    held(&client);

    let overlay = session.open(Solid::new("osd", 0x222222).size(0, 0).layered(Layered {
        layer: Layer::Overlay,
        anchor: Anchor::all(),
        keyboard: KeyboardInteractivity::None,
        ..Layered::default()
    }));
    overlay
        .heard()
        .wait_for("overlay drawn", |heard| matches!(heard, Heard::Drawn));
    session.settle();

    let before = match session.request(Request::PointerPlace) {
        Response::PointerPlace { x, y, .. } => (x, y),
        other => panic!("pointer place: {other:?}"),
    };
    let mark = client.heard().mark();
    pointer(
        &session,
        PointerAction::MoveBy {
            dx: 35.0,
            dy: -15.0,
        },
    );
    client.heard().wait_since(
        mark,
        "locked surface receives relative motion under non-focus-stealing overlay",
        |heard| {
            matches!(
                heard,
                Heard::Relative { dx, dy }
                    if (dx - 35.0).abs() < 1e-6 && (dy + 15.0).abs() < 1e-6
            )
        },
    );
    session.settle();
    let events = client.heard().heard();
    assert!(
        !events
            .iter()
            .any(|heard| matches!(heard, Heard::Held(false))),
        "non-focus-stealing overlay must not unlock pointer: {events:?}"
    );
    match session.request(Request::PointerPlace) {
        Response::PointerPlace { x: px, y: py, .. } => {
            assert!(
                (px - before.0).abs() < 1e-6 && (py - before.1).abs() < 1e-6,
                "frozen cursor moved under locked pointer: before={before:?} after=({px}, {py})"
            );
        }
        other => panic!("pointer place: {other:?}"),
    }
}

#[derive(Default)]
struct RawConstraintClient {
    configured: bool,
    events: Vec<bool>,
}

macro_rules! ignore_raw_dispatch {
    ($($ty:ty),+ $(,)?) => {
        $(
            impl Dispatch<$ty, ()> for RawConstraintClient {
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

ignore_raw_dispatch!(
    WlCompositor,
    WlSubcompositor,
    WlSubsurface,
    WlShm,
    WlShmPool,
    WlBuffer,
    WlRegion,
    WlSurface,
    WlSeat,
    WlPointer,
    XdgToplevel,
    ZwpPointerConstraintsV1,
);

impl Dispatch<WlRegistry, GlobalListContents> for RawConstraintClient {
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

impl Dispatch<XdgWmBase, ()> for RawConstraintClient {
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

impl Dispatch<XdgSurface, ()> for RawConstraintClient {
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

impl Dispatch<ZwpLockedPointerV1, ()> for RawConstraintClient {
    fn event(
        state: &mut Self,
        _: &ZwpLockedPointerV1,
        event: zwp_locked_pointer_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwp_locked_pointer_v1::Event::Locked => state.events.push(true),
            zwp_locked_pointer_v1::Event::Unlocked => state.events.push(false),
            _ => {}
        }
    }
}

fn shm_buffer(
    shm: &WlShm,
    qh: &QueueHandle<RawConstraintClient>,
    (w, h): (i32, i32),
) -> (WlShmPool, WlBuffer, std::fs::File) {
    let bytes = (w * h * 4) as u64;
    let file = tempfile::tempfile().expect("shm file");
    file.set_len(bytes).expect("set len");
    let pool = shm.create_pool(file.as_fd(), bytes as i32, qh, ());
    let buffer = pool.create_buffer(0, w, h, w * 4, Format::Argb8888, qh, ());
    (pool, buffer, file)
}

fn wait_lock_event(
    queue: &mut wayland_client::EventQueue<RawConstraintClient>,
    client: &mut RawConstraintClient,
    from: usize,
    wanted: bool,
    what: &str,
) -> usize {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        if let Some(pos) = client.events[from..].iter().position(|&ev| ev == wanted) {
            return from + pos + 1;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {what}; events={:?}",
            client.events
        );
        queue.roundtrip(client).expect("roundtrip");
        std::thread::sleep(Duration::from_millis(5));
    }
}

enum SubLockCmd {
    LockAndHint,
    WaitUnlocked,
    Quit,
}

fn spawn_subsurface_lock_client(
    stream: UnixStream,
    cmd_rx: mpsc::Receiver<SubLockCmd>,
    reply_tx: mpsc::Sender<()>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let conn = Connection::from_socket(stream).expect("connection");
        let (globals, mut queue) =
            registry_queue_init::<RawConstraintClient>(&conn).expect("registry");
        let qh = queue.handle();
        let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("wl_compositor");
        let subcompositor: WlSubcompositor =
            globals.bind(&qh, 1..=1, ()).expect("wl_subcompositor");
        let shm: WlShm = globals.bind(&qh, 1..=1, ()).expect("wl_shm");
        let wm: XdgWmBase = globals.bind(&qh, 1..=7, ()).expect("xdg_wm_base");
        let seat: WlSeat = globals.bind(&qh, 1..=7, ()).expect("wl_seat");
        let constraints: ZwpPointerConstraintsV1 =
            globals.bind(&qh, 1..=1, ()).expect("pointer_constraints");
        let pointer = seat.get_pointer(&qh, ());

        let parent = compositor.create_surface(&qh, ());
        let xdg_surface = wm.get_xdg_surface(&parent, &qh, ());
        let toplevel = xdg_surface.get_toplevel(&qh, ());
        toplevel.set_app_id("sublock".to_owned());
        parent.commit();

        let mut client = RawConstraintClient::default();
        while !client.configured {
            queue.blocking_dispatch(&mut client).expect("configure");
        }
        let (_parent_pool, parent_buf, _parent_file) = shm_buffer(&shm, &qh, (300, 200));
        parent.attach(Some(&parent_buf), 0, 0);

        let child = compositor.create_surface(&qh, ());
        let subsurface = subcompositor.get_subsurface(&child, &parent, &qh, ());
        subsurface.set_position(40, 25);
        subsurface.set_desync();
        let (_child_pool, child_buf, _child_file) = shm_buffer(&shm, &qh, (100, 100));
        child.attach(Some(&child_buf), 0, 0);
        child.commit();
        parent.commit();
        queue.roundtrip(&mut client).expect("mapped");

        let mut locked = None;
        let mut cursor = 0;
        for cmd in cmd_rx {
            match cmd {
                SubLockCmd::LockAndHint => {
                    let lock = constraints.lock_pointer(
                        &child,
                        &pointer,
                        None,
                        Lifetime::Persistent,
                        &qh,
                        (),
                    );
                    cursor = wait_lock_event(&mut queue, &mut client, cursor, true, "locked");
                    lock.set_cursor_position_hint(15.0, 10.0);
                    child.commit();
                    queue.roundtrip(&mut client).expect("hint committed");
                    locked = Some(lock);
                    reply_tx.send(()).expect("reply");
                }
                SubLockCmd::WaitUnlocked => {
                    cursor = wait_lock_event(&mut queue, &mut client, cursor, false, "unlocked");
                    reply_tx.send(()).expect("reply");
                }
                SubLockCmd::Quit => break,
            }
        }
        drop(locked);
    })
}

#[test]
fn a_locked_subsurface_warps_to_cursor_position_hint_at_subsurface_offset() {
    let session = Session::start();
    let (cmd_tx, cmd_rx) = mpsc::channel();
    let (reply_tx, reply_rx) = mpsc::channel();
    let thread = spawn_subsurface_lock_client(session.connect(), cmd_rx, reply_tx);

    let window = session.wait_window("sublock");
    session.move_window(window.id, 200, 150);
    session.focus(window.id);
    session.settle();
    let window = session.window(window.id);
    let content_x = f64::from(window.x);
    let content_y = f64::from(window.y + window.height - 200);
    pointer(
        &session,
        PointerAction::MoveTo {
            x: content_x + 40.0 + 50.0,
            y: content_y + 25.0 + 50.0,
        },
    );
    session.settle();

    cmd_tx.send(SubLockCmd::LockAndHint).expect("lock");
    reply_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("subsurface locked");

    let (_other_client, other) = session.open_window(Solid::new("other", 0x0000FF).size(200, 100));
    session.move_window(other.id, 600, 400);
    session.settle();
    cmd_tx.send(SubLockCmd::WaitUnlocked).expect("unlock");
    reply_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("subsurface unlocked");

    let expected = (content_x + 40.0 + 15.0, content_y + 25.0 + 10.0);
    match session.request(Request::PointerPlace) {
        Response::PointerPlace { x, y, .. } => {
            assert!(
                (x - expected.0).abs() < 1e-6 && (y - expected.1).abs() < 1e-6,
                "locked subsurface hint must warp to {expected:?}, got ({x}, {y})"
            );
        }
        other => panic!("pointer place: {other:?}"),
    }

    let _ = cmd_tx.send(SubLockCmd::Quit);
    thread.join().expect("subsurface client");
}

enum RegionLockCmd {
    LockAndToggleRegions,
    Quit,
}

fn spawn_region_lock_client(
    stream: UnixStream,
    cmd_rx: mpsc::Receiver<RegionLockCmd>,
    reply_tx: mpsc::Sender<()>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let conn = Connection::from_socket(stream).expect("connection");
        let (globals, mut queue) =
            registry_queue_init::<RawConstraintClient>(&conn).expect("registry");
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
        let toplevel = xdg_surface.get_toplevel(&qh, ());
        toplevel.set_app_id("reglock".to_owned());
        surface.commit();

        let mut client = RawConstraintClient::default();
        while !client.configured {
            queue.blocking_dispatch(&mut client).expect("configure");
        }
        let (_pool, buf, _file) = shm_buffer(&shm, &qh, (300, 200));
        surface.attach(Some(&buf), 0, 0);
        surface.commit();
        queue.roundtrip(&mut client).expect("mapped");

        for cmd in cmd_rx {
            match cmd {
                RegionLockCmd::LockAndToggleRegions => {
                    let wide = compositor.create_region(&qh, ());
                    wide.add(0, 0, 200, 200);
                    let lock = constraints.lock_pointer(
                        &surface,
                        &pointer,
                        Some(&wide),
                        Lifetime::Persistent,
                        &qh,
                        (),
                    );
                    let cursor = wait_lock_event(&mut queue, &mut client, 0, true, "initial lock");

                    let narrow = compositor.create_region(&qh, ());
                    narrow.add(0, 0, 100, 100);
                    lock.set_region(Some(&narrow));
                    surface.commit();
                    let cursor = wait_lock_event(
                        &mut queue,
                        &mut client,
                        cursor,
                        false,
                        "unlock after shrinking constraint region",
                    );

                    lock.set_region(Some(&wide));
                    surface.commit();
                    let _ = wait_lock_event(
                        &mut queue,
                        &mut client,
                        cursor,
                        true,
                        "re-lock after expanding constraint region",
                    );
                    drop(lock);
                    reply_tx.send(()).expect("reply");
                }
                RegionLockCmd::Quit => break,
            }
        }
    })
}

#[test]
fn committing_constraint_region_deactivates_excluded_and_activates_included_lock() {
    let session = Session::start();
    let (cmd_tx, cmd_rx) = mpsc::channel();
    let (reply_tx, reply_rx) = mpsc::channel();
    let thread = spawn_region_lock_client(session.connect(), cmd_rx, reply_tx);

    let window = session.wait_window("reglock");
    session.move_window(window.id, 200, 150);
    session.focus(window.id);
    session.settle();
    let window = session.window(window.id);
    let content_x = f64::from(window.x);
    let content_y = f64::from(window.y + window.height - 200);
    pointer(
        &session,
        PointerAction::MoveTo {
            x: content_x + 150.0,
            y: content_y + 100.0,
        },
    );
    session.settle();

    cmd_tx
        .send(RegionLockCmd::LockAndToggleRegions)
        .expect("toggle regions");
    reply_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("region shrink/expand must unlock then re-lock");

    let _ = cmd_tx.send(RegionLockCmd::Quit);
    thread.join().expect("region client");
}

mod warp_client {
    use std::{io::Write, os::fd::AsFd};

    use wayland_client::{
        Connection, Dispatch, EventQueue, Proxy, QueueHandle,
        globals::{GlobalListContents, registry_queue_init},
        protocol::{
            wl_buffer::WlBuffer,
            wl_compositor::WlCompositor,
            wl_pointer::{self, WlPointer},
            wl_registry,
            wl_seat::WlSeat,
            wl_shm::{self, WlShm},
            wl_shm_pool::WlShmPool,
            wl_subcompositor::WlSubcompositor,
            wl_subsurface::WlSubsurface,
            wl_surface::WlSurface,
        },
    };
    use wayland_protocols::{
        wp::{
            pointer_constraints::zv1::client::{
                zwp_locked_pointer_v1::{self, ZwpLockedPointerV1},
                zwp_pointer_constraints_v1::{self, ZwpPointerConstraintsV1},
            },
            pointer_warp::v1::client::wp_pointer_warp_v1::WpPointerWarpV1,
        },
        xdg::shell::client::{
            xdg_surface::{self, XdgSurface},
            xdg_toplevel::XdgToplevel,
            xdg_wm_base::{self, XdgWmBase},
        },
    };

    pub struct Client {
        queue: EventQueue<State>,
        state: State,
        pub surface: WlSurface,
        pub subsurface: Option<WlSurface>,
        _subsurface_role: Option<WlSubsurface>,
        pub pointer: WlPointer,
        warper: WpPointerWarpV1,
        _lock: Option<ZwpLockedPointerV1>,
        _toplevel: XdgToplevel,
        _xdg_surface: XdgSurface,
        _buffers: Vec<WlBuffer>,
    }

    #[derive(Default)]
    struct State {
        configured: bool,
        last_enter: Option<(WlSurface, u32, (f64, f64))>,
        motions: Vec<(f64, f64)>,
        locked: bool,
    }

    fn shm_buffer(shm: &WlShm, handle: &QueueHandle<State>, width: i32, height: i32) -> WlBuffer {
        let mut file = tempfile::tempfile().expect("shm file");
        let pixels = [0xFFu8; 4].repeat((width * height) as usize);
        file.write_all(&pixels).expect("write pixels");
        let pool = shm.create_pool(file.as_fd(), width * height * 4, handle, ());
        let buffer = pool.create_buffer(
            0,
            width,
            height,
            width * 4,
            wl_shm::Format::Argb8888,
            handle,
            (),
        );
        pool.destroy();
        buffer
    }

    impl Client {
        pub fn open(
            socket: std::os::unix::net::UnixStream,
            app_id: &str,
            size: (i32, i32),
            sub: Option<((i32, i32), (i32, i32))>,
            lock: bool,
        ) -> Self {
            let connection = Connection::from_socket(socket).expect("wayland connection");
            let (globals, mut queue) = registry_queue_init::<State>(&connection).expect("registry");
            let handle = queue.handle();
            let compositor: WlCompositor = globals.bind(&handle, 4..=6, ()).expect("compositor");
            let subcompositor: WlSubcompositor =
                globals.bind(&handle, 1..=1, ()).expect("subcompositor");
            let shm: WlShm = globals.bind(&handle, 1..=2, ()).expect("shm");
            let wm: XdgWmBase = globals.bind(&handle, 1..=6, ()).expect("xdg_wm_base");
            let seat: WlSeat = globals.bind(&handle, 1..=9, ()).expect("wl_seat");
            let warper: WpPointerWarpV1 = globals.bind(&handle, 1..=1, ()).expect("pointer_warp");
            let constraints: Option<ZwpPointerConstraintsV1> =
                lock.then(|| globals.bind(&handle, 1..=1, ()).expect("constraints"));

            let pointer = seat.get_pointer(&handle, ());
            let surface = compositor.create_surface(&handle, ());
            let xdg_surface = wm.get_xdg_surface(&surface, &handle, ());
            let toplevel = xdg_surface.get_toplevel(&handle, ());
            toplevel.set_app_id(app_id.to_owned());
            surface.commit();

            let mut state = State::default();
            while !state.configured {
                queue.blocking_dispatch(&mut state).expect("configure");
            }

            let mut buffers = vec![shm_buffer(&shm, &handle, size.0, size.1)];
            surface.attach(Some(&buffers[0]), 0, 0);
            surface.damage_buffer(0, 0, size.0, size.1);

            let (subsurface, subsurface_role) = if let Some(((sx, sy), (sw, sh))) = sub {
                let sub_surf = compositor.create_surface(&handle, ());
                let role = subcompositor.get_subsurface(&sub_surf, &surface, &handle, ());
                role.set_position(sx, sy);
                let sub_buf = shm_buffer(&shm, &handle, sw, sh);
                sub_surf.attach(Some(&sub_buf), 0, 0);
                sub_surf.damage_buffer(0, 0, sw, sh);
                sub_surf.commit();
                buffers.push(sub_buf);
                (Some(sub_surf), Some(role))
            } else {
                (None, None)
            };

            let lock_obj = constraints.map(|c| {
                c.lock_pointer(
                    &surface,
                    &pointer,
                    None,
                    zwp_pointer_constraints_v1::Lifetime::Persistent,
                    &handle,
                    (),
                )
            });

            surface.commit();
            queue.roundtrip(&mut state).expect("mapped");

            Self {
                queue,
                state,
                surface,
                subsurface,
                _subsurface_role: subsurface_role,
                pointer,
                warper,
                _lock: lock_obj,
                _toplevel: toplevel,
                _xdg_surface: xdg_surface,
                _buffers: buffers,
            }
        }

        pub fn roundtrip(&mut self) {
            self.queue.roundtrip(&mut self.state).expect("roundtrip");
        }

        pub fn enter_serial(&mut self) -> (WlSurface, u32, (f64, f64)) {
            self.roundtrip();
            self.state.last_enter.clone().expect("pointer enter serial")
        }

        pub fn is_locked(&mut self) -> bool {
            self.roundtrip();
            self.state.locked
        }

        pub fn clear_motions(&mut self) {
            self.roundtrip();
            self.state.motions.clear();
        }

        pub fn motions(&mut self) -> Vec<(f64, f64)> {
            self.roundtrip();
            self.state.motions.clone()
        }

        pub fn warp(&mut self, surface: &WlSurface, x: f64, y: f64, serial: u32) {
            self.warper
                .warp_pointer(surface, &self.pointer, x, y, serial);
            self.roundtrip();
        }
    }

    impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
        fn event(
            _: &mut Self,
            _: &wl_registry::WlRegistry,
            _: wl_registry::Event,
            _: &GlobalListContents,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    impl Dispatch<XdgWmBase, ()> for State {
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

    impl Dispatch<XdgSurface, ()> for State {
        fn event(
            state: &mut Self,
            xdg_surface: &XdgSurface,
            event: xdg_surface::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let xdg_surface::Event::Configure { serial } = event {
                xdg_surface.ack_configure(serial);
                state.configured = true;
            }
        }
    }

    impl Dispatch<WlPointer, ()> for State {
        fn event(
            state: &mut Self,
            _: &WlPointer,
            event: wl_pointer::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            match event {
                wl_pointer::Event::Enter {
                    serial,
                    surface,
                    surface_x,
                    surface_y,
                } => {
                    state.last_enter = Some((surface, serial, (surface_x, surface_y)));
                }
                wl_pointer::Event::Motion {
                    surface_x,
                    surface_y,
                    ..
                } => {
                    state.motions.push((surface_x, surface_y));
                }
                _ => {}
            }
        }
    }

    impl Dispatch<ZwpLockedPointerV1, ()> for State {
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
                zwp_locked_pointer_v1::Event::Unlocked => state.locked = false,
                _ => {}
            }
        }
    }

    macro_rules! ignore {
        ($($ty:ty),* $(,)?) => {$(
            impl Dispatch<$ty, ()> for State {
                fn event(_: &mut Self, _: &$ty, _: <$ty as Proxy>::Event, (): &(), _: &Connection, _: &QueueHandle<Self>) {}
            }
        )*};
    }

    ignore!(
        WlBuffer,
        WlCompositor,
        WlSeat,
        WlShm,
        WlShmPool,
        WlSubcompositor,
        WlSubsurface,
        WlSurface,
        WpPointerWarpV1,
        XdgToplevel,
        ZwpPointerConstraintsV1,
    );
}

fn pointer_place(session: &Session) -> (f64, f64) {
    match session.request(Request::PointerPlace) {
        Response::PointerPlace { x, y, .. } => (x, y),
        other => panic!("pointer place: {other:?}"),
    }
}

#[test]
fn warp_pointer_succeeds_during_implicit_click_grab_outside_surface() {
    let session = Session::start();
    let mut client =
        warp_client::Client::open(session.connect(), "warp-grab", (300, HEIGHT), None, false);
    let window = session.wait_window("warp-grab");
    session.move_window(window.id, 200, 150);
    session.focus(window.id);
    session.settle();
    let window = session.window(window.id);
    let content_top = f64::from(window.y + window.height - HEIGHT);

    let (mx, my) = middle(&window);
    pointer(&session, PointerAction::MoveTo { x: mx, y: my });
    session.settle();
    let (_, serial, _) = client.enter_serial();

    pointer(&session, PointerAction::Press(BTN_LEFT));
    pointer(&session, PointerAction::MoveTo { x: 20.0, y: 20.0 });
    session.settle();
    client.clear_motions();

    let surface = client.surface.clone();
    client.warp(&surface, 30.0, 40.0, serial);
    session.settle();
    let motions = client.motions();
    assert!(
        motions
            .iter()
            .any(|&(x, y)| (x - 30.0).abs() < 1e-3 && (y - 40.0).abs() < 1e-3),
        "expected warped motion at (30, 40) during implicit click grab, got {motions:?}"
    );
    let (px, py) = pointer_place(&session);
    assert!(
        (px - (f64::from(window.x) + 30.0)).abs() < 1e-3
            && (py - (content_top + 40.0)).abs() < 1e-3,
        "pointer place mismatch: ({px}, {py})"
    );
}

#[test]
fn warp_pointer_is_refused_during_active_pointer_lock() {
    let session = Session::start();
    let mut client =
        warp_client::Client::open(session.connect(), "warp-lock", (300, HEIGHT), None, true);
    let window = session.wait_window("warp-lock");
    session.move_window(window.id, 200, 150);
    session.focus(window.id);
    session.settle();
    let window = session.window(window.id);

    let (mx, my) = middle(&window);
    pointer(&session, PointerAction::MoveTo { x: mx, y: my });
    session.settle();
    assert!(client.is_locked(), "expected pointer lock active");
    let (_, serial, _) = client.enter_serial();
    client.clear_motions();

    let surface = client.surface.clone();
    client.warp(&surface, 30.0, 40.0, serial);
    session.settle();
    let motions = client.motions();
    assert!(
        motions.is_empty(),
        "warp must not deliver absolute motion during active lock, got {motions:?}"
    );
    assert_eq!(pointer_place(&session), (mx, my));
}

#[test]
fn warp_pointer_allows_cross_surface_subsurface_and_refuses_offscreen_target() {
    let session = Session::start();
    let mut client = warp_client::Client::open(
        session.connect(),
        "warp-sub",
        (300, HEIGHT),
        Some(((120, 60), (100, 80))),
        false,
    );
    let window = session.wait_window("warp-sub");
    session.move_window(window.id, 200, 150);
    session.focus(window.id);
    session.settle();
    let window = session.window(window.id);
    let content_top = f64::from(window.y + window.height - HEIGHT);

    // Enter main surface away from the subsurface at (120..220, 60..140).
    pointer(
        &session,
        PointerAction::MoveTo {
            x: f64::from(window.x) + 20.0,
            y: content_top + 20.0,
        },
    );
    session.settle();
    let (entered, serial, _) = client.enter_serial();
    assert_eq!(entered, client.surface);

    let sub = client.subsurface.clone().expect("subsurface");
    client.warp(&sub, 15.0, 25.0, serial);
    session.settle();
    let (entered_after, _, (ex, ey)) = client.enter_serial();
    assert_eq!(entered_after, sub, "warp should enter target subsurface");
    assert!((ex - 15.0).abs() < 1e-3 && (ey - 25.0).abs() < 1e-3);
    assert_eq!(
        pointer_place(&session),
        (f64::from(window.x) + 135.0, content_top + 85.0)
    );

    // Move window partially off the left edge of the output and try warping off-screen.
    session.move_window(window.id, -150, 150);
    session.settle();
    let moved = session.window(window.id);
    let moved_top = f64::from(moved.y + moved.height - HEIGHT);
    let visible = (20.0, moved_top + 20.0);
    pointer(
        &session,
        PointerAction::MoveTo {
            x: visible.0,
            y: visible.1,
        },
    );
    session.settle();
    let (_, new_serial, _) = client.enter_serial();
    let main_surface = client.surface.clone();
    client.warp(&main_surface, 10.0, 40.0, new_serial);
    session.settle();
    assert_eq!(
        pointer_place(&session),
        visible,
        "warp outside output layout must be refused"
    );
}
