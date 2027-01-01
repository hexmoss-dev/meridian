use std::{
    os::unix::net::UnixStream,
    sync::mpsc,
    time::{Duration, Instant},
};

use calloop::EventLoop;
use wayland_client::{
    Connection, Dispatch, QueueHandle, event_created_child,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_registry, wl_seat::WlSeat},
};
use wayland_protocols::wp::tablet::zv2::client::{
    zwp_tablet_manager_v2::{self, ZwpTabletManagerV2},
    zwp_tablet_seat_v2::{self, ZwpTabletSeatV2},
    zwp_tablet_v2::{self, ZwpTabletV2},
};

use super::*;
use crate::{
    config::{BackendKind, Config, SettingsSource},
    geometry::Size,
};

const VENDOR: u32 = 0x1234;
const PRODUCT: u32 = 0x5678;

#[derive(Default)]
struct TabletClient {
    id: Option<(u32, u32)>,
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for TabletClient {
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

impl Dispatch<WlSeat, ()> for TabletClient {
    fn event(
        _: &mut Self,
        _: &WlSeat,
        _: wayland_client::protocol::wl_seat::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwpTabletManagerV2, ()> for TabletClient {
    fn event(
        _: &mut Self,
        _: &ZwpTabletManagerV2,
        _: zwp_tablet_manager_v2::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwpTabletSeatV2, ()> for TabletClient {
    fn event(
        _: &mut Self,
        _: &ZwpTabletSeatV2,
        _: zwp_tablet_seat_v2::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }

    event_created_child!(TabletClient, ZwpTabletSeatV2, [
        zwp_tablet_seat_v2::EVT_TABLET_ADDED_OPCODE => (ZwpTabletV2, ()),
    ]);
}

impl Dispatch<ZwpTabletV2, ()> for TabletClient {
    fn event(
        client: &mut Self,
        _: &ZwpTabletV2,
        event: zwp_tablet_v2::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwp_tablet_v2::Event::Id { vid, pid } = event {
            client.id = Some((vid, pid));
        }
    }
}

#[test]
fn tablet_id_event_sends_vendor_before_product() {
    let mut event_loop = EventLoop::try_new().expect("event loop");
    let config = Config {
        backend: BackendKind::Headless { outputs: 1 },
        output_size: Some(Size::from((64, 48))),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    let mut state = State::new(&config, &mut event_loop, false).expect("headless state");
    state.add_tablet(&Tablet {
        name: "Pen Tablet".to_owned(),
        usb_id: Some(UsbId {
            vendor: VENDOR,
            product: PRODUCT,
        }),
        syspath: None,
    });

    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);

    let (id_tx, id_rx) = mpsc::channel();
    let client_thread = std::thread::spawn(move || {
        let conn = Connection::from_socket(client_end).expect("wayland connection");
        let (globals, mut queue) =
            registry_queue_init::<TabletClient>(&conn).expect("registry init");
        let qh = queue.handle();
        let seat: WlSeat = globals.bind(&qh, 1..=9, ()).expect("bind wl_seat");
        let manager: ZwpTabletManagerV2 =
            globals.bind(&qh, 1..=1, ()).expect("bind tablet manager");
        let _tablet_seat = manager.get_tablet_seat(&seat, &qh, ());
        let mut client = TabletClient::default();
        queue.roundtrip(&mut client).expect("tablet roundtrip");
        id_tx.send(client.id).expect("send tablet id");
    });

    let deadline = Instant::now() + Duration::from_secs(5);
    let received = loop {
        if let Ok(received) = id_rx.try_recv() {
            break received;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for zwp_tablet_v2.id"
        );
        state
            .turn(&mut event_loop, Some(Duration::from_millis(5)))
            .expect("turn");
    };
    client_thread.join().expect("client thread");

    assert_eq!(received, Some((VENDOR, PRODUCT)));
}

#[derive(Default)]
struct CursorClient {
    configured: bool,
    tool: Option<wayland_protocols::wp::tablet::zv2::client::zwp_tablet_tool_v2::ZwpTabletToolV2>,
    proximity_serial: Option<u32>,
}

macro_rules! ignore_cursor_client {
    ($($ty:ty),+ $(,)?) => {
        $(
            impl Dispatch<$ty, ()> for CursorClient {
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

ignore_cursor_client!(
    wayland_client::protocol::wl_compositor::WlCompositor,
    wayland_client::protocol::wl_shm::WlShm,
    wayland_client::protocol::wl_shm_pool::WlShmPool,
    wayland_client::protocol::wl_buffer::WlBuffer,
    wayland_client::protocol::wl_surface::WlSurface,
    WlSeat,
    wayland_protocols::xdg::shell::client::xdg_toplevel::XdgToplevel,
    ZwpTabletManagerV2,
    ZwpTabletV2,
);

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for CursorClient {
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

impl Dispatch<wayland_protocols::xdg::shell::client::xdg_wm_base::XdgWmBase, ()> for CursorClient {
    fn event(
        _: &mut Self,
        wm: &wayland_protocols::xdg::shell::client::xdg_wm_base::XdgWmBase,
        event: wayland_protocols::xdg::shell::client::xdg_wm_base::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wayland_protocols::xdg::shell::client::xdg_wm_base::Event::Ping { serial } = event {
            wm.pong(serial);
        }
    }
}

impl Dispatch<wayland_protocols::xdg::shell::client::xdg_surface::XdgSurface, ()> for CursorClient {
    fn event(
        client: &mut Self,
        surface: &wayland_protocols::xdg::shell::client::xdg_surface::XdgSurface,
        event: wayland_protocols::xdg::shell::client::xdg_surface::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wayland_protocols::xdg::shell::client::xdg_surface::Event::Configure { serial } =
            event
        {
            surface.ack_configure(serial);
            client.configured = true;
        }
    }
}

impl Dispatch<ZwpTabletSeatV2, ()> for CursorClient {
    fn event(
        client: &mut Self,
        _: &ZwpTabletSeatV2,
        event: zwp_tablet_seat_v2::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwp_tablet_seat_v2::Event::ToolAdded { id } = event
            && client.tool.is_none()
        {
            client.tool = Some(id);
        }
    }
    event_created_child!(CursorClient, ZwpTabletSeatV2, [
        zwp_tablet_seat_v2::EVT_TABLET_ADDED_OPCODE => (ZwpTabletV2, ()),
        zwp_tablet_seat_v2::EVT_TOOL_ADDED_OPCODE => (wayland_protocols::wp::tablet::zv2::client::zwp_tablet_tool_v2::ZwpTabletToolV2, ()),
    ]);
}

impl Dispatch<wayland_protocols::wp::tablet::zv2::client::zwp_tablet_tool_v2::ZwpTabletToolV2, ()>
    for CursorClient
{
    fn event(
        client: &mut Self,
        _: &wayland_protocols::wp::tablet::zv2::client::zwp_tablet_tool_v2::ZwpTabletToolV2,
        event: wayland_protocols::wp::tablet::zv2::client::zwp_tablet_tool_v2::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wayland_protocols::wp::tablet::zv2::client::zwp_tablet_tool_v2::Event::ProximityIn {
            serial,
            ..
        } = event
        {
            client.proximity_serial = Some(serial);
        }
    }
}

fn spawn_cursor_client(
    client_stream: UnixStream,
    ready_tx: mpsc::Sender<()>,
    set_cursor_rx: mpsc::Receiver<()>,
    cursor_sent_tx: mpsc::Sender<()>,
    stop_rx: mpsc::Receiver<()>,
) -> std::thread::JoinHandle<()> {
    use std::os::fd::AsFd;
    use wayland_client::protocol::{wl_compositor::WlCompositor, wl_shm::Format, wl_shm::WlShm};
    use wayland_protocols::xdg::shell::client::xdg_wm_base::XdgWmBase;

    std::thread::spawn(move || {
        let conn = Connection::from_socket(client_stream).expect("conn");
        let (globals, mut queue) = registry_queue_init::<CursorClient>(&conn).expect("reg");
        let qh = queue.handle();
        let mut client = CursorClient::default();
        let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("comp");
        let shm: WlShm = globals.bind(&qh, 1..=1, ()).expect("shm");
        let wm_base: XdgWmBase = globals.bind(&qh, 1..=6, ()).expect("wm");
        let seat: WlSeat = globals.bind(&qh, 1..=9, ()).expect("seat");
        let mgr: ZwpTabletManagerV2 = globals.bind(&qh, 1..=1, ()).expect("mgr");
        let _seats: Vec<_> = (0..20)
            .map(|_| mgr.get_tablet_seat(&seat, &qh, ()))
            .collect();

        let surface = compositor.create_surface(&qh, ());
        let xdg = wm_base.get_xdg_surface(&surface, &qh, ());
        let _toplevel = xdg.get_toplevel(&qh, ());
        surface.commit();
        while !client.configured {
            queue.blocking_dispatch(&mut client).expect("cfg");
        }
        let size = 300 * 200 * 4;
        let file = tempfile::tempfile().expect("shm");
        file.set_len(size as u64).expect("len");
        let pool = shm.create_pool(file.as_fd(), size, &qh, ());
        let buf = pool.create_buffer(0, 300, 200, 300 * 4, Format::Xrgb8888, &qh, ());
        surface.attach(Some(&buf), 0, 0);
        surface.commit();
        queue.roundtrip(&mut client).expect("mapped");
        let _ = ready_tx.send(());

        while client.proximity_serial.is_none() {
            queue.blocking_dispatch(&mut client).expect("wait prox");
        }
        let _ = set_cursor_rx.recv();
        let serial = client.proximity_serial.expect("serial");
        client
            .tool
            .as_ref()
            .expect("tool")
            .set_cursor(serial, None, 0, 0);
        queue.roundtrip(&mut client).expect("set_cursor");
        let _ = cursor_sent_tx.send(());
        let _ = stop_rx.recv();
    })
}

#[test]
fn get_tablet_seat_is_capped_and_tool_cursor_queues_frame() {
    let (mut event_loop, mut state) =
        crate::outputs::tests::headless_state_with(1, (800, 600), false);
    let tablet = Tablet {
        name: "Pen".to_owned(),
        usb_id: None,
        syspath: None,
    };
    let tool = Tool {
        kind: super::zwp_tablet_tool_v2::Type::Pen,
        serial: 1,
        wacom_id: 1,
        capabilities: Capabilities::PRESSURE,
    };
    state.add_tablet(&tablet);

    let (server, client_stream) = UnixStream::pair().expect("socket pair");
    state.add_client(server);
    let (ready_tx, ready_rx) = mpsc::channel::<()>();
    let (set_cursor_tx, set_cursor_rx) = mpsc::channel::<()>();
    let (cursor_sent_tx, cursor_sent_rx) = mpsc::channel::<()>();
    let (stop_tx, stop_rx) = mpsc::channel::<()>();
    let handle = spawn_cursor_client(
        client_stream,
        ready_tx,
        set_cursor_rx,
        cursor_sent_tx,
        stop_rx,
    );

    for _ in 0..100 {
        let _ = event_loop.dispatch(Some(Duration::from_millis(10)), &mut state);
        let _ = state.display.flush_clients();
        if ready_rx.try_recv().is_ok() {
            break;
        }
    }
    assert!(
        state.touch.tablets.seats.len() <= 8,
        "per-client ZwpTabletSeatV2 count must be capped at 8, got {}",
        state.touch.tablets.seats.len()
    );

    let window = state.shell.windows.first().expect("window");
    let hit = (window.wl_surface().clone(), window.location.to_f64());
    let at = hit.1 + Point::from((50.0, 50.0));
    state.tool_near(&tool, &tablet);
    state.tool_moved(&tool, Some(hit), at, &Axes::default(), InputTime::now());
    let _ = state.display.flush_clients();

    state.frame();
    state.clear_scheduled_frame();
    assert!(!state.frame_queued());
    let _ = set_cursor_tx.send(());
    for _ in 0..100 {
        let _ = event_loop.dispatch(Some(Duration::from_millis(10)), &mut state);
        let _ = state.display.flush_clients();
        if cursor_sent_rx.try_recv().is_ok() {
            break;
        }
    }
    assert!(
        state.frame_queued(),
        "set_tool_cursor must call queue_frame so idle outputs repaint the cursor"
    );

    let _ = stop_tx.send(());
    let _ = handle.join();
}
