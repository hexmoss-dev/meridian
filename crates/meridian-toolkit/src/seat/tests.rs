use super::*;

#[test]
fn events_stamped_in_one_millisecond_are_timed_apart_by_their_nanoseconds() {
    let now = clock_gettime(ClockId::Monotonic);
    let now = Duration::new(
        now.tv_sec.cast_unsigned(),
        now.tv_nsec.cast_unsigned() as u32,
    );
    let first = now.saturating_sub(Duration::from_millis(5));
    let millis = first.as_millis() as u32;
    let apart =
        happened(millis, Some(first + Duration::from_micros(300))) - happened(millis, Some(first));
    assert!(
        apart.abs_diff(Duration::from_micros(300)) < Duration::from_micros(100),
        "{apart:?} apart"
    );
}

#[test]
fn compose_locale_skips_empty_env_vars() {
    use std::ffi::OsString;
    assert_eq!(
        compose_locale_from(
            Some(OsString::from("")),
            Some(OsString::from("")),
            Some(OsString::from("en_US.UTF-8")),
        ),
        OsString::from("en_US.UTF-8")
    );
    assert_eq!(
        compose_locale_from(Some(OsString::from("")), None, None),
        OsString::from("C")
    );
}

#[test]
fn latin_keysym_finds_latin_layout_when_group0_is_non_latin() {
    let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    let Some(keymap) = xkb::Keymap::new_from_names(
        &context,
        "",
        "",
        "ru,us",
        "",
        None,
        xkb::KEYMAP_COMPILE_NO_FLAGS,
    ) else {
        return;
    };
    // Evdev KEY_C (46) + 8 = 54 -> Cyrillic_es in group 0, 'c' in group 1.
    let code = xkb::Keycode::new(46 + 8);
    assert_eq!(latin_keysym_of(&keymap, code), Some(xkb::Keysym::c));
}

fn write_wl_global(
    stream: &mut std::os::unix::net::UnixStream,
    registry: u32,
    name: u32,
    interface: &str,
    version: u32,
) -> std::io::Result<()> {
    use std::io::Write;

    let str_len = interface.len() + 1;
    let padded = (str_len + 3) & !3;
    let size = u32::try_from(8 + 4 + 4 + padded + 4).expect("global size");
    let mut msg = Vec::with_capacity(size as usize);
    msg.extend_from_slice(&registry.to_ne_bytes());
    msg.extend_from_slice(&(size << 16).to_ne_bytes());
    msg.extend_from_slice(&name.to_ne_bytes());
    msg.extend_from_slice(&u32::try_from(str_len).expect("str len").to_ne_bytes());
    msg.extend_from_slice(interface.as_bytes());
    msg.resize(msg.len() + (padded - interface.len()), 0);
    msg.extend_from_slice(&version.to_ne_bytes());
    stream.write_all(&msg)
}

fn run_seat_stub_server(mut stream: std::os::unix::net::UnixStream) {
    use std::io::{Read, Write};

    let mut header = [0_u8; 8];
    let mut payload = Vec::new();
    while stream.read_exact(&mut header).is_ok() {
        let object = u32::from_ne_bytes([header[0], header[1], header[2], header[3]]);
        let word = u32::from_ne_bytes([header[4], header[5], header[6], header[7]]);
        let size = (word >> 16) as usize;
        let opcode = word & 0xFFFF;
        if size < 8 {
            break;
        }
        payload.resize(size - 8, 0);
        if stream.read_exact(&mut payload).is_err() {
            break;
        }
        if object == 1 && opcode == 1 && payload.len() >= 4 {
            let reg = u32::from_ne_bytes([payload[0], payload[1], payload[2], payload[3]]);
            let _ = write_wl_global(&mut stream, reg, 1, "wl_compositor", 4);
            let _ = write_wl_global(&mut stream, reg, 2, "wl_seat", 5);
            let _ = write_wl_global(&mut stream, reg, 3, "wl_seat", 5);
            let _ = write_wl_global(&mut stream, reg, 4, "wl_data_device_manager", 3);
        } else if object == 1 && opcode == 0 && payload.len() >= 4 {
            let cb = u32::from_ne_bytes([payload[0], payload[1], payload[2], payload[3]]);
            let mut reply = Vec::with_capacity(24);
            reply.extend_from_slice(&cb.to_ne_bytes());
            reply.extend_from_slice(&(12_u32 << 16).to_ne_bytes());
            reply.extend_from_slice(&0_u32.to_ne_bytes());
            reply.extend_from_slice(&1_u32.to_ne_bytes());
            reply.extend_from_slice(&((12_u32 << 16) | 1).to_ne_bytes());
            reply.extend_from_slice(&cb.to_ne_bytes());
            let _ = stream.write_all(&reply);
        }
    }
}

struct JoinOnDrop(Option<std::thread::JoinHandle<()>>);

impl Drop for JoinOnDrop {
    fn drop(&mut self) {
        if let Some(handle) = self.0.take() {
            let _ = handle.join();
        }
    }
}

struct SeatHarness {
    heard: Heard,
    surface: WlSurface,
    told: Shared,
    globals: wayland_client::globals::GlobalList,
    queue: wayland_client::EventQueue<Heard>,
    connection: Connection,
    _server: JoinOnDrop,
}

impl SeatHarness {
    fn new() -> Self {
        use std::sync::Arc;
        use wayland_client::{
            globals::registry_queue_init,
            protocol::{wl_compositor::WlCompositor, wl_data_device_manager::WlDataDeviceManager},
        };

        let (client, server_sock) = std::os::unix::net::UnixStream::pair().expect("socket pair");
        let server = std::thread::spawn(move || run_seat_stub_server(server_sock));
        let connection = Connection::from_socket(client).expect("wayland connection");
        let (globals, queue) = registry_queue_init::<Heard>(&connection).expect("registry init");
        let handle = queue.handle();
        let compositor: WlCompositor = globals
            .bind(&handle, 4..=4, ())
            .expect("wl_compositor global");
        let told = Shared::default();
        let surface = compositor.create_surface(&handle, Arc::clone(&told));
        let mut heard = Heard::default();
        heard.clipboard.manager = globals
            .bind::<WlDataDeviceManager, _, _>(&handle, 3..=3, ())
            .ok();
        Self {
            heard,
            surface,
            told,
            globals,
            queue,
            connection,
            _server: JoinOnDrop(Some(server)),
        }
    }

