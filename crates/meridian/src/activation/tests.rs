use std::time::{Duration, Instant};

use crate::{
    cursor::{CursorIcon, CursorImage, LaunchEvent, STARTUP_GRACE, STARTUP_TIMEOUT},
    geometry::{Point, Rectangle, Size},
    grabs::{Edges, MoveGrab, ResizeGrab},
    seat::{events::InputTime, pointer::PointerGrab},
    serial::Serial,
    shell::tests::{TestClient, WindowSpec, headless_state},
};

use wayland_server::Resource;

use super::{LAYER_GRANT_LIFETIME, LayerPress, TOKEN_LIFETIME, Token};

fn dispatch_until(
    event_loop: &mut calloop::EventLoop<'static, crate::state::State>,
    state: &mut crate::state::State,
    timeout: Duration,
    mut condition: impl FnMut(&crate::state::State) -> bool,
) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if condition(state) {
            return true;
        }
        state
            .turn(event_loop, Some(Duration::from_millis(10)))
            .expect("turn");
    }
    condition(state)
}

#[test]
fn fast_toplevel_map_inside_grace_window_never_shows_progress_cursor() {
    let (mut event_loop, mut state) = headless_state((1280, 720), None);
    let started = Instant::now();
    state.begin_activation_launch(
        "tok-fast".to_owned(),
        Some("org.example.FastApp".to_owned()),
        started,
    );
    assert_eq!(
        state.shell.cursor.shown(),
        CursorImage::Named(CursorIcon::Default),
        "progress cursor stays inactive during grace window"
    );
    assert_eq!(
        state.runtime.startup_cursor.timer_deadline(),
        Some(started + STARTUP_GRACE)
    );

    let (client, _window) = TestClient::spawn_window(
        &mut event_loop,
        &mut state,
        WindowSpec {
            app_id: "org.example.FastApp",
            size: (640, 480),
            min_size: None,
            max_size: None,
        },
    );

    assert_eq!(state.runtime.startup_cursor.len(), 0);
    assert_eq!(state.runtime.startup_cursor.timer_deadline(), None);
    assert_eq!(
        state.shell.cursor.shown(),
        CursorImage::Named(CursorIcon::Default)
    );

    client.finish(&mut event_loop, &mut state);
}

#[test]
fn grace_timer_activates_progress_and_toplevel_map_or_activation_clears_it() {
    let (mut event_loop, mut state) = headless_state((1280, 720), None);
    let t0 = Instant::now();
    state.begin_activation_launch(
        "tok-slow".to_owned(),
        Some("org.example.SlowApp".to_owned()),
        t0,
    );
    assert_eq!(
        state.shell.cursor.shown(),
        CursorImage::Named(CursorIcon::Default)
    );

    // Let the single calloop timer transition across the 120 ms grace boundary.
    assert!(
        dispatch_until(&mut event_loop, &mut state, Duration::from_secs(1), |s| {
            s.shell.cursor.shown() == CursorImage::Named(CursorIcon::Progress)
        }),
        "calloop grace timer must switch cursor to Progress without polling"
    );
    assert_eq!(
        state.runtime.startup_cursor.timer_deadline(),
        Some(t0 + STARTUP_TIMEOUT),
        "timer must reschedule directly to the bounded expiry deadline"
    );

    // Mapping the matching toplevel clears Progress immediately.
    let (client, window) = TestClient::spawn_window(
        &mut event_loop,
        &mut state,
        WindowSpec {
            app_id: "org.example.SlowApp",
            size: (640, 480),
            min_size: None,
            max_size: None,
        },
    );
    assert_eq!(
        state.shell.cursor.shown(),
        CursorImage::Named(CursorIcon::Default)
    );
    assert_eq!(state.runtime.startup_cursor.timer_deadline(), None);

    // Consuming an xdg-activation token via State::activate also clears Progress immediately.
    let surface = state
        .shell
        .window(window)
        .expect("mapped window")
        .toplevel()
        .expect("xdg toplevel")
        .wl_surface()
        .clone();
    let t1 = Instant::now();
    state.protocols.activation.given.push_back(Token {
        name: "tok-activate".to_owned(),
        made: t1,
        for_input: true,
        had_serial: true,
        serial_sent: true,
        requester: None,
        layer_press: None,
        app_id: Some("org.example.SlowApp".to_owned()),
    });
    state.begin_activation_launch(
        "tok-activate".to_owned(),
        Some("org.example.SlowApp".to_owned()),
        t1,
    );
    state.sync_startup_cursor(t1 + STARTUP_GRACE);
    assert_eq!(
        state.shell.cursor.shown(),
        CursorImage::Named(CursorIcon::Progress)
    );

    state.activate("tok-activate", &surface);
    assert_eq!(
        state.shell.cursor.shown(),
        CursorImage::Named(CursorIcon::Default)
    );
    assert_eq!(state.runtime.startup_cursor.len(), 0);

    client.finish(&mut event_loop, &mut state);
}

