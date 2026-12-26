use std::{os::unix::net::UnixStream, sync::mpsc, thread};

use wayland_client::{
    Connection, Dispatch, QueueHandle, delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_compositor::WlCompositor, wl_registry::WlRegistry, wl_surface::WlSurface},
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::{Layer as ClientLayer, ZwlrLayerShellV1},
    zwlr_layer_surface_v1::{self, ZwlrLayerSurfaceV1},
};

use super::{Layer, map_of};
use crate::{
    handlers::tests::{headless_state, turn_until},
    layers::stacked,
    on_screen_keyboard,
};

#[derive(Default)]
struct LayerClient {
    configured: usize,
}

impl Dispatch<WlRegistry, GlobalListContents> for LayerClient {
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

delegate_noop!(LayerClient: ignore WlCompositor);
delegate_noop!(LayerClient: ignore WlSurface);
delegate_noop!(LayerClient: ignore ZwlrLayerShellV1);

impl Dispatch<ZwlrLayerSurfaceV1, ()> for LayerClient {
    fn event(
        client: &mut Self,
        layer: &ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwlr_layer_surface_v1::Event::Configure { serial, .. } = event {
            layer.ack_configure(serial);
            client.configured += 1;
        }
    }
}

enum LayerCmd {
    MoveTopToOverlay,
    DestroySecond,
    Quit,
}

fn namespaces(map: &super::LayerMap, layer: Layer) -> Vec<String> {
    let slice: &[super::LayerSurface] = stacked(map, layer);
    slice
        .iter()
        .map(|surface| surface.namespace().to_owned())
        .collect()
}

#[test]
fn layer_map_stacked_orders_osk_above_others_and_tracks_restack_and_unmap() {
    let (mut event_loop, mut state) = headless_state(1, (640, 480), false);
    let output = state.shell.outputs[0].clone();

    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);
    let (cmd_tx, cmd_rx) = mpsc::channel();
    let client = thread::spawn(move || {
        let conn = Connection::from_socket(client_end).expect("connection");
        let (globals, mut queue) = registry_queue_init::<LayerClient>(&conn).expect("registry");
        let qh = queue.handle();
        let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("wl_compositor");
        let shell: ZwlrLayerShellV1 = globals.bind(&qh, 1..=4, ()).expect("layer_shell");

        let make = |layer: ClientLayer, namespace: &str| {
            let surface = compositor.create_surface(&qh, ());
            let ls = shell.get_layer_surface(&surface, None, layer, namespace.to_owned(), &qh, ());
            ls.set_size(100, 40);
            surface.commit();
            (surface, ls)
        };
        let osk = make(ClientLayer::Overlay, on_screen_keyboard::NAMESPACE);
        let first = make(ClientLayer::Overlay, "first");
        let mut second = Some(make(ClientLayer::Overlay, "second"));
        let top = make(ClientLayer::Top, "promoted");
        conn.flush().expect("flush initial layers");

        let mut data = LayerClient::default();
        while data.configured < 4 {
            queue.blocking_dispatch(&mut data).expect("configure");
        }

        while let Ok(cmd) = cmd_rx.recv() {
            match cmd {
                LayerCmd::MoveTopToOverlay => {
                    top.1.set_layer(ClientLayer::Overlay);
                    top.0.commit();
                    conn.flush().expect("flush promote");
                }
                LayerCmd::DestroySecond => {
                    if let Some((surface, ls)) = second.take() {
                        ls.destroy();
                        surface.destroy();
                        conn.flush().expect("flush destroy");
                    }
                }
                LayerCmd::Quit => break,
            }
        }
        drop((osk, first, second, top));
    });

    turn_until(&mut state, &mut event_loop, |_| {
        let map = map_of(&output);
        stacked(&map, Layer::Overlay).len() == 3 && stacked(&map, Layer::Top).len() == 1
    });
    assert_eq!(
        namespaces(&map_of(&output), Layer::Overlay),
        vec![on_screen_keyboard::NAMESPACE, "second", "first"]
    );
    assert_eq!(namespaces(&map_of(&output), Layer::Top), vec!["promoted"]);

    cmd_tx
        .send(LayerCmd::MoveTopToOverlay)
        .expect("send promote");
    turn_until(&mut state, &mut event_loop, |_| {
        let map = map_of(&output);
        stacked(&map, Layer::Overlay).len() == 4 && stacked(&map, Layer::Top).is_empty()
    });
    assert_eq!(
        namespaces(&map_of(&output), Layer::Overlay),
        vec![on_screen_keyboard::NAMESPACE, "promoted", "second", "first"]
    );