    fn add_seat(&mut self, name: u32) -> WlSeat {
        use wayland_client::{
            globals::GlobalListContents,
            protocol::wl_registry::{self, WlRegistry},
        };

        let handle = self.queue.handle();
        <Heard as Dispatch<WlRegistry, GlobalListContents>>::event(
            &mut self.heard,
            self.globals.registry(),
            wl_registry::Event::Global {
                name,
                interface: WlSeat::interface().name.to_owned(),
                version: 5,
            },
            self.globals.contents(),
            &self.connection,
            &handle,
        );
        self.heard.seats.last().expect("bound seat").clone()
    }

    fn remove_global(&mut self, name: u32) {
        use wayland_client::{
            globals::GlobalListContents,
            protocol::wl_registry::{self, WlRegistry},
        };

        let handle = self.queue.handle();
        <Heard as Dispatch<WlRegistry, GlobalListContents>>::event(
            &mut self.heard,
            self.globals.registry(),
            wl_registry::Event::GlobalRemove { name },
            self.globals.contents(),
            &self.connection,
            &handle,
        );
    }

    fn dispatch_capabilities(&mut self, seat: &WlSeat, capabilities: Capability) {
        let handle = self.queue.handle();
        let devices = seat.data::<Mutex<Devices>>().expect("seat devices");
        <Heard as Dispatch<WlSeat, Mutex<Devices>>>::event(
            &mut self.heard,
            seat,
            wl_seat::Event::Capabilities {
                capabilities: WEnum::Value(capabilities),
            },
            devices,
            &self.connection,
            &handle,
        );
    }

    fn activate_seat_inputs(&mut self, seat: &WlSeat) -> (WlPointer, WlTouch, WlKeyboard) {
        let handle = self.queue.handle();
        let (pointer, touch, keyboard) = {
            let guard = seat
                .data::<Mutex<Devices>>()
                .expect("seat devices")
                .lock()
                .expect("devices");
            (
                guard.pointer.clone().expect("pointer"),
                guard.touch.clone().expect("touch"),
                guard.keyboard.clone().expect("keyboard"),
            )
        };
        <Heard as Dispatch<WlPointer, Mutex<Pointing>>>::event(
            &mut self.heard,
            &pointer,
            wl_pointer::Event::Enter {
                serial: 1,
                surface: self.surface.clone(),
                surface_x: 10.0,
                surface_y: 10.0,
            },
            pointer.data::<Mutex<Pointing>>().expect("pointing"),
            &self.connection,
            &handle,
        );
        <Heard as Dispatch<WlTouch, Mutex<Touching>>>::event(
            &mut self.heard,
            &touch,
            wl_touch::Event::Down {
                serial: 2,
                time: 10,
                surface: self.surface.clone(),
                id: 7,
                x: 20.0,
                y: 20.0,
            },
            touch.data::<Mutex<Touching>>().expect("touching"),
            &self.connection,
            &handle,
        );
        <Heard as Dispatch<WlKeyboard, ()>>::event(
            &mut self.heard,
            &keyboard,
            wl_keyboard::Event::Enter {
                serial: 3,
                surface: self.surface.clone(),
                keys: Vec::new(),
            },
            &(),
            &self.connection,
            &handle,
        );
        self.heard.keys.repeating = Some(Repeating {
            surface: self.surface.clone(),
            keystroke: Keystroke {
                keysym: xkb::Keysym::a,
                plain: xkb::Keysym::a,
                text: "a".to_owned(),
                modifiers: Modifiers::default(),
                pressed: true,
                repeat: true,
                keycode: 30,
                latin_keysym: Some(xkb::Keysym::a),
            },
            code: xkb::Keycode::new(38),
            delay: Duration::from_millis(400),
            every: Duration::from_millis(40),
        });
        let _ = self.inputs();
        (pointer, touch, keyboard)
    }

    fn inputs(&self) -> Vec<Input> {
        self.told
            .lock()
            .expect("surface told")
            .input
            .drain(..)
            .map(|(input, _)| input)
            .collect()
    }
}

#[test]
fn seat_capability_loss_stops_repeat_and_emits_leave_cancel_unfocus() {
    let mut harness = SeatHarness::new();
    let seat = harness.add_seat(2);
    harness.dispatch_capabilities(
        &seat,
        Capability::Pointer | Capability::Touch | Capability::Keyboard,
    );
    let (pointer, touch, keyboard) = harness.activate_seat_inputs(&seat);

    harness.dispatch_capabilities(&seat, Capability::empty());

    let emitted = harness.inputs();
    assert!(
        emitted.iter().any(|input| matches!(input, Input::Left)),
        "losing pointer capability must emit Input::Left: {emitted:?}"
    );
    assert!(
        emitted
            .iter()
            .any(|input| matches!(input, Input::Cancelled)),
        "losing touch capability must emit Input::Cancelled: {emitted:?}"
    );
    assert!(
        emitted
            .iter()
            .any(|input| matches!(input, Input::Focused(false))),
        "losing keyboard capability must emit Input::Focused(false): {emitted:?}"
    );
    assert!(harness.heard.keys.focus.is_none());
    assert!(harness.heard.keys.repeating.is_none() && harness.heard.keys.rearm);
    assert!(!pointer.is_alive());
    assert!(!touch.is_alive());
    assert!(!keyboard.is_alive());
}