#[test]
fn spawned_process_early_exit_and_failure_clear_progress_before_timeout() {
    let (mut event_loop, mut state) = headless_state((1280, 720), None);
    state.spawn_app("true", "quick-exit");
    assert_eq!(state.runtime.startup_cursor.len(), 1);

    assert!(
        dispatch_until(&mut event_loop, &mut state, Duration::from_secs(2), |s| {
            s.runtime.startup_cursor.len() == 0
        }),
        "pidfd exit watch must clear pending startup launch promptly when child exits"
    );
    assert_eq!(
        state.shell.cursor.shown(),
        CursorImage::Named(CursorIcon::Default)
    );
    assert_eq!(state.runtime.startup_cursor.timer_deadline(), None);

    // Explicit LaunchEvent::Failed clears immediately even after Progress is showing.
    let t0 = Instant::now();
    let failed_id = state.begin_spawner_launch(Some("broken-app".to_owned()), t0);
    state.sync_startup_cursor(t0 + STARTUP_GRACE);
    assert_eq!(
        state.shell.cursor.shown(),
        CursorImage::Named(CursorIcon::Progress)
    );
    let tx = state
        .runtime
        .startup_cursor
        .events_sender()
        .expect("startup launch channel");
    tx.send(LaunchEvent::Failed { id: failed_id })
        .expect("send failure");
    assert!(
        dispatch_until(&mut event_loop, &mut state, Duration::from_secs(1), |s| {
            s.runtime.startup_cursor.len() == 0
        }),
        "LaunchEvent::Failed must clear Progress immediately"
    );
    assert_eq!(
        state.shell.cursor.shown(),
        CursorImage::Named(CursorIcon::Default)
    );
}