    cmd_tx.send(LayerCmd::DestroySecond).expect("send destroy");
    turn_until(&mut state, &mut event_loop, |_| {
        stacked(&map_of(&output), Layer::Overlay).len() == 3
    });
    assert_eq!(
        namespaces(&map_of(&output), Layer::Overlay),
        vec![on_screen_keyboard::NAMESPACE, "promoted", "first"]
    );

    let _ = cmd_tx.send(LayerCmd::Quit);
    client.join().expect("client thread");
}

#[derive(Default)]
struct FullLayerClient {
    configures: Vec<(u32, u32)>,
    last_serial: Option<u32>,
    closed: bool,
}

impl Dispatch<WlRegistry, GlobalListContents> for FullLayerClient {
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

delegate_noop!(FullLayerClient: ignore WlCompositor);
delegate_noop!(FullLayerClient: ignore WlSurface);
delegate_noop!(FullLayerClient: ignore ZwlrLayerShellV1);
delegate_noop!(FullLayerClient: ignore wayland_client::protocol::wl_shm::WlShm);
delegate_noop!(FullLayerClient: ignore wayland_client::protocol::wl_shm_pool::WlShmPool);
delegate_noop!(FullLayerClient: ignore wayland_client::protocol::wl_buffer::WlBuffer);

impl Dispatch<ZwlrLayerSurfaceV1, ()> for FullLayerClient {
    fn event(
        client: &mut Self,
        _: &ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_layer_surface_v1::Event::Configure {
                serial,
                width,
                height,
            } => {
                client.last_serial = Some(serial);
                client.configures.push((width, height));
            }
            zwlr_layer_surface_v1::Event::Closed => client.closed = true,
            _ => {}
        }
    }
}

#[test]
fn unmapped_layer_skips_premature_configure_and_remaps_cleanly() {
    use std::{io::Write as _, os::fd::AsFd};
    use wayland_client::protocol::wl_shm::{self, WlShm};
    use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_surface_v1::Anchor as ClientAnchor;

    let (mut event_loop, mut state) = headless_state(1, (640, 480), false);
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);
    let (done_tx, done_rx) = mpsc::channel();
    let client = thread::spawn(move || {
        let conn = Connection::from_socket(client_end).expect("connection");
        let (globals, mut queue) = registry_queue_init::<FullLayerClient>(&conn).expect("registry");
        let qh = queue.handle();
        let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("wl_compositor");
        let shm: WlShm = globals.bind(&qh, 1..=1, ()).expect("wl_shm");
        let shell: ZwlrLayerShellV1 = globals.bind(&qh, 1..=4, ()).expect("layer_shell");

        let surface = compositor.create_surface(&qh, ());
        let ls =
            shell.get_layer_surface(&surface, None, ClientLayer::Top, "overlay".into(), &qh, ());
        let all_edges =
            ClientAnchor::Top | ClientAnchor::Bottom | ClientAnchor::Left | ClientAnchor::Right;
        ls.set_anchor(all_edges);
        ls.set_size(0, 0);
        surface.commit();

        let mut data = FullLayerClient::default();
        queue.roundtrip(&mut data).expect("initial roundtrip");
        assert_eq!(data.configures, vec![(640, 480)]);
        ls.ack_configure(data.last_serial.take().expect("initial serial"));

        let byte_len = 640 * 480 * 4;
        let mut file = tempfile::tempfile().expect("shm file");
        file.write_all(&vec![0xFF_u8; byte_len as usize])
            .expect("write shm");
        let pool = shm.create_pool(file.as_fd(), byte_len, &qh, ());
        let buffer = pool.create_buffer(0, 640, 480, 640 * 4, wl_shm::Format::Argb8888, &qh, ());
        surface.attach(Some(&buffer), 0, 0);
        surface.commit();
        queue.roundtrip(&mut data).expect("map roundtrip");

        // Unmap: must not send a premature configure.
        surface.attach(None, 0, 0);
        surface.commit();
        queue.roundtrip(&mut data).expect("unmap roundtrip");
        let after_unmap = data.configures.len();

        // Remap with the same all-edge 0x0 request: must send a fresh configure.
        ls.set_anchor(all_edges);
        ls.set_size(0, 0);
        surface.commit();
        queue.roundtrip(&mut data).expect("remap roundtrip");
        let after_remap = data.configures.clone();
        done_tx
            .send((after_unmap, after_remap))
            .expect("send result");
        drop((buffer, pool, ls, surface));
    });

    let mut result = None;
    turn_until(&mut state, &mut event_loop, |_| {
        if let Ok(value) = done_rx.try_recv() {
            result = Some(value);
        }
        result.is_some()
    });
    client.join().expect("client finished");
    let (after_unmap, after_remap) = result.expect("result");
    assert_eq!(after_unmap, 1, "unmap must not send a premature configure");
    assert_eq!(
        after_remap,
        vec![(640, 480), (640, 480)],
        "remap initial commit must receive a fresh configure"
    );
}