#[test]
fn seat_global_remove_cleans_up_seat_touchscreen_and_data_devices() {
    let mut harness = SeatHarness::new();
    let seat_one = harness.add_seat(2);
    let dev_one = harness
        .heard
        .clipboard
        .device
        .clone()
        .expect("seat 1 data device");
    harness.dispatch_capabilities(&seat_one, Capability::Touch);
    assert_eq!(harness.heard.touchscreens.len(), 1);

    let _seat_two = harness.add_seat(3);
    assert_eq!(harness.heard.seats.len(), 2);
    assert!(dev_one.is_alive());

    harness.remove_global(2);

    assert_eq!(
        harness.heard.seats.len(),
        1,
        "GlobalRemove must remove the gone seat"
    );
    assert!(
        !seat_one.is_alive(),
        "GlobalRemove must release the gone seat"
    );
    assert!(
        harness.heard.touchscreens.is_empty(),
        "GlobalRemove must clear touchscreens for the gone seat"
    );
    assert!(
        !dev_one.is_alive(),
        "seat 1 data device must be released when its seat is removed"
    );
    let dev_two = harness
        .heard
        .clipboard
        .device
        .clone()
        .expect("seat 2 data device must remain active");
    assert!(dev_two.is_alive());
}

#[test]
fn elapsed_millis_handles_wraparound_and_clamps_future_timestamps() {
    assert_eq!(elapsed_millis(1_000, 995), Some(5));
    assert_eq!(elapsed_millis(5, u32::MAX - 4), Some(10));
    assert_eq!(elapsed_millis(1_000, 1_001), None);
    assert_eq!(elapsed_millis(0, 1), None);
    assert_eq!(elapsed_millis(u32::MAX, 0), None);
}

fn send_pointer(
    harness: &mut SeatHarness,
    pointer: &WlPointer,
    event: wayland_client::protocol::wl_pointer::Event,
) {
    let handle = harness.queue.handle();
    let pointing = pointer.data::<Mutex<Pointing>>().expect("pointing");
    <Heard as Dispatch<WlPointer, Mutex<Pointing>>>::event(
        &mut harness.heard,
        pointer,
        event,
        pointing,
        &harness.connection,
        &handle,
    );
}

fn load_us_keymap(harness: &mut SeatHarness, keyboard: &WlKeyboard) -> u32 {
    let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    let keymap = xkb::Keymap::new_from_names(
        &context,
        "",
        "",
        "us",
        "",
        None,
        xkb::KEYMAP_COMPILE_NO_FLAGS,
    )
    .expect("us keymap");
    let shift_index = keymap.mod_get_index(xkb::MOD_NAME_SHIFT);
    let keymap_bytes = format!("{}\0", keymap.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1));
    let mut keymap_file = tempfile::tempfile().expect("keymap file");
    std::io::Write::write_all(&mut keymap_file, keymap_bytes.as_bytes()).expect("write keymap");
    let handle = harness.queue.handle();
    for event in [
        wl_keyboard::Event::Keymap {
            format: WEnum::Value(wl_keyboard::KeymapFormat::XkbV1),
            fd: keymap_file.into(),
            size: u32::try_from(keymap_bytes.len()).expect("keymap size"),
        },
        wl_keyboard::Event::RepeatInfo {
            rate: 25,
            delay: 300,
        },
    ] {
        <Heard as Dispatch<WlKeyboard, ()>>::event(
            &mut harness.heard,
            keyboard,
            event,
            &(),
            &harness.connection,
            &handle,
        );
    }
    shift_index
}

#[test]
fn pointer_leave_clears_closing_buttons_and_unframed_scroll() {
    use wayland_client::protocol::wl_pointer::{self, Axis, ButtonState};

    let mut harness = SeatHarness::new();
    let seat = harness.add_seat(2);
    harness.dispatch_capabilities(&seat, Capability::Pointer);
    let handle = harness.queue.handle();
    let pointer = seat
        .data::<Mutex<Devices>>()
        .expect("devices")
        .lock()
        .expect("lock")
        .pointer
        .clone()
        .expect("pointer");
    let compositor: wayland_client::protocol::wl_compositor::WlCompositor = harness
        .globals
        .bind(&handle, 4..=6, ())
        .expect("wl_compositor");
    let menu = compositor.create_surface(
        &handle,
        std::sync::Arc::new(Mutex::new(surface::Told::default())),
    );
    harness.heard.menus.push(menu);

    let surface = harness.surface.clone();
    for event in [
        wl_pointer::Event::Enter {
            serial: 1,
            surface: surface.clone(),
            surface_x: 10.0,
            surface_y: 10.0,
        },
        wl_pointer::Event::Button {
            serial: 2,
            time: 10,
            button: 0x110,
            state: WEnum::Value(ButtonState::Pressed),
        },
        wl_pointer::Event::Axis {
            time: 11,
            axis: WEnum::Value(Axis::VerticalScroll),
            value: 24.0,
        },
        wl_pointer::Event::AxisStop {
            time: 12,
            axis: WEnum::Value(Axis::VerticalScroll),
        },
        wl_pointer::Event::Leave {
            serial: 3,
            surface: surface.clone(),
        },
    ] {
        send_pointer(&mut harness, &pointer, event);
    }
    let _ = harness.inputs();

    for event in [
        wl_pointer::Event::Enter {
            serial: 4,
            surface,
            surface_x: 20.0,
            surface_y: 20.0,
        },
        wl_pointer::Event::Frame,
        wl_pointer::Event::Button {
            serial: 5,
            time: 20,
            button: 0x110,
            state: WEnum::Value(ButtonState::Pressed),
        },
        wl_pointer::Event::Button {
            serial: 6,
            time: 25,
            button: 0x110,
            state: WEnum::Value(ButtonState::Released),
        },
    ] {
        send_pointer(&mut harness, &pointer, event);
    }

    let events = harness.inputs();
    assert!(
        !events
            .iter()
            .any(|input| matches!(input, Input::Scroll { .. } | Input::ScrollEnded)),
        "unframed scroll leaked across pointer leave: {events:?}"
    );
    assert!(
        events
            .iter()
            .any(|input| matches!(input, Input::Down { .. }))
    );
    assert!(
        events.iter().any(|input| matches!(input, Input::Up { .. })),
        "Input::Up swallowed by stale closing button after leave: {events:?}"
    );
}

