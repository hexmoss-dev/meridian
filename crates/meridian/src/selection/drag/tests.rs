use std::{
    os::{fd::AsFd, unix::net::UnixStream},
    sync::mpsc::{Receiver, Sender},
    time::{Duration, Instant},
};

use calloop::EventLoop;
use wayland_client::{
    Connection, Dispatch, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer::WlBuffer,
        wl_compositor::WlCompositor,
        wl_data_device::{self, WlDataDevice},
        wl_data_device_manager::WlDataDeviceManager,
        wl_data_offer::WlDataOffer,
        wl_data_source::{self, WlDataSource},
        wl_registry::WlRegistry,
        wl_seat::WlSeat,
        wl_shm::WlShm,
        wl_shm_pool::WlShmPool,
        wl_surface::WlSurface,
        wl_touch::{self, WlTouch},
    },
};
use wayland_protocols::xdg::shell::client::{
    xdg_surface::{self, XdgSurface},
    xdg_toplevel::XdgToplevel,
    xdg_wm_base::{self, XdgWmBase},
};
use wayland_server::protocol::wl_data_device_manager::DndAction;

use super::chosen;
use crate::{
    config::{BackendKind, Config, SettingsSource},
    geometry::{Point, Size},
    seat::events::InputTime,
    state::State,
    touch::Finger,
};

#[derive(Default)]
struct DndClient {
    configured: bool,
    downs: Vec<(i32, u32)>,
    entered_at: Option<(f64, f64)>,
    cancelled: bool,
}

