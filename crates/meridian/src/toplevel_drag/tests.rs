use std::{
    io::Write as _,
    os::{fd::AsFd, unix::net::UnixStream},
    sync::mpsc,
    thread,
};

use wayland_client::{
    Connection, Dispatch, DispatchError, QueueHandle, WEnum,
    backend::{WaylandError, protocol::ProtocolError},
    delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer::WlBuffer,
        wl_compositor::WlCompositor,
        wl_data_device::{self, WlDataDevice},
        wl_data_device_manager::{DndAction, WlDataDeviceManager},
        wl_data_offer::WlDataOffer,
        wl_data_source::{self, WlDataSource},
        wl_pointer::{self, ButtonState, WlPointer},
        wl_registry::WlRegistry,
        wl_seat::WlSeat,
        wl_shm::{self, WlShm},
        wl_shm_pool::WlShmPool,
        wl_surface::WlSurface,
    },
};
use wayland_protocols::xdg::{
    shell::client::{
        xdg_surface::{self, XdgSurface},
        xdg_toplevel::XdgToplevel,
        xdg_wm_base::{self, XdgWmBase},
    },
    toplevel_drag::v1::client::{
        xdg_toplevel_drag_manager_v1::XdgToplevelDragManagerV1,
        xdg_toplevel_drag_v1::XdgToplevelDragV1,
    },
};

use crate::{
    handlers::tests::{headless_state, turn_until},
    pointer::BTN_LEFT,
    seat::events::{ButtonState as SeatButtonState, InputTime},
};

#[derive(Default)]
struct DragClient {
    configured: usize,
    press_serial: Option<u32>,
}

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

delegate_noop!(DragClient: ignore WlCompositor);
delegate_noop!(DragClient: ignore WlSurface);
delegate_noop!(DragClient: ignore WlShm);
delegate_noop!(DragClient: ignore WlShmPool);
delegate_noop!(DragClient: ignore WlBuffer);
delegate_noop!(DragClient: ignore WlSeat);
delegate_noop!(DragClient: ignore WlDataDeviceManager);
delegate_noop!(DragClient: ignore WlDataOffer);
delegate_noop!(DragClient: ignore XdgToplevel);
delegate_noop!(DragClient: ignore XdgToplevelDragManagerV1);
delegate_noop!(DragClient: ignore XdgToplevelDragV1);

impl Dispatch<WlDataDevice, ()> for DragClient {
    fn event(
        _: &mut Self,
        _: &WlDataDevice,
        _: wl_data_device::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }

    wayland_client::event_created_child!(DragClient, WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, ()),
    ]);
}