#[test]
fn repeat_keystroke_reflects_modifier_changes_mid_repeat() {
    let mut harness = SeatHarness::new();
    let seat = harness.add_seat(2);
    harness.dispatch_capabilities(&seat, Capability::Keyboard);
    let handle = harness.queue.handle();
    let keyboard = seat
        .data::<Mutex<Devices>>()
        .expect("devices")
        .lock()
        .expect("lock")
        .keyboard
        .clone()
        .expect("keyboard");
    let shift_index = load_us_keymap(&mut harness, &keyboard);

    for event in [
        wl_keyboard::Event::Enter {
            serial: 1,
            surface: harness.surface.clone(),
            keys: Vec::new(),
        },
        wl_keyboard::Event::Key {
            serial: 2,
            time: 10,
            key: 106,
            state: WEnum::Value(wl_keyboard::KeyState::Pressed),
        },
    ] {
        <Heard as Dispatch<WlKeyboard, ()>>::event(
            &mut harness.heard,
            &keyboard,
            event,
            &(),
            &harness.connection,
            &handle,
        );
    }
    let repeating = harness
        .heard
        .keys
        .repeating
        .clone()
        .expect("repeating right arrow");
    assert!(!repeating.keystroke.modifiers.shift);
    let _ = harness.inputs();

    <Heard as Dispatch<WlKeyboard, ()>>::event(
        &mut harness.heard,
        &keyboard,
        wl_keyboard::Event::Modifiers {
            serial: 3,
            mods_depressed: 1_u32 << shift_index,
            mods_latched: 0,
            mods_locked: 0,
            group: 0,
        },
        &(),
        &harness.connection,
        &handle,
    );
    let _ = harness.inputs();

    super::repeat(&mut harness.heard, &repeating);
    let stroke = harness
        .inputs()
        .into_iter()
        .find_map(|input| match input {
            Input::Key(stroke) => Some(stroke),
            _ => None,
        })
        .expect("repeat keystroke");
    assert!(stroke.repeat);
    assert!(
        stroke.modifiers.shift,
        "repeat keystroke kept stale modifiers after Shift changed: {stroke:?}"
    );
}

#[test]
fn seat_pointer_capability_tracks_hotplug_and_release() {
    let mut harness = SeatHarness::new();
    let seat = harness.add_seat(2);
    assert!(harness.heard.pointers.is_empty());

    harness.heard.changed = false;
    harness.dispatch_capabilities(&seat, Capability::Touch);
    assert!(harness.heard.pointers.is_empty());
    assert!(!harness.heard.changed);

    harness.dispatch_capabilities(&seat, Capability::Touch | Capability::Pointer);
    assert!(harness.heard.pointers.contains(&seat.id()));
    assert!(harness.heard.changed);

    harness.heard.changed = false;
    harness.dispatch_capabilities(&seat, Capability::Touch);
    assert!(harness.heard.pointers.is_empty());
    assert!(harness.heard.changed);

    harness.dispatch_capabilities(&seat, Capability::Pointer);
    harness.heard.changed = false;
    harness.remove_global(2);
    assert!(harness.heard.pointers.is_empty());
    assert!(harness.heard.changed);
}

#[derive(Debug, Default)]
struct CursorWireLog {
    surfaces_created: Vec<u32>,
    surfaces_destroyed: Vec<u32>,
    buffers_created: Vec<(u32, i32, i32, u32)>,
    buffers_destroyed: Vec<u32>,
    buffer_scales: Vec<(u32, i32)>,
    commits: Vec<u32>,
    set_cursors: Vec<(u32, u32, i32, i32)>,
    set_shapes: Vec<(u32, u32)>,
    auto_release_buffers: bool,
    held_buffers: Vec<u32>,
}

fn send_buffer_release(stream: &mut std::os::unix::net::UnixStream, buffer_id: u32) {
    use std::io::Write;
    let mut msg = Vec::with_capacity(8);
    msg.extend_from_slice(&buffer_id.to_ne_bytes());
    msg.extend_from_slice(&(8_u32 << 16).to_ne_bytes());
    let _ = stream.write_all(&msg);
}

struct CursorWireState {
    reg_id: Option<u32>,
    comp_id: Option<u32>,
    shm_id: Option<u32>,
    seat_id: Option<u32>,
    shape_mgr_id: Option<u32>,
    pointer_id: Option<u32>,
    shape_dev_id: Option<u32>,
    pools: Vec<u32>,
    surfaces: Vec<u32>,
    buffers: Vec<u32>,
}

impl CursorWireState {
    fn new() -> Self {
        Self {
            reg_id: None,
            comp_id: None,
            shm_id: None,
            seat_id: None,
            shape_mgr_id: None,
            pointer_id: None,
            shape_dev_id: None,
            pools: Vec::new(),
            surfaces: Vec::new(),
            buffers: Vec::new(),
        }
    }

    fn handle_msg(
        &mut self,
        server: &mut std::os::unix::net::UnixStream,
        log_srv: &Mutex<CursorWireLog>,
        object: u32,
        opcode: u32,
        payload: &[u8],
    ) {
        use std::io::Write;
        let u32_at = |offset: usize| {
            u32::from_ne_bytes(payload[offset..offset + 4].try_into().expect("u32"))
        };
        if object == 1 && opcode == 1 && payload.len() >= 4 {
            let reg = u32_at(0);
            self.reg_id = Some(reg);
            let _ = write_wl_global(server, reg, 1, "wl_compositor", 4);
            let _ = write_wl_global(server, reg, 2, "wl_shm", 1);
            let _ = write_wl_global(server, reg, 3, "wl_seat", 5);
            let _ = write_wl_global(server, reg, 4, "wp_cursor_shape_manager_v1", 1);
        } else if object == 1 && opcode == 0 && payload.len() >= 4 {
            let cb = u32_at(0);
            let mut reply = Vec::with_capacity(24);
            reply.extend_from_slice(&cb.to_ne_bytes());
            reply.extend_from_slice(&(12_u32 << 16).to_ne_bytes());
            reply.extend_from_slice(&0_u32.to_ne_bytes());
            reply.extend_from_slice(&1_u32.to_ne_bytes());
            reply.extend_from_slice(&((12_u32 << 16) | 1).to_ne_bytes());
            reply.extend_from_slice(&cb.to_ne_bytes());
            let _ = server.write_all(&reply);
        } else if Some(object) == self.reg_id && opcode == 0 && payload.len() >= 8 {
            let new_id = u32_at(payload.len() - 4);
            match u32_at(0) {
                1 => self.comp_id = Some(new_id),
                2 => self.shm_id = Some(new_id),
                3 => self.seat_id = Some(new_id),
                4 => self.shape_mgr_id = Some(new_id),
                _ => {}
            }
        } else {
            self.handle_cursor_object(server, log_srv, object, opcode, payload);
        }
    }

