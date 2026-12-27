use std::{os::unix::net::UnixStream, sync::mpsc, thread, time::Duration};

use wayland_client::{
    Connection, Dispatch, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_compositor::WlCompositor, wl_registry::WlRegistry,
        wl_surface::WlSurface as ClientSurface,
    },
};
use wayland_protocols::xdg::{
    shell::client::{
        xdg_surface::{self, XdgSurface},
        xdg_toplevel::XdgToplevel,
        xdg_wm_base::{self, XdgWmBase},
    },
    toplevel_tag::v1::client::xdg_toplevel_tag_manager_v1::XdgToplevelTagManagerV1,
};

use super::tag_of;
use crate::outputs::tests::headless_state_with;

struct TagClient;

macro_rules! ignore_tag_dispatch {
    ($($ty:ty),+ $(,)?) => {
        $(
            impl Dispatch<$ty, ()> for TagClient {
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

ignore_tag_dispatch!(
    WlCompositor,
    ClientSurface,
    XdgToplevel,
    XdgToplevelTagManagerV1,
);

impl Dispatch<WlRegistry, GlobalListContents> for TagClient {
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

impl Dispatch<XdgWmBase, ()> for TagClient {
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

impl Dispatch<XdgSurface, ()> for TagClient {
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

#[test]
fn oversized_toplevel_tag_is_bounded_on_utf8_boundary() {
    let (mut event_loop, mut state) = headless_state_with(1, (800, 600), false);
    let (server, client_stream) = UnixStream::pair().expect("socket pair");
    state.add_client(server);
    let (done_tx, done_rx) = mpsc::channel::<()>();
    let (stop_tx, stop_rx) = mpsc::channel::<()>();

    let handle = thread::spawn(move || {
        let conn = Connection::from_socket(client_stream).expect("conn");
        let (globals, mut queue) = registry_queue_init::<TagClient>(&conn).expect("reg");
        let qh = queue.handle();
        let mut client = TagClient;
        let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("comp");
        let wm_base: XdgWmBase = globals.bind(&qh, 1..=6, ()).expect("wm");
        let tags: XdgToplevelTagManagerV1 = globals.bind(&qh, 1..=1, ()).expect("tags");

        let surface = compositor.create_surface(&qh, ());
        let xdg = wm_base.get_xdg_surface(&surface, &qh, ());
        let toplevel = xdg.get_toplevel(&qh, ());
        tags.set_toplevel_tag(&toplevel, "é".repeat(200));
        surface.commit();
        queue.roundtrip(&mut client).expect("roundtrip");
        let _ = done_tx.send(());
        let _ = stop_rx.recv();
    });

    for _ in 0..100 {
        let _ = event_loop.dispatch(Some(Duration::from_millis(10)), &mut state);
        let _ = state.display.flush_clients();
        if done_rx.try_recv().is_ok() {
            break;
        }
    }
    let surface = state
        .shell
        .windows
        .first()
        .expect("toplevel window")
        .wl_surface()
        .clone();
    let stored = tag_of(&surface);
    assert!(
        stored.len() <= 256,
        "xdg_toplevel_tag must be bounded to 256 bytes, got {} bytes",
        stored.len()
    );
    assert_ne!(stored, "");

    let _ = stop_tx.send(());
    let _ = handle.join();
}
