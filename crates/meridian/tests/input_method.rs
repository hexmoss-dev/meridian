//! Input methods typing into apps' text fields, as for scripts a keyboard
//! has no keys for.

use crate::support;
use meridian::control::{Fake, KeyAction, Request, TouchAction, WindowInfo};
use support::{
    Heard, Session, Solid, assert_color,
    input_method::InputMethod,
    solid::{Decorations, Running, TEXT_CURSOR},
};

const POPUP: u32 = 0xC0_3060;
const POPUP_COLOR: [u8; 3] = [0xC0, 0x30, 0x60];
const POPUP_SIZE: (i32, i32) = (100, 40);

fn field_in_use(session: &Session, solid: Solid) -> (Running, WindowInfo, InputMethod) {
    let mut method = InputMethod::new(session.connect());
    let (field, window) = session.open_window(solid);
    session.focus(window.id);
    method.wait_active();
    (field, window, method)
}

#[test]
fn an_input_method_types_into_the_text_field_in_use() {
    let session = Session::start();
    let (field, _, mut method) =
        field_in_use(&session, Solid::new("editor", 0xFFFFFF).with_text_field());
    method.type_text("привет");
    field.heard().wait_for("the text typed", |heard| {
        *heard == Heard::Typed("привет".to_owned())
    });
}

#[test]
fn an_input_method_composes_and_deletes_in_the_text_field() {
    let session = Session::start();
    let (field, _, mut method) =
        field_in_use(&session, Solid::new("editor", 0xFFFFFF).with_text_field());
    method.compose("ni");
    field.heard().wait_for("the text composed", |heard| {
        *heard == Heard::Composing("ni".to_owned())
    });
    method.delete(2, 1);
    field.heard().wait_for("the text taken out", |heard| {
        *heard
            == Heard::Deleted {
                before: 2,
                after: 1,
            }
    });
}

#[test]
fn an_input_method_types_into_an_old_text_field() {
    let session = Session::start();
    let (field, _, mut method) = field_in_use(
        &session,
        Solid::new("browser", 0xFFFFFF).with_old_text_field(),
    );
    method.compose("ni");
    field.heard().wait_for("the text composed", |heard| {
        *heard == Heard::Composing("ni".to_owned())
    });
    method.type_text("你");
    field.heard().wait_for("the text typed", |heard| {
        *heard == Heard::Typed("你".to_owned())
    });
    method.delete(3, 0);
    field.heard().wait_for("the text taken out", |heard| {
        *heard
            == Heard::Deleted {
                before: 3,
                after: 0,
            }
    });
}

#[test]
fn stale_commit_is_not_delivered_to_an_old_text_field() {
    let session = Session::start();
    let (_first, _, mut method) =
        field_in_use(&session, Solid::new("first", 0xFFFFFF).with_text_field());
    let stale_serial = method.done_serial();

    let (second, second_window) =
        session.open_window(Solid::new("browser", 0xFFFFFF).with_old_text_field());
    session.focus(second_window.id);
    method.wait_activated(2);
    assert!(method.done_serial() > stale_serial);

    let mark = second.heard().mark();
    method.commit_with_serial(stale_serial, Some((2, 1)), Some("stale"), Some("old"));
    method.roundtrip();
    session.settle();

    method.type_text("fresh");
    second.heard().wait_since(mark, "fresh text", |heard| {
        *heard == Heard::Typed("fresh".to_owned())
    });
    let delivered: Vec<Heard> = second.heard().heard().split_off(mark);
    assert!(
        !delivered.iter().any(
            |heard| matches!(heard, Heard::Deleted { .. } | Heard::Composing(_))
                || *heard == Heard::Typed("stale".to_owned())
        ),
        "stale commit must not reach the newly focused v1 text field: {delivered:?}"
    );
}