#[test]
fn bounded_timeout_clears_progress_and_interactive_grabs_are_not_clobbered() {
    let (mut event_loop, mut state) = headless_state((1280, 720), None);
    let (client, window) = TestClient::spawn_window(
        &mut event_loop,
        &mut state,
        WindowSpec {
            app_id: "org.example.Existing",
            size: (640, 480),
            min_size: None,
            max_size: None,
        },
    );

    let t0 = Instant::now();
    state.begin_activation_launch(
        "tok-stuck".to_owned(),
        Some("org.example.NeverMaps".to_owned()),
        t0,
    );
    state.sync_startup_cursor(t0 + STARTUP_GRACE);
    assert_eq!(
        state.shell.cursor.shown(),
        CursorImage::Named(CursorIcon::Progress)
    );

    // Interactive Move grab suppresses Progress without losing the pending launch.
    state.set_pointer_grab(
        PointerGrab::Move(MoveGrab {
            start: Point::from((100.0, 100.0)),
            window,
            origin: Point::from((50, 50)),
            unfill: false,
            by_touch: false,
        }),
        Serial::next(),
        true,
    );
    assert_eq!(
        state.shell.cursor.shown(),
        CursorImage::Named(CursorIcon::Default)
    );
    state.unset_pointer_grab(InputTime::now());
    state.sync_startup_cursor(t0 + STARTUP_GRACE + Duration::from_millis(10));
    assert_eq!(
        state.shell.cursor.shown(),
        CursorImage::Named(CursorIcon::Progress)
    );

    // Interactive Resize grab and resize-edge cursor hold take precedence over Progress.
    state.shell.cursor.hold(Some(CursorIcon::SeResize));
    state.set_pointer_grab(
        PointerGrab::Resize(ResizeGrab {
            start: Point::from((200.0, 200.0)),
            window,
            edges: Edges {
                right: true,
                bottom: true,
                ..Edges::default()
            },
            grabbed: Rectangle::new(Point::from((50, 50)), Size::from((640, 480))),
            neighbours: Vec::new(),
        }),
        Serial::next(),
        true,
    );
    assert_eq!(
        state.shell.cursor.shown(),
        CursorImage::Named(CursorIcon::SeResize)
    );
    state.shell.cursor.hold(None);
    state.unset_pointer_grab(InputTime::now());
    state.sync_startup_cursor(t0 + STARTUP_GRACE + Duration::from_millis(20));
    assert_eq!(
        state.shell.cursor.shown(),
        CursorImage::Named(CursorIcon::Progress)
    );

    // Color/window picker grab keeps Crosshair and restores Progress on cancel.
    state.start_kill_window();
    assert_eq!(
        state.shell.cursor.shown(),
        CursorImage::Named(CursorIcon::Crosshair)
    );
    state.give_up_pick(InputTime::now());
    state.sync_startup_cursor(t0 + STARTUP_GRACE + Duration::from_millis(30));
    assert_eq!(
        state.shell.cursor.shown(),
        CursorImage::Named(CursorIcon::Progress)
    );

    // Advancing past the 8 s timeout clears Progress and removes the timer.
    state.sync_startup_cursor(t0 + STARTUP_TIMEOUT);
    assert_eq!(
        state.shell.cursor.shown(),
        CursorImage::Named(CursorIcon::Default)
    );
    assert_eq!(state.runtime.startup_cursor.len(), 0);
    assert_eq!(state.runtime.startup_cursor.timer_deadline(), None);

    client.finish(&mut event_loop, &mut state);
}

#[test]
fn reduced_motion_setting_freezes_startup_progress_animation() {
    let (_event_loop, mut state) = headless_state((1280, 720), None);
    let started = Instant::now()
        .checked_sub(STARTUP_GRACE)
        .expect("past grace window");
    state.begin_activation_launch("tok-reduced".to_owned(), None, started);
    state.sync_startup_cursor(Instant::now());
    assert_eq!(
        state.shell.cursor.shown(),
        CursorImage::Named(CursorIcon::Progress)
    );

    let mut reduced_desktop = state.shell.desktop.clone();
    reduced_desktop.animations.reduced = true;
    state.apply_desktop(reduced_desktop);
    assert!(!state.shell.cursor.animated());
    assert_eq!(
        state.shell.cursor.shown(),
        CursorImage::Named(CursorIcon::Progress)
    );

    let mut disabled_desktop = state.shell.desktop.clone();
    disabled_desktop.animations.reduced = false;
    disabled_desktop.animations.enabled = false;
    state.apply_desktop(disabled_desktop);
    assert!(!state.shell.cursor.animated());
    assert_eq!(
        state.shell.cursor.shown(),
        CursorImage::Named(CursorIcon::Progress)
    );
}

fn mapped_window(
    event_loop: &mut calloop::EventLoop<'static, crate::state::State>,
    state: &mut crate::state::State,
    app_id: &'static str,
) -> (
    TestClient,
    crate::window::WindowId,
    wayland_server::protocol::wl_surface::WlSurface,
) {
    let (client, id) = TestClient::spawn_window(
        event_loop,
        state,
        WindowSpec {
            app_id,
            size: (400, 300),
            min_size: None,
            max_size: None,
        },
    );
    let surface = state
        .shell
        .window(id)
        .expect("window mapped")
        .wl_surface()
        .clone();
    (client, id, surface)
}

