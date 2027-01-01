use super::*;

fn rect(x: f64, y: f64, w: f64, h: f64) -> Rectangle<f64, Logical> {
    Rectangle::new((x, y).into(), (w, h).into())
}

#[test]
fn the_pill_sits_above_the_line_and_stays_on_the_output() {
    let area = rect(0.0, 0.0, 800.0, 600.0);
    let line = rect(300.0, 200.0, 0.0, 20.0);
    let (pill, source) = placed(line, 300.0, area);
    assert_eq!(pill, rect(240.0, 136.0, SIZE.0, SIZE.1));
    assert!((source.size.w * ZOOM - SIZE.0).abs() < 1e-9);
    assert!((source.loc.y + source.size.h / 2.0 - 210.0).abs() < 1e-9);

    let (top_left, _) = placed(rect(0.0, 10.0, 0.0, 20.0), 5.0, area);
    assert_eq!((top_left.loc.x, top_left.loc.y), (0.0, 0.0));

    let (right_edge, _) = placed(rect(795.0, 200.0, 0.0, 20.0), 795.0, area);
    assert_eq!((right_edge.loc.x, right_edge.loc.y), (680.0, 136.0));

    let (bottom_edge, _) = placed(rect(400.0, 650.0, 0.0, 20.0), 400.0, area);
    assert_eq!(
        (bottom_edge.loc.x, bottom_edge.loc.y),
        (340.0, 600.0 - SIZE.1)
    );
}

#[test]
fn height_clamps_to_bounds_and_rejects_non_positive_or_non_finite() {
    assert_eq!(clamp_height(0.0), None);
    assert_eq!(clamp_height(-12.0), None);
    assert_eq!(clamp_height(f64::NAN), None);
    assert_eq!(clamp_height(f64::INFINITY), None);
    assert_eq!(clamp_height(1.0), Some(MIN_HEIGHT));
    assert_eq!(clamp_height(24.0), Some(24.0));
    assert_eq!(clamp_height(500.0), Some(MAX_HEIGHT));
}

#[test]
fn clamp_to_surface_bounds_coordinates_and_rejects_empty_surface() {
    let size = Size::from((300, 200));
    assert_eq!(
        clamp_to_surface(120.0, 80.0, 20.0, size),
        Some((120.0, 80.0))
    );
    assert_eq!(clamp_to_surface(-50.0, -30.0, 20.0, size), Some((0.0, 0.0)));
    assert_eq!(
        clamp_to_surface(900.0, 500.0, 20.0, size),
        Some((300.0, 180.0))
    );
    assert_eq!(
        clamp_to_surface(10.0, 50.0, 200.0, Size::from((100, 50))),
        Some((10.0, 0.0))
    );
    assert_eq!(
        clamp_to_surface(10.0, 10.0, 20.0, Size::from((0, 200))),
        None
    );
    assert_eq!(
        clamp_to_surface(10.0, 10.0, 20.0, Size::from((200, 0))),
        None
    );
}

#[derive(Default)]
struct LoupeClient {
    windows_configured: usize,
    layer_configured: bool,
}

mod client_dispatch {
    use wayland_client::{
        Connection, Dispatch, QueueHandle,
        globals::GlobalListContents,
        protocol::{
            wl_buffer::WlBuffer, wl_compositor::WlCompositor, wl_registry::WlRegistry,
            wl_shm::WlShm, wl_shm_pool::WlShmPool, wl_surface::WlSurface,
        },
    };
    use wayland_protocols::xdg::shell::client::{
        xdg_surface::{self, XdgSurface},
        xdg_toplevel::XdgToplevel,
        xdg_wm_base::{self, XdgWmBase},
    };
    use wayland_protocols_wlr::layer_shell::v1::client::{
        zwlr_layer_shell_v1::ZwlrLayerShellV1,
        zwlr_layer_surface_v1::{self, ZwlrLayerSurfaceV1},
    };

    use super::LoupeClient;