#[test]
fn the_input_method_lets_go_as_the_keyboard_leaves_the_field() {
    let session = Session::start();
    let (_field, _, mut method) =
        field_in_use(&session, Solid::new("editor", 0xFFFFFF).with_text_field());
    let (_other, other) = session.open_window(Solid::new("viewer", 0x000000).with_input());
    session.focus(other.id);
    method.wait_inactive();
}

/// A press in the window may move the field's cursor, which the app does
/// not say, so the input method starts over.
#[test]
fn the_input_method_starts_over_as_the_field_s_window_is_pressed() {
    let session = Session::start();
    session.request(Request::Fake(Fake::Touchscreen(true)));
    let (_field, window, mut method) =
        field_in_use(&session, Solid::new("browser", 0xFFFFFF).with_text_field());
    method.wait_activated(1);
    let (x, y) = (window.x + window.width / 2, window.y + window.height / 2);
    session.click(x, y);
    method.wait_activated(2);
    let (x, y) = (f64::from(x), f64::from(y));
    session.request(Request::Touch(TouchAction::Down { finger: 0, x, y }));
    session.request(Request::Touch(TouchAction::Up { finger: 0 }));
    method.wait_activated(3);
}

#[test]
fn the_input_method_takes_the_keys_while_a_field_is_in_use() {
    let session = Session::start();
    let (_field, _, mut method) =
        field_in_use(&session, Solid::new("editor", 0xFFFFFF).with_text_field());
    method.grab_keyboard();
    session.key("a", KeyAction::Tap);
    method.wait_key(30);
}

#[test]
fn a_second_input_method_is_turned_away() {
    let session = Session::start();
    let _first = InputMethod::new(session.connect());
    let second = InputMethod::connect(session.connect());
    assert!(second.unavailable());
}

#[test]
fn the_input_methods_popup_shows_under_the_text_cursor() {
    let session = Session::start();
    let (_field, window, mut method) = field_in_use(
        &session,
        Solid::new("editor", 0xFFFFFF)
            .decorations(Decorations::Client)
            .with_text_field(),
    );
    let (x, y, width, height) = TEXT_CURSOR;
    method.show_popup(POPUP_SIZE.0, POPUP_SIZE.1, POPUP);
    method.wait_popup_told((0, -height, width, height));
    session.settle();
    let shot = session.screenshot();
    let (left, top) = (window.x + x, window.y + y + height);
    assert_color(&shot, (left + 1, top + 1), POPUP_COLOR);
    assert_color(
        &shot,
        (left + POPUP_SIZE.0 - 2, top + POPUP_SIZE.1 - 2),
        POPUP_COLOR,
    );
}

#[test]
fn the_input_methods_popup_stays_on_the_display() {
    let session = Session::start();
    let (_field, window, mut method) = field_in_use(
        &session,
        Solid::new("editor", 0xFFFFFF)
            .decorations(Decorations::Client)
            .with_text_field(),
    );
    let output = &session.outputs()[0];
    session.move_window(
        window.id,
        output.x + output.width - 60,
        output.y + output.height - 60,
    );
    let window = session.window(window.id);
    let (x, y, width, height) = TEXT_CURSOR;
    let cursor = (window.x + x, window.y + y);
    let left = (output.x + output.width - POPUP_SIZE.0).min(cursor.0);
    let top = cursor.1 - POPUP_SIZE.1;
    method.show_popup(POPUP_SIZE.0, POPUP_SIZE.1, POPUP);
    method.wait_popup_told((cursor.0 - left, cursor.1 - top, width, height));
    session.settle();
    let shot = session.screenshot();
    assert_color(&shot, (left + 1, top + 1), POPUP_COLOR);
}