impl Dispatch<WlDataSource, ()> for DragClient {
    fn event(
        _: &mut Self,
        _: &WlDataSource,
        _: wl_data_source::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WlPointer, ()> for DragClient {
    fn event(
        client: &mut Self,
        _: &WlPointer,
        event: wl_pointer::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_pointer::Event::Button {
            serial,
            state: WEnum::Value(ButtonState::Pressed),
            ..
        } = event
        {
            client.press_serial = Some(serial);
        }
    }
}

impl Dispatch<XdgWmBase, ()> for DragClient {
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

impl Dispatch<XdgSurface, ()> for DragClient {
    fn event(
        client: &mut Self,
        surface: &XdgSurface,
        event: xdg_surface::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            surface.ack_configure(serial);
            client.configured += 1;
        }
    }
}

fn attach_shm(
    shm: &WlShm,
    qh: &QueueHandle<DragClient>,
    surface: &WlSurface,
    width: i32,
    height: i32,
) -> (WlShmPool, WlBuffer) {
    let stride = width * 4;
    let byte_len = stride * height;
    let mut file = tempfile::tempfile().expect("shm file");
    file.write_all(&vec![0xFF_u8; usize::try_from(byte_len).expect("size")])
        .expect("write shm");
    let pool = shm.create_pool(file.as_fd(), byte_len, qh, ());
    let buffer = pool.create_buffer(0, width, height, stride, wl_shm::Format::Xrgb8888, qh, ());
    surface.attach(Some(&buffer), 0, 0);
    surface.commit();
    (pool, buffer)
}

fn expect_protocol_error(result: Result<usize, DispatchError>) -> ProtocolError {
    match result {
        Err(DispatchError::Backend(WaylandError::Protocol(error))) => error,
        other => panic!("expected Wayland protocol error, got {other:?}"),
    }
}

#[test]
fn duplicate_data_source_posts_invalid_source_without_panicking() {
    let (mut event_loop, mut state) = headless_state(1, (640, 480), false);
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);
    let (done_tx, done_rx) = mpsc::channel();
    let client = thread::spawn(move || {
        let conn = Connection::from_socket(client_end).expect("connection");
        let (globals, mut queue) = registry_queue_init::<DragClient>(&conn).expect("registry");
        let qh = queue.handle();
        let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("wl_compositor");
        let wm_base: XdgWmBase = globals.bind(&qh, 1..=6, ()).expect("xdg_wm_base");
        let ddm: WlDataDeviceManager = globals
            .bind(&qh, 1..=3, ())
            .expect("wl_data_device_manager");
        let drag_mgr: XdgToplevelDragManagerV1 = globals
            .bind(&qh, 1..=1, ())
            .expect("xdg_toplevel_drag_manager_v1");

        let surface = compositor.create_surface(&qh, ());
        let xdg = wm_base.get_xdg_surface(&surface, &qh, ());
        let toplevel = xdg.get_toplevel(&qh, ());
        let source = ddm.create_data_source(&qh, ());
        let _drag1 = drag_mgr.get_xdg_toplevel_drag(&source, &qh, ());
        let drag2 = drag_mgr.get_xdg_toplevel_drag(&source, &qh, ());
        drag2.attach(&toplevel, 0, 0);

        let mut data = DragClient::default();
        let error = expect_protocol_error(queue.roundtrip(&mut data));
        done_tx.send(error).expect("send error");
    });

    let mut error = None;
    turn_until(&mut state, &mut event_loop, |_| {
        if let Ok(err) = done_rx.try_recv() {
            error = Some(err);
        }
        error.is_some()
    });
    client.join().expect("client finished");
    let error = error.expect("protocol error");
    assert_eq!(error.object_interface, "xdg_toplevel_drag_manager_v1");
    assert_eq!(error.code, 0);
}

#[test]
fn used_data_source_posts_invalid_source() {
    let (mut event_loop, mut state) = headless_state(1, (640, 480), false);
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);
    let (err_tx, err_rx) = mpsc::channel();
    let (press_tx, press_rx) = mpsc::channel();
    let client = thread::spawn(move || {
        let conn = Connection::from_socket(client_end).expect("connection");
        let (globals, mut queue) = registry_queue_init::<DragClient>(&conn).expect("registry");
        let qh = queue.handle();
        let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("wl_compositor");
        let shm: WlShm = globals.bind(&qh, 1..=1, ()).expect("wl_shm");
        let seat: WlSeat = globals.bind(&qh, 1..=7, ()).expect("wl_seat");
        let wm_base: XdgWmBase = globals.bind(&qh, 1..=6, ()).expect("xdg_wm_base");
        let ddm: WlDataDeviceManager = globals
            .bind(&qh, 1..=3, ())
            .expect("wl_data_device_manager");
        let drag_mgr: XdgToplevelDragManagerV1 = globals
            .bind(&qh, 1..=1, ())
            .expect("xdg_toplevel_drag_manager_v1");

        let _pointer = seat.get_pointer(&qh, ());
        let data_device = ddm.get_data_device(&seat, &qh, ());
        let surface = compositor.create_surface(&qh, ());
        let xdg = wm_base.get_xdg_surface(&surface, &qh, ());
        let _toplevel = xdg.get_toplevel(&qh, ());
        surface.commit();

        let mut data = DragClient::default();
        while data.configured == 0 {
            queue.blocking_dispatch(&mut data).expect("configure");
        }
        let _buf = attach_shm(&shm, &qh, &surface, 200, 150);
        conn.flush().expect("flush map");

        while data.press_serial.is_none() {
            queue.blocking_dispatch(&mut data).expect("press");
        }
        let serial = data.press_serial.take().expect("press serial");
        press_tx.send(()).expect("signal press received");

        let source = ddm.create_data_source(&qh, ());
        source.offer("text/plain".to_owned());
        data_device.set_selection(Some(&source), serial);
        queue.roundtrip(&mut data).expect("selection roundtrip");

        let _drag = drag_mgr.get_xdg_toplevel_drag(&source, &qh, ());
        let error = expect_protocol_error(queue.roundtrip(&mut data));
        err_tx.send(error).expect("send error");
    });

    turn_until(&mut state, &mut event_loop, |state| {
        state.shell.windows.iter().any(|window| window.mapped)
    });
    let center = {
        let window = state
            .shell
            .windows
            .iter()
            .find(|w| w.mapped)
            .expect("mapped");
        let frame = window.frame();
        (
            f64::from(frame.loc.x + frame.size.w / 2),
            f64::from(frame.loc.y + frame.size.h / 2),
        )
    };
    let now = InputTime::now();
    state.pointer_moved(center.into(), now);
    state.pointer_button(BTN_LEFT, SeatButtonState::Pressed, now);
    turn_until(&mut state, &mut event_loop, |_| press_rx.try_recv().is_ok());
    state.pointer_button(BTN_LEFT, SeatButtonState::Released, InputTime::now());

    let mut error = None;
    turn_until(&mut state, &mut event_loop, |_| {
        if let Ok(err) = err_rx.try_recv() {
            error = Some(err);
        }
        error.is_some()
    });
    client.join().expect("client finished");
    let error = error.expect("protocol error");
    assert_eq!(error.object_interface, "xdg_toplevel_drag_manager_v1");
    assert_eq!(error.code, 0);
}