    fn handle_cursor_object(
        &mut self,
        server: &mut std::os::unix::net::UnixStream,
        log_srv: &Mutex<CursorWireLog>,
        object: u32,
        opcode: u32,
        payload: &[u8],
    ) {
        let u32_at = |offset: usize| {
            u32::from_ne_bytes(payload[offset..offset + 4].try_into().expect("u32"))
        };
        let i32_at = |offset: usize| {
            i32::from_ne_bytes(payload[offset..offset + 4].try_into().expect("i32"))
        };
        if Some(object) == self.comp_id && opcode == 0 && payload.len() >= 4 {
            let surf = u32_at(0);
            self.surfaces.push(surf);
            log_srv
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .surfaces_created
                .push(surf);
        } else if Some(object) == self.shm_id && opcode == 0 && payload.len() >= 4 {
            self.pools.push(u32_at(0));
        } else if self.pools.contains(&object) && opcode == 0 && payload.len() >= 24 {
            let buf = u32_at(0);
            self.buffers.push(buf);
            let mut log = log_srv.lock().unwrap_or_else(PoisonError::into_inner);
            log.buffers_created
                .push((buf, i32_at(8), i32_at(12), u32_at(20)));
            if log.auto_release_buffers {
                drop(log);
                send_buffer_release(server, buf);
            } else {
                log.held_buffers.push(buf);
            }
        } else if self.buffers.contains(&object) && opcode == 0 {
            log_srv
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .buffers_destroyed
                .push(object);
        } else if self.surfaces.contains(&object) {
            let mut log = log_srv.lock().unwrap_or_else(PoisonError::into_inner);
            match opcode {
                0 => log.surfaces_destroyed.push(object),
                6 => log.commits.push(object),
                8 if payload.len() >= 4 => log.buffer_scales.push((object, i32_at(0))),
                _ => {}
            }
        } else if Some(object) == self.seat_id && opcode == 0 && payload.len() >= 4 {
            self.pointer_id = Some(u32_at(0));
        } else if Some(object) == self.shape_mgr_id && opcode == 1 && payload.len() >= 4 {
            self.shape_dev_id = Some(u32_at(0));
        } else if Some(object) == self.pointer_id && opcode == 0 && payload.len() >= 16 {
            log_srv
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .set_cursors
                .push((u32_at(0), u32_at(4), i32_at(8), i32_at(12)));
        } else if Some(object) == self.shape_dev_id && opcode == 1 && payload.len() >= 8 {
            log_srv
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .set_shapes
                .push((u32_at(0), u32_at(4)));
        }
    }
}

fn spawn_cursor_wire_server(
    auto_release: bool,
) -> (
    std::os::unix::net::UnixStream,
    std::sync::Arc<Mutex<CursorWireLog>>,
    std::sync::mpsc::Sender<()>,
    std::thread::JoinHandle<()>,
) {
    use std::io::Read;

    let (client, mut server) = std::os::unix::net::UnixStream::pair().expect("socket pair");
    let log = std::sync::Arc::new(Mutex::new(CursorWireLog {
        auto_release_buffers: auto_release,
        ..CursorWireLog::default()
    }));
    let log_srv = std::sync::Arc::clone(&log);
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let thread = std::thread::spawn(move || {
        let mut header = [0_u8; 8];
        let mut payload = Vec::new();
        let mut wire = CursorWireState::new();
        while server.read_exact(&mut header).is_ok() {
            let object = u32::from_ne_bytes([header[0], header[1], header[2], header[3]]);
            let word = u32::from_ne_bytes([header[4], header[5], header[6], header[7]]);
            let size = (word >> 16) as usize;
            let opcode = word & 0xFFFF;
            if size < 8 {
                break;
            }
            payload.resize(size - 8, 0);
            if server.read_exact(&mut payload).is_err() {
                break;
            }
            if release_rx.try_recv().is_ok() {
                let pending: Vec<u32> = std::mem::take(
                    &mut log_srv
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .held_buffers,
                );
                for buf in pending {
                    send_buffer_release(&mut server, buf);
                }
            }
            wire.handle_msg(&mut server, &log_srv, object, opcode, &payload);
        }
    });
    (client, log, release_tx, thread)
}

struct CursorTestHarness {
    heard: Heard,
    compositor: wayland_client::protocol::wl_compositor::WlCompositor,
    shm: wayland_client::protocol::wl_shm::WlShm,
    seat: WlSeat,
    told: Shared,
    _app_surface: WlSurface,
    _globals: wayland_client::globals::GlobalList,
    queue: wayland_client::EventQueue<Heard>,
    _connection: Connection,
    log: std::sync::Arc<Mutex<CursorWireLog>>,
    release_tx: std::sync::mpsc::Sender<()>,
    _server: JoinOnDrop,
}

