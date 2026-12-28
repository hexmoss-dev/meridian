use std::{
    os::{fd::AsFd, unix::net::UnixStream},
    time::{Duration, Instant},
};

use calloop::EventLoop;
use wayland_client::{
    Connection, Dispatch, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer::WlBuffer, wl_compositor::WlCompositor, wl_output::WlOutput,
        wl_registry::WlRegistry, wl_shm::WlShm, wl_shm_pool::WlShmPool, wl_surface::WlSurface,
    },
};
use wayland_protocols::xdg::shell::client::{
    xdg_surface::{self, XdgSurface},
    xdg_toplevel::XdgToplevel,
    xdg_wm_base::{self, XdgWmBase},
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::{Layer, ZwlrLayerShellV1},
    zwlr_layer_surface_v1::{self, Anchor, ZwlrLayerSurfaceV1},
};

use super::*;
use crate::{
    config::{BackendKind, Config, SettingsSource},
    geometry::Size,
    grabs::MoveGrab,
    layers::usable_area,
    tiling::Snap,
};

#[derive(Default)]
struct DragClient {
    window_configured: bool,
    bars_configured: usize,
}

macro_rules! ignore_dispatch {
        ($($ty:ty),+ $(,)?) => {
            $(
                impl Dispatch<$ty, ()> for DragClient {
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
    WlOutput,
    WlShm,
    WlShmPool,
    WlBuffer,
    WlSurface,
    XdgToplevel,
    ZwlrLayerShellV1,
);

impl Dispatch<WlRegistry, GlobalListContents> for DragClient {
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

impl Dispatch<XdgWmBase, ()> for DragClient {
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

impl Dispatch<XdgSurface, ()> for DragClient {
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
            state.window_configured = true;
        }
    }
}

impl Dispatch<ZwlrLayerSurfaceV1, ()> for DragClient {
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
            state.bars_configured += 1;
        }
    }
}

fn shm_buffer(shm: &WlShm, width: i32, height: i32, qh: &QueueHandle<DragClient>) -> WlBuffer {
    let len = (width * height * 4).cast_unsigned();
    let file = tempfile::tempfile().expect("shm file");
    file.set_len(u64::from(len)).expect("set len");
    let pool = shm.create_pool(file.as_fd(), len.cast_signed(), qh, ());
    pool.create_buffer(
        0,
        width,
        height,
        width * 4,
        wayland_client::protocol::wl_shm::Format::Argb8888,
        qh,
        (),
    )
}

fn spawn_window_and_bar(
    client_end: UnixStream,
    ready_tx: std::sync::mpsc::Sender<()>,
    done_rx: std::sync::mpsc::Receiver<()>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let conn = Connection::from_socket(client_end).expect("wayland connection");
        let (globals, mut queue) = registry_queue_init::<DragClient>(&conn).expect("registry");
        let qh = queue.handle();
        let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("wl_compositor");
        let shm: WlShm = globals.bind(&qh, 1..=1, ()).expect("wl_shm");
        let wm_base: XdgWmBase = globals.bind(&qh, 1..=6, ()).expect("xdg_wm_base");
        let layers: ZwlrLayerShellV1 = globals.bind(&qh, 1..=4, ()).expect("layer_shell");

        let outputs: Vec<WlOutput> = globals
            .contents()
            .clone_list()
            .into_iter()
            .filter(|global| global.interface == "wl_output")
            .map(|global| {
                globals
                    .registry()
                    .bind(global.name, global.version.min(4), &qh, ())
            })
            .collect();
        let bars: Vec<(WlSurface, ZwlrLayerSurfaceV1)> = outputs
            .iter()
            .map(|output| {
                let bar_surf = compositor.create_surface(&qh, ());
                let bar = layers.get_layer_surface(
                    &bar_surf,
                    Some(output),
                    Layer::Top,
                    "panel".to_owned(),
                    &qh,
                    (),
                );
                bar.set_anchor(Anchor::Top | Anchor::Left | Anchor::Right);
                bar.set_size(0, 32);
                bar.set_exclusive_zone(32);
                bar_surf.commit();
                (bar_surf, bar)
            })
            .collect();

        let win_surf = compositor.create_surface(&qh, ());
        let xdg_surface = wm_base.get_xdg_surface(&win_surf, &qh, ());
        let _toplevel = xdg_surface.get_toplevel(&qh, ());
        win_surf.commit();

        let mut client = DragClient::default();
        while !client.window_configured || client.bars_configured < bars.len() {
            queue.blocking_dispatch(&mut client).expect("configure");
        }
        let mut bar_bufs = Vec::with_capacity(bars.len());
        for (bar_surf, _) in &bars {
            let bar_buf = shm_buffer(&shm, 800, 32, &qh);
            bar_surf.attach(Some(&bar_buf), 0, 0);
            bar_surf.commit();
            bar_bufs.push(bar_buf);
        }

        let win_buf = shm_buffer(&shm, 300, 200, &qh);
        win_surf.attach(Some(&win_buf), 0, 0);
        win_surf.commit();

        queue.roundtrip(&mut client).expect("mapped");
        ready_tx.send(()).expect("ready");
        let _ = done_rx.recv();
        drop((bar_bufs, bars, outputs));
    })
}

