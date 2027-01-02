use calloop::EventLoop;

use super::{Capability, Seat, keyboard::XkbConfig};
use crate::{
    config::{BackendKind, Config, SettingsSource},
    geometry::Size,
    state::State,
};

#[test]
fn seat_omits_pointer_capability_until_pointer_is_present() {
    let mut seat = Seat::new(XkbConfig::default(), 25, 600).expect("seat");
    assert!(
        !seat.capabilities().contains(Capability::Pointer),
        "pointer capability must be absent without an attached pointer source"
    );
    assert!(seat.capabilities().contains(Capability::Keyboard));

    seat.set_pointer(true);
    assert!(seat.capabilities().contains(Capability::Pointer));
    seat.set_pointer(false);
    assert!(!seat.capabilities().contains(Capability::Pointer));
}

#[test]
fn pointer_count_toggles_seat_capability_on_zero_boundary() {
    let mut event_loop = EventLoop::try_new().expect("event loop");
    let config = Config {
        backend: BackendKind::Headless { outputs: 1 },
        output_size: Some(Size::from((800, 600))),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    let mut state = State::new(&config, &mut event_loop, false).expect("headless state");
    assert_eq!(state.pointer.pointers, 1);
    assert!(state.seat.has_pointer);

    state.add_pointer();
    assert_eq!(state.pointer.pointers, 2);
    assert!(state.seat.has_pointer);

    state.remove_pointer();
    assert_eq!(state.pointer.pointers, 1);
    assert!(state.seat.has_pointer);

    state.remove_pointer();
    assert_eq!(state.pointer.pointers, 0);
    assert!(!state.seat.has_pointer);

    state.remove_pointer();
    assert_eq!(state.pointer.pointers, 0);
    assert!(!state.seat.has_pointer);

    state.add_pointer();
    assert_eq!(state.pointer.pointers, 1);
    assert!(state.seat.has_pointer);
}

mod layer_popup_focus {
    use std::{os::unix::net::UnixStream, sync::mpsc, thread};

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
    use wayland_protocols::xdg::shell::client::{
        xdg_popup::XdgPopup,
        xdg_positioner::{self, XdgPositioner},
        xdg_surface::{self, XdgSurface},
        xdg_toplevel::XdgToplevel,
        xdg_wm_base::{self, XdgWmBase},
    };
    use wayland_protocols_wlr::layer_shell::v1::client::{
        zwlr_layer_shell_v1::{Layer as ClientLayer, ZwlrLayerShellV1},
        zwlr_layer_surface_v1::{
            self, Anchor as ClientAnchor, KeyboardInteractivity, ZwlrLayerSurfaceV1,
        },
    };
    use xkbcommon::xkb::Keysym;

    use crate::{
        handlers::tests::{headless_state, spawn_shm_window, turn_until},
        keyboard::KeyOrigin,
        seat::events::{InputTime, KeyState},
    };

    #[derive(Default)]
    struct PanelClient {
        keyboard: Option<WlKeyboard>,
        keys: Vec<u32>,
    }

    impl Dispatch<WlRegistry, GlobalListContents> for PanelClient {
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

    delegate_noop!(PanelClient: ignore WlCompositor);
    delegate_noop!(PanelClient: ignore WlSurface);
    delegate_noop!(PanelClient: ignore ZwlrLayerShellV1);
    delegate_noop!(PanelClient: ignore XdgPositioner);
    delegate_noop!(PanelClient: ignore XdgPopup);
    delegate_noop!(PanelClient: ignore XdgToplevel);

    impl Dispatch<WlSeat, ()> for PanelClient {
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

    impl Dispatch<WlKeyboard, ()> for PanelClient {
        fn event(
            client: &mut Self,
            _: &WlKeyboard,
            event: wl_keyboard::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let wl_keyboard::Event::Key {
                key,
                state: WEnum::Value(wl_keyboard::KeyState::Pressed),
                ..
            } = event
            {
                client.keys.push(key);
            }
        }
    }

    impl Dispatch<XdgWmBase, ()> for PanelClient {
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

    impl Dispatch<ZwlrLayerSurfaceV1, ()> for PanelClient {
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

    impl Dispatch<XdgSurface, ()> for PanelClient {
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

    enum PanelCmd {
        OpenGrabPopup,
        OpenNestedSubmenu,
        ReadKeys(mpsc::Sender<Vec<u32>>),
        CloseTopPopup,
        Quit,
    }

    fn spawn_keyless_panel(
        client_end: UnixStream,
        ready_tx: mpsc::Sender<()>,
        cmd_rx: mpsc::Receiver<PanelCmd>,
    ) -> thread::JoinHandle<()> {
        thread::spawn(move || {
            let conn = Connection::from_socket(client_end).expect("connection");
            let (globals, mut queue) = registry_queue_init::<PanelClient>(&conn).expect("registry");
            let qh = queue.handle();
            let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("wl_compositor");
            let shell: ZwlrLayerShellV1 = globals.bind(&qh, 1..=4, ()).expect("layer_shell");
            let wm_base: XdgWmBase = globals.bind(&qh, 1..=6, ()).expect("xdg_wm_base");
            let seat: WlSeat = globals.bind(&qh, 1..=9, ()).expect("wl_seat");

            let panel_surface = compositor.create_surface(&qh, ());
            let panel = shell.get_layer_surface(
                &panel_surface,
                None,
                ClientLayer::Top,
                "panel".into(),
                &qh,
                (),
            );
            panel.set_anchor(ClientAnchor::Top | ClientAnchor::Left | ClientAnchor::Right);
            panel.set_size(0, 32);
            panel.set_exclusive_zone(32);
            panel.set_keyboard_interactivity(KeyboardInteractivity::None);
            panel_surface.commit();

            let mut data = PanelClient::default();
            queue.roundtrip(&mut data).expect("panel roundtrip");
            ready_tx.send(()).expect("panel ready");

            let mut popup_objs: Vec<(WlSurface, XdgSurface, XdgPopup)> = Vec::new();
            while let Ok(cmd) = cmd_rx.recv() {
                match cmd {
                    PanelCmd::OpenGrabPopup => {
                        let surface = compositor.create_surface(&qh, ());
                        let xdg = wm_base.get_xdg_surface(&surface, &qh, ());
                        let pos = wm_base.create_positioner(&qh, ());
                        pos.set_size(160, 100);
                        pos.set_anchor_rect(10, 4, 24, 24);
                        pos.set_anchor(xdg_positioner::Anchor::Bottom);
                        pos.set_gravity(xdg_positioner::Gravity::Bottom);
                        let popup = xdg.get_popup(None, &pos, &qh, ());
                        panel.get_popup(&popup);
                        popup.grab(&seat, 0);
                        pos.destroy();
                        surface.commit();
                        queue.roundtrip(&mut data).expect("popup roundtrip");
                        popup_objs.push((surface, xdg, popup));
                    }
                    PanelCmd::OpenNestedSubmenu => {
                        let parent_xdg = &popup_objs
                            .last()
                            .expect("parent popup open before submenu")
                            .1;
                        let surface = compositor.create_surface(&qh, ());
                        let xdg = wm_base.get_xdg_surface(&surface, &qh, ());
                        let pos = wm_base.create_positioner(&qh, ());
                        pos.set_size(120, 80);
                        pos.set_anchor_rect(140, 20, 20, 20);
                        pos.set_anchor(xdg_positioner::Anchor::Right);
                        pos.set_gravity(xdg_positioner::Gravity::Right);
                        let popup = xdg.get_popup(Some(parent_xdg), &pos, &qh, ());
                        popup.grab(&seat, 0);
                        pos.destroy();
                        surface.commit();
                        queue.roundtrip(&mut data).expect("submenu roundtrip");
                        popup_objs.push((surface, xdg, popup));
                    }
                    PanelCmd::ReadKeys(reply) => {
                        queue.roundtrip(&mut data).expect("keys roundtrip");
                        reply.send(data.keys.clone()).expect("send keys");
                    }
                    PanelCmd::CloseTopPopup => {
                        if let Some((surface, xdg, popup)) = popup_objs.pop() {
                            popup.destroy();
                            xdg.destroy();
                            surface.destroy();
                            queue.roundtrip(&mut data).expect("close roundtrip");
                        }
                    }
                    PanelCmd::Quit => break,
                }
            }
            drop((popup_objs, panel, panel_surface, data.keyboard));
        })
    }

    #[test]
    fn grabbed_popup_of_keyless_panel_takes_keyboard_focus_and_restores_window_on_close() {
        let (mut event_loop, mut state) = headless_state(1, (800, 600), false);
        let _window = spawn_shm_window(&mut state, (300, 200), None, 0xFF30_60C0);
        turn_until(&mut state, &mut event_loop, |state| {
            state
                .shell
                .windows
                .first()
                .is_some_and(|window| window.mapped)
        });
        let win_id = state.shell.windows[0].id;
        let win_surface = state.shell.windows[0].wl_surface().clone();
        assert_eq!(state.seat.keyboard.current_focus(), Some(&win_surface));

        let (server_end, client_end) = UnixStream::pair().expect("socket pair");
        state.add_client(server_end);
        let (ready_tx, ready_rx) = mpsc::channel();
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let panel = spawn_keyless_panel(client_end, ready_tx, cmd_rx);
        turn_until(&mut state, &mut event_loop, |_| ready_rx.try_recv().is_ok());

        // Idle KeyboardInteractivity::None panel must leave focus on the window.
        assert_eq!(state.seat.keyboard.current_focus(), Some(&win_surface));

        cmd_tx.send(PanelCmd::OpenGrabPopup).expect("open popup");
        turn_until(&mut state, &mut event_loop, |state| {
            state.open_menus().is_some()
        });
        let popup_surface = state
            .open_menus()
            .and_then(|menus| menus.current().cloned())
            .expect("open menu popup");
        assert_eq!(
            state.menu_keyboard_focus().as_ref(),
            Some(&popup_surface),
            "grabbed panel popup must take menu keyboard focus"
        );
        assert_eq!(state.seat.keyboard.current_focus(), Some(&popup_surface));

        let down = state
            .seat
            .keyboard
            .keycode_for_keysym(Keysym::Down)
            .expect("Down keycode");
        let escape = state
            .seat
            .keyboard
            .keycode_for_keysym(Keysym::Escape)
            .expect("Escape keycode");
        let now = InputTime::now();
        state.key(down, KeyState::Pressed, now, KeyOrigin::Local);
        state.key(down, KeyState::Released, now, KeyOrigin::Local);
        state.key(escape, KeyState::Pressed, now, KeyOrigin::Local);
        state.key(escape, KeyState::Released, now, KeyOrigin::Local);

        // Escape must reach the popup instead of being swallowed by the compositor.
        assert!(
            state.open_menus().is_some(),
            "compositor must forward Escape to the grabbed popup and keep the menu open"
        );
        let (keys_tx, keys_rx) = mpsc::channel();
        cmd_tx.send(PanelCmd::ReadKeys(keys_tx)).expect("read keys");
        let mut received = None;
        turn_until(&mut state, &mut event_loop, |_| {
            if let Ok(keys) = keys_rx.try_recv() {
                received = Some(keys);
            }
            received.is_some()
        });
        assert_eq!(
            received.expect("keys"),
            vec![down.raw() - 8, escape.raw() - 8]
        );

        let menu_focus_change = state.seat.keyboard.last_focus_change();
        cmd_tx.send(PanelCmd::CloseTopPopup).expect("close popup");
        turn_until(&mut state, &mut event_loop, |state| {
            state.open_menus().is_none()
        });
        assert_eq!(
            state.seat.keyboard.current_focus(),
            Some(&win_surface),
            "closing the panel popup must restore keyboard focus to the window"
        );
        assert_eq!(
            state.seat.keyboard.last_focus_change(),
            menu_focus_change,
            "restoring window focus after a menu closes must not invalidate menu activation grants"
        );
        assert_ne!(
            state.seat.keyboard.last_enter(),
            menu_focus_change,
            "restoring window focus still issues a fresh wl_keyboard.enter serial"
        );
        state.focus(None);
        assert_eq!(state.seat.keyboard.last_focus_change(), None);
        state.focus(Some(win_id));
        assert_eq!(
            state.seat.keyboard.last_focus_change(),
            state.seat.keyboard.last_enter(),
            "explicit window focus must advance last_focus_change"
        );

        let _ = cmd_tx.send(PanelCmd::Quit);
        panel.join().expect("panel client");
    }

    #[test]
    fn closing_nested_submenu_preserves_last_focus_change_for_activation_grants() {
        let (mut event_loop, mut state) = headless_state(1, (800, 600), false);
        let _window = spawn_shm_window(&mut state, (300, 200), None, 0xFF30_60C0);
        turn_until(&mut state, &mut event_loop, |state| {
            state
                .shell
                .windows
                .first()
                .is_some_and(|window| window.mapped)
        });
        let win_surface = state.shell.windows[0].wl_surface().clone();

        let (server_end, client_end) = UnixStream::pair().expect("socket pair");
        state.add_client(server_end);
        let (ready_tx, ready_rx) = mpsc::channel();
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let panel = spawn_keyless_panel(client_end, ready_tx, cmd_rx);
        turn_until(&mut state, &mut event_loop, |_| ready_rx.try_recv().is_ok());

        cmd_tx.send(PanelCmd::OpenGrabPopup).expect("open parent");
        turn_until(&mut state, &mut event_loop, |state| {
            state.open_menus().is_some()
        });
        let parent_surface = state
            .open_menus()
            .and_then(|menus| menus.current().cloned())
            .expect("parent popup");

        cmd_tx
            .send(PanelCmd::OpenNestedSubmenu)
            .expect("open submenu");
        turn_until(&mut state, &mut event_loop, |state| {
            state
                .open_menus()
                .and_then(|menus| menus.current())
                .is_some_and(|surface| surface != &parent_surface)
        });
        let submenu_surface = state
            .open_menus()
            .and_then(|menus| menus.current().cloned())
            .expect("submenu popup");
        assert_eq!(state.seat.keyboard.current_focus(), Some(&submenu_surface));
        let submenu_focus_change = state.seat.keyboard.last_focus_change();

        // Top-down Wayland popup teardown destroys the child submenu before
        // its parent; returning keyboard focus to the parent must not advance
        // last_focus_change past the click serial.
        cmd_tx.send(PanelCmd::CloseTopPopup).expect("close submenu");
        turn_until(&mut state, &mut event_loop, |state| {
            state
                .open_menus()
                .and_then(|menus| menus.current())
                .is_some_and(|surface| surface == &parent_surface)
        });
        assert_eq!(state.seat.keyboard.current_focus(), Some(&parent_surface));
        assert_eq!(
            state.seat.keyboard.last_focus_change(),
            submenu_focus_change,
            "closing a nested submenu must preserve last_focus_change for activation grants"
        );

        cmd_tx.send(PanelCmd::CloseTopPopup).expect("close parent");
        turn_until(&mut state, &mut event_loop, |state| {
            state.open_menus().is_none()
        });
        assert_eq!(state.seat.keyboard.current_focus(), Some(&win_surface));
        assert_eq!(
            state.seat.keyboard.last_focus_change(),
            submenu_focus_change,
            "closing the parent menu afterward must still preserve last_focus_change"
        );

        let _ = cmd_tx.send(PanelCmd::Quit);
        panel.join().expect("panel client");
    }

    fn press_key(state: &mut crate::state::State, sym: Keysym) -> crate::serial::Serial {
        let code = state
            .seat
            .keyboard
            .keycode_for_keysym(sym)
            .expect("keysym keycode");
        let now = InputTime::now();
        state.key(code, KeyState::Pressed, now, KeyOrigin::Local);
        let serial = state
            .seat
            .keyboard
            .last_press()
            .expect("recorded key press")
            .0;
        state.key(code, KeyState::Released, now, KeyOrigin::Local);
        serial
    }

    fn spawn_popup_toplevel(
        client_end: UnixStream,
        ready_tx: mpsc::Sender<()>,
        grab_rx: mpsc::Receiver<u32>,
    ) -> thread::JoinHandle<()> {
        thread::spawn(move || {
            let conn = Connection::from_socket(client_end).expect("connection");
            let (globals, mut queue) = registry_queue_init::<PanelClient>(&conn).expect("registry");
            let qh = queue.handle();
            let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("wl_compositor");
            let wm_base: XdgWmBase = globals.bind(&qh, 1..=6, ()).expect("xdg_wm_base");
            let seat: WlSeat = globals.bind(&qh, 1..=9, ()).expect("wl_seat");

            let surface = compositor.create_surface(&qh, ());
            let xdg = wm_base.get_xdg_surface(&surface, &qh, ());
            let _toplevel = xdg.get_toplevel(&qh, ());
            surface.commit();

            let mut data = PanelClient::default();
            queue.roundtrip(&mut data).expect("toplevel roundtrip");
            ready_tx.send(()).expect("toplevel ready");

            let mut kept = Vec::new();
            while let Ok(serial) = grab_rx.recv() {
                let popup_surface = compositor.create_surface(&qh, ());
                let popup_xdg = wm_base.get_xdg_surface(&popup_surface, &qh, ());
                let pos = wm_base.create_positioner(&qh, ());
                pos.set_size(120, 80);
                pos.set_anchor_rect(10, 10, 20, 20);
                pos.set_anchor(xdg_positioner::Anchor::Bottom);
                pos.set_gravity(xdg_positioner::Gravity::Bottom);
                let popup = popup_xdg.get_popup(Some(&xdg), &pos, &qh, ());
                popup.grab(&seat, serial);
                pos.destroy();
                popup_surface.commit();
                queue.roundtrip(&mut data).expect("popup grab roundtrip");
                kept.push((popup_surface, popup_xdg, popup));
            }
        })
    }

    #[test]
    fn typeahead_key_press_serials_stay_valid_until_focus_leaves_client() {
        let (mut event_loop, mut state) = headless_state(1, (800, 600), false);
        let _first = spawn_shm_window(&mut state, (300, 200), None, 0xFF30_60C0);
        let _second = spawn_shm_window(&mut state, (300, 200), None, 0xFFC0_6030);
        turn_until(&mut state, &mut event_loop, |state| {
            state.shell.windows.len() == 2 && state.shell.windows.iter().all(|window| window.mapped)
        });
        let first_surface = state.shell.windows[0].wl_surface().clone();
        let second_surface = state.shell.windows[1].wl_surface().clone();

        state.set_keyboard_focus(Some(first_surface.clone()));
        let f10_serial = press_key(&mut state, Keysym::F10);
        let return_serial = press_key(&mut state, Keysym::Return);
        assert!(
            state.input_serial_for(&first_surface, f10_serial),
            "earlier F10 press serial must remain valid after typeahead Return on the same client"
        );
        assert!(state.input_serial_for(&first_surface, return_serial));
        assert!(
            !state.input_serial_for(&second_surface, f10_serial),
            "another client must not use first client's key press serial"
        );

        state.set_keyboard_focus(Some(second_surface));
        assert!(
            !state.input_serial_for(&first_surface, f10_serial),
            "moving keyboard focus to another client must invalidate earlier key press serials"
        );
        assert!(!state.input_serial_for(&first_surface, return_serial));
    }

    #[test]
    fn recent_key_press_queue_evicts_oldest_past_bound() {
        let (mut event_loop, mut state) = headless_state(1, (800, 600), false);
        let _window = spawn_shm_window(&mut state, (300, 200), None, 0xFF30_60C0);
        turn_until(&mut state, &mut event_loop, |state| {
            state.shell.windows.len() == 1 && state.shell.windows[0].mapped
        });
        let surface = state.shell.windows[0].wl_surface().clone();
        state.set_keyboard_focus(Some(surface.clone()));

        let evicted = press_key(&mut state, Keysym::a);
        let kept: Vec<_> = (0..8).map(|_| press_key(&mut state, Keysym::b)).collect();
        assert!(
            !state.input_serial_for(&surface, evicted),
            "oldest key press serial must evict once recent press queue exceeds bound"
        );
        for serial in kept {
            assert!(state.input_serial_for(&surface, serial));
        }
    }

    #[test]
    fn top_level_popup_grab_consumes_serials_through_grab_preserving_newer_typeahead() {
        let (mut event_loop, mut state) = headless_state(1, (800, 600), false);
        let (server_end, client_end) = UnixStream::pair().expect("socket pair");
        state.add_client(server_end);
        let (ready_tx, ready_rx) = mpsc::channel();
        let (grab_tx, grab_rx) = mpsc::channel();
        let client = spawn_popup_toplevel(client_end, ready_tx, grab_rx);
        turn_until(&mut state, &mut event_loop, |_| ready_rx.try_recv().is_ok());

        let surface = state.shell.windows[0].wl_surface().clone();
        state.set_keyboard_focus(Some(surface.clone()));
        let older = press_key(&mut state, Keysym::a);
        let grabbed = press_key(&mut state, Keysym::F10);
        let newer = press_key(&mut state, Keysym::Return);

        grab_tx.send(u32::from(grabbed)).expect("send grab serial");
        turn_until(&mut state, &mut event_loop, |state| {
            state.open_menus().is_some()
        });
        assert!(
            !state.input_serial_for(&surface, older),
            "serials older than the grabbed serial must be consumed"
        );
        assert!(
            !state.input_serial_for(&surface, grabbed),
            "grabbed serial itself must be consumed and not replayable"
        );
        assert!(
            state.input_serial_for(&surface, newer),
            "strictly newer typeahead serial must remain valid"
        );

        drop(grab_tx);
        client.join().expect("toplevel client");
    }
}