    macro_rules! ignore_dispatch {
            ($($ty:ty),+ $(,)?) => {
                $(
                    impl Dispatch<$ty, ()> for LoupeClient {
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

    ignore_dispatch!(
        WlCompositor,
        WlShm,
        WlShmPool,
        WlBuffer,
        WlSurface,
        XdgToplevel,
        ZwlrLayerShellV1,
    );

    impl Dispatch<WlRegistry, GlobalListContents> for LoupeClient {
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

    impl Dispatch<XdgWmBase, ()> for LoupeClient {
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

    impl Dispatch<XdgSurface, ()> for LoupeClient {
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
                state.windows_configured += 1;
            }
        }
    }

    impl Dispatch<ZwlrLayerSurfaceV1, ()> for LoupeClient {
        fn event(
            state: &mut Self,
            surface: &ZwlrLayerSurfaceV1,
            event: zwlr_layer_surface_v1::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let zwlr_layer_surface_v1::Event::Configure { serial, .. } = event {
                surface.ack_configure(serial);
                state.layer_configured = true;
            }
        }
    }
}

fn spawn_two_windows_and_layer(
    client_end: std::os::unix::net::UnixStream,
    ready_tx: std::sync::mpsc::Sender<()>,
    done_rx: std::sync::mpsc::Receiver<()>,
) -> std::thread::JoinHandle<()> {
    use std::os::fd::AsFd;
    use wayland_client::{
        Connection,
        globals::registry_queue_init,
        protocol::{wl_compositor::WlCompositor, wl_shm::WlShm},
    };
    use wayland_protocols::xdg::shell::client::xdg_wm_base::XdgWmBase;
    use wayland_protocols_wlr::layer_shell::v1::client::{
        zwlr_layer_shell_v1::{Layer, ZwlrLayerShellV1},
        zwlr_layer_surface_v1::Anchor,
    };

    std::thread::spawn(move || {
        let conn = Connection::from_socket(client_end).expect("connect");
        let (globals, mut queue) = registry_queue_init::<LoupeClient>(&conn).expect("registry");
        let qh = queue.handle();
        let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("wl_compositor");
        let shm: WlShm = globals.bind(&qh, 1..=1, ()).expect("wl_shm");
        let wm_base: XdgWmBase = globals.bind(&qh, 1..=6, ()).expect("xdg_wm_base");
        let layers: ZwlrLayerShellV1 = globals.bind(&qh, 1..=4, ()).expect("layer_shell");

        let make_buf = |w: i32, h: i32| {
            let len = (w * h * 4).cast_unsigned();
            let file = tempfile::tempfile().expect("shm file");
            file.set_len(u64::from(len)).expect("set len");
            let pool = shm.create_pool(file.as_fd(), len.cast_signed(), &qh, ());
            pool.create_buffer(
                0,
                w,
                h,
                w * 4,
                wayland_client::protocol::wl_shm::Format::Argb8888,
                &qh,
                (),
            )
        };

        let s1 = compositor.create_surface(&qh, ());
        let x1 = wm_base.get_xdg_surface(&s1, &qh, ());
        let _t1 = x1.get_toplevel(&qh, ());
        s1.commit();

        let s2 = compositor.create_surface(&qh, ());
        let x2 = wm_base.get_xdg_surface(&s2, &qh, ());
        let _t2 = x2.get_toplevel(&qh, ());
        s2.commit();

        let ls = compositor.create_surface(&qh, ());
        let layer =
            layers.get_layer_surface(&ls, None, Layer::Overlay, "loupe-test".to_owned(), &qh, ());
        layer.set_anchor(Anchor::Top | Anchor::Left);
        layer.set_size(200, 100);
        ls.commit();

        let mut client = LoupeClient::default();
        while client.windows_configured < 2 || !client.layer_configured {
            queue.blocking_dispatch(&mut client).expect("configure");
        }

        let b1 = make_buf(300, 200);
        s1.attach(Some(&b1), 0, 0);
        s1.commit();

        let b2 = make_buf(300, 200);
        s2.attach(Some(&b2), 0, 0);
        s2.commit();

        let bl = make_buf(200, 100);
        ls.attach(Some(&bl), 0, 0);
        ls.commit();

        queue.roundtrip(&mut client).expect("mapped");
        ready_tx.send(()).expect("ready");
        let _ = done_rx.recv();
    })
}

fn state_with_two_windows_and_layer() -> (
    State,
    std::sync::mpsc::Sender<()>,
    std::thread::JoinHandle<()>,
) {
    use crate::config::{BackendKind, Config, SettingsSource};
    use calloop::EventLoop;
    use std::{
        os::unix::net::UnixStream,
        time::{Duration, Instant},
    };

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

    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let handle = spawn_two_windows_and_layer(client_end, ready_tx, done_rx);
    let deadline = Instant::now() + Duration::from_secs(5);
    while ready_rx.try_recv().is_err() {
        assert!(Instant::now() < deadline, "timed out waiting for client");
        state
            .turn(&mut event_loop, Some(Duration::from_millis(5)))
            .expect("turn");
    }
    (state, done_tx, handle)
}

#[test]
fn set_text_loupe_rejects_unfocused_toplevel_and_clamps_to_surface() {
    use crate::{layers::map_of, seat::events::InputTime};

    let (mut state, done_tx, handle) = state_with_two_windows_and_layer();
    let output = state.shell.outputs[0].clone();

    assert_eq!(state.shell.windows.len(), 2);
    let first_id = state.shell.windows[0].id;
    let second_id = state.shell.windows[1].id;
    let first_surface = state.shell.windows[0].wl_surface().clone();
    let second_surface = state.shell.windows[1].wl_surface().clone();
    let layer_surface = map_of(&output)
        .layers()
        .next()
        .expect("layer")
        .wl_surface()
        .clone();

    state.focus(Some(first_id));
    let first_origin = state
        .shell
        .surface_origin(&first_surface)
        .expect("first origin")
        .to_f64();

    // Unfocused toplevel is rejected.
    state.set_text_loupe(&second_surface, 50.0, 50.0, 20.0);
    assert!(state.shell.text_loupe.owner.is_none());
    assert!(
        state
            .shell
            .text_loupe_view(&output, Instant::now())
            .is_none()
    );

    // Focused toplevel out-of-bounds (x, y) is clamped to its surface size (300x200).
    state.set_text_loupe(&first_surface, 900.0, 500.0, 20.0);
    assert_eq!(state.shell.text_loupe.owner.as_ref(), Some(&first_surface));
    assert_eq!(
        state.shell.text_loupe.line.loc,
        Point::from((first_origin.x + 300.0, first_origin.y + 180.0))
    );

    state.set_text_loupe(&first_surface, -40.0, -25.0, 20.0);
    assert_eq!(
        state.shell.text_loupe.line.loc,
        Point::from((first_origin.x, first_origin.y))
    );

    // Unfocused toplevel cannot dismiss or overwrite the focused toplevel's loupe.
    state.set_text_loupe(&second_surface, 40.0, 40.0, 20.0);
    assert_eq!(state.shell.text_loupe.owner.as_ref(), Some(&first_surface));

    // An unfocused toplevel with an active touch finger is allowed.
    let second_origin = state
        .shell
        .surface_origin(&second_surface)
        .expect("second origin")
        .to_f64();
    state.touch_down_on(
        1,
        (second_surface.clone(), second_origin),
        second_origin + Point::from((50.0, 50.0)),
        InputTime::from_millis(10),
    );
    state.set_text_loupe(&second_surface, 50.0, 50.0, 20.0);
    assert_eq!(state.shell.text_loupe.owner.as_ref(), Some(&second_surface));
    state.touch_up_of(1, InputTime::from_millis(20));
    let _ = second_id;

    // Layer surfaces remain allowed without keyboard focus or touch, and also clamp.
    let layer_origin = state
        .shell
        .surface_origin(&layer_surface)
        .expect("layer origin")
        .to_f64();
    state.set_text_loupe(&layer_surface, 500.0, 500.0, 20.0);
    assert_eq!(state.shell.text_loupe.owner.as_ref(), Some(&layer_surface));
    assert_eq!(
        state.shell.text_loupe.line.loc,
        Point::from((layer_origin.x + 200.0, layer_origin.y + 80.0))
    );

    let _ = done_tx.send(());
    handle.join().expect("client thread");
}

#[test]
fn cancelling_sibling_surface_touch_clears_loupe_on_other_window() {
    use crate::{seat::events::InputTime, touch::Finger};

    let (mut state, done_tx, handle) = state_with_two_windows_and_layer();
    state.add_touchscreen();
    let first = state.shell.windows[0].wl_surface().clone();
    let second = state.shell.windows[1].wl_surface().clone();
    let now = InputTime::from_millis(10);

    for (slot, surface) in [(0, &first), (1, &second)] {
        let origin = state
            .shell
            .surface_origin(surface)
            .expect("origin")
            .to_f64();
        let at = origin + Point::from((40.0, 40.0));
        let hit = (surface.clone(), origin);
        state.touch.finger_places.insert(slot, at);
        state
            .touch
            .touches
            .insert(slot, Finger::Surface(hit.clone(), at));
        state.touch_down_on(slot, hit, at, now);
    }
    state
        .touch
        .finger_places
        .insert(2, Point::from((10.0, 10.0)));
    state.touch.touches.insert(2, Finger::Nothing);

    state.set_text_loupe(&first, 40.0, 40.0, 20.0);
    assert_eq!(state.shell.text_loupe.owner.as_ref(), Some(&first));

    state.touch_cancelled(1);
    assert!(state.shell.text_loupe.owner.is_none());
    assert_eq!(state.shell.text_loupe.shown.target(), 0.0);
    assert!(state.touch.touches.contains_key(&2));

    let _ = done_tx.send(());
    handle.join().expect("client thread");
}

#[derive(Default)]
struct LockAndSubClient {
    configures: usize,
    locked: bool,
}

impl
    wayland_client::Dispatch<
        wayland_client::protocol::wl_registry::WlRegistry,
        wayland_client::globals::GlobalListContents,
    > for LockAndSubClient
{
    fn event(
        _: &mut Self,
        _: &wayland_client::protocol::wl_registry::WlRegistry,
        _: wayland_client::protocol::wl_registry::Event,
        _: &wayland_client::globals::GlobalListContents,
        _: &wayland_client::Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
    }
}

macro_rules! ignore_lock_sub_dispatch {
    ($($ty:ty),+ $(,)?) => {
        $(
            impl wayland_client::Dispatch<$ty, ()> for LockAndSubClient {
                fn event(
                    _: &mut Self,
                    _: &$ty,
                    _: <$ty as wayland_client::Proxy>::Event,
                    (): &(),
                    _: &wayland_client::Connection,
                    _: &wayland_client::QueueHandle<Self>,
                ) {
                }
            }
        )+
    };
}

ignore_lock_sub_dispatch!(
    wayland_client::protocol::wl_compositor::WlCompositor,
    wayland_client::protocol::wl_subcompositor::WlSubcompositor,
    wayland_client::protocol::wl_subsurface::WlSubsurface,
    wayland_client::protocol::wl_shm::WlShm,
    wayland_client::protocol::wl_shm_pool::WlShmPool,
    wayland_client::protocol::wl_buffer::WlBuffer,
    wayland_client::protocol::wl_surface::WlSurface,
    wayland_protocols::xdg::shell::client::xdg_toplevel::XdgToplevel,
    wayland_protocols::ext::session_lock::v1::client::ext_session_lock_manager_v1::ExtSessionLockManagerV1,
);

impl wayland_client::Dispatch<wayland_protocols::xdg::shell::client::xdg_wm_base::XdgWmBase, ()>
    for LockAndSubClient
{
    fn event(
        _: &mut Self,
        wm: &wayland_protocols::xdg::shell::client::xdg_wm_base::XdgWmBase,
        event: wayland_protocols::xdg::shell::client::xdg_wm_base::Event,
        (): &(),
        _: &wayland_client::Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
        if let wayland_protocols::xdg::shell::client::xdg_wm_base::Event::Ping { serial } = event {
            wm.pong(serial);
        }
    }
}

impl wayland_client::Dispatch<wayland_protocols::xdg::shell::client::xdg_surface::XdgSurface, ()>
    for LockAndSubClient
{
    fn event(
        state: &mut Self,
        surface: &wayland_protocols::xdg::shell::client::xdg_surface::XdgSurface,
        event: wayland_protocols::xdg::shell::client::xdg_surface::Event,
        (): &(),
        _: &wayland_client::Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
        if let wayland_protocols::xdg::shell::client::xdg_surface::Event::Configure { serial } =
            event
        {
            surface.ack_configure(serial);
            state.configures += 1;
        }
    }
}

impl
    wayland_client::Dispatch<
        wayland_protocols::ext::session_lock::v1::client::ext_session_lock_v1::ExtSessionLockV1,
        (),
    > for LockAndSubClient
{
    fn event(
        state: &mut Self,
        _: &wayland_protocols::ext::session_lock::v1::client::ext_session_lock_v1::ExtSessionLockV1,
        event: wayland_protocols::ext::session_lock::v1::client::ext_session_lock_v1::Event,
        (): &(),
        _: &wayland_client::Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
        if matches!(
            event,
            wayland_protocols::ext::session_lock::v1::client::ext_session_lock_v1::Event::Locked
        ) {
            state.locked = true;
        }
    }
}

fn spawn_lock_and_sub_client(
    client_stream: std::os::unix::net::UnixStream,
    lock_rx: std::sync::mpsc::Receiver<()>,
    stop_rx: std::sync::mpsc::Receiver<()>,
) -> std::thread::JoinHandle<()> {
    use std::os::fd::AsFd;
    use wayland_client::{
        Connection,
        globals::registry_queue_init,
        protocol::{
            wl_compositor::WlCompositor, wl_shm::Format, wl_shm::WlShm,
            wl_subcompositor::WlSubcompositor,
        },
    };
    use wayland_protocols::{
        ext::session_lock::v1::client::ext_session_lock_manager_v1::ExtSessionLockManagerV1,
        xdg::shell::client::xdg_wm_base::XdgWmBase,
    };

    std::thread::spawn(move || {
        let conn = Connection::from_socket(client_stream).expect("conn");
        let (globals, mut queue) = registry_queue_init::<LockAndSubClient>(&conn).expect("reg");
        let qh = queue.handle();
        let mut client = LockAndSubClient::default();
        let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("wl_compositor");
        let subcomp: WlSubcompositor = globals.bind(&qh, 1..=1, ()).expect("wl_subcompositor");
        let shm: WlShm = globals.bind(&qh, 1..=1, ()).expect("wl_shm");
        let wm_base: XdgWmBase = globals.bind(&qh, 1..=6, ()).expect("xdg_wm_base");
        let locker: ExtSessionLockManagerV1 = globals.bind(&qh, 1..=1, ()).expect("session_lock");

        let make_buf = |w: i32, h: i32| {
            let size = w * h * 4;
            let file = tempfile::tempfile().expect("shm");
            file.set_len(u64::try_from(size).expect("pos"))
                .expect("len");
            let pool = shm.create_pool(file.as_fd(), size, &qh, ());
            let buf = pool.create_buffer(0, w, h, w * 4, Format::Argb8888, &qh, ());
            (pool, buf)
        };

        let s1 = compositor.create_surface(&qh, ());
        let x1 = wm_base.get_xdg_surface(&s1, &qh, ());
        let _t1 = x1.get_toplevel(&qh, ());
        s1.commit();

        let s2 = compositor.create_surface(&qh, ());
        let x2 = wm_base.get_xdg_surface(&s2, &qh, ());
        let _t2 = x2.get_toplevel(&qh, ());
        let sub_s = compositor.create_surface(&qh, ());
        let _sub = subcomp.get_subsurface(&sub_s, &s2, &qh, ());
        s2.commit();

        while client.configures < 2 {
            queue.blocking_dispatch(&mut client).expect("configure");
        }
        let (_p1, b1) = make_buf(300, 200);
        s1.attach(Some(&b1), 0, 0);
        s1.commit();
        let (_ps, bs) = make_buf(100, 50);
        sub_s.attach(Some(&bs), 0, 0);
        sub_s.commit();
        let (_p2, b2) = make_buf(300, 200);
        s2.attach(Some(&b2), 0, 0);
        s2.commit();
        queue.roundtrip(&mut client).expect("mapped");

        let _ = lock_rx.recv();
        let _lock = locker.lock(&qh, ());
        conn.flush().expect("flush lock");
        let _ = stop_rx.recv();
    })
}

#[test]
fn text_loupe_rejects_unfocused_subsurface_and_lock_resets_transient_state() {
    use std::{os::unix::net::UnixStream, sync::mpsc, time::Duration};

    use calloop::timer::{TimeoutAction, Timer};

    use crate::{outputs::tests::headless_state_with, settings::WindowButton, titlebar::Titlebar};

    let (mut event_loop, mut state) = headless_state_with(1, (800, 600), false);
    let (server, client_stream) = UnixStream::pair().expect("socket pair");
    state.add_client(server);
    let (lock_tx, lock_rx) = mpsc::channel::<()>();
    let (stop_tx, stop_rx) = mpsc::channel::<()>();
    let handle = spawn_lock_and_sub_client(client_stream, lock_rx, stop_rx);

    for _ in 0..100 {
        let _ = event_loop.dispatch(Some(Duration::from_millis(10)), &mut state);
        let _ = state.display.flush_clients();
        if state.shell.windows.iter().filter(|w| w.mapped).count() == 2 {
            break;
        }
    }
    let first_id = state.shell.windows[0].id;
    let first_surface = state.shell.windows[0].wl_surface().clone();
    let second_surface = state.shell.windows[1].wl_surface().clone();
    state.focus(Some(first_id));

    let mut sub_surface = None;
    crate::compositor::with_surface_tree_downward(
        &second_surface,
        &(),
        |_, _, ()| crate::compositor::TraversalAction::DoChildren(()),
        |surface, _, ()| {
            if *surface != second_surface {
                sub_surface = Some(surface.clone());
            }
        },
        |_, _, ()| true,
    );
    let sub_surface = sub_surface.expect("subsurface on second window");

    // Unfocused subsurface must not be allowed to show the text loupe.
    assert!(
        !state.may_show_text_loupe(&sub_surface),
        "may_show_text_loupe must reject subsurfaces of unfocused windows"
    );
    state.set_text_loupe(&sub_surface, 20.0, 20.0, 16.0);
    assert!(
        state.shell.text_loupe.owner.is_none(),
        "subsurface of unfocused window must not show text loupe"
    );

    // Show text loupe on focused window, hover snap_layouts, and arm a repeat timer.
    state.set_text_loupe(&first_surface, 40.0, 40.0, 20.0);
    assert_eq!(state.shell.text_loupe.owner.as_ref(), Some(&first_surface));
    state.shell.window_mut(first_id).expect("first").decorated = true;
    let frame = state.shell.window(first_id).expect("first").frame();
    let button = Titlebar::button_area(
        &state.shell.desktop.look,
        frame.size.w,
        true,
        WindowButton::Maximize,
    )
    .expect("maximize button");
    let hover = Point::from((
        f64::from(frame.loc.x) + button.loc.x + button.size.w / 2.0,
        f64::from(frame.loc.y) + button.loc.y + button.size.h / 2.0,
    ));
    state.snap_layouts_hover(hover);
    assert!(state.shell.snap_layouts.is_some());
    let token = state
        .loop_handle
        .insert_source(Timer::from_duration(Duration::from_secs(60)), |_, (), _| {
            TimeoutAction::Drop
        })
        .expect("repeat timer");
    state.runtime.shell_actions.repeat = Some(token);

    let _ = lock_tx.send(());
    for _ in 0..100 {
        let _ = event_loop.dispatch(Some(Duration::from_millis(10)), &mut state);
        let _ = state.display.flush_clients();
        if state.locked() {
            break;
        }
    }
    assert!(state.locked());
    assert!(
        state.shell.text_loupe.owner.is_none(),
        "State::lock must clear active text_loupe"
    );
    assert!(
        state.shell.snap_layouts.is_none(),
        "State::lock must clear active snap_layouts"
    );
    assert!(
        state.shell.snap_layouts_leaving.is_none(),
        "State::lock must clear leaving snap_layouts"
    );
    assert!(
        state.runtime.shell_actions.repeat.is_none(),
        "State::lock must cancel repeating shell action timer"
    );
    assert!(
        !state.may_show_text_loupe(&first_surface),
        "may_show_text_loupe must return false while session is locked"
    );

    let _ = stop_tx.send(());
    let _ = handle.join();
}