impl CursorTestHarness {
    fn new() -> Self {
        use std::sync::Arc;
        use wayland_client::{
            globals::registry_queue_init,
            protocol::{wl_compositor::WlCompositor, wl_shm::WlShm},
        };
        use wayland_protocols::wp::cursor_shape::v1::client::wp_cursor_shape_manager_v1::WpCursorShapeManagerV1;

        let (client, log, release_tx, server) = spawn_cursor_wire_server(false);
        let connection = Connection::from_socket(client).expect("connection");
        let (globals, queue) = registry_queue_init::<Heard>(&connection).expect("registry");
        let handle = queue.handle();
        let compositor: WlCompositor = globals.bind(&handle, 4..=4, ()).expect("compositor");
        let shm: WlShm = globals.bind(&handle, 1..=1, ()).expect("shm");
        let mut heard = Heard::default();
        heard.cursor_shapes = globals
            .bind::<WpCursorShapeManagerV1, _, _>(&handle, 1..=1, ())
            .ok();
        let seat: WlSeat = globals
            .bind(&handle, 5..=5, Mutex::new(Devices::for_global(3)))
            .expect("seat");
        heard.seats.push(seat.clone());
        let told = Shared::default();
        let app_surface = compositor.create_surface(&handle, Arc::clone(&told));
        <Heard as Dispatch<WlSeat, Mutex<Devices>>>::event(
            &mut heard,
            &seat,
            wl_seat::Event::Capabilities {
                capabilities: WEnum::Value(Capability::Pointer),
            },
            seat.data::<Mutex<Devices>>().expect("devices"),
            &connection,
            &handle,
        );
        let pointer = seat
            .data::<Mutex<Devices>>()
            .expect("devices")
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pointer
            .clone()
            .expect("pointer");
        let pointing = pointer.data::<Mutex<Pointing>>().expect("pointing");
        <Heard as Dispatch<WlPointer, Mutex<Pointing>>>::event(
            &mut heard,
            &pointer,
            wl_pointer::Event::Enter {
                serial: 42,
                surface: app_surface.clone(),
                surface_x: 10.0,
                surface_y: 10.0,
            },
            pointing,
            &connection,
            &handle,
        );
        Self {
            heard,
            compositor,
            shm,
            seat,
            told,
            _app_surface: app_surface,
            _globals: globals,
            queue,
            _connection: connection,
            log,
            release_tx,
            _server: JoinOnDrop(Some(server)),
        }
    }

    fn set_and_show(&mut self, cursor: crate::view::Cursor, with_shm: bool) {
        self.told
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .cursor = Some(cursor);
        let handle = self.queue.handle();
        let shm = with_shm.then_some(&self.shm);
        show_cursor(&self.seat, &self.compositor, shm, &handle);
    }

    fn roundtrip(&mut self) {
        self.queue.roundtrip(&mut self.heard).expect("roundtrip");
    }
}

#[test]
fn show_cursor_presents_bitmap_reuses_released_buffers_handles_scale_and_cleans_up() {
    use crate::view::{Cursor, CursorBitmap};

    let mut harness = CursorTestHarness::new();
    let bmp1 = CursorBitmap::new(16, 16, (4, 6), &[255_u8; 16 * 16 * 4])
        .expect("bmp1")
        .with_scale(2)
        .expect("2x");
    harness.set_and_show(Cursor::Bitmap(bmp1.clone()), true);
    harness.set_and_show(Cursor::Bitmap(bmp1.clone()), true);
    harness.roundtrip();

    let cursor_surface = {
        let snap = harness.log.lock().unwrap_or_else(PoisonError::into_inner);
        assert_eq!(snap.surfaces_created.len(), 2, "app + 1 cursor surface");
        let surf = snap.surfaces_created[1];
        assert_eq!(snap.buffers_created.len(), 1);
        assert_eq!(
            (snap.buffers_created[0].1, snap.buffers_created[0].2),
            (16, 16)
        );
        assert_eq!(snap.buffer_scales, vec![(surf, 2)]);
        assert_eq!(snap.set_cursors, vec![(42, surf, 2, 3)]);
        surf
    };

    // Busy slot 1 -> allocates double-buffered slot 2.
    let bmp2 = CursorBitmap::new(16, 16, (2, 2), &[128_u8; 16 * 16 * 4]).expect("bmp2");
    harness.set_and_show(Cursor::Bitmap(bmp2), true);
    harness.roundtrip();
    assert_eq!(
        harness
            .log
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .buffers_created
            .len(),
        2
    );

    // Release buffers -> 3rd upload reuses slot 1 without allocating a 3rd buffer.
    let _ = harness.release_tx.send(());
    harness.roundtrip();
    let bmp3 = CursorBitmap::new(16, 16, (8, 4), &[64_u8; 16 * 16 * 4]).expect("bmp3");
    harness.set_and_show(Cursor::Bitmap(bmp3), true);
    harness.roundtrip();
    assert_eq!(
        harness
            .log
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .buffers_created
            .len(),
        2,
        "released cursor buffer must be reused without allocating a third"
    );

    // Switch Bitmap -> Pointer (shape) -> Hidden -> Bitmap (reuses surface) + no-shm skip.
    harness.set_and_show(Cursor::Pointer, true);
    harness.set_and_show(Cursor::Hidden, true);
    harness.set_and_show(Cursor::Bitmap(bmp1), true);
    harness.set_and_show(
        Cursor::Bitmap(CursorBitmap::new(4, 4, (0, 0), &[0; 64]).expect("bmp4")),
        false,
    );
    harness.roundtrip();
    {
        let snap = harness.log.lock().unwrap_or_else(PoisonError::into_inner);
        assert_eq!(snap.surfaces_created.len(), 2, "cursor surface is cached");
        assert_eq!(snap.set_shapes.len(), 1);
        assert!(snap.set_cursors.contains(&(42, 0, 0, 0)));
        assert_eq!(
            snap.set_cursors.last().copied(),
            Some((42, cursor_surface, 2, 3))
        );
    }

    // Releasing seat destroys cached wl_buffers and cursor wl_surface.
    release_seat(&mut harness.heard, &harness.seat);
    harness.roundtrip();
    let snap = harness.log.lock().unwrap_or_else(PoisonError::into_inner);
    assert!(snap.surfaces_destroyed.contains(&cursor_surface));
    assert_eq!(snap.buffers_destroyed.len(), 2);
}