#[test]
fn primary_layer_created_without_outputs_parks_until_output_added() {
    let (mut event_loop, mut state) = headless_state(1, (640, 480), false);
    let initial = state.shell.outputs[0].clone();
    state.remove_output(&initial).expect("remove sole output");
    assert_eq!(state.shell.outputs.len(), 0);

    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);
    let (committed_tx, committed_rx) = mpsc::channel();
    let (plug_tx, plug_rx) = mpsc::channel();
    let (done_tx, done_rx) = mpsc::channel();
    let client = thread::spawn(move || {
        let conn = Connection::from_socket(client_end).expect("connection");
        let (globals, mut queue) = registry_queue_init::<FullLayerClient>(&conn).expect("registry");
        let qh = queue.handle();
        let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("wl_compositor");
        let shell: ZwlrLayerShellV1 = globals.bind(&qh, 1..=4, ()).expect("layer_shell");

        let surface = compositor.create_surface(&qh, ());
        let ls = shell.get_layer_surface(&surface, None, ClientLayer::Top, "bar".into(), &qh, ());
        ls.set_size(120, 32);
        surface.commit();

        let mut data = FullLayerClient::default();
        queue.roundtrip(&mut data).expect("zero-output roundtrip");
        committed_tx.send(data.closed).expect("send closed state");

        plug_rx.recv().expect("wait for output plug");
        queue.roundtrip(&mut data).expect("post-plug roundtrip");
        done_tx
            .send((data.closed, data.configures))
            .expect("send final state");
        drop((ls, surface));
    });

    let mut closed_before_plug = None;
    turn_until(&mut state, &mut event_loop, |_| {
        if let Ok(closed) = committed_rx.try_recv() {
            closed_before_plug = Some(closed);
        }
        closed_before_plug.is_some()
    });
    assert_eq!(
        closed_before_plug,
        Some(false),
        "primary layer must be parked instead of closed when no outputs exist"
    );
    assert_eq!(state.shell.unplaced_layers.len(), 1);

    state
        .add_output(Some(crate::geometry::Size::from((640, 480))), None, None)
        .expect("add output");
    plug_tx.send(()).expect("notify output plugged");

    let mut final_state = None;
    turn_until(&mut state, &mut event_loop, |_| {
        if let Ok(value) = done_rx.try_recv() {
            final_state = Some(value);
        }
        final_state.is_some()
    });
    client.join().expect("client finished");
    let (closed, configures) = final_state.expect("final state");
    assert!(!closed);
    assert_eq!(configures, vec![(120, 32)]);
}

#[test]
fn negative_margin_exclusive_zone_clamps_usable_area_inside_output() {
    use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_surface_v1::Anchor as ClientAnchor;

    let (mut event_loop, mut state) = headless_state(1, (640, 480), false);
    let output = state.shell.outputs[0].clone();
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);
    let (done_tx, done_rx) = mpsc::channel();
    let (quit_tx, quit_rx) = mpsc::channel();
    let client = thread::spawn(move || {
        let conn = Connection::from_socket(client_end).expect("connection");
        let (globals, mut queue) = registry_queue_init::<FullLayerClient>(&conn).expect("registry");
        let qh = queue.handle();
        let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("wl_compositor");
        let shell: ZwlrLayerShellV1 = globals.bind(&qh, 1..=4, ()).expect("layer_shell");

        let surface = compositor.create_surface(&qh, ());
        let ls = shell.get_layer_surface(&surface, None, ClientLayer::Top, "neg".into(), &qh, ());
        ls.set_anchor(ClientAnchor::Top | ClientAnchor::Left | ClientAnchor::Right);
        ls.set_size(0, 40);
        ls.set_exclusive_zone(40);
        ls.set_margin(-100, 0, 0, 0);
        surface.commit();

        let mut data = FullLayerClient::default();
        queue.roundtrip(&mut data).expect("roundtrip");
        done_tx.send(()).expect("arranged");
        let _ = quit_rx.recv();
        drop((ls, surface));
    });

    turn_until(&mut state, &mut event_loop, |_| done_rx.try_recv().is_ok());
    let usable = map_of(&output).usable();
    assert!(
        usable.loc.y >= 0 && usable.size.h <= 480,
        "negative margin must not expand usable area past output: {usable:?}"
    );
    let _ = quit_tx.send(());
    client.join().expect("client finished");
}
