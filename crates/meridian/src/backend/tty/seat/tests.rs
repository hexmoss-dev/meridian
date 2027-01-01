use std::time::Instant;

use crate::{
    cursor::{CursorIcon, CursorImage},
    geometry::Point,
    grabs::{Edges, FingerGrab, MoveGrab},
    pointer::BTN_LEFT,
    seat::events::{ButtonState, InputTime},
    serial::Serial,
    settings::{Animations, TileGaps, WindowButton},
    shell::tests::{TestClient, WindowSpec, headless_state},
    state::State,
    tiling::{Fit, Snap, Snapping, Tile},
    titlebar::Titlebar,
    window::WindowId,
};

fn arm_snap_layouts(state: &mut State, id: WindowId) {
    let frame = state.shell.window(id).expect("window").frame();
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
}

#[test]
fn vt_pause_cancels_active_move_and_resize_grabs_and_clears_pressed() {
    let (mut event_loop, mut state) = headless_state((800, 600), None);
    state.shell.desktop.behaviour.snap_layouts = true;
    state.shell.desktop.look.buttons.right = vec![WindowButton::Close, WindowButton::Maximize];
    let output = state.shell.outputs[0].clone();

    let (client, id) = TestClient::spawn_window(
        &mut event_loop,
        &mut state,
        WindowSpec {
            app_id: "vt.pause",
            size: (300, 200),
            min_size: None,
            max_size: None,
        },
    );
    state.shell.window_mut(id).expect("window").decorated = true;
    state.move_to(id, (100, 100).into());
    let frame = state.shell.window(id).expect("window").frame();

    arm_snap_layouts(&mut state, id);
    assert!(state.shell.snap_layouts.is_some());

    let time = InputTime::now();
    state.pointer_button_motion(BTN_LEFT, ButtonState::Pressed, Serial::next(), time);
    state.start_resize(
        id,
        Edges {
            right: true,
            ..Edges::default()
        },
        Serial::next(),
        (400.0, 200.0).into(),
    );
    state.pointer.pressed_button = Some((id, WindowButton::Close));
    state.shell.snapping = Some(Snapping::new(
        id,
        output.clone(),
        Snap::Tile(Tile::LEFT),
        TileGaps::default(),
        frame,
        Instant::now(),
        Animations::default(),
    ));
    state.hold_window_by_finger(
        0,
        FingerGrab::Move(MoveGrab {
            start: (200.0, 150.0).into(),
            window: id,
            origin: frame.loc,
            unfill: false,
            by_touch: true,
        }),
    );

    state.pause_session_input();

    assert!(state.seat.pointer.grab().is_none());
    assert_eq!(state.seat.pointer.pressed(), &[] as &[u32]);
    assert!(!state.seat.touch.holds_window());
    assert!(state.pointer.pressed_button.is_none());
    assert!(state.shell.snapping.is_none());
    assert!(state.shell.snap_layouts.is_none());
    assert_eq!(
        state.shell.cursor.shown(),
        CursorImage::Named(CursorIcon::Default)
    );

    // A move grab near an edge must not commit a snap when paused.
    state.start_move(id, Serial::next(), (200.0, 120.0).into(), false);
    state.shell.snapping = Some(Snapping::new(
        id,
        output,
        Snap::Tile(Tile::LEFT),
        TileGaps::default(),
        frame,
        Instant::now(),
        Animations::default(),
    ));
    state.pause_session_input();
    assert!(state.seat.pointer.grab().is_none());
    assert!(state.shell.snapping.is_none());
    assert_eq!(state.shell.window(id).expect("window").fit, Fit::Floating);

    client.finish(&mut event_loop, &mut state);
}

mod client_helpers {
    use std::{
        os::{fd::AsFd as _, unix::net::UnixStream},
        sync::mpsc,
    };

    use wayland_client::{
        Connection, Dispatch, QueueHandle, WEnum,
        globals::{GlobalListContents, registry_queue_init},
        protocol::{
            wl_buffer::WlBuffer,
            wl_compositor::WlCompositor,
            wl_keyboard::{self, WlKeyboard},
            wl_registry::{self, WlRegistry},
            wl_seat::WlSeat,
            wl_shm::WlShm,
            wl_shm_pool::WlShmPool,
            wl_surface::WlSurface,
        },
    };
    use wayland_protocols::{
        ext::session_lock::v1::client::{
            ext_session_lock_manager_v1::ExtSessionLockManagerV1,
            ext_session_lock_v1::ExtSessionLockV1,
        },
        xdg::shell::client::{
            xdg_surface::{self, XdgSurface},
            xdg_toplevel::XdgToplevel,
            xdg_wm_base::{self, XdgWmBase},
        },
    };