#[test]
fn clamp_drag_keeps_touch_within_strips_and_clamps_mouse_top_only() {
    let area = Rectangle::new((0, 0).into(), (1000, 800).into());
    let usable = Rectangle::new((0, 32).into(), (1000, 768).into());
    let touch = |to: (i32, i32), loc: (f64, f64)| {
        clamp_drag(to.into(), 400, loc.into(), area, usable, true, |_| false)
    };
    let mouse = |to: (i32, i32), loc: (f64, f64)| {
        clamp_drag(to.into(), 400, loc.into(), area, usable, false, |_| false)
    };

    assert_eq!(touch((100, -20), (200.0, 10.0)), (100, 32).into());
    assert_eq!(touch((-500, 200), (10.0, 220.0)), (-352, 200).into());
    assert_eq!(touch((980, 200), (990.0, 220.0)), (952, 200).into());
    assert_eq!(touch((100, 790), (200.0, 795.0)), (100, 752).into());

    assert_eq!(mouse((100, -20), (200.0, 10.0)), (100, 32).into());
    assert_eq!(mouse((-500, -20), (10.0, 10.0)), (-500, 32).into());
    assert_eq!(mouse((980, 790), (990.0, 795.0)), (980, 790).into());
}

#[test]
fn clamp_touch_drag_stays_above_bottom_panel() {
    let area = Rectangle::new((0, 0).into(), (1000, 800).into());
    let usable = Rectangle::new((0, 32).into(), (1000, 720).into());
    assert_eq!(
        clamp_drag(
            (100, 740).into(),
            400,
            (200.0, 795.0).into(),
            area,
            usable,
            true,
            |_| false,
        ),
        (100, 704).into()
    );

    let tight = Rectangle::new((0, 32).into(), (1000, 20).into());
    assert_eq!(
        clamp_drag(
            (100, 740).into(),
            400,
            (200.0, 795.0).into(),
            area,
            tight,
            true,
            |_| false,
        ),
        (100, 32).into()
    );
}

#[test]
fn clamp_drag_leaves_shared_multi_monitor_seam_unclamped() {
    let top_out = Rectangle::new((0, 0).into(), (1000, 800).into());
    let bot_out = Rectangle::new((0, 800).into(), (1000, 800).into());
    let top_usable = Rectangle::new((0, 32).into(), (1000, 768).into());
    let bot_usable = Rectangle::new((0, 832).into(), (1000, 768).into());
    let open = |point: Point<f64, Logical>| {
        top_out.to_f64().contains(point) || bot_out.to_f64().contains(point)
    };

    for by_touch in [true, false] {
        // Dragging up across the shared seam from the bottom monitor stays unclamped.
        assert_eq!(
            clamp_drag(
                (200, 780).into(),
                400,
                (300.0, 810.0).into(),
                bot_out,
                bot_usable,
                by_touch,
                open
            ),
            (200, 780).into()
        );
        // Dragging down across the shared seam from the top monitor stays unclamped.
        assert_eq!(
            clamp_drag(
                (200, 790).into(),
                400,
                (300.0, 795.0).into(),
                top_out,
                top_usable,
                by_touch,
                open
            ),
            (200, 790).into()
        );
        // The outer top wall of the top monitor still clamps flush below its top bar.
        assert_eq!(
            clamp_drag(
                (200, -10).into(),
                400,
                (300.0, 5.0).into(),
                top_out,
                top_usable,
                by_touch,
                open
            ),
            (200, 32).into()
        );
    }
}

