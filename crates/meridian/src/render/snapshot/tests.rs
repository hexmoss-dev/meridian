use super::*;
use crate::{
    outputs::{Mode, PhysicalProperties, Subpixel},
    settings::{Shading, Wallpaper},
    workspaces::SCRATCHPAD,
};

#[test]
fn workspace_thumbnail_scales_whole_wallpaper_to_target_size() {
    let mut renderer = renderer::open_test_software();
    let output = Output::new(
        "TEST-THUMB".to_owned(),
        PhysicalProperties {
            size: (0, 0).into(),
            subpixel: Subpixel::Unknown,
            make: String::new(),
            model: String::new(),
            serial_number: String::new(),
        },
    );
    let mode = Mode {
        size: (800, 400).into(),
        refresh: 60_000,
    };
    output.add_mode(mode);
    output.set_preferred(mode);
    output.change_current_state(Some(mode), Some(Transform::Normal), Some(1.0), None);

    let mut shell = Shell::default();
    shell.outputs.push(output.clone());
    shell.wallpaper.look = Wallpaper {
        primary: [0.0, 0.0, 0.0, 1.0],
        secondary: [1.0, 0.0, 0.0, 1.0],
        shading: Shading::Vertical,
        ..Wallpaper::default()
    };

    let thumb_size: Size<i32, Physical> = (80, 40).into();
    let target = renderer::texture(&mut renderer, "thumbnail", (80, 40)).expect("target");
    let assets = Assets::default();
    workspace(
        &mut renderer,
        &assets,
        &mut shell,
        &output,
        SCRATCHPAD,
        &[],
        &target,
    )
    .expect("record workspace thumbnail");
    renderer.flush().expect("flush thumbnail");

    let image = renderer::read(&mut renderer, &target, Rectangle::from_size(thumb_size))
        .expect("read thumbnail pixels");
    let pixel = |x: usize, y: usize| {
        let at = (y * 80 + x) * 4;
        &image.pixels[at..at + 4]
    };
    let top = pixel(40, 2);
    let bottom = pixel(40, 38);
    assert!(
        top[0] < 40,
        "top of vertical black->red thumbnail should stay dark, got {top:?}"
    );
    assert!(
        bottom[0] > 200,
        "bottom of vertical black->red thumbnail should show red bottom of wallpaper, got {bottom:?}"
    );
}

#[test]
fn workspace_thumbnail_paints_at_native_output_scale_and_downscales_on_rotated_output() {
    let mut renderer = renderer::open_test_software();
    let output = Output::new(
        "TEST-ROTATED-THUMB".to_owned(),
        PhysicalProperties {
            size: (0, 0).into(),
            subpixel: Subpixel::Unknown,
            make: String::new(),
            model: String::new(),
            serial_number: String::new(),
        },
    );
    // Portrait hardware panel rotated 270° to upright 1600x800 physical @ 2.0x.
    let mode = Mode {
        size: (800, 1600).into(),
        refresh: 60_000,
    };
    output.add_mode(mode);
    output.set_preferred(mode);
    output.change_current_state(Some(mode), Some(Transform::_270), Some(2.0), None);

    let mut shell = Shell::default();
    shell.outputs.push(output.clone());
    shell.wallpaper.look = Wallpaper {
        primary: [0.0, 0.0, 0.0, 1.0],
        secondary: [0.0, 0.0, 1.0, 1.0],
        shading: Shading::Vertical,
        ..Wallpaper::default()
    };

    let thumb_size: Size<i32, Physical> = (160, 80).into();
    let assets = Assets::default();
    let (elements, drawn_size) =
        workspace_elements(&mut renderer, &assets, &mut shell, &output, SCRATCHPAD, &[]);
    assert_eq!(
        drawn_size,
        Size::from((1600, 800)),
        "workspace thumbnail must paint in upright native output coordinates to reuse window caches"
    );
    assert_eq!(
        elements[0].geometry,
        Rectangle::from_size(Size::from((1600, 800)))
    );

    let target = renderer::texture(&mut renderer, "rot-thumb", (160, 80)).expect("target");
    workspace(
        &mut renderer,
        &assets,
        &mut shell,
        &output,
        SCRATCHPAD,
        &[],
        &target,
    )
    .expect("record rotated workspace thumbnail");
    renderer.flush().expect("flush rotated thumbnail");

    let image = renderer::read(&mut renderer, &target, Rectangle::from_size(thumb_size))
        .expect("read rotated thumbnail pixels");
    let pixel = |x: usize, y: usize| {
        let at = (y * 160 + x) * 4;
        &image.pixels[at..at + 4]
    };
    assert!(
        pixel(80, 2)[2] < 40,
        "top should stay dark: {:?}",
        pixel(80, 2)
    );
    assert!(
        pixel(80, 77)[2] > 200,
        "bottom should show blue bottom of wallpaper: {:?}",
        pixel(80, 77)
    );
}