#[test]
fn token_layer_grant_claim_allows_own_sent_serial_and_rejects_forged_or_cross_client() {
    let (mut event_loop, mut state) = headless_state((1280, 720), None);
    let (alpha_client, _, alpha_surface) =
        mapped_window(&mut event_loop, &mut state, "org.example.Alpha");
    let (beta_client, _, beta_surface) =
        mapped_window(&mut event_loop, &mut state, "org.example.Beta");
    let alpha_cid = alpha_surface.client().map(|client| client.id());
    let beta_cid = beta_surface.client().map(|client| client.id());
    let now = Instant::now();

    let make = |made, had_serial, serial_sent, requester| Token {
        name: "tok".to_owned(),
        made,
        for_input: false,
        had_serial,
        serial_sent,
        requester,
        layer_press: None,
        app_id: None,
    };

    assert!(make(now, false, false, alpha_cid.clone()).can_claim_layer_grant(&alpha_surface));
    assert!(make(now, true, true, alpha_cid.clone()).can_claim_layer_grant(&alpha_surface));
    assert!(!make(now, true, false, alpha_cid.clone()).can_claim_layer_grant(&alpha_surface));
    assert!(!make(now, true, true, beta_cid).can_claim_layer_grant(&alpha_surface));
    let expired = now.checked_sub(TOKEN_LIFETIME).expect("token expiry");
    assert!(!make(expired, true, true, alpha_cid).can_claim_layer_grant(&alpha_surface));

    beta_client.finish(&mut event_loop, &mut state);
    alpha_client.finish(&mut event_loop, &mut state);
}

#[test]
fn implicit_layer_press_is_one_shot_expires_and_clears_on_window_press() {
    let (mut event_loop, mut state) = headless_state((1280, 720), None);
    let (client, window_id, surface) =
        mapped_window(&mut event_loop, &mut state, "org.example.Settings");
    let cid = surface.client().expect("client").id();

    state.touch_down_on(
        1,
        (surface.clone(), Point::default()),
        Point::from((10.0, 10.0)),
        InputTime::now(),
    );
    let (serial, _) = state.newest_press().expect("recorded press");

    assert!(state.protocols.activation.last_layer_press.is_none());
    assert!(!state.take_layer_grant(window_id));

    let focused = state.focused();
    state.protocols.activation.last_layer_press = Some(LayerPress {
        serial,
        client: cid.clone(),
        made: Instant::now()
            .checked_sub(LAYER_GRANT_LIFETIME)
            .expect("layer grant expiry"),
        focused,
        implicit: true,
    });
    assert!(!state.take_layer_grant(window_id));

    state.protocols.activation.last_layer_press = Some(LayerPress {
        serial,
        client: cid.clone(),
        made: Instant::now(),
        focused,
        implicit: true,
    });
    assert!(state.take_layer_grant(window_id));
    assert!(!state.take_layer_grant(window_id));

    state.protocols.activation.last_layer_press = Some(LayerPress {
        serial,
        client: cid,
        made: Instant::now(),
        focused,
        implicit: true,
    });
    state.note_layer_press(&surface, Serial::next());
    assert!(state.protocols.activation.last_layer_press.is_none());

    client.finish(&mut event_loop, &mut state);
}

mod desktop_popup_grant {
    use std::{os::unix::net::UnixStream, sync::mpsc, thread, time::Instant};

    use wayland_client::{
        Connection, Dispatch, QueueHandle, WEnum, delegate_noop,
        globals::{GlobalListContents, registry_queue_init},
        protocol::{
            wl_compositor::WlCompositor,
            wl_keyboard::{self, WlKeyboard},
            wl_registry::WlRegistry,
            wl_seat::{self, WlSeat},
            wl_surface::WlSurface,
        },
    };
    use wayland_protocols::xdg::{
        activation::v1::client::{
            xdg_activation_token_v1::{self, XdgActivationTokenV1},
            xdg_activation_v1::XdgActivationV1,
        },
        shell::client::{
            xdg_popup::XdgPopup,
            xdg_positioner::{self, XdgPositioner},
            xdg_surface::{self, XdgSurface},
            xdg_wm_base::{self, XdgWmBase},
        },
    };
    use wayland_protocols_wlr::layer_shell::v1::client::{
        zwlr_layer_shell_v1::{Layer as ClientLayer, ZwlrLayerShellV1},
        zwlr_layer_surface_v1::{
            self, Anchor as ClientAnchor, KeyboardInteractivity, ZwlrLayerSurfaceV1,
        },
    };
    use wayland_server::Resource;
    use xkbcommon::xkb::Keysym;