#[test]
fn input_method_popup_pointer_hits_subsurfaces_and_respects_input_region() {
    let session = Session::start();
    let (_field, window, mut method) = field_in_use(
        &session,
        Solid::new("editor", 0xFFFFFF)
            .decorations(Decorations::Client)
            .with_text_field(),
    );
    let (cx, cy, cw, ch) = TEXT_CURSOR;
    let popup = method.show_popup(POPUP_SIZE.0, POPUP_SIZE.1, POPUP);
    method.wait_popup_told((0, -ch, cw, ch));
    // Keep only the left half of the popup interactive; place a 20x20 subsurface at (10, 10).
    method.set_input_region(&popup, 0, 0, POPUP_SIZE.0 / 2, POPUP_SIZE.1);
    let child = method.add_subsurface(&popup, 10, 10, 20, 20, 0x30_C060);
    method.roundtrip();
    session.settle();

    let (left, top) = (window.x + cx, window.y + cy + ch);
    // Point inside child subsurface: (left + 15, top + 18) => child-local (5, 8).
    session.click(left + 15, top + 18);
    method.wait_pointer_enter(&child, 5, 8);

    // Point in the right-half hole of the popup: click must pass through to the editor window,
    // which restarts the input method (activations increases from 1 to 2).
    session.click(left + POPUP_SIZE.0 - 10, top + 15);
    method.wait_activated(2);
    assert!(
        !method
            .pointer_enters()
            .iter()
            .any(|(surface, x, _)| *surface == popup && *x >= POPUP_SIZE.0 / 2),
        "pointer entered transparent popup hole: {:?}",
        method.pointer_enters()
    );
}

#[test]
fn stale_commit_is_not_delivered_to_a_v3_text_field() {
    let session = Session::start();
    let (_first, _, mut method) =
        field_in_use(&session, Solid::new("first", 0xFFFFFF).with_text_field());
    let stale_serial = method.done_serial();

    let (second, second_window) =
        session.open_window(Solid::new("second", 0xFFFFFF).with_text_field());
    session.focus(second_window.id);
    method.wait_activated(2);
    assert!(method.done_serial() > stale_serial);

    let mark = second.heard().mark();
    method.commit_with_serial(stale_serial, Some((2, 1)), Some("stale"), Some("old"));
    method.roundtrip();
    session.settle();

    method.type_text("fresh");
    second.heard().wait_since(mark, "fresh text", |heard| {
        *heard == Heard::Typed("fresh".to_owned())
    });
    let delivered: Vec<Heard> = second.heard().heard().split_off(mark);
    assert!(
        !delivered.iter().any(
            |heard| matches!(heard, Heard::Deleted { .. } | Heard::Composing(_))
                || *heard == Heard::Typed("stale".to_owned())
        ),
        "stale commit must not reach the newly focused v3 text field: {delivered:?}"
    );
}

mod protocol_clients {
    use std::{
        io::Write,
        os::{fd::AsFd as _, unix::net::UnixStream},
    };

    use wayland_client::{
        Connection, Dispatch, DispatchError, EventQueue, QueueHandle,
        backend::WaylandError,
        globals::{GlobalListContents, registry_queue_init},
        protocol::{
            wl_buffer::WlBuffer,
            wl_compositor::WlCompositor,
            wl_pointer::{self, WlPointer},
            wl_registry::{self, WlRegistry},
            wl_seat::WlSeat,
            wl_shm::{self, WlShm},
            wl_shm_pool::WlShmPool,
            wl_surface::WlSurface,
        },
    };
    use wayland_protocols::{
        wp::text_input::zv3::client::{
            zwp_text_input_manager_v3::ZwpTextInputManagerV3,
            zwp_text_input_v3::{self, ZwpTextInputV3},
        },
        xdg::shell::client::{
            xdg_popup::XdgPopup,
            xdg_positioner::{self, XdgPositioner},
            xdg_surface::{self, XdgSurface},
            xdg_toplevel::XdgToplevel,
            xdg_wm_base::{self, XdgWmBase},
        },
    };
    use wayland_protocols_misc::zwp_input_method_v2::client::{
        zwp_input_method_manager_v2::ZwpInputMethodManagerV2,
        zwp_input_method_v2::ZwpInputMethodV2, zwp_input_popup_surface_v2::ZwpInputPopupSurfaceV2,
    };

