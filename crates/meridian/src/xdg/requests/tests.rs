use std::{os::unix::net::UnixStream, sync::mpsc, thread};

use wayland_client::{
    Connection, Dispatch, QueueHandle, delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_compositor::WlCompositor, wl_registry::WlRegistry, wl_surface::WlSurface},
};
use wayland_protocols::xdg::shell::client::{
    xdg_popup::{self, XdgPopup},
    xdg_positioner::{self, ConstraintAdjustment, XdgPositioner},
    xdg_surface::{self, XdgSurface},
    xdg_wm_base::{self, XdgWmBase},
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::{Layer as ClientLayer, ZwlrLayerShellV1},
    zwlr_layer_surface_v1::{self, Anchor as ClientAnchor, ZwlrLayerSurfaceV1},
};

use super::*;
use crate::{
    handlers::tests::{headless_state, turn_until},
    layers::map_of,
};

#[derive(Default)]
struct LayerPopupClient {
    popup_rect: Option<(i32, i32, i32, i32)>,
}

impl Dispatch<WlRegistry, GlobalListContents> for LayerPopupClient {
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

delegate_noop!(LayerPopupClient: ignore WlCompositor);
delegate_noop!(LayerPopupClient: ignore WlSurface);
delegate_noop!(LayerPopupClient: ignore ZwlrLayerShellV1);
delegate_noop!(LayerPopupClient: ignore XdgPositioner);

impl Dispatch<XdgWmBase, ()> for LayerPopupClient {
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

impl Dispatch<ZwlrLayerSurfaceV1, ()> for LayerPopupClient {
    fn event(
        _: &mut Self,
        layer: &ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwlr_layer_surface_v1::Event::Configure { serial, .. } = event {
            layer.ack_configure(serial);
        }
    }
}

impl Dispatch<XdgSurface, ()> for LayerPopupClient {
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

impl Dispatch<XdgPopup, ()> for LayerPopupClient {
    fn event(
        client: &mut Self,
        _: &XdgPopup,
        event: xdg_popup::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_popup::Event::Configure {
            x,
            y,
            width,
            height,
        } = event
        {
            client.popup_rect = Some((x, y, width, height));
        }
    }
}

fn create_layer(
    compositor: &WlCompositor,
    shell: &ZwlrLayerShellV1,
    qh: &QueueHandle<LayerPopupClient>,
    namespace: &str,
    anchor: ClientAnchor,
    size: (u32, u32),
    zone: i32,
) -> (WlSurface, ZwlrLayerSurfaceV1) {
    let surface = compositor.create_surface(qh, ());
    let layer = shell.get_layer_surface(&surface, None, ClientLayer::Top, namespace.into(), qh, ());
    layer.set_anchor(anchor);
    layer.set_size(size.0, size.1);
    layer.set_exclusive_zone(zone);
    surface.commit();
    (surface, layer)
}

fn open_corner_popup(
    compositor: &WlCompositor,
    wm_base: &XdgWmBase,
    panel: &ZwlrLayerSurfaceV1,
    qh: &QueueHandle<LayerPopupClient>,
) -> (WlSurface, XdgSurface, XdgPopup) {
    let surface = compositor.create_surface(qh, ());
    let xdg_surface = wm_base.get_xdg_surface(&surface, qh, ());
    let positioner = wm_base.create_positioner(qh, ());
    positioner.set_size(200, 120);
    positioner.set_anchor_rect(760, 4, 36, 24);
    positioner.set_anchor(xdg_positioner::Anchor::Bottom);
    positioner.set_gravity(xdg_positioner::Gravity::Bottom);
    positioner.set_offset(0, 12);
    positioner.set_constraint_adjustment(
        ConstraintAdjustment::SlideX
            | ConstraintAdjustment::SlideY
            | ConstraintAdjustment::ResizeX
            | ConstraintAdjustment::ResizeY,
    );
    let popup = xdg_surface.get_popup(None, &positioner, qh, ());
    panel.get_popup(&popup);
    positioner.destroy();
    surface.commit();
    (surface, xdg_surface, popup)
}

fn spawn_layer_popup_client(
    client_end: UnixStream,
    done_tx: mpsc::Sender<(i32, i32, i32, i32)>,
    quit_rx: mpsc::Receiver<()>,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let conn = Connection::from_socket(client_end).expect("connection");
        let (globals, mut queue) =
            registry_queue_init::<LayerPopupClient>(&conn).expect("registry");
        let qh = queue.handle();
        let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("wl_compositor");
        let shell: ZwlrLayerShellV1 = globals.bind(&qh, 1..=4, ()).expect("layer_shell");
        let wm_base: XdgWmBase = globals.bind(&qh, 1..=6, ()).expect("xdg_wm_base");

        let panel = create_layer(
            &compositor,
            &shell,
            &qh,
            "panel",
            ClientAnchor::Top | ClientAnchor::Left | ClientAnchor::Right,
            (0, 32),
            32,
        );
        let bottom_dock = create_layer(
            &compositor,
            &shell,
            &qh,
            "dock-bottom",
            ClientAnchor::Bottom | ClientAnchor::Left | ClientAnchor::Right,
            (0, 60),
            0,
        );
        let left_dock = create_layer(
            &compositor,
            &shell,
            &qh,
            "dock-left",
            ClientAnchor::Left | ClientAnchor::Top | ClientAnchor::Bottom,
            (60, 0),
            60,
        );

        let mut data = LayerPopupClient::default();
        queue.roundtrip(&mut data).expect("layer roundtrip");
        let popup = open_corner_popup(&compositor, &wm_base, &panel.1, &qh);
        queue.roundtrip(&mut data).expect("popup roundtrip");
        done_tx
            .send(data.popup_rect.expect("popup configured"))
            .expect("send popup rect");
        let _ = quit_rx.recv();
        drop((popup, left_dock, bottom_dock, panel));
    })
}

#[test]
fn layer_popup_area_insets_free_display_edges_and_keeps_corner_popups_off_border() {
    let (mut event_loop, mut state) = headless_state(1, (800, 600), false);
    let output = state.shell.outputs[0].clone();
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);
    let (done_tx, done_rx) = mpsc::channel();
    let (quit_tx, quit_rx) = mpsc::channel();
    let client = spawn_layer_popup_client(client_end, done_tx, quit_rx);

