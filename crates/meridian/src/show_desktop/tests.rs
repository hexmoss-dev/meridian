use std::{
    os::{fd::AsFd, unix::net::UnixStream},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

use wayland_client::{
    Connection, Dispatch, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer::WlBuffer,
        wl_compositor::WlCompositor,
        wl_pointer::{self, WlPointer},
        wl_registry::WlRegistry,
        wl_seat::WlSeat,
        wl_shm::{Format, WlShm},
        wl_shm_pool::WlShmPool,
        wl_surface::WlSurface,
    },
};
use wayland_protocols::xdg::shell::client::{
    xdg_popup::{self, XdgPopup},
    xdg_positioner::XdgPositioner,
    xdg_surface::{self, XdgSurface},
    xdg_toplevel::XdgToplevel,
    xdg_wm_base::{self, XdgWmBase},
};

use crate::{
    geometry::Point,
    outputs::tests::{MappedHarness, TestWindowSpec, headless_state_with},
    seat::events::{ButtonState, InputTime},
    serial::Serial,
};

#[derive(Default)]
struct PopupClient {
    popup_done: Arc<AtomicBool>,
    popup_configured: bool,
    toplevel_configured: bool,
    press_serial: Option<u32>,
}

macro_rules! ignore_dispatch {
    ($($ty:ty),+ $(,)?) => {
        $(
            impl Dispatch<$ty, ()> for PopupClient {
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

ignore_dispatch!(
    WlCompositor,
    WlShm,
    WlShmPool,
    WlBuffer,
    WlSurface,
    WlSeat,
    XdgPositioner,
    XdgToplevel,
);

impl Dispatch<WlRegistry, GlobalListContents> for PopupClient {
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

impl Dispatch<XdgWmBase, ()> for PopupClient {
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

impl Dispatch<XdgSurface, bool> for PopupClient {
    fn event(
        state: &mut Self,
        surface: &XdgSurface,
        event: xdg_surface::Event,
        is_popup: &bool,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            surface.ack_configure(serial);
            if *is_popup {
                state.popup_configured = true;
            } else {
                state.toplevel_configured = true;
            }
        }
    }
}

impl Dispatch<XdgPopup, ()> for PopupClient {
    fn event(
        state: &mut Self,
        _: &XdgPopup,
        event: xdg_popup::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if matches!(event, xdg_popup::Event::PopupDone) {
            state.popup_done.store(true, Ordering::SeqCst);
        }
    }
}

impl Dispatch<WlPointer, ()> for PopupClient {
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
            state.press_serial = Some(serial);
        }
    }
}

fn shm_buffer(shm: &WlShm, qh: &QueueHandle<PopupClient>, w: i32, h: i32) -> (WlShmPool, WlBuffer) {
    let stride = w * 4;
    let size = stride * h;
    let file = tempfile::tempfile().expect("shm tempfile");
    file.set_len(u64::try_from(size).expect("positive"))
        .expect("set shm len");
    let pool = shm.create_pool(file.as_fd(), size, qh, ());
    let buffer = pool.create_buffer(0, w, h, stride, Format::Xrgb8888, qh, ());
    (pool, buffer)
}

fn spawn_popup_client(
    client_stream: UnixStream,
    popup_done: Arc<AtomicBool>,
    stop_rx: mpsc::Receiver<()>,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let conn = Connection::from_socket(client_stream).expect("connection");
        let (globals, mut queue) = registry_queue_init::<PopupClient>(&conn).expect("registry");
        let qh = queue.handle();
        let mut client = PopupClient {
            popup_done,
            ..PopupClient::default()
        };
        let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("wl_compositor");
        let shm: WlShm = globals.bind(&qh, 1..=1, ()).expect("wl_shm");
        let wm_base: XdgWmBase = globals.bind(&qh, 1..=6, ()).expect("xdg_wm_base");
        let seat: WlSeat = globals.bind(&qh, 1..=9, ()).expect("wl_seat");
        let _pointer = seat.get_pointer(&qh, ());

        let surface = compositor.create_surface(&qh, ());
        let xdg_surface = wm_base.get_xdg_surface(&surface, &qh, false);
        let _toplevel = xdg_surface.get_toplevel(&qh, ());
        surface.commit();
        while !client.toplevel_configured {
            queue.blocking_dispatch(&mut client).expect("dispatch");
        }
        let (_pool, buf) = shm_buffer(&shm, &qh, 200, 150);
        surface.attach(Some(&buf), 0, 0);
        surface.commit();
        conn.flush().expect("flush");

        while client.press_serial.is_none() {
            queue.blocking_dispatch(&mut client).expect("wait press");
        }
        let serial = client.press_serial.expect("press serial");
        let pos = wm_base.create_positioner(&qh, ());
        pos.set_size(80, 60);
        pos.set_anchor_rect(10, 10, 20, 20);
        let popup_wl = compositor.create_surface(&qh, ());
        let popup_xdg = wm_base.get_xdg_surface(&popup_wl, &qh, true);
        let popup = popup_xdg.get_popup(Some(&xdg_surface), &pos, &qh, ());
        popup.grab(&seat, serial);
        popup_wl.commit();
        while !client.popup_configured {
            queue
                .blocking_dispatch(&mut client)
                .expect("wait popup cfg");
        }
        let (_ppool, pbuf) = shm_buffer(&shm, &qh, 80, 60);
        popup_wl.attach(Some(&pbuf), 0, 0);
        popup_wl.commit();
        conn.flush().expect("flush popup");

        while stop_rx.try_recv().is_err() {
            let _ = queue.dispatch_pending(&mut client);
            if let Some(guard) = conn.prepare_read() {
                let _ = guard.read();
            }
            let _ = queue.dispatch_pending(&mut client);
            thread::sleep(Duration::from_millis(5));
        }
    })
}

#[test]
fn show_desktop_cancels_active_window_grab() {
    let (mut event_loop, mut state) = headless_state_with(1, (800, 600), false);
    let (client, ids) =
        MappedHarness::spawn(&mut state, &mut event_loop, vec![TestWindowSpec::default()]);
    let id = ids[0];
    state.start_move(id, Serial::from(1), Point::from((100.0, 100.0)), false);
    assert!(state.seat.pointer.is_grabbed());

    state.toggle_show_desktop();

    assert!(state.shell.window(id).expect("window").aside);
    assert!(
        !state.seat.pointer.is_grabbed(),
        "show_desktop_on must cancel active window grabs"
    );
    drop(client);
}

#[test]
fn show_desktop_dismisses_grabbing_popup() {
    let (mut event_loop, mut state) = headless_state_with(1, (800, 600), false);
    let (server, client_stream) = UnixStream::pair().expect("socket pair");
    state.add_client(server);

    let popup_done = Arc::new(AtomicBool::new(false));
    let (stop_tx, stop_rx) = mpsc::channel::<()>();
    let handle = spawn_popup_client(client_stream, Arc::clone(&popup_done), stop_rx);

    for _ in 0..100 {
        let _ = event_loop.dispatch(Some(Duration::from_millis(10)), &mut state);
        let _ = state.display.flush_clients();
        if state.shell.windows.iter().any(|window| window.mapped) {
            break;
        }
    }
    let window = state.shell.windows.first().expect("mapped window");
    let center = (
        f64::from(window.location.x + window.frame().size.w / 2),
        f64::from(window.location.y + window.frame().size.h / 2),
    );
    state.pointer_moved(Point::from(center), InputTime::now());
    state.pointer_button(0x110, ButtonState::Pressed, InputTime::now());
    let _ = state.display.flush_clients();

    for _ in 0..100 {
        let _ = event_loop.dispatch(Some(Duration::from_millis(10)), &mut state);
        let _ = state.display.flush_clients();
        if state.open_menus().is_some() {
            break;
        }
    }
    assert!(state.open_menus().is_some(), "menu grab should be active");

    state.toggle_show_desktop();
    let _ = state.display.flush_clients();

    assert!(
        state.open_menus().is_none(),
        "show_desktop_on must release PointerGrab::Menus"
    );
    for _ in 0..40 {
        if popup_done.load(Ordering::SeqCst) {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    assert!(
        popup_done.load(Ordering::SeqCst),
        "show_desktop_on must send popup_done to grabbing popups"
    );

    let _ = stop_tx.send(());
    let _ = handle.join();
}