#[derive(Debug, Default)]
struct LockWireLog {
    lock_requests: Vec<(u32, u32, u32)>,
    locked_destroyed: Vec<u32>,
    relative_created: Vec<u32>,
    relative_destroyed: Vec<u32>,
}

struct LockWireState {
    reg_id: Option<u32>,
    seat_id: Option<u32>,
    constraints_id: Option<u32>,
    rel_mgr_id: Option<u32>,
    locked_ids: Vec<u32>,
    relative_ids: Vec<u32>,
}

impl LockWireState {
    fn handle(
        &mut self,
        server: &mut std::os::unix::net::UnixStream,
        log: &Mutex<LockWireLog>,
        object: u32,
        opcode: u32,
        payload: &[u8],
    ) {
        use std::io::Write;
        let u32_at = |offset: usize| {
            u32::from_ne_bytes(payload[offset..offset + 4].try_into().expect("u32"))
        };
        if object == 1 && opcode == 1 && payload.len() >= 4 {
            let reg = u32_at(0);
            self.reg_id = Some(reg);
            let _ = write_wl_global(server, reg, 1, "wl_compositor", 4);
            let _ = write_wl_global(server, reg, 2, "wl_seat", 5);
            let _ = write_wl_global(server, reg, 3, "zwp_pointer_constraints_v1", 1);
            let _ = write_wl_global(server, reg, 4, "zwp_relative_pointer_manager_v1", 1);
        } else if object == 1 && opcode == 0 && payload.len() >= 4 {
            let cb = u32_at(0);
            let mut reply = Vec::with_capacity(24);
            reply.extend_from_slice(&cb.to_ne_bytes());
            reply.extend_from_slice(&(12_u32 << 16).to_ne_bytes());
            reply.extend_from_slice(&0_u32.to_ne_bytes());
            reply.extend_from_slice(&1_u32.to_ne_bytes());
            reply.extend_from_slice(&((12_u32 << 16) | 1).to_ne_bytes());
            reply.extend_from_slice(&cb.to_ne_bytes());
            let _ = server.write_all(&reply);
        } else if Some(object) == self.reg_id && opcode == 0 && payload.len() >= 8 {
            let new_id = u32_at(payload.len() - 4);
            match u32_at(0) {
                2 => self.seat_id = Some(new_id),
                3 => self.constraints_id = Some(new_id),
                4 => self.rel_mgr_id = Some(new_id),
                _ => {}
            }
        } else if Some(object) == self.constraints_id && opcode == 1 && payload.len() >= 20 {
            let id = u32_at(0);
            let surface = u32_at(4);
            let lifetime = u32_at(16);
            self.locked_ids.push(id);
            log.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .lock_requests
                .push((id, surface, lifetime));
        } else if Some(object) == self.rel_mgr_id && opcode == 1 && payload.len() >= 8 {
            let id = u32_at(0);
            self.relative_ids.push(id);
            log.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .relative_created
                .push(id);
        } else if self.locked_ids.contains(&object) && opcode == 0 {
            log.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .locked_destroyed
                .push(object);
        } else if self.relative_ids.contains(&object) && opcode == 0 {
            log.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .relative_destroyed
                .push(object);
        }
    }
}

fn spawn_lock_wire_server() -> (
    std::os::unix::net::UnixStream,
    std::sync::Arc<Mutex<LockWireLog>>,
    std::thread::JoinHandle<()>,
) {
    use std::io::Read;

    let (client, mut server) = std::os::unix::net::UnixStream::pair().expect("socket pair");
    let log = std::sync::Arc::new(Mutex::new(LockWireLog::default()));
    let log_srv = std::sync::Arc::clone(&log);
    let thread = std::thread::spawn(move || {
        let mut header = [0_u8; 8];
        let mut payload = Vec::new();
        let mut wire = LockWireState {
            reg_id: None,
            seat_id: None,
            constraints_id: None,
            rel_mgr_id: None,
            locked_ids: Vec::new(),
            relative_ids: Vec::new(),
        };
        while server.read_exact(&mut header).is_ok() {
            let object = u32::from_ne_bytes([header[0], header[1], header[2], header[3]]);
            let word = u32::from_ne_bytes([header[4], header[5], header[6], header[7]]);
            let size = (word >> 16) as usize;
            let opcode = word & 0xFFFF;
            if size < 8 {
                break;
            }
            payload.resize(size - 8, 0);
            if server.read_exact(&mut payload).is_err() {
                break;
            }
            wire.handle(&mut server, &log_srv, object, opcode, &payload);
        }
    });
    (client, log, thread)
}

struct LockTestHarness {
    heard: Heard,
    constraints: wayland_protocols::wp::pointer_constraints::zv1::client::zwp_pointer_constraints_v1::ZwpPointerConstraintsV1,
    rel_mgr: wayland_protocols::wp::relative_pointer::zv1::client::zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1,
    seat: WlSeat,
    pointer: WlPointer,
    told: Shared,
    surface: WlSurface,
    _compositor: wayland_client::protocol::wl_compositor::WlCompositor,
    _globals: wayland_client::globals::GlobalList,
    queue: wayland_client::EventQueue<Heard>,
    connection: Connection,
    log: std::sync::Arc<Mutex<LockWireLog>>,
    _server: JoinOnDrop,
}