#[test]
fn carry_window_clamps_extreme_offsets_and_follows_second_output() {
    let (mut event_loop, mut state) = headless_state(2, (640, 480), false);
    let second_output = state.shell.outputs[1].name();

    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);
    let (cmd_tx, cmd_rx) = mpsc::channel();
    let (ready_tx, ready_rx) = mpsc::channel();
    let client = thread::spawn(move || {
        let conn = Connection::from_socket(client_end).expect("connection");
        let (globals, mut queue) = registry_queue_init::<DragClient>(&conn).expect("registry");
        let qh = queue.handle();
        let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("wl_compositor");
        let shm: WlShm = globals.bind(&qh, 1..=1, ()).expect("wl_shm");
        let seat: WlSeat = globals.bind(&qh, 1..=7, ()).expect("wl_seat");
        let wm_base: XdgWmBase = globals.bind(&qh, 1..=6, ()).expect("xdg_wm_base");
        let ddm: WlDataDeviceManager = globals
            .bind(&qh, 1..=3, ())
            .expect("wl_data_device_manager");
        let drag_mgr: XdgToplevelDragManagerV1 = globals
            .bind(&qh, 1..=1, ())
            .expect("xdg_toplevel_drag_manager_v1");

        let _pointer = seat.get_pointer(&qh, ());
        let data_device = ddm.get_data_device(&seat, &qh, ());
        let surface = compositor.create_surface(&qh, ());
        let xdg = wm_base.get_xdg_surface(&surface, &qh, ());
        let toplevel = xdg.get_toplevel(&qh, ());
        surface.commit();

        let mut data = DragClient::default();
        while data.configured == 0 {
            queue.blocking_dispatch(&mut data).expect("configure");
        }
        let _buf = attach_shm(&shm, &qh, &surface, 200, 150);
        conn.flush().expect("flush map");

        let mut kept = Vec::new();
        while let Ok((x_off, y_off)) = cmd_rx.recv() {
            while data.press_serial.is_none() {
                queue.blocking_dispatch(&mut data).expect("press");
            }
            let serial = data.press_serial.take().expect("press serial");
            let source = ddm.create_data_source(&qh, ());
            source.set_actions(DndAction::Move);
            let drag = drag_mgr.get_xdg_toplevel_drag(&source, &qh, ());
            drag.attach(&toplevel, x_off, y_off);
            data_device.start_drag(Some(&source), &surface, None, serial);
            queue.roundtrip(&mut data).expect("drag roundtrip");
            ready_tx.send(()).expect("drag started");
            kept.push((source, drag));
        }
    });

    turn_until(&mut state, &mut event_loop, |state| {
        state.shell.windows.iter().any(|window| window.mapped)
    });
    let id = state.shell.windows[0].id;
    let center = {
        let frame = state.shell.window(id).expect("window").frame();
        (
            f64::from(frame.loc.x + frame.size.w / 2),
            f64::from(frame.loc.y + frame.size.h / 2),
        )
    };

    // 1. Extreme i32::MIN offset must not panic on integer overflow.
    let now = InputTime::now();
    state.pointer_moved(center.into(), now);
    state.pointer_button(BTN_LEFT, SeatButtonState::Pressed, now);
    cmd_tx
        .send((i32::MIN, i32::MIN))
        .expect("start extreme drag");
    turn_until(&mut state, &mut event_loop, |_| ready_rx.try_recv().is_ok());
    assert_eq!(
        state.carried_window(),
        Some(id),
        "drag must carry the window"
    );
    state.carry_window();
    let carried_loc = state.shell.window(id).expect("window").location;
    assert!(
        carried_loc.x.abs() < 100_000 && carried_loc.y.abs() < 100_000,
        "extreme drag offset must be clamped instead of moving window to {carried_loc:?}"
    );
    state.pointer_button(BTN_LEFT, SeatButtonState::Released, InputTime::now());
    state
        .turn(&mut event_loop, Some(std::time::Duration::from_millis(5)))
        .expect("release");

    // 2. Dragging across to output 2 must update window.workspace to output 2.
    state.move_to(id, (100, 100).into());
    state.follow_display(id);
    let now = InputTime::now();
    state.pointer_moved((200.0, 180.0).into(), now);
    state.pointer_button(BTN_LEFT, SeatButtonState::Pressed, now);
    cmd_tx.send((20, 20)).expect("start cross-output drag");
    turn_until(&mut state, &mut event_loop, |_| ready_rx.try_recv().is_ok());
    state.pointer_moved((900.0, 200.0).into(), InputTime::now());
    state.carry_window();

    let ws = state.shell.window(id).expect("window").workspace;
    assert_eq!(
        state.shell.workspaces.output_of(ws),
        Some(second_output.as_str()),
        "window dragged to second output must move onto second output's workspace"
    );

    state.pointer_button(BTN_LEFT, SeatButtonState::Released, InputTime::now());
    drop(cmd_tx);
    client.join().expect("client finished");
}