    #[derive(Default)]
    pub(super) struct KeyClient {
        configures: usize,
        keys: Vec<(u32, wl_keyboard::KeyState)>,
        last_depressed: Option<u32>,
    }

    macro_rules! ignore_dispatch {
        ($client:ty => $($ty:ty),+ $(,)?) => {
            $(
                impl Dispatch<$ty, ()> for $client {
                    fn event(
                        _: &mut Self,
                        _: &$ty,
                        _: <$ty as wayland_client::Proxy>::Event,
                        (): &(),
                        _: &Connection,
                        _: &QueueHandle<Self>,
                    ) {
                    }
                }
            )+
        };
    }

    impl Dispatch<WlRegistry, GlobalListContents> for KeyClient {
        fn event(
            _: &mut Self,
            _: &WlRegistry,
            _: wl_registry::Event,
            _: &GlobalListContents,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    ignore_dispatch!(KeyClient => WlCompositor, WlShm, WlShmPool, WlBuffer, WlSurface, XdgToplevel, WlSeat);

    impl Dispatch<XdgWmBase, ()> for KeyClient {
        fn event(
            _: &mut Self,
            wm_base: &XdgWmBase,
            event: xdg_wm_base::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let xdg_wm_base::Event::Ping { serial } = event {
                wm_base.pong(serial);
            }
        }
    }

    impl Dispatch<XdgSurface, ()> for KeyClient {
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
                state.configures += 1;
            }
        }
    }

    impl Dispatch<WlKeyboard, ()> for KeyClient {
        fn event(
            state: &mut Self,
            _: &WlKeyboard,
            event: wl_keyboard::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            match event {
                wl_keyboard::Event::Key {
                    key,
                    state: WEnum::Value(key_state),
                    ..
                } => state.keys.push((key, key_state)),
                wl_keyboard::Event::Modifiers { mods_depressed, .. } => {
                    state.last_depressed = Some(mods_depressed);
                }
                _ => {}
            }
        }
    }

    pub(super) type KeyReport = (Vec<(u32, wl_keyboard::KeyState)>, Option<u32>);

    pub(super) fn run_key_client(
        client_end: UnixStream,
        ready_tx: &mpsc::Sender<()>,
        pause_rx: &mpsc::Receiver<()>,
        done_tx: &mpsc::Sender<KeyReport>,
    ) {
        let conn = Connection::from_socket(client_end).expect("wayland connection");
        let (globals, mut queue) = registry_queue_init::<KeyClient>(&conn).expect("registry");
        let qh = queue.handle();
        let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("wl_compositor");
        let shm: WlShm = globals.bind(&qh, 1..=1, ()).expect("wl_shm");
        let wm_base: XdgWmBase = globals.bind(&qh, 1..=6, ()).expect("xdg_wm_base");
        let seat: WlSeat = globals.bind(&qh, 1..=9, ()).expect("wl_seat");
        let _keyboard = seat.get_keyboard(&qh, ());

        let mut harness = KeyClient::default();
        let surface = compositor.create_surface(&qh, ());
        let xdg = wm_base.get_xdg_surface(&surface, &qh, ());
        let _toplevel = xdg.get_toplevel(&qh, ());
        surface.commit();
        while harness.configures == 0 {
            queue.blocking_dispatch(&mut harness).expect("configure");
        }
        let file = tempfile::tempfile().expect("shm");
        file.set_len(200 * 150 * 4).expect("set len");
        let pool = shm.create_pool(file.as_fd(), 200 * 150 * 4, &qh, ());
        let buffer = pool.create_buffer(
            0,
            200,
            150,
            200 * 4,
            wayland_client::protocol::wl_shm::Format::Argb8888,
            &qh,
            (),
        );
        surface.attach(Some(&buffer), 0, 0);
        surface.commit();
        queue.roundtrip(&mut harness).expect("mapped");
        ready_tx.send(()).expect("ready");

        pause_rx.recv().expect("wait pause");
        queue.roundtrip(&mut harness).expect("drain after pause");
        done_tx
            .send((harness.keys, harness.last_depressed))
            .expect("send events");
    }