impl LockTestHarness {
    fn new() -> Self {
        use std::sync::Arc;
        use wayland_client::{globals::registry_queue_init, protocol::wl_compositor::WlCompositor};

        let (client, log, server) = spawn_lock_wire_server();
        let connection = Connection::from_socket(client).expect("connection");
        let (globals, queue) = registry_queue_init::<Heard>(&connection).expect("registry");
        let handle = queue.handle();
        let compositor: WlCompositor = globals.bind(&handle, 4..=4, ()).expect("compositor");
        let constraints = globals.bind(&handle, 1..=1, ()).expect("constraints");
        let rel_mgr = globals.bind(&handle, 1..=1, ()).expect("rel_mgr");
        let seat: WlSeat = globals
            .bind(&handle, 5..=5, Mutex::new(Devices::for_global(2)))
            .expect("seat");
        let mut heard = Heard::default();
        heard.seats.push(seat.clone());
        let told = Shared::default();
        let surface = compositor.create_surface(&handle, Arc::clone(&told));
        <Heard as Dispatch<WlSeat, Mutex<Devices>>>::event(
            &mut heard,
            &seat,
            wl_seat::Event::Capabilities {
                capabilities: WEnum::Value(Capability::Pointer),
            },
            seat.data::<Mutex<Devices>>().expect("devices"),
            &connection,
            &handle,
        );
        let pointer = seat
            .data::<Mutex<Devices>>()
            .expect("devices")
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pointer
            .clone()
            .expect("pointer");
        Self {
            heard,
            constraints,
            rel_mgr,
            seat,
            pointer,
            told,
            surface,
            _compositor: compositor,
            _globals: globals,
            queue,
            connection,
            log,
            _server: JoinOnDrop(Some(server)),
        }
    }

    fn take_inputs(&self) -> Vec<Input> {
        std::mem::take(
            &mut self
                .told
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .input,
        )
        .into_iter()
        .map(|(input, _)| input)
        .collect()
    }

    fn last_lock_inner(&self) -> std::sync::Arc<Mutex<pointer_lock::LockInner>> {
        self.pointer
            .data::<Mutex<Pointing>>()
            .expect("pointing")
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .locks
            .last()
            .expect("live lock")
            .upgrade()
            .expect("upgraded lock")
    }
}

#[test]
fn pointer_lock_dispatches_events_and_destroys_on_unlocked() {
    use wayland_protocols::wp::{
        pointer_constraints::zv1::client::zwp_locked_pointer_v1::{self, ZwpLockedPointerV1},
        relative_pointer::zv1::client::zwp_relative_pointer_v1::{self, ZwpRelativePointerV1},
    };

    let mut h = LockTestHarness::new();
    let handle = h.queue.handle();
    let lock = PointerLock::request_with(
        &h.constraints,
        Some(&h.rel_mgr),
        &h.surface,
        &h.pointer,
        &handle,
    );
    h.queue.roundtrip(&mut h.heard).expect("roundtrip 1");
    let inner = h.last_lock_inner();
    let dummy_locked = ZwpLockedPointerV1::inert(h.connection.backend().downgrade());
    let dummy_rel = ZwpRelativePointerV1::inert(h.connection.backend().downgrade());

    <Heard as Dispatch<ZwpLockedPointerV1, _>>::event(
        &mut h.heard,
        &dummy_locked,
        zwp_locked_pointer_v1::Event::Locked,
        &inner,
        &h.connection,
        &handle,
    );
    <Heard as Dispatch<ZwpRelativePointerV1, _>>::event(
        &mut h.heard,
        &dummy_rel,
        zwp_relative_pointer_v1::Event::RelativeMotion {
            utime_hi: 1,
            utime_lo: 0x2a,
            dx: 3.5,
            dy: -1.25,
            dx_unaccel: 3.0,
            dy_unaccel: -1.0,
        },
        &inner,
        &h.connection,
        &handle,
    );
    <Heard as Dispatch<ZwpLockedPointerV1, _>>::event(
        &mut h.heard,
        &dummy_locked,
        zwp_locked_pointer_v1::Event::Unlocked,
        &inner,
        &h.connection,
        &handle,
    );
    <Heard as Dispatch<ZwpRelativePointerV1, _>>::event(
        &mut h.heard,
        &dummy_rel,
        zwp_relative_pointer_v1::Event::RelativeMotion {
            utime_hi: 2,
            utime_lo: 0,
            dx: 9.0,
            dy: 9.0,
            dx_unaccel: 9.0,
            dy_unaccel: 9.0,
        },
        &inner,
        &h.connection,
        &handle,
    );
    h.queue.roundtrip(&mut h.heard).expect("roundtrip 2");

    assert!(lock.is_released());
    assert_eq!(
        h.take_inputs(),
        vec![
            Input::PointerLock(true),
            Input::RelativePointer(crate::view::RelativePointerEvent::new(
                3.5,
                -1.25,
                3.0,
                -1.0,
                (1_u64 << 32) | 0x2a,
            )),
            Input::PointerLock(false),
        ]
    );
    let snap = h.log.lock().unwrap_or_else(PoisonError::into_inner);
    assert_eq!(snap.lock_requests.len(), 1);
    assert_eq!(snap.locked_destroyed.len(), 1);
    assert_eq!(snap.relative_destroyed.len(), 1);
}

#[test]
fn pointer_lock_destroys_on_drop_and_seat_release() {
    use wayland_protocols::wp::pointer_constraints::zv1::client::zwp_locked_pointer_v1::{
        self, ZwpLockedPointerV1,
    };

    let mut h = LockTestHarness::new();
    let handle = h.queue.handle();
    let lock_dropped = PointerLock::request_with(
        &h.constraints,
        Some(&h.rel_mgr),
        &h.surface,
        &h.pointer,
        &handle,
    );
    drop(lock_dropped);

    let lock_seat =
        PointerLock::request_with(&h.constraints, None, &h.surface, &h.pointer, &handle);
    let inner = h.last_lock_inner();
    let dummy_locked = ZwpLockedPointerV1::inert(h.connection.backend().downgrade());
    <Heard as Dispatch<ZwpLockedPointerV1, _>>::event(
        &mut h.heard,
        &dummy_locked,
        zwp_locked_pointer_v1::Event::Locked,
        &inner,
        &h.connection,
        &handle,
    );
    release_seat(&mut h.heard, &h.seat);
    h.queue.roundtrip(&mut h.heard).expect("roundtrip");

    assert!(lock_seat.is_released());
    assert_eq!(
        h.take_inputs(),
        vec![Input::PointerLock(true), Input::PointerLock(false)]
    );
    let snap = h.log.lock().unwrap_or_else(PoisonError::into_inner);
    assert_eq!(snap.locked_destroyed.len(), 2);
    assert_eq!(snap.relative_destroyed.len(), 1);
}