macro_rules! ignore_dnd_dispatch {
        ($($ty:ty),+ $(,)?) => {
            $(
                impl Dispatch<$ty, ()> for DndClient {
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

ignore_dnd_dispatch!(
    WlCompositor,
    WlShm,
    WlShmPool,
    WlBuffer,
    WlSurface,
    XdgToplevel,
    WlSeat,
    WlDataDeviceManager,
    WlDataOffer,
);

impl Dispatch<WlDataDevice, ()> for DndClient {
    fn event(
        state: &mut Self,
        _: &WlDataDevice,
        event: wl_data_device::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_data_device::Event::Enter { x, y, .. } = event {
            state.entered_at = Some((x, y));
        }
    }

    wayland_client::event_created_child!(DndClient, WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, ()),
    ]);
}

impl Dispatch<WlRegistry, GlobalListContents> for DndClient {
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

impl Dispatch<XdgWmBase, ()> for DndClient {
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

impl Dispatch<XdgSurface, ()> for DndClient {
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

impl Dispatch<WlTouch, ()> for DndClient {
    fn event(
        state: &mut Self,
        _: &WlTouch,
        event: wl_touch::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_touch::Event::Down { serial, id, .. } = event {
            state.downs.push((id, serial));
        }
    }
}

impl Dispatch<WlDataSource, ()> for DndClient {
    fn event(
        state: &mut Self,
        _: &WlDataSource,
        event: wl_data_source::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if matches!(event, wl_data_source::Event::Cancelled) {
            state.cancelled = true;
        }
    }
}

fn turn_until<T>(
    state: &mut State,
    event_loop: &mut EventLoop<'static, State>,
    rx: &Receiver<T>,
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

fn spawn_touch_dnd_client(
    client_end: UnixStream,
    mapped_tx: Sender<()>,
    start_rx: Receiver<()>,
    started_tx: Sender<(bool, Option<(f64, f64)>)>,
    done_rx: Receiver<()>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let conn = Connection::from_socket(client_end).expect("wayland connection");
        let (globals, mut queue) = registry_queue_init::<DndClient>(&conn).expect("registry");
        let qh = queue.handle();
        let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("wl_compositor");
        let shm: WlShm = globals.bind(&qh, 1..=1, ()).expect("wl_shm");
        let wm_base: XdgWmBase = globals.bind(&qh, 1..=6, ()).expect("xdg_wm_base");
        let seat: WlSeat = globals.bind(&qh, 1..=7, ()).expect("wl_seat");
        let dnd: WlDataDeviceManager = globals.bind(&qh, 1..=3, ()).expect("data_device_mgr");
        let _touch = seat.get_touch(&qh, ());
        let data_device = dnd.get_data_device(&seat, &qh, ());

        let surface = compositor.create_surface(&qh, ());
        let xdg_surface = wm_base.get_xdg_surface(&surface, &qh, ());
        let _toplevel = xdg_surface.get_toplevel(&qh, ());
        surface.commit();

        let mut client = DndClient::default();
        while !client.configured {
            queue.blocking_dispatch(&mut client).expect("configure");
        }
        let file = tempfile::tempfile().expect("shm");
        file.set_len(400 * 300 * 4).expect("set len");
        let pool = shm.create_pool(file.as_fd(), 400 * 300 * 4, &qh, ());
        let buf = pool.create_buffer(
            0,
            400,
            300,
            400 * 4,
            wayland_client::protocol::wl_shm::Format::Argb8888,
            &qh,
            (),
        );
        surface.attach(Some(&buf), 0, 0);
        surface.commit();
        queue.roundtrip(&mut client).expect("mapped");
        mapped_tx.send(()).expect("mapped");

        start_rx.recv().expect("start trigger");
        while client.downs.len() < 2 {
            queue.blocking_dispatch(&mut client).expect("touch downs");
        }
        let serial1 = client.downs[1].1;
        let source = dnd.create_data_source(&qh, ());
        source.offer("text/plain".to_owned());
        let icon = compositor.create_surface(&qh, ());
        data_device.start_drag(Some(&source), &surface, Some(&icon), serial1);
        queue.roundtrip(&mut client).expect("start_drag");
        started_tx
            .send((client.cancelled, client.entered_at))
            .expect("started");
        let _ = done_rx.recv();
    })
}

#[test]
fn modifiers_held_choose_the_action_both_sides_have_over_the_target_s() {
    let all = DndAction::Copy | DndAction::Move | DndAction::Ask;
    assert_eq!(
        chosen(all, DndAction::Copy, DndAction::Move),
        DndAction::Copy
    );
    assert_eq!(chosen(all, DndAction::Ask, DndAction::Move), DndAction::Ask);
    assert_eq!(
        chosen(all, DndAction::empty(), DndAction::Move),
        DndAction::Move
    );
    let no_ask = DndAction::Copy | DndAction::Move;
    assert_eq!(
        chosen(no_ask, DndAction::Ask, DndAction::Move),
        DndAction::Move
    );
    assert_eq!(
        chosen(no_ask, DndAction::empty(), DndAction::empty()),
        DndAction::Copy
    );
    assert_eq!(
        chosen(DndAction::empty(), DndAction::Copy, DndAction::Copy),
        DndAction::empty()
    );
}

struct TwoFingerTouchDrag {
    event_loop: EventLoop<'static, State>,
    state: State,
    down1: Point<f64, crate::geometry::Logical>,
    live1: Point<f64, crate::geometry::Logical>,
    origin: Point<i32, crate::geometry::Logical>,
    done_tx: std::sync::mpsc::Sender<()>,
    handle: std::thread::JoinHandle<()>,
}

fn setup_two_finger_touch_drag() -> (TwoFingerTouchDrag, bool, Option<(f64, f64)>) {
    let mut event_loop = EventLoop::try_new().expect("event loop");
    let config = Config {
        backend: BackendKind::Headless { outputs: 1 },
        output_size: Some(Size::from((800, 600))),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    let mut state = State::new(&config, &mut event_loop, false).expect("headless state");
    state.add_touchscreen();
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);

    let (mapped_tx, mapped_rx) = std::sync::mpsc::channel();
    let (start_tx, start_rx) = std::sync::mpsc::channel();
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let handle = spawn_touch_dnd_client(client_end, mapped_tx, start_rx, started_tx, done_rx);

    turn_until(&mut state, &mut event_loop, &mapped_rx);
    let id = state.shell.windows[0].id;
    state.move_to(id, (50, 50).into());
    let origin = state.shell.window(id).expect("window").content_origin();
    let down0 = Point::from((f64::from(origin.x + 30), f64::from(origin.y + 30)));
    let down1 = Point::from((f64::from(origin.x + 80), f64::from(origin.y + 60)));
    let live1 = Point::from((f64::from(origin.x + 210), f64::from(origin.y + 150)));
    let now = InputTime::now();

    state.touch_down(0, down0, now);
    state.touch_down(1, down1, now);
    state.touch_moved(1, live1, now);
    state.touch_frame();
    start_tx.send(()).expect("trigger");

    let (cancelled, entered_at) = turn_until(&mut state, &mut event_loop, &started_rx);
    (
        TwoFingerTouchDrag {
            event_loop,
            state,
            down1,
            live1,
            origin,
            done_tx,
            handle,
        },
        cancelled,
        entered_at,
    )
}

#[test]
fn touch_drag_uses_live_coordinates_keeps_home_and_blocks_second_finger_pointer() {
    let (mut drag, cancelled, entered_at) = setup_two_finger_touch_drag();
    let _keep_loop = &mut drag.event_loop;
    assert!(
        !cancelled,
        "second finger touch drag should not be cancelled"
    );
    assert_eq!(entered_at, Some((210.0, 150.0)));
    assert_eq!(drag.state.shell.drag_finger, Some((1, drag.live1)));
    assert_eq!(
        drag.state
            .shell
            .drag_icon
            .as_ref()
            .and_then(|icon| icon.home),
        Some(drag.down1)
    );
    assert_eq!(
        drag.state
            .selections
            .drags
            .holding
            .as_ref()
            .map(|h| h.location),
        Some(drag.live1)
    );

    let on_titlebar = Point::from((
        f64::from(drag.origin.x + 100),
        f64::from(drag.origin.y - 10),
    ));
    assert!(matches!(drag.state.finger_at(on_titlebar), Finger::Nothing));

    drag.state.cancel_drag();
    assert!(drag.state.seat.touch.grab().is_none());
    assert!(drag.state.seat.touch.press().is_none());

    let _ = drag.done_tx.send(());
    drag.handle.join().expect("client thread");
}

#[test]
fn cancelling_sibling_or_drag_slot_clears_touch_drag_and_client_fingers() {
    for cancel_slot in [0_u32, 1_u32] {
        let (mut drag, cancelled, _) = setup_two_finger_touch_drag();
        let _keep_loop = &mut drag.event_loop;
        assert!(!cancelled, "drag setup failed for slot {cancel_slot}");
        assert!(drag.state.seat.touch.grab().is_some());
        assert!(drag.state.touches.contains_key(&0) && drag.state.touches.contains_key(&1));

        drag.state.touch_cancelled(cancel_slot);
        assert!(
            drag.state.seat.touch.grab().is_none(),
            "touch drag grab stuck after cancelling slot {cancel_slot}"
        );
        assert!(
            !drag.state.seat.touch.has_fingers(),
            "client fingers leaked after cancelling slot {cancel_slot}"
        );
        assert!(drag.state.touches.is_empty());

        let _ = drag.done_tx.send(());
        drag.handle.join().expect("client thread");
    }
}

#[derive(Default)]
struct LayerDragClient {
    configured: bool,
    down_serial: Option<u32>,
    offer: Option<WlDataOffer>,
    entered_at: Option<(f64, f64)>,
    motion_at: Option<(f64, f64)>,
    dropped: bool,
    drop_performed: bool,
    cancelled: bool,
}

impl Dispatch<WlRegistry, GlobalListContents> for LayerDragClient {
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

macro_rules! ignore_layer_dnd_dispatch {
    ($($ty:ty),+ $(,)?) => {
        $(
            impl Dispatch<$ty, ()> for LayerDragClient {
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

ignore_layer_dnd_dispatch!(
    WlCompositor,
    WlShm,
    WlShmPool,
    WlBuffer,
    WlSurface,
    WlSeat,
    WlDataDeviceManager,
    WlDataOffer,
    wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_shell_v1::ZwlrLayerShellV1,
);

impl
    Dispatch<
        wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
        (),
    > for LayerDragClient
{
    fn event(
        state: &mut Self,
        surface: &wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
        event: wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_surface_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_surface_v1::Event::Configure {
            serial,
            ..
        } = event
        {
            surface.ack_configure(serial);
            state.configured = true;
        }
    }
}

impl Dispatch<WlTouch, ()> for LayerDragClient {
    fn event(
        state: &mut Self,
        _: &WlTouch,
        event: wl_touch::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_touch::Event::Down { serial, .. } = event {
            state.down_serial = Some(serial);
        }
    }
}

impl Dispatch<WlDataDevice, ()> for LayerDragClient {
    fn event(
        state: &mut Self,
        _: &WlDataDevice,
        event: wl_data_device::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use wayland_client::protocol::wl_data_device_manager::DndAction as ClientAction;
        match event {
            wl_data_device::Event::DataOffer { id } => {
                state.offer = Some(id);
            }
            wl_data_device::Event::Enter {
                serial,
                x,
                y,
                id: offer,
                ..
            } => {
                state.entered_at = Some((x, y));
                if let Some(offer) = offer.or_else(|| state.offer.clone()) {
                    offer.accept(serial, Some("text/plain".to_owned()));
                    offer.set_actions(ClientAction::Copy | ClientAction::Move, ClientAction::Move);
                }
            }
            wl_data_device::Event::Motion { x, y, .. } => {
                state.motion_at = Some((x, y));
            }
            wl_data_device::Event::Drop => {
                state.dropped = true;
                if let Some(offer) = state.offer.as_ref() {
                    offer.finish();
                }
            }
            _ => {}
        }
    }

    wayland_client::event_created_child!(LayerDragClient, WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, ()),
    ]);
}

impl Dispatch<WlDataSource, ()> for LayerDragClient {
    fn event(
        state: &mut Self,
        _: &WlDataSource,
        event: wl_data_source::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_data_source::Event::DndDropPerformed => state.drop_performed = true,
            wl_data_source::Event::Cancelled => state.cancelled = true,
            _ => {}
        }
    }
}

type LayerDragResult = (bool, Option<(f64, f64)>, Option<(f64, f64)>, bool, bool);

fn spawn_layer_bottom_touch_dnd_client(
    client_end: UnixStream,
    mapped_tx: Sender<()>,
    start_rx: Receiver<()>,
    started_tx: Sender<()>,
    drop_rx: Receiver<()>,
    result_tx: Sender<LayerDragResult>,
) -> std::thread::JoinHandle<()> {
    use wayland_client::protocol::wl_data_device_manager::DndAction as ClientAction;
    use wayland_protocols_wlr::layer_shell::v1::client::{
        zwlr_layer_shell_v1::{Layer, ZwlrLayerShellV1},
        zwlr_layer_surface_v1::Anchor,
    };

    std::thread::spawn(move || {
        let conn = Connection::from_socket(client_end).expect("wayland connection");
        let (globals, mut queue) = registry_queue_init::<LayerDragClient>(&conn).expect("registry");
        let qh = queue.handle();
        let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("wl_compositor");
        let shm: WlShm = globals.bind(&qh, 1..=1, ()).expect("wl_shm");
        let layer_shell: ZwlrLayerShellV1 =
            globals.bind(&qh, 1..=4, ()).expect("zwlr_layer_shell_v1");
        let seat: WlSeat = globals.bind(&qh, 1..=7, ()).expect("wl_seat");
        let dnd: WlDataDeviceManager = globals.bind(&qh, 1..=3, ()).expect("data_device_mgr");
        let _touch = seat.get_touch(&qh, ());
        let data_device = dnd.get_data_device(&seat, &qh, ());

        let surface = compositor.create_surface(&qh, ());
        let layer = layer_shell.get_layer_surface(
            &surface,
            None,
            Layer::Bottom,
            "desktop-icons".to_owned(),
            &qh,
            (),
        );
        layer.set_anchor(Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right);
        surface.commit();

        let mut client = LayerDragClient::default();
        while !client.configured {
            queue.blocking_dispatch(&mut client).expect("configure");
        }
        let file = tempfile::tempfile().expect("shm");
        file.set_len(800 * 600 * 4).expect("set len");
        let pool = shm.create_pool(file.as_fd(), 800 * 600 * 4, &qh, ());
        let buf = pool.create_buffer(
            0,
            800,
            600,
            800 * 4,
            wayland_client::protocol::wl_shm::Format::Argb8888,
            &qh,
            (),
        );
        surface.attach(Some(&buf), 0, 0);
        surface.commit();
        queue.roundtrip(&mut client).expect("mapped");
        mapped_tx.send(()).expect("mapped");

        start_rx.recv().expect("start trigger");
        while client.down_serial.is_none() {
            queue.blocking_dispatch(&mut client).expect("touch down");
        }
        let serial = client.down_serial.expect("down serial");
        let source = dnd.create_data_source(&qh, ());
        source.offer("text/plain".to_owned());
        source.set_actions(ClientAction::Copy | ClientAction::Move);
        let icon = compositor.create_surface(&qh, ());
        data_device.start_drag(Some(&source), &surface, Some(&icon), serial);
        queue.roundtrip(&mut client).expect("start_drag");
        // Flush offer.accept and offer.set_actions queued during wl_data_device.enter.
        queue.roundtrip(&mut client).expect("accept");
        started_tx.send(()).expect("started");

        drop_rx.recv().expect("drop trigger");
        while !(client.cancelled || (client.dropped && client.drop_performed)) {
            queue.blocking_dispatch(&mut client).expect("drop");
        }
        queue.roundtrip(&mut client).expect("finish");
        result_tx
            .send((
                client.cancelled,
                client.entered_at,
                client.motion_at,
                client.dropped,
                client.drop_performed,
            ))
            .expect("result");
    })
}

#[test]
fn layer_bottom_touch_drag_delivers_enter_motion_and_drop() {
    let mut event_loop = EventLoop::try_new().expect("event loop");
    let config = Config {
        backend: BackendKind::Headless { outputs: 1 },
        output_size: Some(Size::from((800, 600))),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    let mut state = State::new(&config, &mut event_loop, false).expect("headless state");
    state.add_touchscreen();
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);

    let (mapped_tx, mapped_rx) = std::sync::mpsc::channel();
    let (start_tx, start_rx) = std::sync::mpsc::channel();
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let (drop_tx, drop_rx) = std::sync::mpsc::channel();
    let (result_tx, result_rx) = std::sync::mpsc::channel();
    let handle = spawn_layer_bottom_touch_dnd_client(
        client_end, mapped_tx, start_rx, started_tx, drop_rx, result_tx,
    );

    turn_until(&mut state, &mut event_loop, &mapped_rx);
    let now = InputTime::now();
    state.touch_down(0, Point::from((120.0, 100.0)), now);
    state.touch_frame();
    start_tx.send(()).expect("trigger");
    turn_until(&mut state, &mut event_loop, &started_rx);

    state.touch_moved(0, Point::from((260.0, 180.0)), now);
    state.touch_frame();
    state.touch_up(0, now);
    state.touch_frame();
    drop_tx.send(()).expect("drop trigger");

    let (cancelled, entered_at, motion_at, dropped, drop_performed) =
        turn_until(&mut state, &mut event_loop, &result_rx);
    assert!(!cancelled, "Layer::Bottom touch drag must not cancel");
    assert_eq!(entered_at, Some((120.0, 100.0)));
    assert_eq!(motion_at, Some((260.0, 180.0)));
    assert!(dropped && drop_performed);

    handle.join().expect("client thread");
}