    use super::{Token, mapped_window};
    use crate::{
        handlers::tests::turn_until,
        keyboard::KeyOrigin,
        seat::events::{InputTime, KeyState},
        shell::tests::headless_state,
    };

    #[derive(Default)]
    struct DesktopClient {
        keyboard: Option<WlKeyboard>,
        last_key_serial: Option<u32>,
        token: Option<String>,
    }

    impl Dispatch<WlRegistry, GlobalListContents> for DesktopClient {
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

    delegate_noop!(DesktopClient: ignore WlCompositor);
    delegate_noop!(DesktopClient: ignore WlSurface);
    delegate_noop!(DesktopClient: ignore ZwlrLayerShellV1);
    delegate_noop!(DesktopClient: ignore XdgPositioner);
    delegate_noop!(DesktopClient: ignore XdgPopup);
    delegate_noop!(DesktopClient: ignore XdgActivationV1);

    impl Dispatch<WlSeat, ()> for DesktopClient {
        fn event(
            client: &mut Self,
            seat: &WlSeat,
            event: wl_seat::Event,
            (): &(),
            _: &Connection,
            qh: &QueueHandle<Self>,
        ) {
            if let wl_seat::Event::Capabilities { .. } = event
                && client.keyboard.is_none()
            {
                client.keyboard = Some(seat.get_keyboard(qh, ()));
            }
        }
    }

    impl Dispatch<WlKeyboard, ()> for DesktopClient {
        fn event(
            client: &mut Self,
            _: &WlKeyboard,
            event: wl_keyboard::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let wl_keyboard::Event::Key {
                serial,
                state: WEnum::Value(wl_keyboard::KeyState::Pressed),
                ..
            } = event
            {
                client.last_key_serial = Some(serial);
            }
        }
    }

    impl Dispatch<XdgWmBase, ()> for DesktopClient {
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

    impl Dispatch<ZwlrLayerSurfaceV1, ()> for DesktopClient {
        fn event(
            _: &mut Self,
            layer: &ZwlrLayerSurfaceV1,
            event: zwlr_layer_surface_v1::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let zwlr_layer_surface_v1::Event::Configure { serial, .. } = event {
                layer.ack_configure(serial);
            }
        }
    }

    impl Dispatch<XdgSurface, ()> for DesktopClient {
        fn event(
            _: &mut Self,
            surface: &XdgSurface,
            event: xdg_surface::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let xdg_surface::Event::Configure { serial } = event {
                surface.ack_configure(serial);
            }
        }
    }

    impl Dispatch<XdgActivationTokenV1, ()> for DesktopClient {
        fn event(
            client: &mut Self,
            _: &XdgActivationTokenV1,
            event: xdg_activation_token_v1::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let xdg_activation_token_v1::Event::Done { token } = event {
                client.token = Some(token);
            }
        }
    }

    enum DesktopCmd {
        OpenPopup(mpsc::Sender<()>),
        ClosePopup(mpsc::Sender<Option<u32>>),
        MintBoundToken {
            serial: u32,
            app_id: String,
            reply: mpsc::Sender<String>,
        },
        Quit,
    }

    struct DesktopGlobals {
        compositor: WlCompositor,
        wm_base: XdgWmBase,
        seat: WlSeat,
        activation: XdgActivationV1,
        layer: ZwlrLayerSurfaceV1,
    }