struct DragFixture {
    _event_loop: EventLoop<'static, State>,
    state: State,
    window: WindowId,
    done_tx: std::sync::mpsc::Sender<()>,
    handle: std::thread::JoinHandle<()>,
}

impl DragFixture {
    fn start(outputs: usize) -> Self {
        let mut event_loop = EventLoop::try_new().expect("event loop");
        let config = Config {
            backend: BackendKind::Headless { outputs },
            output_size: Some(Size::from((800, 600))),
            settings: SettingsSource::Fixed,
            ..Config::default()
        };
        let mut state = State::new(&config, &mut event_loop, false).expect("headless state");
        for (index, output) in state.shell.outputs.iter().enumerate() {
            let y = i32::try_from(index).expect("output index") * 600;
            output.change_current_state(None, None, None, Some((0, y).into()));
        }
        let (server_end, client_end) = UnixStream::pair().expect("socket pair");
        state.add_client(server_end);

        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let handle = spawn_window_and_bar(client_end, ready_tx, done_rx);
        let deadline = Instant::now() + Duration::from_secs(5);
        while ready_rx.try_recv().is_err() {
            assert!(Instant::now() < deadline, "timed out waiting for client");
            state
                .turn(&mut event_loop, Some(Duration::from_millis(5)))
                .expect("turn");
        }
        let window = state.shell.windows[0].id;
        Self {
            _event_loop: event_loop,
            state,
            window,
            done_tx,
            handle,
        }
    }

    fn finish(self) {
        let _ = self.done_tx.send(());
        self.handle.join().expect("client thread");
    }
}

#[test]
fn drag_clamps_against_top_bar_while_preserving_maximize_snap() {
    let mut fixture = DragFixture::start(1);
    let (state, id) = (&mut fixture.state, fixture.window);
    assert_eq!(usable_area(&state.shell.outputs[0]).loc.y, 32);

    state.move_to(id, (200, 100).into());

    // Touch drag sliding into the top bar clamps y to 32 yet still triggers Maximize snap.
    let mut touch_grab = state
        .move_grab(id, (300.0, 150.0).into(), true)
        .expect("touch move grab");
    state.drag_window(&mut touch_grab, (300.0, 10.0).into());
    assert_eq!(state.shell.window(id).expect("window").location.y, 32);
    assert_eq!(
        state.shell.snapping.as_ref().map(|s| s.snap),
        Some(Snap::Maximize)
    );

    // Moving back below the bar keeps the clamped position intact when dropped unsnapped.
    state.drag_window(&mut touch_grab, (300.0, 60.0).into());
    assert!(state.shell.snapping.is_none());
    state.drop_window(id, touch_grab.origin);
    assert_eq!(state.shell.window(id).expect("window").location.y, 32);

    // Mouse drag clamps at y=32 without snapping at y=10, and triggers Maximize snap at y=0.
    state.move_to(id, (200, 100).into());
    let mut mouse_grab = state
        .move_grab(id, (300.0, 150.0).into(), false)
        .expect("mouse move grab");
    state.drag_window(&mut mouse_grab, (300.0, 10.0).into());
    assert_eq!(state.shell.window(id).expect("window").location.y, 32);
    assert!(state.shell.snapping.is_none());

    state.drag_window(&mut mouse_grab, (300.0, 0.0).into());
    assert_eq!(state.shell.window(id).expect("window").location.y, 32);
    assert_eq!(
        state.shell.snapping.as_ref().map(|s| s.snap),
        Some(Snap::Maximize)
    );

    state.drag_window(&mut mouse_grab, (300.0, 60.0).into());
    assert!(state.shell.snapping.is_none());
    state.drop_window(id, mouse_grab.origin);
    assert_eq!(state.shell.window(id).expect("window").location.y, 32);

    fixture.finish();
}