    #[derive(Default)]
    pub(super) struct LockClient;

    impl Dispatch<WlRegistry, GlobalListContents> for LockClient {
        fn event(
            _: &mut Self,
            _: &WlRegistry,
            _: wl_registry::Event,
            _: &GlobalListContents,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    ignore_dispatch!(LockClient => ExtSessionLockManagerV1, ExtSessionLockV1);

    pub(super) fn run_lock_client(client_end: UnixStream, done_tx: &mpsc::Sender<()>) {
        let conn = Connection::from_socket(client_end).expect("wayland connection");
        let (globals, mut queue) = registry_queue_init::<LockClient>(&conn).expect("registry");
        let qh = queue.handle();
        let manager: ExtSessionLockManagerV1 = globals
            .bind(&qh, 1..=1, ())
            .expect("ext_session_lock_manager_v1");
        let lock = manager.lock(&qh, ());
        let mut harness = LockClient;
        queue.roundtrip(&mut harness).expect("lock roundtrip");
        done_tx.send(()).expect("done");
        lock.destroy();
    }
}

#[test]
fn vt_pause_releases_held_keys_modifiers_repeat_and_constraints() {
    use std::{
        os::unix::net::UnixStream,
        sync::{Arc, mpsc},
        time::Duration,
    };

    use calloop::timer::{TimeoutAction, Timer};
    use wayland_client::protocol::wl_keyboard;

    use crate::{
        keyboard::{KeyOrigin, SuperTap},
        seat::{
            events::KeyState,
            keyboard::{Keycode, Keysym},
        },
        state::ClientState,
    };

    let (mut event_loop, mut state) = headless_state((800, 600), None);
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state
        .display
        .insert_client(server_end, Arc::new(ClientState::default()))
        .expect("insert client");

    let (ready_tx, ready_rx) = mpsc::channel();
    let (pause_tx, pause_rx) = mpsc::channel();
    let (done_tx, done_rx) = mpsc::channel();
    let handle = std::thread::spawn(move || {
        client_helpers::run_key_client(client_end, &ready_tx, &pause_rx, &done_tx);
    });

    let deadline = Instant::now() + Duration::from_secs(5);
    while ready_rx.try_recv().is_err() {
        assert!(Instant::now() < deadline, "timed out mapping window");
        state
            .turn(&mut event_loop, Some(Duration::from_millis(5)))
            .expect("turn");
    }

    let ctrl = state
        .seat
        .keyboard
        .keycode_for_keysym(Keysym::Control_L)
        .expect("Control_L keycode");
    let key_a = state
        .seat
        .keyboard
        .keycode_for_keysym(Keysym::a)
        .expect("a keycode");
    let time = InputTime::now();
    state.key(ctrl, KeyState::Pressed, time, KeyOrigin::Local);
    state.key(key_a, KeyState::Pressed, time, KeyOrigin::Local);
    state.keys.taken_keys.insert(Keycode::new(99));
    state.keys.super_tap = SuperTap::Alone;
    state.pointer.workspace_scroll = 1.5;
    let repeat_token = state
        .loop_handle
        .insert_source(Timer::from_duration(Duration::from_secs(60)), |_, (), _| {
            TimeoutAction::Drop
        })
        .expect("repeat timer");
    state.runtime.shell_actions.repeat = Some(repeat_token);
    assert!(state.seat.keyboard.modifier_state().ctrl);

    state.pause_session_input();
    state.display.flush_clients().expect("flush");
    pause_tx.send(()).expect("signal client");

    let (client_keys, last_depressed) = loop {
        if let Ok(result) = done_rx.try_recv() {
            break result;
        }
        assert!(Instant::now() < deadline, "timed out reading client events");
        state
            .turn(&mut event_loop, Some(Duration::from_millis(5)))
            .expect("turn");
    };
    handle.join().expect("client thread joined");

    assert!(
        !state.seat.keyboard.modifier_state().ctrl,
        "Ctrl modifier must be cleared on VT pause"
    );
    assert_eq!(state.seat.keyboard.modifier_state().serialized.depressed, 0);
    assert!(state.keys.taken_keys.is_empty());
    assert!(state.runtime.shell_actions.repeat.is_none());
    assert_eq!(state.keys.super_tap, SuperTap::Up);
    assert!(state.pointer.workspace_scroll.abs() < f64::EPSILON);
    assert!(
        client_keys
            .iter()
            .any(|&(key, st)| key == key_a.raw() - 8 && st == wl_keyboard::KeyState::Released),
        "client must receive Released for forwarded key: {client_keys:?}"
    );
    assert_eq!(last_depressed, Some(0));
}

#[test]
fn lock_cancels_shell_action_repeat_and_super_tap() {
    use std::{
        os::unix::net::UnixStream,
        sync::{Arc, mpsc},
        time::Duration,
    };

    use calloop::timer::{TimeoutAction, Timer};

    use crate::{keyboard::SuperTap, state::ClientState};

    let (mut event_loop, mut state) = headless_state((800, 600), None);
    let repeat_token = state
        .loop_handle
        .insert_source(Timer::from_duration(Duration::from_secs(60)), |_, (), _| {
            TimeoutAction::Drop
        })
        .expect("repeat timer");
    state.runtime.shell_actions.repeat = Some(repeat_token);
    state.keys.super_tap = SuperTap::Alone;

    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state
        .display
        .insert_client(server_end, Arc::new(ClientState::default()))
        .expect("insert client");

    let (done_tx, done_rx) = mpsc::channel();
    let handle = std::thread::spawn(move || {
        client_helpers::run_lock_client(client_end, &done_tx);
    });

    let deadline = Instant::now() + Duration::from_secs(5);
    while done_rx.try_recv().is_err() {
        assert!(Instant::now() < deadline, "timed out locking session");
        state
            .turn(&mut event_loop, Some(Duration::from_millis(5)))
            .expect("turn");
    }
    handle.join().expect("lock thread joined");

    assert!(state.locked());
    assert!(
        state.runtime.shell_actions.repeat.is_none(),
        "State::lock must cancel repeating shell action timer"
    );
    assert_eq!(state.keys.super_tap, SuperTap::Up);
}

#[test]
fn vt_pause_and_overview_cancel_active_client_and_desktop_gestures() {
    use crate::gestures::Gesture;

    let (mut event_loop, mut state) = headless_state((800, 600), None);
    let (client, id) = TestClient::spawn_window(
        &mut event_loop,
        &mut state,
        WindowSpec {
            app_id: "gestures.pause",
            size: (300, 200),
            min_size: None,
            max_size: None,
        },
    );
    state.move_to(id, (100, 100).into());
    let frame = state.shell.window(id).expect("window").frame();
    let center = Point::from((
        f64::from(frame.loc.x + frame.size.w / 2),
        f64::from(frame.loc.y + frame.size.h / 2),
    ));
    let time = InputTime::now();
    state.pointer_moved(center, time);

    // Client 4-finger swipe + desktop 3-finger pinch active, then VT pause.
    state.gesture(Gesture::SwipeBegin { fingers: 4 }, time);
    assert!(state.seat.gestures.has_active_gesture());
    state.gesture(Gesture::PinchBegin { fingers: 3 }, time);
    assert!(state.pointer.pinch.is_some());

    state.pause_session_input();
    assert!(
        !state.seat.gestures.has_active_gesture(),
        "VT pause must cancel active client pointer gesture"
    );
    assert!(
        state.pointer.pinch.is_none(),
        "VT pause must cancel active desktop pinch gesture"
    );

    // Desktop 3-finger swipe active, then VT pause.
    state.gesture(Gesture::SwipeBegin { fingers: 3 }, time);
    assert!(state.pointer.swipe.is_some());
    state.pause_session_input();
    assert!(
        state.pointer.swipe.is_none(),
        "VT pause must cancel active desktop swipe gesture"
    );

    // Opening overview cancels active client gesture.
    state.pointer_moved(center, time);
    state.gesture(Gesture::SwipeBegin { fingers: 4 }, time);
    assert!(state.seat.gestures.has_active_gesture());
    state.open_overview();
    assert!(
        !state.seat.gestures.has_active_gesture(),
        "opening overview must cancel active client gesture"
    );

    client.finish(&mut event_loop, &mut state);
}
