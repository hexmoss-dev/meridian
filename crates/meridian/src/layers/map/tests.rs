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