#[test]
fn mouse_titlebar_drag_clamps_at_top_panel_and_crosses_vertical_seam() {
    let mut fixture = DragFixture::start(2);
    let (state, id) = (&mut fixture.state, fixture.window);
    assert_eq!(usable_area(&state.shell.outputs[0]).loc.y, 32);
    assert_eq!(usable_area(&state.shell.outputs[1]).loc.y, 632);

    state.shell.window_mut(id).expect("window").decorated = true;
    let mut ms = 10;
    let mut next_time = || {
        ms += 10;
        InputTime::from_millis(ms)
    };

    state.move_to(id, (200, 700).into());
    state.pointer_moved((300.0, 720.0).into(), next_time());
    state.pointer_button(BTN_LEFT, ButtonState::Pressed, next_time());
    state.pointer_moved((300.0, 610.0).into(), next_time());
    assert_eq!(state.shell.window(id).expect("window").location.y, 590);

    state.pointer_moved((300.0, 10.0).into(), next_time());
    assert_eq!(state.shell.window(id).expect("window").location.y, 32);
    assert!(state.shell.snapping.is_none());

    state.pointer_moved((50.0, 10.0).into(), next_time());
    assert_eq!(
        state.shell.window(id).expect("window").location,
        (-50, 32).into()
    );

    state.pointer_moved((300.0, 0.0).into(), next_time());
    assert_eq!(state.shell.window(id).expect("window").location.y, 32);
    assert_eq!(
        state.shell.snapping.as_ref().map(|s| s.snap),
        Some(Snap::Maximize)
    );
    state.pointer_button(BTN_LEFT, ButtonState::Released, next_time());
    assert!(state.shell.window(id).expect("window").maximized());

    fixture.finish();
}

#[test]
fn super_drag_clamps_at_top_panel_and_crosses_vertical_seam() {
    use crate::{keyboard::KeyOrigin, seat::events::KeyState};
    use xkbcommon::xkb::Keysym;

    let mut fixture = DragFixture::start(2);
    let (state, id) = (&mut fixture.state, fixture.window);
    assert_eq!(usable_area(&state.shell.outputs[0]).loc.y, 32);
    assert_eq!(usable_area(&state.shell.outputs[1]).loc.y, 632);

    state.shell.window_mut(id).expect("window").decorated = true;
    let super_code = state
        .seat
        .keyboard
        .keycode_for_keysym(Keysym::Super_L)
        .expect("Super_L keycode");
    let mut ms = 10;
    let mut next_time = || {
        ms += 10;
        InputTime::from_millis(ms)
    };

    state.key(super_code, KeyState::Pressed, next_time(), KeyOrigin::Local);
    state.move_to(id, (200, 700).into());
    state.pointer_moved((300.0, 800.0).into(), next_time());
    state.pointer_button(BTN_LEFT, ButtonState::Pressed, next_time());
    state.pointer_moved((300.0, 690.0).into(), next_time());
    assert_eq!(state.shell.window(id).expect("window").location.y, 590);
    state.pointer_button(BTN_LEFT, ButtonState::Released, next_time());

    state.move_to(id, (200, 100).into());
    state.pointer_moved((300.0, 200.0).into(), next_time());
    state.pointer_button(BTN_LEFT, ButtonState::Pressed, next_time());
    state.pointer_moved((300.0, 100.0).into(), next_time());
    assert_eq!(state.shell.window(id).expect("window").location.y, 32);
    assert!(state.shell.snapping.is_none());

    state.pointer_moved((300.0, 0.0).into(), next_time());
    assert_eq!(state.shell.window(id).expect("window").location.y, 32);
    assert_eq!(
        state.shell.snapping.as_ref().map(|s| s.snap),
        Some(Snap::Maximize)
    );
    state.pointer_button(BTN_LEFT, ButtonState::Released, next_time());
    state.key(
        super_code,
        KeyState::Released,
        next_time(),
        KeyOrigin::Local,
    );
    assert!(state.shell.window(id).expect("window").maximized());

    fixture.finish();
}