    fn open_popup(
        globals: &DesktopGlobals,
        qh: &QueueHandle<DesktopClient>,
    ) -> (WlSurface, XdgSurface, XdgPopup) {
        let surface = globals.compositor.create_surface(qh, ());
        let xdg = globals.wm_base.get_xdg_surface(&surface, qh, ());
        let pos = globals.wm_base.create_positioner(qh, ());
        pos.set_size(160, 100);
        pos.set_anchor_rect(10, 10, 20, 20);
        pos.set_anchor(xdg_positioner::Anchor::Bottom);
        pos.set_gravity(xdg_positioner::Gravity::Bottom);
        let popup = xdg.get_popup(None, &pos, qh, ());
        globals.layer.get_popup(&popup);
        popup.grab(&globals.seat, 0);
        pos.destroy();
        surface.commit();
        (surface, xdg, popup)
    }

    fn spawn_desktop_client(
        client_end: UnixStream,
        ready_tx: mpsc::Sender<()>,
        cmd_rx: mpsc::Receiver<DesktopCmd>,
    ) -> thread::JoinHandle<()> {
        thread::spawn(move || {
            let conn = Connection::from_socket(client_end).expect("connection");
            let (gl, mut queue) = registry_queue_init::<DesktopClient>(&conn).expect("registry");
            let qh = queue.handle();
            let compositor: WlCompositor = gl.bind(&qh, 1..=6, ()).expect("wl_compositor");
            let shell: ZwlrLayerShellV1 = gl.bind(&qh, 1..=4, ()).expect("layer_shell");
            let wm_base: XdgWmBase = gl.bind(&qh, 1..=6, ()).expect("xdg_wm_base");
            let seat: WlSeat = gl.bind(&qh, 1..=9, ()).expect("wl_seat");
            let activation: XdgActivationV1 = gl.bind(&qh, 1..=1, ()).expect("xdg_activation_v1");
            let layer_surface = compositor.create_surface(&qh, ());
            let layer = shell.get_layer_surface(
                &layer_surface,
                None,
                ClientLayer::Bottom,
                "spiral-desktop".into(),
                &qh,
                (),
            );
            layer.set_anchor(ClientAnchor::all());
            layer.set_keyboard_interactivity(KeyboardInteractivity::OnDemand);
            layer_surface.commit();
            let mut data = DesktopClient::default();
            queue.roundtrip(&mut data).expect("layer roundtrip");
            let globals = DesktopGlobals {
                compositor,
                wm_base,
                seat,
                activation,
                layer,
            };
            ready_tx.send(()).expect("ready");
            run_desktop_commands(&globals, &mut queue, &mut data, &cmd_rx);
            drop((globals, layer_surface, data.keyboard));
        })
    }

    fn run_desktop_commands(
        globals: &DesktopGlobals,
        queue: &mut wayland_client::EventQueue<DesktopClient>,
        data: &mut DesktopClient,
        cmd_rx: &mpsc::Receiver<DesktopCmd>,
    ) {
        let qh = queue.handle();
        let mut popup: Option<(WlSurface, XdgSurface, XdgPopup)> = None;
        while let Ok(cmd) = cmd_rx.recv() {
            match cmd {
                DesktopCmd::OpenPopup(done) => {
                    popup = Some(open_popup(globals, &qh));
                    queue.roundtrip(data).expect("popup roundtrip");
                    done.send(()).expect("popup open");
                }
                DesktopCmd::ClosePopup(reply) => {
                    queue.roundtrip(data).expect("before close");
                    if let Some((surface, xdg, pop)) = popup.take() {
                        pop.destroy();
                        xdg.destroy();
                        surface.destroy();
                        queue.roundtrip(data).expect("close roundtrip");
                    }
                    reply.send(data.last_key_serial).expect("serial reply");
                }
                DesktopCmd::MintBoundToken {
                    serial,
                    app_id,
                    reply,
                } => {
                    data.token = None;
                    let tok = globals.activation.get_activation_token(&qh, ());
                    tok.set_serial(serial, &globals.seat);
                    tok.set_app_id(app_id);
                    tok.commit();
                    while data.token.is_none() {
                        queue.blocking_dispatch(data).expect("token dispatch");
                    }
                    tok.destroy();
                    reply
                        .send(data.token.take().expect("token"))
                        .expect("token reply");
                }
                DesktopCmd::Quit => break,
            }
        }
    }