    let mut popup_rect = None;
    turn_until(&mut state, &mut event_loop, |_| {
        if let Ok(rect) = done_rx.try_recv() {
            popup_rect = Some(rect);
        }
        popup_rect.is_some()
    });
    let popup_rect = popup_rect.expect("popup rect");

    let (panel_layer, bottom_dock_layer, left_dock_layer) = {
        let map = map_of(&output);
        let find_layer = |ns: &str| {
            map.stacked(Layer::Top)
                .iter()
                .find(|layer| layer.namespace() == ns)
                .cloned()
                .expect(ns)
        };
        (
            find_layer("panel"),
            find_layer("dock-bottom"),
            find_layer("dock-left"),
        )
    };
    let panel_area = layer_popup_area(&output, &panel_layer);
    let bottom_dock_area = layer_popup_area(&output, &bottom_dock_layer);
    let left_dock_area = layer_popup_area(&output, &left_dock_layer);

    assert_eq!(
        panel_area,
        Rectangle::new((12, 32).into(), (776, 556).into()),
        "top-bar popup area must inset left, right, and bottom edges by 12 px"
    );
    assert_eq!(
        bottom_dock_area,
        Rectangle::new((72, 44).into(), (716, 556).into()),
        "bottom dock popup area must inset left, right, and top edges without shifting bottom"
    );
    assert_eq!(
        left_dock_area,
        Rectangle::new((60, 44).into(), (728, 544).into()),
        "left dock popup area must inset top (below top bar), right, and bottom edges"
    );
    assert_eq!(
        popup_rect,
        (588, 40, 200, 120),
        "right-edge panel popup must stop 12 px inside the display border"
    );

    let _ = quit_tx.send(());
    client.join().expect("client finished");
}

#[test]
fn inset_layer_popup_area_keeps_positive_dimensions_on_narrow_outputs() {
    let tiny = Rectangle::new((0, 0).into(), (20, 10).into());
    let inset = inset_layer_popup_area(tiny, Anchor::Top | Anchor::Left | Anchor::Right, 12);
    assert_eq!(inset, Rectangle::new((9, 0).into(), (1, 1).into()));

    let single = Rectangle::new((5, 7).into(), (1, 1).into());
    assert_eq!(
        inset_layer_popup_area(single, Anchor::empty(), 12),
        Rectangle::new((5, 7).into(), (1, 1).into())
    );
}