#[test]
fn punch_out_backdrops_carves_floor_under_sidebar_while_keeping_foreground_and_corners() {
    let win_rect = Rectangle::<f64, Physical>::new((20.0, 20.0).into(), (480.0, 280.0).into());
    let hole = Rectangle::<i32, Physical>::new((20, 20).into(), (240, 280).into());
    let inner_holes: Vec<_> = straight_interior_rects(win_rect, [16.0; 4], false)
        .into_iter()
        .filter_map(|strip| strip.intersection(hole))
        .collect();
    let collected = vec![CollectedPane {
        marker: 1,
        content_floor: 3,
        hole,
        inner_holes,
        pane: BackdropPane {
            rect: Rectangle::new((0.0, 0.0).into(), (240.0, 280.0).into()),
            radii: [0.0; 4],
            opacity: 1.0,
            contrast: Contrast::None,
            frost: 4,
        },
        clip: Some((
            Rectangle::new((0.0, 0.0).into(), (480.0, 280.0).into()),
            [16.0; 4],
        )),
    }];

    let fg_id = Id::new();
    let marker_id = Id::new();
    let floor_id = Id::new();
    let content_floor_id = Id::new();
    let corner_border_id = Id::new();

    let mut floor = Element::new(
        floor_id,
        Rectangle::new((20, 20).into(), (480, 280).into()),
        Draw::Solid([0.1, 0.1, 0.1, 1.0]),
    );
    floor.opaque = vec![floor.geometry];

    let elements = vec![
        Element::new(fg_id, hole, Draw::Solid([0.1, 0.1, 0.1, 0.25])),
        Element::new(
            marker_id,
            Rectangle::new((20, 20).into(), (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        floor,
        Element::new(
            content_floor_id,
            Rectangle::new((20, 20).into(), (0, 0).into()),
            Draw::Solid([0.0; 4]),
        ),
        Element::new(
            corner_border_id,
            Rectangle::new((18, 18).into(), (20, 20).into()),
            Draw::Solid([0.0, 0.0, 0.0, 0.5]),
        ),
    ];

    let punched = punch_out_backdrops(elements, &collected);
    let fg = punched.iter().find(|el| el.id == fg_id).expect("fg kept");
    assert_eq!(fg.area(), Some(hole));
    assert!(punched.iter().any(|el| el.id == marker_id));
    assert!(punched.iter().any(|el| el.id == content_floor_id));

    let floor_pieces: Vec<_> = punched
        .iter()
        .filter(|el| el.id == floor_id)
        .filter_map(Element::area)
        .collect();
    assert_eq!(
        floor_pieces,
        vec![Rectangle::new((260, 20).into(), (240, 280).into())],
        "floor under behind_window sidebar must be removed while keeping right page intact"
    );
    let floor_el = punched.iter().find(|el| el.id == floor_id).unwrap();
    assert_eq!(
        floor_el.opaque,
        vec![Rectangle::new((260, 20).into(), (240, 280).into())]
    );

    let corner = punched
        .iter()
        .find(|el| el.id == corner_border_id)
        .expect("curved corner border/shadow must not be clipped out");
    assert_eq!(
        corner.area(),
        Some(Rectangle::new((18, 18).into(), (20, 20).into()))
    );
}

mod dmabuf_window {
    use std::{
        os::{
            fd::{AsFd as _, OwnedFd},
            unix::net::UnixStream,
        },
        sync::mpsc,
        thread,
    };

    use meridian_kms::Format;
    use wayland_client::{
        Connection, Dispatch, Proxy, QueueHandle,
        globals::{GlobalListContents, registry_queue_init},
        protocol::{
            wl_buffer::WlBuffer, wl_compositor::WlCompositor, wl_registry::WlRegistry,
            wl_surface::WlSurface,
        },
    };
    use wayland_protocols::{
        wp::linux_dmabuf::zv1::client::{
            zwp_linux_buffer_params_v1::{self, ZwpLinuxBufferParamsV1},
            zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
        },
        xdg::shell::client::{
            xdg_surface::{self, XdgSurface},
            xdg_toplevel::XdgToplevel,
            xdg_wm_base::{self, XdgWmBase},
        },
    };

    #[derive(Default)]
    struct Client;

    impl Dispatch<WlRegistry, GlobalListContents> for Client {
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

    macro_rules! noop_dispatch {
        ($($ty:ty),+ $(,)?) => {
            $(
                impl Dispatch<$ty, ()> for Client {
                    fn event(
                        _: &mut Self,
                        _: &$ty,
                        _: <$ty as Proxy>::Event,
                        (): &(),
                        _: &Connection,
                        _: &QueueHandle<Self>,
                    ) {
                    }
                }
            )+
        };
    }

    noop_dispatch!(
        WlCompositor,
        WlSurface,
        WlBuffer,
        XdgToplevel,
        ZwpLinuxDmabufV1,
        ZwpLinuxBufferParamsV1,
    );

    impl Dispatch<XdgWmBase, ()> for Client {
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

    impl Dispatch<XdgSurface, ()> for Client {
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

    pub(super) fn spawn(
        client_end: UnixStream,
        fd: OwnedFd,
        (stride, offset): (u32, u32),
        format: Format,
    ) -> (mpsc::Sender<()>, thread::JoinHandle<()>) {
        let (go_tx, go_rx) = mpsc::channel();
        let worker = thread::spawn(move || {
            let conn = Connection::from_socket(client_end).expect("connect");
            let (globals, mut queue) = registry_queue_init::<Client>(&conn).expect("init");
            let qh = queue.handle();
            let comp: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("comp");
            let wm: XdgWmBase = globals.bind(&qh, 1..=6, ()).expect("wm");
            let dmabuf_mgr: ZwpLinuxDmabufV1 = globals.bind(&qh, 2..=4, ()).expect("dmabuf");

            let surface = comp.create_surface(&qh, ());
            let xdg_surface = wm.get_xdg_surface(&surface, &qh, ());
            let toplevel = xdg_surface.get_toplevel(&qh, ());
            surface.commit();
            queue.roundtrip(&mut Client).expect("configure");

            let params = dmabuf_mgr.create_params(&qh, ());
            params.add(
                fd.as_fd(),
                0,
                offset,
                stride,
                (format.modifier >> 32) as u32,
                format.modifier as u32,
            );
            let buffer = params.create_immed(
                64,
                64,
                format.fourcc,
                zwp_linux_buffer_params_v1::Flags::empty(),
                &qh,
                (),
            );
            params.destroy();
            surface.attach(Some(&buffer), 0, 0);
            surface.damage_buffer(0, 0, 64, 64);
            surface.commit();
            queue.roundtrip(&mut Client).expect("map");

            let _ = go_rx.recv();
            drop((buffer, toplevel, xdg_surface, surface));
        });
        (go_tx, worker)
    }
}

#[test]
fn draw_picture_texture_batches_dmabuf_window_into_open_run() {
    use std::os::unix::net::UnixStream;

    use crate::handlers::tests::{headless_state, turn_until};

    let (mut event_loop, mut state) = headless_state(1, (320, 240), false);
    let Some(dmabuf) = state.backend.gpu_mut().picture_buffer((64, 64).into()) else {
        return;
    };
    let target = state
        .backend
        .gpu_mut()
        .target(&dmabuf)
        .expect("import dmabuf target");
    let paint = vec![Element::new(
        Id::new(),
        Rectangle::from_size((64, 64).into()),
        Draw::Solid([1.0, 0.0, 0.0, 1.0]),
    )];
    let ended = scene::draw_into(
        &mut state.backend.gpu_mut().renderer,
        &target,
        paint,
        (64, 64).into(),
        Transform::Normal,
        [0.0; 4],
    )
    .expect("paint dmabuf");
    ended.wait(None).expect("wait paint");
    drop(target);

    let plane = dmabuf.planes().first().expect("plane");
    let fd = plane.fd.try_clone().expect("clone plane fd");
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);
    let (go_tx, worker) = dmabuf_window::spawn(
        client_end,
        fd,
        (plane.stride, plane.offset),
        dmabuf.format(),
    );

    turn_until(&mut state, &mut event_loop, |state| {
        state
            .shell
            .windows
            .first()
            .is_some_and(|window| window.mapped)
    });
    let id = state.shell.windows[0].id;
    state.backend.gpu_mut().renderer.flush().expect("flush");
    state.backend.gpu_mut().renderer.cleanup();
    let _ = state.backend.gpu_mut().renderer.take_gpu_runs();
    assert!(!state.backend.gpu().renderer.running());

    let mut thumb = None;
    assert!(state.backend.gpu_mut().draw_picture_texture(
        &mut state.shell,
        id,
        (64, 64).into(),
        &mut thumb,
    ));
    assert!(
        !state.backend.gpu().renderer.running(),
        "draw_picture_texture must record into the open run without flushing per thumbnail"
    );

    state.backend.gpu_mut().renderer.flush().expect("flush");
    let thumb_tex = thumb.expect("thumbnail texture");
    let image = renderer::read(
        &mut state.backend.gpu_mut().renderer,
        &thumb_tex,
        Rectangle::from_size((64, 64).into()),
    )
    .expect("read thumbnail");
    let mid = ((32 * 64) + 32) * 4;
    assert!(
        image.pixels[mid] > 200 && image.pixels[mid + 1] < 30 && image.pixels[mid + 2] < 30,
        "flushed thumbnail must contain the red dmabuf window, got {:?}",
        &image.pixels[mid..mid + 4]
    );

    let _ = go_tx.send(());
    worker.join().expect("worker");
}