fn headless_state() -> (EventLoop<'static, State>, State) {
    let mut event_loop = EventLoop::try_new().expect("event loop");
    let config = Config {
        backend: BackendKind::Headless { outputs: 1 },
        output_size: Some(Size::from((800, 600))),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    let state = State::new(&config, &mut event_loop, false).expect("headless state");
    (event_loop, state)
}

fn dummy_touch_move() -> crate::grabs::FingerGrab {
    crate::grabs::FingerGrab::Move(MoveGrab {
        start: (200.0, 100.0).into(),
        window: WindowId(1),
        origin: (150, 80).into(),
        unfill: false,
        by_touch: true,
    })
}

#[test]
fn touch_window_drag_blocks_hot_corner_until_rearmed() {
    let (_loop, mut state) = headless_state();
    let time = InputTime::from_millis(10);
    state.pointer_moved((5.0, 5.0).into(), time);
    state.hold_window_by_finger(1, dummy_touch_move());

    state.pointer_moved_by((-50.0, -50.0).into(), (-50.0, -50.0).into(), time);
    assert!(!state.overview_active());

    state.touch_up_of(1, time);
    state.pointer_moved_by((-50.0, -50.0).into(), (-50.0, -50.0).into(), time);
    assert!(!state.overview_active());

    state.pointer_moved_by((40.0, 40.0).into(), (40.0, 40.0).into(), time);
    state.pointer_moved_by((-40.0, -40.0).into(), (-40.0, -40.0).into(), time);
    state.pointer_moved_by((-40.0, -40.0).into(), (-40.0, -40.0).into(), time);
    assert!(state.overview_active());
}

#[test]
fn hot_corner_clears_prior_pressure_on_corner_drag_and_stays_armed_off_corner() {
    let (_loop, mut state) = headless_state();
    let time = InputTime::from_millis(10);
    state.pointer_moved((0.0, 0.0).into(), time);
    state.pointer_moved_by((-20.0, -20.0).into(), (-20.0, -20.0).into(), time);
    assert!(!state.overview_active());

    state.hold_window_by_finger(1, dummy_touch_move());
    state.touch_up_of(1, time);
    state.pointer_moved_by((-20.0, -20.0).into(), (-20.0, -20.0).into(), time);
    assert!(!state.overview_active());

    state.pointer_moved((400.0, 300.0).into(), time);
    state.hold_window_by_finger(2, dummy_touch_move());
    state.touch_up_of(2, time);
    state.pointer_moved_by((-500.0, -400.0).into(), (-500.0, -400.0).into(), time);
    assert!(state.overview_active());
}

fn headless_state_with_workspaces(count: usize) -> (EventLoop<'static, State>, State) {
    let (event_loop, mut state) = headless_state();
    state.shell.desktop.workspaces = crate::settings::WorkspaceCount::Fixed(count);
    state.tidy_workspaces();
    (event_loop, state)
}

#[test]
fn pressing_super_mid_finger_scroll_does_not_hijack_into_workspace_switch() {
    use crate::{
        keyboard::KeyOrigin,
        seat::events::{Axis, AxisSource, KeyState},
    };
    use xkbcommon::xkb::Keysym;

    let (_loop, mut state) = headless_state_with_workspaces(2);
    let super_code = state
        .seat
        .keyboard
        .keycode_for_keysym(Keysym::Super_L)
        .expect("Super_L keycode");
    let time = InputTime::from_millis(10);

    // Begin a two-finger client scroll before Super is held.
    state.pointer_scrolled(
        AxisFrame::new(time)
            .source(AxisSource::Finger)
            .value(Axis::Vertical, 20.0),
    );
    state.key(super_code, KeyState::Pressed, time, KeyOrigin::Local);
    state.pointer_scrolled(
        AxisFrame::new(InputTime::from_millis(20))
            .source(AxisSource::Finger)
            .value(Axis::Vertical, 80.0),
    );
    assert_eq!(
        state.current_row().expect("row").active_index(),
        0,
        "ongoing finger scroll must not switch workspaces when Super is pressed mid-gesture"
    );

    // Once the finger scroll stops, a new Super+scroll switches workspaces.
    state.pointer_scrolled(
        AxisFrame::new(InputTime::from_millis(30))
            .source(AxisSource::Finger)
            .stop(Axis::Vertical),
    );
    state.pointer_scrolled(
        AxisFrame::new(InputTime::from_millis(40))
            .source(AxisSource::Finger)
            .value(Axis::Vertical, 80.0),
    );
    assert_eq!(state.current_row().expect("row").active_index(), 1);
}

#[test]
fn releasing_super_clears_partial_workspace_scroll_residue() {
    use crate::{
        keyboard::KeyOrigin,
        seat::events::{Axis, AxisSource, KeyState},
    };
    use xkbcommon::xkb::Keysym;

    let (_loop, mut state) = headless_state_with_workspaces(2);
    let super_code = state
        .seat
        .keyboard
        .keycode_for_keysym(Keysym::Super_L)
        .expect("Super_L keycode");
    let time = InputTime::from_millis(10);

    state.key(super_code, KeyState::Pressed, time, KeyOrigin::Local);
    state.pointer_scrolled(
        AxisFrame::new(time)
            .source(AxisSource::Finger)
            .value(Axis::Vertical, 48.0),
    );
    assert_eq!(state.current_row().expect("row").active_index(), 0);
    state.key(
        super_code,
        KeyState::Released,
        InputTime::from_millis(20),
        KeyOrigin::Local,
    );

    state.key(
        super_code,
        KeyState::Pressed,
        InputTime::from_millis(30),
        KeyOrigin::Local,
    );
    state.pointer_scrolled(
        AxisFrame::new(InputTime::from_millis(40))
            .source(AxisSource::Finger)
            .value(Axis::Vertical, 20.0),
    );
    assert_eq!(
        state.current_row().expect("row").active_index(),
        0,
        "partial Super+scroll residue must not carry across Super release"
    );
}

#[test]
fn cancelled_workspace_and_overview_swipes_return_to_start() {
    use crate::gestures::Gesture;

    let (_loop, mut state) = headless_state_with_workspaces(2);
    let mut ms = 10;
    let mut next_time = || {
        ms += 10;
        InputTime::from_millis(ms)
    };

    // Cancelled horizontal workspace swipe past 50% must return to workspace 0.
    state.gesture(Gesture::SwipeBegin { fingers: 3 }, next_time());
    state.gesture(
        Gesture::SwipeUpdate {
            delta: (-20.0, 0.0).into(),
        },
        next_time(),
    );
    state.gesture(
        Gesture::SwipeUpdate {
            delta: (-520.0, 0.0).into(),
        },
        next_time(),
    );
    state.gesture(Gesture::SwipeEnd { cancelled: true }, next_time());
    assert_eq!(
        state.current_row().expect("row").active_index(),
        0,
        "cancelled desktop workspace swipe must return to starting workspace"
    );

    // Cancelled vertical opening swipe past 50% must leave overview closed.
    state.gesture(Gesture::SwipeBegin { fingers: 3 }, next_time());
    state.gesture(
        Gesture::SwipeUpdate {
            delta: (0.0, -20.0).into(),
        },
        next_time(),
    );
    state.gesture(
        Gesture::SwipeUpdate {
            delta: (0.0, -240.0).into(),
        },
        next_time(),
    );
    state.gesture(Gesture::SwipeEnd { cancelled: true }, next_time());
    assert!(
        !state.overview_active(),
        "cancelled overview opening swipe must return to closed desktop"
    );

    // Cancelled horizontal workspace swipe inside overview past 50% must keep workspace 0.
    state.toggle_overview();
    assert!(state.overview_active());
    state.gesture(Gesture::SwipeBegin { fingers: 3 }, next_time());
    state.gesture(
        Gesture::SwipeUpdate {
            delta: (-20.0, 0.0).into(),
        },
        next_time(),
    );
    state.gesture(
        Gesture::SwipeUpdate {
            delta: (-520.0, 0.0).into(),
        },
        next_time(),
    );
    state.gesture(Gesture::SwipeEnd { cancelled: true }, next_time());
    assert_eq!(
        state.current_row().expect("row").active_index(),
        0,
        "cancelled overview row swipe must return to starting workspace"
    );
}

#[test]
fn diagonal_vertical_touchpad_scroll_in_overview_does_not_switch_workspace() {
    use crate::seat::events::{Axis, AxisSource};

    let (_loop, mut state) = headless_state_with_workspaces(2);
    state.toggle_overview();
    assert!(state.overview_active());

    let mut ms = 10;
    for _ in 0..8 {
        ms += 8;
        state.pointer_scrolled(
            AxisFrame::new(InputTime::from_millis(ms))
                .source(AxisSource::Finger)
                .value(Axis::Horizontal, 60.0)
                .value(Axis::Vertical, 200.0),
        );
    }
    state.pointer_scrolled(
        AxisFrame::new(InputTime::from_millis(ms + 8))
            .source(AxisSource::Finger)
            .stop(Axis::Vertical),
    );
    assert_eq!(
        state.current_row().expect("row").active_index(),
        0,
        "diagonal vertical touchpad scroll in overview must not move the workspace row"
    );
}