    fn press_popup_and_destroy(
        event_loop: &mut calloop::EventLoop<'static, crate::state::State>,
        state: &mut crate::state::State,
        cmd_tx: &mpsc::Sender<DesktopCmd>,
    ) -> u32 {
        let (open_tx, open_rx) = mpsc::channel();
        cmd_tx.send(DesktopCmd::OpenPopup(open_tx)).expect("open");
        turn_until(state, event_loop, |_| open_rx.try_recv().is_ok());
        assert!(state.open_menus().is_some());

        let ret = state
            .seat
            .keyboard
            .keycode_for_keysym(Keysym::Return)
            .expect("Return keycode");
        state.key(ret, KeyState::Pressed, InputTime::now(), KeyOrigin::Local);
        state.key(ret, KeyState::Released, InputTime::now(), KeyOrigin::Local);

        let (close_tx, close_rx) = mpsc::channel();
        cmd_tx
            .send(DesktopCmd::ClosePopup(close_tx))
            .expect("close");
        let mut serial = None;
        turn_until(state, event_loop, |state| {
            if let Ok(got) = close_rx.try_recv() {
                serial = got;
            }
            serial.is_some() && state.open_menus().is_none()
        });
        serial.expect("popup key serial")
    }

    fn push_stale_token(
        state: &mut crate::state::State,
        name: &str,
        requester: Option<wayland_server::backend::ClientId>,
    ) {
        state.protocols.activation.given.push_back(Token {
            name: name.to_owned(),
            made: Instant::now(),
            for_input: false,
            had_serial: true,
            serial_sent: true,
            requester,
            layer_press: None,
            app_id: None,
        });
    }

    #[test]
    fn destroyed_desktop_popup_keeps_implicit_grant_and_disarms_on_bound_token() {
        let (mut event_loop, mut state) = headless_state((1280, 720), None);
        let (alpha_client, alpha_id, alpha_surface) =
            mapped_window(&mut event_loop, &mut state, "org.example.Settings");
        let (beta_client, beta_id, _) =
            mapped_window(&mut event_loop, &mut state, "org.example.Other");
        state.set_minimized(alpha_id, true);
        state.focus(Some(beta_id));
        assert!(state.shell.window(alpha_id).expect("alpha").minimized);

        let (server_end, client_end) = UnixStream::pair().expect("socket pair");
        state.add_client(server_end);
        let (ready_tx, ready_rx) = mpsc::channel();
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let desktop = spawn_desktop_client(client_end, ready_tx, cmd_rx);
        turn_until(&mut state, &mut event_loop, |_| ready_rx.try_recv().is_ok());

        let _ = press_popup_and_destroy(&mut event_loop, &mut state, &cmd_tx);
        let requester = alpha_surface.client().map(|client| client.id());
        push_stale_token(&mut state, "alpha-stale", requester.clone());
        state.activate("alpha-stale", &alpha_surface);
        assert!(!state.shell.window(alpha_id).expect("alpha").minimized);
        assert_eq!(state.focused(), Some(alpha_id));

        state.set_minimized(alpha_id, true);
        state.focus(Some(beta_id));
        let serial = press_popup_and_destroy(&mut event_loop, &mut state, &cmd_tx);
        let (tok_tx, tok_rx) = mpsc::channel();
        cmd_tx
            .send(DesktopCmd::MintBoundToken {
                serial,
                app_id: "org.example.Gamma".to_owned(),
                reply: tok_tx,
            })
            .expect("mint token");
        turn_until(&mut state, &mut event_loop, |_| tok_rx.try_recv().is_ok());

        push_stale_token(&mut state, "alpha-steal", requester);
        state.activate("alpha-steal", &alpha_surface);
        assert!(state.shell.window(alpha_id).expect("alpha").minimized);
        assert_eq!(state.focused(), Some(beta_id));

        cmd_tx.send(DesktopCmd::Quit).expect("quit");
        desktop.join().expect("desktop join");
        beta_client.finish(&mut event_loop, &mut state);
        alpha_client.finish(&mut event_loop, &mut state);
    }
}
