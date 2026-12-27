use std::{os::fd::AsFd, os::unix::net::UnixStream, sync::mpsc, thread, time::Duration};

use meridian_protocols::stream_workspace::client::{
    meridian_stream_workspace_v1::{self, MeridianStreamWorkspaceV1},
    meridian_stream_workspaces_v1::MeridianStreamWorkspacesV1,
};
use wayland_client::{
    Connection, Dispatch, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer::WlBuffer,
        wl_compositor::WlCompositor,
        wl_registry::WlRegistry,
        wl_shm::{Format, WlShm},
        wl_shm_pool::WlShmPool,
        wl_surface::WlSurface as ClientSurface,
    },
};
use wayland_protocols::xdg::shell::client::{
    xdg_surface::{self, XdgSurface},
    xdg_toplevel::XdgToplevel,
    xdg_wm_base::{self, XdgWmBase},
};

use crate::outputs::tests::headless_state_with;

#[derive(Default)]
struct StreamClient {
    configures: usize,
}

macro_rules! ignore_dispatch {
    ($($ty:ty),+ $(,)?) => {
        $(
            impl Dispatch<$ty, ()> for StreamClient {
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
    ClientSurface,
    XdgToplevel,
    MeridianStreamWorkspacesV1,
);

impl Dispatch<WlRegistry, GlobalListContents> for StreamClient {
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

impl Dispatch<XdgWmBase, ()> for StreamClient {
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

impl Dispatch<XdgSurface, ()> for StreamClient {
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
            state.configures += 1;
        }
    }
}

impl Dispatch<MeridianStreamWorkspaceV1, ()> for StreamClient {
    fn event(
        _: &mut Self,
        _: &MeridianStreamWorkspaceV1,
        _: meridian_stream_workspace_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

fn make_buffer(shm: &WlShm, qh: &QueueHandle<StreamClient>) -> (WlShmPool, WlBuffer) {
    let size = 200 * 150 * 4;
    let file = tempfile::tempfile().expect("shm file");
    file.set_len(size as u64).expect("set len");
    let pool = shm.create_pool(file.as_fd(), size, qh, ());
    let buf = pool.create_buffer(0, 200, 150, 200 * 4, Format::Xrgb8888, qh, ());
    (pool, buf)
}

#[test]
fn stream_surface_unmapped_migrates_sibling_windows_off_removed_workspace() {
    let (mut event_loop, mut state) = headless_state_with(1, (800, 600), false);
    let (server, client_stream) = UnixStream::pair().expect("socket pair");
    state.add_client(server);
    let (stop_tx, stop_rx) = mpsc::channel::<()>();

    let handle = thread::spawn(move || {
        let conn = Connection::from_socket(client_stream).expect("conn");
        let (globals, mut queue) = registry_queue_init::<StreamClient>(&conn).expect("registry");
        let qh = queue.handle();
        let mut client = StreamClient::default();
        let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("wl_compositor");
        let shm: WlShm = globals.bind(&qh, 1..=1, ()).expect("wl_shm");
        let wm_base: XdgWmBase = globals.bind(&qh, 1..=6, ()).expect("xdg_wm_base");
        let streams: MeridianStreamWorkspacesV1 =
            globals.bind(&qh, 1..=1, ()).expect("stream_workspaces");

        let s1 = compositor.create_surface(&qh, ());
        let x1 = wm_base.get_xdg_surface(&s1, &qh, ());
        let t1 = x1.get_toplevel(&qh, ());
        let _sw = streams.get_stream_workspace(&t1, "remote".to_owned(), &qh, ());
        s1.commit();

        let s2 = compositor.create_surface(&qh, ());
        let x2 = wm_base.get_xdg_surface(&s2, &qh, ());
        let _t2 = x2.get_toplevel(&qh, ());
        s2.commit();

        while client.configures < 2 {
            queue.blocking_dispatch(&mut client).expect("configure");
        }
        let (_p1, b1) = make_buffer(&shm, &qh);
        s1.attach(Some(&b1), 0, 0);
        s1.commit();
        let (_p2, b2) = make_buffer(&shm, &qh);
        s2.attach(Some(&b2), 0, 0);
        s2.commit();
        queue.roundtrip(&mut client).expect("mapped");
        let _ = stop_rx.recv();
    });

    for _ in 0..100 {
        let _ = event_loop.dispatch(Some(Duration::from_millis(10)), &mut state);
        let _ = state.display.flush_clients();
        if state.shell.windows.iter().filter(|w| w.mapped).count() == 2 {
            break;
        }
    }
    let stream_ws = state.shell.streams.list[0]
        .workspace
        .expect("stream workspace assigned");
    let stream_surface = state.shell.streams.list[0].surface.clone();
    let sibling_id = state
        .shell
        .windows
        .iter()
        .find(|window| window.wl_surface() != &stream_surface)
        .expect("sibling window")
        .id;
    state
        .shell
        .window_mut(sibling_id)
        .expect("sibling")
        .workspace = stream_ws;

    state.stream_surface_unmapped(&stream_surface);

    let sibling_ws = state.shell.window(sibling_id).expect("sibling").workspace;
    assert_ne!(
        sibling_ws, stream_ws,
        "sibling window must not remain on the removed stream workspace"
    );
    assert!(
        state.shell.workspaces.row_of(sibling_ws).is_some(),
        "sibling window must move onto a live workspace row"
    );

    let _ = stop_tx.send(());
    let _ = handle.join();
}
