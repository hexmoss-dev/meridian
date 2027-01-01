use calloop::EventLoop;

use super::{BTN_STYLUS, made_up};
use crate::{
    config::{BackendKind, Config, SettingsSource},
    geometry::Size,
    pointer::{BTN_LEFT, BTN_RIGHT},
    seat::{
        events::{ButtonState, InputTime},
        tablet::Axes,
    },
    state::State,
};

#[test]
fn dark_screen_pen_away_releases_pointer_buttons_without_waking() {
    let mut event_loop = EventLoop::try_new().expect("event loop");
    let config = Config {
        backend: BackendKind::Headless { outputs: 1 },
        output_size: Some(Size::from((64, 48))),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    let mut state = State::new(&config, &mut event_loop, false).expect("headless state");
    state.shell.desktop.behaviour.handheld = true;

    let (tablet, tool) = made_up();
    let time = InputTime::now();
    state.add_tablet(&tablet);
    state.pen_near(&tablet, &tool, (10.0, 10.0).into(), Axes::default(), time);
    state.pen_tip(&tool, true, time);
    state.pen_button(&tool, BTN_STYLUS, ButtonState::Pressed, time);
    assert_eq!(state.seat.pointer.pressed(), &[BTN_LEFT, BTN_RIGHT]);

    let output = state.shell.outputs[0].clone();
    state.set_lit(&output, false);
    assert!(state.displays_dark());
    assert!(state.pen_suppressed_dark());

    state.pen_away(&tool, time);

    assert!(state.displays_dark());
    assert_eq!(state.seat.pointer.pressed().len(), 0);
    assert!(!state.seat.pointer.is_grabbed());
    assert!(state.touch.pen.tip.is_none());
    assert_eq!(state.touch.pen.buttons.len(), 0);
}

#[derive(Default)]
struct PenClient {
    configured: bool,
}

macro_rules! ignore_pen_dispatch {
    ($($ty:ty),+ $(,)?) => {
        $(
            impl wayland_client::Dispatch<$ty, ()> for PenClient {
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

ignore_pen_dispatch!(
    wayland_client::protocol::wl_compositor::WlCompositor,
    wayland_client::protocol::wl_shm::WlShm,
    wayland_client::protocol::wl_shm_pool::WlShmPool,
    wayland_client::protocol::wl_buffer::WlBuffer,
    wayland_client::protocol::wl_surface::WlSurface,
    wayland_client::protocol::wl_seat::WlSeat,
    wayland_protocols::xdg::shell::client::xdg_toplevel::XdgToplevel,
    wayland_protocols::wp::tablet::zv2::client::zwp_tablet_manager_v2::ZwpTabletManagerV2,
    wayland_protocols::wp::tablet::zv2::client::zwp_tablet_v2::ZwpTabletV2,
    wayland_protocols::wp::tablet::zv2::client::zwp_tablet_tool_v2::ZwpTabletToolV2,
);

impl
    wayland_client::Dispatch<
        wayland_client::protocol::wl_registry::WlRegistry,
        wayland_client::globals::GlobalListContents,
    > for PenClient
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

impl wayland_client::Dispatch<wayland_protocols::xdg::shell::client::xdg_wm_base::XdgWmBase, ()>
    for PenClient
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
    for PenClient
{
    fn event(
        client: &mut Self,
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
            client.configured = true;
        }
    }
}

impl
    wayland_client::Dispatch<
        wayland_protocols::wp::tablet::zv2::client::zwp_tablet_seat_v2::ZwpTabletSeatV2,
        (),
    > for PenClient
{
    fn event(
        _: &mut Self,
        _: &wayland_protocols::wp::tablet::zv2::client::zwp_tablet_seat_v2::ZwpTabletSeatV2,
        _: wayland_protocols::wp::tablet::zv2::client::zwp_tablet_seat_v2::Event,
        (): &(),
        _: &wayland_client::Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
    }

    wayland_client::event_created_child!(PenClient, wayland_protocols::wp::tablet::zv2::client::zwp_tablet_seat_v2::ZwpTabletSeatV2, [
        wayland_protocols::wp::tablet::zv2::client::zwp_tablet_seat_v2::EVT_TABLET_ADDED_OPCODE => (wayland_protocols::wp::tablet::zv2::client::zwp_tablet_v2::ZwpTabletV2, ()),
        wayland_protocols::wp::tablet::zv2::client::zwp_tablet_seat_v2::EVT_TOOL_ADDED_OPCODE => (wayland_protocols::wp::tablet::zv2::client::zwp_tablet_tool_v2::ZwpTabletToolV2, ()),
    ]);
}

fn spawn_pen_client(
    client_stream: std::os::unix::net::UnixStream,
    ready_tx: std::sync::mpsc::Sender<()>,
    stop_rx: std::sync::mpsc::Receiver<()>,
) -> std::thread::JoinHandle<()> {
    use std::os::fd::AsFd;
    use wayland_client::{
        Connection,
        globals::registry_queue_init,
        protocol::{wl_compositor::WlCompositor, wl_seat::WlSeat, wl_shm::Format, wl_shm::WlShm},
    };
    use wayland_protocols::{
        wp::tablet::zv2::client::zwp_tablet_manager_v2::ZwpTabletManagerV2,
        xdg::shell::client::xdg_wm_base::XdgWmBase,
    };

    std::thread::spawn(move || {
        let conn = Connection::from_socket(client_stream).expect("conn");
        let (globals, mut queue) = registry_queue_init::<PenClient>(&conn).expect("reg");
        let qh = queue.handle();
        let mut client = PenClient::default();
        let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("comp");
        let shm: WlShm = globals.bind(&qh, 1..=1, ()).expect("shm");
        let wm_base: XdgWmBase = globals.bind(&qh, 1..=6, ()).expect("wm");
        let seat: WlSeat = globals.bind(&qh, 1..=9, ()).expect("seat");
        let mgr: ZwpTabletManagerV2 = globals.bind(&qh, 1..=1, ()).expect("tablet mgr");
        let _tseat = mgr.get_tablet_seat(&seat, &qh, ());

        let surface = compositor.create_surface(&qh, ());
        let xdg = wm_base.get_xdg_surface(&surface, &qh, ());
        let _toplevel = xdg.get_toplevel(&qh, ());
        surface.commit();
        while !client.configured {
            queue.blocking_dispatch(&mut client).expect("cfg");
        }
        let size = 300 * 200 * 4;
        let file = tempfile::tempfile().expect("shm file");
        file.set_len(size as u64).expect("len");
        let pool = shm.create_pool(file.as_fd(), size, &qh, ());
        let buf = pool.create_buffer(0, 300, 200, 300 * 4, Format::Xrgb8888, &qh, ());
        surface.attach(Some(&buf), 0, 0);
        surface.commit();
        queue.roundtrip(&mut client).expect("mapped");
        let _ = ready_tx.send(());
        let _ = stop_rx.recv();
    })
}

#[test]
fn drawn_on_blocks_tablet_delivery_during_picking_and_pointer_grab() {
    use std::{os::unix::net::UnixStream, sync::mpsc, time::Duration};

    use crate::{geometry::Point, outputs::tests::headless_state_with, serial::Serial};

    let (mut event_loop, mut state) = headless_state_with(1, (800, 600), false);
    let (tablet, tool) = made_up();
    state.add_tablet(&tablet);
    let (server, client_stream) = UnixStream::pair().expect("socket pair");
    state.add_client(server);
    let (ready_tx, ready_rx) = mpsc::channel::<()>();
    let (stop_tx, stop_rx) = mpsc::channel::<()>();
    let handle = spawn_pen_client(client_stream, ready_tx, stop_rx);

    for _ in 0..100 {
        let _ = event_loop.dispatch(Some(Duration::from_millis(10)), &mut state);
        let _ = state.display.flush_clients();
        if ready_rx.try_recv().is_ok() {
            break;
        }
    }
    let window = state.shell.windows.first().expect("window");
    let id = window.id;
    let at = Point::from((
        f64::from(window.location.x + window.frame().size.w / 2),
        f64::from(window.location.y + window.frame().size.h / 2),
    ));
    state.pen_near(&tablet, &tool, at, Axes::default(), InputTime::now());
    assert!(state.drawn_on(&tool, at).is_some());

    state.start_kill_window();
    assert!(state.picking());
    assert!(
        state.drawn_on(&tool, at).is_none(),
        "stylus must not deliver tablet events to surfaces while picking is active"
    );
    state.shell.pick = None;
    state.unset_pointer_grab(InputTime::now());

    state.start_move(id, Serial::from(1), at, false);
    assert!(state.seat.pointer.is_grabbed());
    assert!(
        state.drawn_on(&tool, at).is_none(),
        "stylus must not deliver tablet events while a pointer grab is active"
    );

    let _ = stop_tx.send(());
    let _ = handle.join();
}