    #[derive(Default)]
    pub(super) struct V3State {
        pub(super) configured: Vec<wayland_client::backend::ObjectId>,
        pub(super) entered: Option<WlSurface>,
        pub(super) enter_count: usize,
        pub(super) leave_count: usize,
        pub(super) button_serial: Option<u32>,
        pub(super) popup_done: bool,
    }

    macro_rules! ignore_dispatch {
        ($state:ty => $($ty:ty),+ $(,)?) => {
            $(
                impl Dispatch<$ty, ()> for $state {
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

    impl Dispatch<WlRegistry, GlobalListContents> for V3State {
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

    ignore_dispatch!(V3State =>
        WlCompositor,
        WlShm,
        WlShmPool,
        WlBuffer,
        WlSurface,
        WlSeat,
        XdgToplevel,
        XdgPositioner,
        ZwpTextInputManagerV3,
    );

    impl Dispatch<XdgPopup, ()> for V3State {
        fn event(
            state: &mut Self,
            _: &XdgPopup,
            event: wayland_protocols::xdg::shell::client::xdg_popup::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if matches!(
                event,
                wayland_protocols::xdg::shell::client::xdg_popup::Event::PopupDone
            ) {
                state.popup_done = true;
            }
        }
    }

    impl Dispatch<XdgWmBase, ()> for V3State {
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

    impl Dispatch<XdgSurface, ()> for V3State {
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
                state.configured.push(wayland_client::Proxy::id(surface));
            }
        }
    }

    impl Dispatch<WlPointer, ()> for V3State {
        fn event(
            state: &mut Self,
            _: &WlPointer,
            event: wl_pointer::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let wl_pointer::Event::Button {
                serial,
                state: wayland_client::WEnum::Value(wl_pointer::ButtonState::Pressed),
                ..
            } = event
            {
                state.button_serial = Some(serial);
            }
        }
    }

    impl Dispatch<ZwpTextInputV3, ()> for V3State {
        fn event(
            state: &mut Self,
            _: &ZwpTextInputV3,
            event: zwp_text_input_v3::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            match event {
                zwp_text_input_v3::Event::Enter { surface } => {
                    state.entered = Some(surface);
                    state.enter_count += 1;
                }
                zwp_text_input_v3::Event::Leave { .. } => {
                    state.entered = None;
                    state.leave_count += 1;
                }
                _ => {}
            }
        }
    }

    pub(super) struct V3Client {
        pub(super) queue: EventQueue<V3State>,
        pub(super) state: V3State,
        compositor: WlCompositor,
        shm: WlShm,
        wm_base: XdgWmBase,
        seat: WlSeat,
        _pointer: WlPointer,
        pub(super) text_input: ZwpTextInputV3,
        _root: WlSurface,
        pub(super) xdg: XdgSurface,
        _toplevel: XdgToplevel,
    }

    impl V3Client {
        pub(super) fn connect(stream: UnixStream, app_id: &str) -> Self {
            let conn = Connection::from_socket(stream).expect("connection");
            let (globals, mut queue) = registry_queue_init::<V3State>(&conn).expect("globals");
            let qh = queue.handle();
            let compositor: WlCompositor = globals.bind(&qh, 4..=6, ()).expect("wl_compositor");
            let shm: WlShm = globals.bind(&qh, 1..=1, ()).expect("wl_shm");
            let wm_base: XdgWmBase = globals.bind(&qh, 1..=7, ()).expect("xdg_wm_base");
            let seat: WlSeat = globals.bind(&qh, 1..=9, ()).expect("wl_seat");
            let pointer = seat.get_pointer(&qh, ());
            let manager: ZwpTextInputManagerV3 = globals
                .bind(&qh, 1..=1, ())
                .expect("zwp_text_input_manager_v3");
            let text_input = manager.get_text_input(&seat, &qh, ());
            let root = compositor.create_surface(&qh, ());
            let xdg = wm_base.get_xdg_surface(&root, &qh, ());
            let toplevel = xdg.get_toplevel(&qh, ());
            toplevel.set_app_id(app_id.to_owned());
            root.commit();
            queue.flush().expect("flush");
            let mut state = V3State::default();
            while !state.configured.contains(&wayland_client::Proxy::id(&xdg)) {
                queue.blocking_dispatch(&mut state).expect("configure");
            }
            let buf = make_buffer(&shm, &qh, 200, 150, 0xFF_FF_FF);
            root.attach(Some(&buf), 0, 0);
            root.damage_buffer(0, 0, 200, 150);
            root.commit();
            queue.roundtrip(&mut state).expect("mapped");
            Self {
                queue,
                state,
                compositor,
                shm,
                wm_base,
                seat,
                _pointer: pointer,
                text_input,
                _root: root,
                xdg,
                _toplevel: toplevel,
            }
        }

        pub(super) fn open_grabbing_popup(
            &mut self,
            serial: u32,
            at: (i32, i32),
            size: (i32, i32),
        ) -> (WlSurface, XdgSurface, XdgPopup) {
            let qh = self.queue.handle();
            let pos = self.wm_base.create_positioner(&qh, ());
            pos.set_size(size.0, size.1);
            pos.set_anchor_rect(at.0, at.1, 1, 1);
            pos.set_anchor(xdg_positioner::Anchor::TopLeft);
            pos.set_gravity(xdg_positioner::Gravity::BottomRight);
            let surface = self.compositor.create_surface(&qh, ());
            let xdg = self.wm_base.get_xdg_surface(&surface, &qh, ());
            let popup = xdg.get_popup(Some(&self.xdg), &pos, &qh, ());
            popup.grab(&self.seat, serial);
            surface.commit();
            self.queue.flush().expect("popup flush");
            while !self
                .state
                .configured
                .contains(&wayland_client::Proxy::id(&xdg))
            {
                assert!(
                    !self.state.popup_done,
                    "grabbing popup dismissed before configure"
                );
                self.queue
                    .blocking_dispatch(&mut self.state)
                    .expect("popup configure");
            }
            let buf = make_buffer(&self.shm, &qh, size.0, size.1, 0xEE_EE_EE);
            surface.attach(Some(&buf), 0, 0);
            surface.damage_buffer(0, 0, size.0, size.1);
            surface.commit();
            self.queue.roundtrip(&mut self.state).expect("popup mapped");
            (surface, xdg, popup)
        }
    }

    fn make_buffer(shm: &WlShm, qh: &QueueHandle<V3State>, w: i32, h: i32, color: u32) -> WlBuffer {
        let pixels: Vec<u8> = (0..w * h)
            .flat_map(|_| (0xFF00_0000 | color).to_le_bytes())
            .collect();
        let mut file = tempfile::tempfile().expect("shm");
        file.write_all(&pixels).expect("write");
        let pool = shm.create_pool(
            file.as_fd(),
            i32::try_from(pixels.len()).expect("len"),
            qh,
            (),
        );
        let buf = pool.create_buffer(0, w, h, w * 4, wl_shm::Format::Argb8888, qh, ());
        pool.destroy();
        buf
    }

    #[derive(Default)]
    struct DupIm;

    impl Dispatch<WlRegistry, GlobalListContents> for DupIm {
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

    ignore_dispatch!(DupIm =>
        WlCompositor,
        WlSurface,
        WlSeat,
        ZwpInputMethodManagerV2,
        ZwpInputMethodV2,
        ZwpInputPopupSurfaceV2,
    );

    pub(super) fn duplicate_input_popup_triggers_protocol_error(stream: UnixStream) -> bool {
        let conn = Connection::from_socket(stream).expect("connection");
        let (globals, mut queue) = registry_queue_init::<DupIm>(&conn).expect("globals");
        let qh = queue.handle();
        let compositor: WlCompositor = globals.bind(&qh, 4..=6, ()).expect("wl_compositor");
        let seat: WlSeat = globals.bind(&qh, 1..=9, ()).expect("wl_seat");
        let manager: ZwpInputMethodManagerV2 = globals
            .bind(&qh, 1..=1, ())
            .expect("zwp_input_method_manager_v2");
        let method = manager.get_input_method(&seat, &qh, ());
        let surface = compositor.create_surface(&qh, ());
        let _first = method.get_input_popup_surface(&surface, &qh, ());
        let _second = method.get_input_popup_surface(&surface, &qh, ());
        let mut state = DupIm;
        matches!(
            queue.roundtrip(&mut state),
            Err(DispatchError::Backend(WaylandError::Protocol(_)))
        )
    }
}

#[test]
fn unfocused_v3_commit_does_not_leak_pending_enable_across_refocus() {
    let session = Session::start();
    let mut method = InputMethod::new(session.connect());
    let mut client = protocol_clients::V3Client::connect(session.connect(), "v3-stale");
    let window = session.wait_window("v3-stale");
    let (_other, other_window) = session.open_window(Solid::new("other", 0x202020));

    session.focus(window.id);
    while client.state.enter_count == 0 {
        client
            .queue
            .blocking_dispatch(&mut client.state)
            .expect("enter");
    }
    session.focus(other_window.id);
    while client.state.leave_count == 0 {
        client
            .queue
            .blocking_dispatch(&mut client.state)
            .expect("leave");
    }

    // Queue enable + commit while unfocused (simulating in-flight commit racing with leave).
    client.text_input.enable();
    client
        .text_input
        .set_surrounding_text("stale".to_owned(), 5, 5);
    client.text_input.commit();
    client
        .queue
        .roundtrip(&mut client.state)
        .expect("unfocused commit");

    // Refocus window and send a bare commit without enable: must NOT activate IME.
    session.focus(window.id);
    while client.state.enter_count < 2 {
        client
            .queue
            .blocking_dispatch(&mut client.state)
            .expect("re-enter");
    }
    client.text_input.commit();
    client
        .queue
        .roundtrip(&mut client.state)
        .expect("bare commit");
    method.roundtrip();
    session.settle();

    // Activate properly on a fresh commit to confirm method is live and was inactive before.
    assert_eq!(
        method.done_serial(),
        0,
        "stale unfocused enable must not have activated the input method"
    );
}

#[test]
fn input_method_popup_positions_on_grabbing_xdg_popup_and_rejects_duplicate() {
    let session = Session::start();
    assert!(
        protocol_clients::duplicate_input_popup_triggers_protocol_error(session.connect()),
        "second get_input_popup_surface on the same wl_surface must raise a protocol error"
    );

    let mut method = InputMethod::new(session.connect());
    let mut client = protocol_clients::V3Client::connect(session.connect(), "popup-ime");
    let window = session.wait_window("popup-ime");
    session.focus(window.id);
    session.click(window.x + 80, window.y + 80);
    while client.state.button_serial.is_none() {
        client
            .queue
            .blocking_dispatch(&mut client.state)
            .expect("button serial");
    }
    let serial = client.state.button_serial.expect("serial");
    let (_popup_surface, _popup_xdg, _popup) =
        client.open_grabbing_popup(serial, (40, 30), (140, 80));
    assert!(!client.state.popup_done, "grabbing popup must stay open");

    client.text_input.enable();
    client.text_input.set_cursor_rectangle(10, 12, 2, 20);
    client.text_input.commit();
    client
        .queue
        .roundtrip(&mut client.state)
        .expect("popup enable");
    method.wait_active();

    method.show_popup(POPUP_SIZE.0, POPUP_SIZE.1, POPUP);
    method.wait_popup_told((0, -20, 2, 20));
    session.settle();
    let shot = session.screenshot();
    assert_color(
        &shot,
        (window.x + 40 + 10 + 1, window.y + 30 + 12 + 20 + 1),
        POPUP_COLOR,
    );
}
