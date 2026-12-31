use super::*;

#[test]
fn a_frame_outline_follows_continuous_and_simple_corners() {
    let mut renderer = gpu::open(None, false).expect("a GPU");
    let edits = framed(
        Frame {
            room: 40,
            radius: 30.0,
            active: true,
            dark: false,
        },
        (200, 200),
        120,
    );
    // Only the one-pixel outline around the frame, without the blurred
    // layers under it.
    let mut bytes = Vec::new();
    for edit in edits {
        let edit = match edit {
            Edit::Children { group, .. } => Edit::Children {
                group,
                children: vec![NodeId(NonZeroU32::new(4).expect("outline id"))],
            },
            other => other,
        };
        edit.write_within_limits(&mut bytes);
    }
    let mut model = Model::default();
    let now = Instant::now();
    model.apply(&bytes, now, Pace::default());
    let resources = Resources::default();
    let glyphs = Glyphs::default();
    let icons = Icons::default();
    let raster = RefCell::default();
    let size = Size::from((200, 200));
    let draw_outline = |renderer: &mut Renderer, model: &mut Model, simple: bool| {
        renderer.simple_corners = simple;
        let painting = Painting {
            now,
            target: &Target::SDR,
            area: Some(Rectangle::from_size(size)),
            glyphs: &glyphs,
            icons: &icons,
            raster: &raster,
            shape: None,
            stretch: Scale::from(1.0),
            stretch_resolution: 1.0,
            display: false,
            defer_glass_corners: false,
        };
        let spot = Spot {
            origin: Point::default(),
            scale: Scale::from(1.0),
            alpha: 1.0,
        };
        let elements = canvas::elements(model, &resources, renderer, spot, painting);
        let target =
            gpu::texture_of(renderer, "outline", DrmFourcc::Argb8888, (200, 200)).expect("tex");
        scene::draw_into(renderer, &target, elements, size, Transform::Normal, CLEAR)
            .expect("drawn");
        renderer
            .read(
                &target,
                Region {
                    x: 0,
                    y: 0,
                    width: 200,
                    height: 200,
                },
            )
            .expect("read")
            .stored()
            .expect("stored")
            .to_vec()
    };
    let continuous = draw_outline(&mut renderer, &mut model, false);
    let simple = draw_outline(&mut renderer, &mut model, true);
    let alpha = |pixels: &[u8], x: usize, y: usize| pixels[(y * 200 + x) * 4 + 3];
    // Along the straight middle of the top edge (y = 39), both draw the
    // full outline; 26 pixels in from x = 40 (x = 66), the continuous
    // curve bends well below a circular arc of 31.
    assert_eq!(alpha(&continuous, 100, 39), alpha(&simple, 100, 39));
    assert!(
        alpha(&continuous, 66, 39) * 2 <= alpha(&simple, 66, 39),
        "continuous {}, simple {}",
        alpha(&continuous, 66, 39),
        alpha(&simple, 66, 39)
    );
}

fn run_compositor_stub(mut stream: std::os::unix::net::UnixStream) {
    use std::io::{Read, Write};

    let mut header = [0_u8; 8];
    let mut payload = Vec::new();
    while stream.read_exact(&mut header).is_ok() {
        let object = u32::from_ne_bytes([header[0], header[1], header[2], header[3]]);
        let word = u32::from_ne_bytes([header[4], header[5], header[6], header[7]]);
        let size = (word >> 16) as usize;
        let opcode = word & 0xFFFF;
        if size < 8 {
            break;
        }
        payload.resize(size - 8, 0);
        if stream.read_exact(&mut payload).is_err() {
            break;
        }
        if object == 1 && opcode == 1 && payload.len() >= 4 {
            let reg = u32::from_ne_bytes([payload[0], payload[1], payload[2], payload[3]]);
            let mut send_global = |name: u32, iface: &str, version: u32| {
                let str_len = iface.len() + 1;
                let padded = (str_len + 3) & !3;
                let msg_size = u32::try_from(8 + 4 + 4 + padded + 4).expect("global size");
                let mut msg = Vec::with_capacity(msg_size as usize);
                msg.extend_from_slice(&reg.to_ne_bytes());
                msg.extend_from_slice(&(msg_size << 16).to_ne_bytes());
                msg.extend_from_slice(&name.to_ne_bytes());
                msg.extend_from_slice(&u32::try_from(str_len).expect("str len").to_ne_bytes());
                msg.extend_from_slice(iface.as_bytes());
                msg.resize(msg.len() + (padded - iface.len()), 0);
                msg.extend_from_slice(&version.to_ne_bytes());
                let _ = stream.write_all(&msg);
            };
            send_global(1, "wl_compositor", 4);
            send_global(2, "wl_shm", 1);
            send_global(3, "wp_viewporter", 1);
        } else if object == 1 && opcode == 0 && payload.len() >= 4 {
            let cb = u32::from_ne_bytes([payload[0], payload[1], payload[2], payload[3]]);
            let mut reply = Vec::with_capacity(24);
            reply.extend_from_slice(&cb.to_ne_bytes());
            reply.extend_from_slice(&(12_u32 << 16).to_ne_bytes());
            reply.extend_from_slice(&0_u32.to_ne_bytes());
            reply.extend_from_slice(&1_u32.to_ne_bytes());
            reply.extend_from_slice(&((12_u32 << 16) | 1).to_ne_bytes());
            reply.extend_from_slice(&cb.to_ne_bytes());
            let _ = stream.write_all(&reply);
        }
    }
}

struct JoinOnDrop(Option<std::thread::JoinHandle<()>>);

impl Drop for JoinOnDrop {
    fn drop(&mut self) {
        if let Some(handle) = self.0.take() {
            let _ = handle.join();
        }
    }
}

struct DrawingHarness {
    drawing: OwnDrawing,
    _queue: wayland_client::EventQueue<Heard>,
    _connection: Connection,
    _server: JoinOnDrop,
}

impl DrawingHarness {
    fn new() -> Self {
        Self::open(None)
    }

    fn open(node: Option<u64>) -> Self {
        let (client, server_sock) = std::os::unix::net::UnixStream::pair().expect("socket pair");
        let server = std::thread::spawn(move || run_compositor_stub(server_sock));
        let connection = Connection::from_socket(client).expect("wayland connection");
        let (globals, queue) = wayland_client::globals::registry_queue_init::<Heard>(&connection)
            .expect("registry init");
        let handle = queue.handle();
        let compositor: WlCompositor = globals
            .bind(&handle, 4..=4, ())
            .expect("wl_compositor global");
        let shm: Option<WlShm> = globals.bind(&handle, 1..=1, ()).ok();
        let viewporter: Option<WpViewporter> = globals.bind(&handle, 1..=1, ()).ok();
        let bound = Bound {
            compositor,
            shm,
            dmabuf: None,
            fractional: None,
            viewporter,
            effects: None,
            syncobj: None,
            presentation: None,
        };
        let drawing = OwnDrawing::open(node, bound, &[], handle).expect("own drawing");
        Self {
            drawing,
            _queue: queue,
            _connection: connection,
            _server: JoinOnDrop(Some(server)),
        }
    }

    fn read_slot(&self, slot: u32, (width, height): (u32, u32)) -> Vec<u8> {
        let texture = self
            .drawing
            .resources
            .borrow()
            .image(meridian_canvas::ImageId(slot))
            .expect("slot image")
            .texture
            .clone();
        self.drawing
            .renderer
            .borrow_mut()
            .read(
                &texture,
                Region {
                    x: 0,
                    y: 0,
                    width,
                    height,
                },
            )
            .expect("read slot")
            .stored()
            .expect("stored pixels")
            .to_vec()
    }
}

fn fill_strided(
    (width, height): (u32, u32),
    stride: u32,
    pixel: impl Fn(u32, u32) -> [u8; 4],
) -> Vec<u8> {
    let mut buf = vec![0xEE_u8; (stride * height) as usize];
    for y in 0..height {
        for x in 0..width {
            let offset = (y * stride + x * 4) as usize;
            buf[offset..offset + 4].copy_from_slice(&pixel(x, y));
        }
    }
    buf
}

fn pixel_at(pixels: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let offset = ((y * width + x) * 4) as usize;
    [
        pixels[offset],
        pixels[offset + 1],
        pixels[offset + 2],
        pixels[offset + 3],
    ]
}

#[test]
fn upload_slot_pixels_clips_negative_overflowing_and_out_of_bounds_damage() {
    use crate::image::DamageRect;

    let rect = |x, y, width, height| DamageRect {
        x,
        y,
        width,
        height,
    };
    let harness = DrawingHarness::new();
    let size = (16, 16);
    let stride = 80;
    let sentinel = [0x10_u8, 0x20, 0x30, 0xFF];
    let base = fill_strided(size, stride, |_, _| sentinel);
    let patterned = fill_strided(size, stride, |x, y| [x as u8, y as u8, 0xCC, 0xFF]);
    let red = fill_strided(size, stride, |_, _| [0x00, 0x00, 0xFF, 0xFF]);

    harness.drawing.create_image_slot(1);
    harness
        .drawing
        .upload_slot_pixels(1, size, stride, &base, &[])
        .expect("initial full upload");

    // Negative origin (-4, -2, 10, 8) clips to (0..6, 0..6).
    harness
        .drawing
        .upload_slot_pixels(1, size, stride, &patterned, &[rect(-4, -2, 10, 8)])
        .expect("negative origin upload");
    let after_neg = harness.read_slot(1, size);
    assert_eq!(pixel_at(&after_neg, 16, 0, 0), [0, 0, 0xCC, 0xFF]);
    assert_eq!(pixel_at(&after_neg, 16, 5, 5), [5, 5, 0xCC, 0xFF]);
    assert_eq!(
        pixel_at(&after_neg, 16, 6, 0),
        sentinel,
        "negative origin must not shift upload rightward past x=6"
    );
    assert_eq!(
        pixel_at(&after_neg, 16, 0, 6),
        sentinel,
        "negative origin must not shift upload downward past y=6"
    );

    // Fully out-of-bounds rects (negative, past extent, and i32 overflow) must skip upload.
    let oob = [
        rect(-10, -10, 4, 4),
        rect(20, 20, 4, 4),
        rect(i32::MAX - 2, 0, 10, 10),
    ];
    harness
        .drawing
        .upload_slot_pixels(1, size, stride, &red, &oob)
        .expect("out-of-bounds damage upload");
    let after_oob = harness.read_slot(1, size);
    assert_eq!(
        pixel_at(&after_oob, 16, 0, 0),
        [0, 0, 0xCC, 0xFF],
        "fully out-of-bounds damage must not overwrite (0, 0)"
    );
    assert_eq!(pixel_at(&after_oob, 16, 15, 15), sentinel);

    // Overflowing extent (12, 14, 10, 10) clips to (12..16, 14..16).
    harness
        .drawing
        .upload_slot_pixels(1, size, stride, &patterned, &[rect(12, 14, 10, 10)])
        .expect("overflowing extent upload");
    let after_edge = harness.read_slot(1, size);
    assert_eq!(pixel_at(&after_edge, 16, 12, 14), [12, 14, 0xCC, 0xFF]);
    assert_eq!(pixel_at(&after_edge, 16, 15, 15), [15, 15, 0xCC, 0xFF]);
    assert_eq!(pixel_at(&after_edge, 16, 11, 14), sentinel);
    assert_eq!(pixel_at(&after_edge, 16, 12, 13), sentinel);
}

#[test]
fn first_frame_icons_defer_until_ready_or_deadline_expires() {
    let mut running = meridian_loop::Loop::new().expect("event loop");
    let harness = DrawingHarness::new();
    let drawing = Rc::new(harness.drawing);
    let woken = Rc::new(Cell::new(false));
    let mark_woken = Rc::clone(&woken);
    let taking = Rc::clone(&drawing);
    drawing.wake_on_icons(move || {
        if taking.take_up_icons() {
            mark_woken.set(true);
        }
    });

    let surface = drawing
        .bound
        .compositor
        .create_surface(&drawing.handle, crate::surface::Shared::default());
    let canvas = drawing.canvas(&surface, crate::surface::Shared::default(), true);
    let icon_node = meridian_canvas::Icon {
        rect: Rect {
            x: 0.0,
            y: 0.0,
            width: 24.0,
            height: 24.0,
        },
        names: vec!["meridian-test-missing-icon-first-frame".to_owned()],
        palette: [[1.0; 4]; 4],
    };
    let mut bytes = Vec::new();
    let id = NodeId(NonZeroU32::new(1).expect("node id"));
    for edit in [
        Edit::Size {
            width: 64,
            height: 64,
        },
        Edit::Node {
            id,
            node: NodeData::Icon(icon_node),
        },
        Edit::Root(Some(id)),
    ] {
        edit.write_within_limits(&mut bytes);
    }
    canvas.apply(&bytes, Instant::now());

    let now = Instant::now();
    {
        let mut renderer = drawing.renderer.borrow_mut();
        drawing.prepare(&mut renderer);
    }
    assert!(
        canvas.defer_for_first_frame_icons(&canvas.model.borrow(), 120, now),
        "first frame must defer while uncached icons are loading"
    );
    assert!(canvas.due.get());
    assert!(canvas.first_frame_hold.get().is_some());
    assert!(canvas.hold_timer.borrow().is_some());

    running.turn_until(|| woken.get());
    assert!(
        !canvas.defer_for_first_frame_icons(&canvas.model.borrow(), 120, Instant::now()),
        "once icons finish loading, first frame must proceed immediately"
    );
    assert!(canvas.hold_timer.borrow().is_none());

    let deadline = Instant::now();
    let after_deadline = deadline + Duration::from_millis(1);
    canvas.first_frame_hold.set(Some(deadline));
    assert!(drawing.has_expired_first_frame_hold(after_deadline));
    assert!(
        !canvas.defer_for_first_frame_icons(&canvas.model.borrow(), 120, after_deadline),
        "expired hold deadline must release first frame without stalling"
    );
}

#[test]
fn look_uses_app_glass_optics_when_app_glass_enabled_and_shell_optics_otherwise() {
    let rendering = meridian_style::Rendering {
        hinting: String::new(),
        icon_theme: String::new(),
        animations: true,
        speed: 1.0,
        reduced_motion: false,
        motion_style: meridian_motion::MotionStyle::DepthPeel,
    };
    let base = meridian_style::Choices {
        glass: true,
        glass_clarity: 0.72,
        glass_apps_clarity: 0.19,
        ..meridian_style::Choices::default()
    };

    let app_on = meridian_style::Choices {
        app: true,
        glass_apps: true,
        ..base
    };
    let app_style = meridian_style::Style::new(app_on);
    let app_fill =
        crate::view::widget::material::surface_glass(&app_style, meridian_style::Tier::Card).fill;
    let app_look = Look::of(&rendering, app_fill, &app_on);
    assert_eq!(app_look.clarity, 0.19);
    assert_eq!(
        app_fill,
        app_style.app_glass_surface(meridian_style::Tier::Card).fill
    );
    assert_eq!(app_look.glass, [app_fill[0], app_fill[1], app_fill[2], 1.0]);

    let shell = meridian_style::Choices {
        app: false,
        glass_apps: true,
        ..base
    };
    let shell_style = meridian_style::Style::new(shell);
    let shell_fill =
        crate::view::widget::material::surface_glass(&shell_style, meridian_style::Tier::Card).fill;
    let shell_look = Look::of(&rendering, shell_fill, &shell);
    assert_eq!(shell_look.clarity, 0.72);
    assert_eq!(
        shell_fill,
        shell_style.glass(meridian_style::Tier::Card).fill
    );

    let app_off = meridian_style::Choices {
        app: true,
        glass_apps: false,
        ..base
    };
    let app_off_look = Look::of(&rendering, [0.5; 4], &app_off);
    assert_eq!(app_off_look.clarity, 0.72);
    assert!(!app_off_look.dark);

    let dark_choices = meridian_style::Choices {
        scheme: meridian_style::Scheme::Dark,
        ..base
    };
    assert!(Look::of(&rendering, [0.1; 4], &dark_choices).dark);
}

#[test]
fn corner_motion_morphs_after_initial_look_and_snaps_when_animations_off() {
    let harness = DrawingHarness::new();
    let drawing = harness.drawing;
    let look_at = |corner_scale: f32, animations: bool| Look {
        corner_scale,
        pace: Pace {
            speed: if animations { 1.0 } else { f64::INFINITY },
            reduced: false,
            ..Pace::default()
        },
        ..Look::default()
    };

    // Initial look snaps directly to the configured corner scale without a startup morph.
    assert!(drawing.set_look(look_at(1.25, true)));
    let now = Instant::now();
    assert!(!drawing.corner_animating(now));
    assert!((drawing.animated_corner_scale(now) - 1.25).abs() < 1e-4);

    // Subsequent live corner changes animate smoothly over Spring::QUICK.
    assert!(drawing.set_look(look_at(0.5, true)));
    let start = Instant::now();
    assert!(drawing.corner_animating(start));
    let mid = drawing.animated_corner_scale(start + Duration::from_millis(40));
    assert!(
        mid > 0.52 && mid < 1.23,
        "mid-flight animated_corner_scale should interpolate smoothly between 1.25 and 0.5, got {mid}"
    );
    let settled = start + Duration::from_secs(2);
    assert!(!drawing.corner_animating(settled));
    assert!((drawing.animated_corner_scale(settled) - 0.5).abs() < 1e-4);

    // When animations are off, corner_scale snaps immediately.
    assert!(drawing.set_look(look_at(1.5, false)));
    let snapped_at = Instant::now();
    assert!(!drawing.corner_animating(snapped_at));
    assert!((drawing.animated_corner_scale(snapped_at) - 1.5).abs() < 1e-4);
}

#[expect(
    unsafe_code,
    reason = "exports test dmabufs to exercise Released drain"
)]
fn export_and_drop_dmabufs(drawing: &OwnDrawing, count: usize) -> Option<u64> {
    let mut renderer = drawing.renderer.borrow_mut();
    let modifiers: Vec<u64> = renderer
        .dmabuf_formats(vk::ImageUsageFlags::COLOR_ATTACHMENT)
        .into_iter()
        .filter(|format| format.fourcc == DrmFourcc::Argb8888 as u32)
        .map(|format| format.modifier)
        .collect();
    if modifiers.is_empty() {
        return None;
    }
    let mut first_exported = None;
    for _ in 0..count {
        // SAFETY: no texture is reused.
        let (texture, exported) = unsafe {
            renderer
                .export_dmabuf(DrmFourcc::Argb8888 as u32, (64, 64), &modifiers, None)
                .expect("export test dmabuf")
        };
        if first_exported.is_none() {
            first_exported = Some(exported.modifier);
        }
        drop(texture);
    }
    first_exported
}

fn render_node_id() -> Option<u64> {
    use std::os::unix::fs::MetadataExt;

    std::fs::read_dir("/dev/dri")
        .ok()?
        .filter_map(Result::ok)
        .find(|entry| {
            entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.starts_with("renderD"))
        })
        .and_then(|entry| entry.metadata().ok())
        .map(|meta| meta.rdev())
}

#[test]
fn own_drawing_flushes_released_dmabufs_on_draw_and_drains_when_idle() {
    let mut running = meridian_loop::Loop::new().expect("event loop");
    let harness = DrawingHarness::open(render_node_id());
    let drawing = Rc::new(harness.drawing);
    drawing.enable_idle_cleanup();

    let surface = drawing
        .bound
        .compositor
        .create_surface(&drawing.handle, crate::surface::Shared::default());
    let canvas = drawing.canvas(&surface, crate::surface::Shared::default(), true);
    let group = NodeId(NonZeroU32::new(1).expect("group id"));
    let rect = NodeId(NonZeroU32::new(2).expect("rect id"));
    let apply_color = |color: [f32; 4]| {
        let mut bytes = Vec::new();
        for edit in [
            Edit::Size {
                width: 64,
                height: 64,
            },
            Edit::Node {
                id: group,
                node: NodeData::Group(Group {
                    opacity: 0.5,
                    ..Group::default()
                }),
            },
            Edit::Node {
                id: rect,
                node: NodeData::Rectangle(Filled {
                    rect: Rect {
                        x: 0.0,
                        y: 0.0,
                        width: 64.0,
                        height: 64.0,
                    },
                    radii: [0.0; 4],
                    color,
                    bottom: None,
                    border: None,
                }),
            },
            Edit::Children {
                group,
                children: vec![rect],
            },
            Edit::Root(Some(group)),
        ] {
            edit.write_within_limits(&mut bytes);
        }
        canvas.apply(&bytes, Instant::now());
    };

    let exported_dmabufs = export_and_drop_dmabufs(&drawing, 1).is_some();
    if exported_dmabufs {
        assert!(drawing.renderer.borrow().has_released());
    }

    // Active frame draws call renderer.cleanup() and renderer.flush(),
    // retiring queued Released dmabufs and their kept fds without running idle cleanup.
    for step in 0..3 {
        let shade = 0.2 + 0.2 * step as f32;
        apply_color([shade, 0.4, 0.8, 1.0]);
        canvas.draw(Instant::now());
    }
    if exported_dmabufs {
        assert!(
            !drawing.renderer.borrow().has_released(),
            "active OwnCanvas::draw turns must flush Released dmabufs via renderer.flush()"
        );

        // Queue multiple dmabufs while idle and trigger arm_idle_cleanup through
        // let_go_of_image: the armed meridian_loop timer must drain them via flush_idle()
        // without any additional draw.
        assert!(export_and_drop_dmabufs(&drawing, 4).is_some());
        drawing.let_go_of_image(999);
        assert!(drawing.renderer.borrow().has_released());
        assert!(
            drawing.idle_timer.borrow().is_some(),
            "OwnDrawing must arm idle cleanup timer when Released entries remain"
        );

        running.turn_until(|| !drawing.renderer.borrow().has_released());
        assert!(
            !drawing.renderer.borrow().has_released(),
            "idle cleanup timer must drain all remaining Released dmabufs without another draw"
        );
    }

    // Idle cleanup past TTL releases expired canvas pictures plus staging & heap spares.
    assert!(canvas.model.borrow().pictures_until().is_some());
    let future = Instant::now() + Duration::from_secs(60);
    let _ = drawing.run_idle_cleanup(future);
    assert!(canvas.model.borrow().pictures_until().is_none());

    drop(canvas);
    let next = drawing.run_idle_cleanup(future + Duration::from_secs(60));
    assert!(next.is_none(), "no idle work should remain past spares TTL");
    assert!(drawing.renderer.borrow().spares_until().is_none());
    assert_eq!(drawing.renderer.borrow().gpu_memory().1, 0);
}

fn outline_alpha(frame: Frame) -> f32 {
    framed(frame, (200, 160), 120)
        .into_iter()
        .find_map(|edit| match edit {
            Edit::Node {
                node: NodeData::Rim(rim),
                ..
            } if rim.outer => Some(rim.color[3]),
            _ => None,
        })
        .expect("outline node")
}

fn effect_top_bottom_alpha(draw: &scene::Draw<Texture>) -> Option<(f32, f32)> {
    let scene::Draw::Effect { params, .. } = draw else {
        return None;
    };
    let f32_at = |offset: usize| {
        f32::from_ne_bytes([
            params[offset],
            params[offset + 1],
            params[offset + 2],
            params[offset + 3],
        ])
    };
    (params.len() >= 32).then(|| (f32_at(12), f32_at(28)))
}

fn framed_scene_model(now: Instant, with_glass: bool) -> Model {
    use meridian_canvas::{Contrast, Glass};

    let id = |n: u32| NodeId(NonZeroU32::new(n).expect("node id"));
    let rect = |w| Rect {
        x: 24.0,
        y: 24.0,
        width: w,
        height: 160.0,
    };
    let mut edits = vec![
        Edit::Size {
            width: 248,
            height: 208,
        },
        Edit::Node {
            id: id(1),
            node: NodeData::Group(Group::default()),
        },
        Edit::Node {
            id: id(2),
            node: NodeData::Rectangle(Filled {
                rect: rect(200.0),
                radii: [0.0; 4],
                color: [0.09, 0.094, 0.102, 1.0],
                bottom: None,
                border: None,
            }),
        },
    ];
    let mut children = vec![id(2)];
    if with_glass {
        edits.push(Edit::Node {
            id: id(3),
            node: NodeData::Glass(Glass {
                rect: rect(100.0),
                radii: [0.0; 4],
                opacity: 1.0,
                contrast: Contrast::None,
                frost: 4,
                fade: 0.0,
                at_edge: [true; 4],
                behind_window: false,
            }),
        });
        children.push(id(3));
    }
    edits.push(Edit::Children {
        group: id(1),
        children,
    });
    edits.push(Edit::Root(Some(id(1))));
    let mut bytes = Vec::new();
    for edit in edits {
        edit.write_within_limits(&mut bytes);
    }
    let mut model = Model::default();
    model.apply(&bytes, now, Pace::default());
    model
}

#[test]
fn framed_outline_and_own_canvas_inner_rim_follow_scheme_focus_and_radius() {
    use meridian_style::{WindowRim, WindowShadow};

    let make = |active, dark| Frame {
        room: 24,
        radius: 15.0,
        active,
        dark,
    };
    for (active, dark) in [(true, true), (false, true), (true, false), (false, false)] {
        assert_eq!(
            outline_alpha(make(active, dark)),
            WindowShadow::of(active, dark).outline
        );
    }

    let drawing = Rc::new(DrawingHarness::new().drawing);
    let surface = drawing
        .bound
        .compositor
        .create_surface(&drawing.handle, crate::surface::Shared::default());
    let canvas = drawing.canvas(&surface, crate::surface::Shared::default(), true);
    let now = Instant::now();
    let mut model = framed_scene_model(now, false);
    let paint = |model: &mut Model| {
        let mut renderer = drawing.renderer.borrow_mut();
        canvas.elements(model, &mut renderer, Size::from((248, 208)), 120, now)
    };

    assert!(paint(&mut model).iter().all(|el| el.id != canvas.rim_id));

    let scaled_radius = 15.0 * Look::default().corner_scale;
    canvas.set_frame(Some(make(true, false)));
    let light_els = paint(&mut model);
    assert_eq!(light_els[0].id, canvas.rim_id);
    assert!(light_els[0].hole.is_some());
    assert_eq!(
        effect_top_bottom_alpha(&light_els[0].draw),
        Some((WindowRim::ACTIVE.top, WindowRim::ACTIVE.bottom))
    );
    assert_eq!(
        canvas.framing.borrow().made_for,
        Some((
            Frame {
                radius: scaled_radius,
                ..make(true, false)
            },
            (248, 208),
            120,
        ))
    );

    assert!(drawing.set_look(Look {
        dark: true,
        ..Look::default()
    }));
    let dark_els = paint(&mut model);
    assert_eq!(dark_els[0].id, canvas.rim_id);
    assert_eq!(
        effect_top_bottom_alpha(&dark_els[0].draw),
        Some((WindowRim::ACTIVE_DARK.top, WindowRim::ACTIVE_DARK.bottom))
    );
    assert_eq!(
        canvas.framing.borrow().made_for,
        Some((
            Frame {
                radius: scaled_radius,
                ..make(true, true)
            },
            (248, 208),
            120,
        ))
    );

    canvas.set_frame(Some(Frame {
        radius: 0.0,
        ..make(true, true)
    }));
    let square_els = paint(&mut model);
    assert_eq!(square_els[0].id, canvas.rim_id);
    assert!(square_els[0].hole.is_some());

    canvas.set_frame(None);
    assert!(paint(&mut model).iter().all(|el| el.id != canvas.rim_id));
}

#[test]
fn own_canvas_inner_rim_is_inserted_after_frost_so_intra_window_glass_does_not_sample_it() {
    let drawing = Rc::new(DrawingHarness::new().drawing);
    let surface = drawing
        .bound
        .compositor
        .create_surface(&drawing.handle, crate::surface::Shared::default());
    let canvas = drawing.canvas(&surface, crate::surface::Shared::default(), true);
    let now = Instant::now();
    let mut model = framed_scene_model(now, true);

    canvas.set_frame(Some(Frame {
        room: 24,
        radius: 15.0,
        active: true,
        dark: true,
    }));
    let size = Size::from((248, 208));
    let mut renderer = drawing.renderer.borrow_mut();
    let elements = canvas.elements(&mut model, &mut renderer, size, 120, now);
    assert_eq!(elements[0].id, canvas.rim_id);

    let target =
        gpu::texture_of(&mut renderer, "rim-frost", DrmFourcc::Argb8888, (248, 208)).expect("tex");
    scene::draw_into(
        &mut renderer,
        &target,
        elements,
        size,
        Transform::Normal,
        CLEAR,
    )
    .expect("draw");
    let pixels = renderer
        .read(
            &target,
            Region {
                x: 0,
                y: 0,
                width: 248,
                height: 208,
            },
        )
        .expect("read")
        .stored()
        .expect("stored")
        .to_vec();
    let edge = pixel_at(&pixels, 248, 24, 104);
    let glass_near_edge = pixel_at(&pixels, 248, 28, 104);
    let plain_interior = pixel_at(&pixels, 248, 180, 104);
    assert!(
        edge[2] >= plain_interior[2].saturating_add(40),
        "edge={edge:02x?} plain={plain_interior:02x?}"
    );
    assert!(
        glass_near_edge[2].abs_diff(plain_interior[2]) <= 3,
        "glass_near_edge={glass_near_edge:02x?} plain={plain_interior:02x?}"
    );
}

fn own_sidebar_corner_model(now: Instant, dark: bool, with_glass: bool) -> Model {
    use meridian_canvas::{Contrast, Glass};

    let id = |n: u32| NodeId(NonZeroU32::new(n).expect("id"));
    let rect = |w| Rect {
        x: 24.0,
        y: 24.0,
        width: w,
        height: 160.0,
    };
    let fill = if dark {
        [
            0x20 as f32 / 255.0,
            0x22 as f32 / 255.0,
            0x26 as f32 / 255.0,
            1.0,
        ]
    } else {
        [
            0xeb as f32 / 255.0,
            0xec as f32 / 255.0,
            0xf4 as f32 / 255.0,
            1.0,
        ]
    };
    let mut edits = vec![
        Edit::Size {
            width: 248,
            height: 208,
        },
        Edit::Node {
            id: id(1),
            node: NodeData::Group(Group::default()),
        },
        Edit::Node {
            id: id(2),
            node: NodeData::Rectangle(Filled {
                rect: rect(200.0),
                radii: [0.0; 4],
                color: fill,
                bottom: None,
                border: None,
            }),
        },
    ];
    let mut children = vec![id(2)];
    if with_glass {
        edits.push(Edit::Node {
            id: id(3),
            node: NodeData::Glass(Glass {
                rect: rect(120.0),
                radii: [0.0; 4],
                opacity: 1.0,
                contrast: Contrast::None,
                frost: 4,
                fade: 0.0,
                at_edge: [true; 4],
                behind_window: true,
            }),
        });
        edits.push(Edit::Node {
            id: id(4),
            node: NodeData::Rectangle(Filled {
                rect: rect(120.0),
                radii: [0.0; 4],
                color: [fill[0], fill[1], fill[2], 0.84],
                bottom: None,
                border: None,
            }),
        });
        children.extend([id(3), id(4)]);
    }
    edits.push(Edit::Children {
        group: id(1),
        children,
    });
    edits.push(Edit::Root(Some(id(1))));
    let mut bytes = Vec::new();
    for edit in edits {
        edit.write_within_limits(&mut bytes);
    }
    let mut model = Model::default();
    model.apply(&bytes, now, Pace::default());
    model
}

fn render_own_corner(
    drawing: &OwnDrawing,
    canvas: &OwnCanvas,
    now: Instant,
    (scale_120, dark, with_glass): (u32, bool, bool),
    bg: [f32; 4],
) -> (Vec<u8>, Size<i32, meridian_renderer::geometry::Physical>) {
    let s = (scale_120 / 120).cast_signed();
    let size = Size::from((248 * s, 208 * s));
    let mut model = own_sidebar_corner_model(now, dark, with_glass);
    let mut renderer = drawing.renderer.borrow_mut();
    let elements = canvas.elements(&mut model, &mut renderer, size, scale_120, now);
    let target = gpu::texture_of(
        &mut renderer,
        "own-corner",
        DrmFourcc::Argb8888,
        (size.w, size.h),
    )
    .expect("tex");
    scene::draw_into(
        &mut renderer,
        &target,
        elements,
        size,
        Transform::Normal,
        bg,
    )
    .expect("draw");
    let pixels = renderer
        .read(
            &target,
            Region {
                x: 0,
                y: 0,
                width: size.w as u32,
                height: size.h as u32,
            },
        )
        .expect("read")
        .stored()
        .expect("stored")
        .to_vec();
    (pixels, size)
}

#[test]
fn own_canvas_corner_outline_and_glass_sidebar_match_smooth_single_mask() {
    let drawing = Rc::new(DrawingHarness::new().drawing);
    let surface = drawing
        .bound
        .compositor
        .create_surface(&drawing.handle, crate::surface::Shared::default());
    let canvas = drawing.canvas(&surface, crate::surface::Shared::default(), true);
    let now = Instant::now();

    for (scale_120, scale_name) in [(120_u32, "1x"), (240_u32, "2x")] {
        let s = (scale_120 / 120).cast_signed();
        for (dark, scheme_name) in [(false, "light"), (true, "dark")] {
            let bg = if dark {
                [0.12_f32, 0.13, 0.15, 1.0]
            } else {
                [0.92_f32, 0.93, 0.96, 1.0]
            };
            let glass_fill = if dark {
                [32.0 / 255.0, 34.0 / 255.0, 38.0 / 255.0, 1.0]
            } else {
                [235.0 / 255.0, 236.0 / 255.0, 244.0 / 255.0, 1.0]
            };
            drawing.set_look(Look {
                dark,
                glass: glass_fill,
                ..Look::default()
            });
            canvas.set_frame(Some(Frame {
                room: 24,
                radius: 15.0,
                active: true,
                dark,
            }));

            let (plain, size) =
                render_own_corner(&drawing, &canvas, now, (scale_120, dark, false), bg);
            let (glass, _) = render_own_corner(&drawing, &canvas, now, (scale_120, dark, true), bg);
            let mut max_diff = 0_u8;
            for y in (20 * s)..(64 * s) {
                for x in (20 * s)..(64 * s) {
                    let a = pixel_at(&plain, size.w as u32, x as u32, y as u32);
                    let b = pixel_at(&glass, size.w as u32, x as u32, y as u32);
                    max_diff = max_diff.max(
                        a[0].abs_diff(b[0])
                            .max(a[1].abs_diff(b[1]))
                            .max(a[2].abs_diff(b[2])),
                    );
                }
            }
            assert!(
                max_diff <= 2,
                "own {scale_name} {scheme_name}: plain vs glass max_diff={max_diff}"
            );

            if scale_120 == 240 && dark {
                let row1 = pixel_at(&plain, size.w as u32, 240, (24 * s - 1) as u32)[2];
                let row2 = pixel_at(&plain, size.w as u32, 240, (24 * s - 2) as u32)[2];
                let just_outside = pixel_at(&plain, size.w as u32, 240, (24 * s - 3) as u32)[2];
                assert!(
                    row1.abs_diff(row2) <= 2 && just_outside >= row2.saturating_add(10),
                    "2x dark outer outline must be 1 logical px (2 physical px) wide: row-1={row1} row-2={row2} row-3={just_outside}"
                );
            }
            if scale_120 == 120 && !dark {
                let on_arc = pixel_at(&plain, size.w as u32, 24 + 19, 24)[2];
                assert!(
                    on_arc <= 210,
                    "1x light tucked outer outline on corner arc washed out: {on_arc}"
                );
            }
        }
    }
}

#[test]
fn bucket_dmabuf_size_stays_within_two_x_area_and_clamps_damage() {
    use super::buffers::{bucket_dmabuf_size, buffer_covers_within_ratio, clamp_damage_to_size};
    use meridian_renderer::geometry::Physical;

    for (w, h) in [
        (16, 16),
        (47, 47),
        (48, 48),
        (64, 48),
        (120, 90),
        (320, 240),
        (600, 400),
        (769, 769),
        (1440, 900),
        (1710, 1244),
        (2320, 1520),
        (3840, 2160),
    ] {
        let bucket = bucket_dmabuf_size((w, h));
        assert!(bucket.0 >= w && bucket.1 >= h, "{bucket:?} < ({w}, {h})");
        assert!(
            buffer_covers_within_ratio(bucket, (w, h), true),
            "bucket {bucket:?} exceeds 2x area for ({w}, {h})"
        );
        if w >= 768 {
            assert_eq!(
                bucket.0 % 256,
                0,
                "width >= 768 must align to 256: {bucket:?}"
            );
        }
    }
    assert!(buffer_covers_within_ratio((1024, 768), (800, 600), true));
    assert!(!buffer_covers_within_ratio((1024, 768), (800, 600), false));
    assert!(!buffer_covers_within_ratio((2048, 2048), (800, 600), true));

    let clamped = clamp_damage_to_size(
        &[
            Rectangle::<i32, Physical>::new((-10, -5).into(), (40, 25).into()),
            Rectangle::<i32, Physical>::new((90, 95).into(), (30, 30).into()),
            Rectangle::<i32, Physical>::new((200, 200).into(), (10, 10).into()),
        ],
        (100, 100),
    );
    assert_eq!(
        clamped,
        vec![
            Rectangle::<i32, Physical>::new((0, 0).into(), (30, 20).into()),
            Rectangle::<i32, Physical>::new((90, 95).into(), (10, 5).into()),
        ]
    );
}

fn solid_rect_scene_bytes(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    let id = NodeId(NonZeroU32::new(1).expect("node id"));
    for edit in [
        Edit::Size { width, height },
        Edit::Node {
            id,
            node: NodeData::Rectangle(Filled {
                rect: Rect {
                    x: 0.0,
                    y: 0.0,
                    width: width as f32,
                    height: height as f32,
                },
                radii: [0.0; 4],
                color: [0.2, 0.3, 0.4, 1.0],
                bottom: None,
                border: None,
            }),
        },
        Edit::Root(Some(id)),
    ] {
        edit.write_within_limits(&mut bytes);
    }
    bytes
}

#[test]
fn own_drawing_disables_gpu_timing_outside_trace_and_skips_empty_damage_alloc() {
    let harness = DrawingHarness::new();
    let drawing = Rc::new(harness.drawing);
    if !tracing::enabled!(tracing::Level::TRACE) {
        assert!(
            drawing.renderer.borrow_mut().take_gpu_runs().is_none(),
            "non-TRACE OwnDrawing must disable GPU timestamp queries"
        );
    }

    let surface = drawing
        .bound
        .compositor
        .create_surface(&drawing.handle, crate::surface::Shared::default());
    let canvas = drawing.canvas(&surface, crate::surface::Shared::default(), true);
    canvas.apply(&solid_rect_scene_bytes(80, 60), Instant::now());
    canvas.draw(Instant::now());
    assert_eq!(canvas.buffers.borrow().len(), 1);
    assert!(canvas.attached.get());

    // Leave the first buffer marked busy and draw an unchanged scene: must not
    // allocate a second buffer when damage is empty.
    canvas.draw(Instant::now());
    assert_eq!(
        canvas.buffers.borrow().len(),
        1,
        "empty damage must skip allocating a second buffer while first is busy"
    );

    // wp_viewport binds independently of wp_fractional_scale_v1 and caches
    // destination/source state across repeated frames.
    assert!(canvas.viewport.is_some());
    assert!(canvas.fractional.is_none());
    assert_eq!(canvas.viewport_dest.get(), Some((80, 60)));
    assert_eq!(canvas.viewport_source.get(), None);

    // Scale changes keep exact buffer sizing; same-scale size changes mark a resize.
    let mut buffers = canvas.buffers.borrow_mut();
    assert!(!canvas.reset_drawn_size(&mut buffers, Size::from((160, 120)), 240));
    assert!(canvas.reset_drawn_size(&mut buffers, Size::from((200, 140)), 240));
}

#[test]
fn oversized_shrink_timers_return_none_when_suspended_or_only_busy_buffer() {
    use super::buffers::SHRINK_OVERSIZED_AFTER;
    use std::sync::atomic::Ordering;

    let harness = DrawingHarness::new();
    let drawing = Rc::new(harness.drawing);
    let told = crate::surface::Shared::default();
    let surface = drawing
        .bound
        .compositor
        .create_surface(&drawing.handle, told.clone());
    let canvas = drawing.canvas(&surface, told.clone(), true);
    let now = Instant::now();
    canvas.apply(&solid_rect_scene_bytes(80, 60), now);
    canvas.draw(now);
    assert_eq!(canvas.buffers.borrow().len(), 1);
    assert!(canvas.attached.get());

    // Simulate an expired oversized buffer that is still busy on the compositor.
    let expired = now
        .checked_sub(SHRINK_OVERSIZED_AFTER + Duration::from_secs(1))
        .expect("past instant");
    {
        let mut buffers = canvas.buffers.borrow_mut();
        buffers[0].size = (128, 128);
        buffers[0].busy.store(true, Ordering::Relaxed);
    }
    canvas.oversized_since.set(Some(expired));
    drawing.renderer.borrow_mut().cleanup();

    // Sole oversized buffer is busy: idle_cleanup_at must not spin at 0 ms.
    assert!(
        drawing.idle_cleanup_at(now).is_none_or(|at| at > now),
        "idle_cleanup_at must return no past deadline while sole oversized buffer is busy: {:?}",
        drawing.idle_cleanup_at(now)
    );

    // Mark the initial frame callback done so the canvas starts framed and ready.
    canvas.framed.told_shown(1);
    assert!(canvas.framed());
    assert_eq!(drawing.rests_at(), Some(expired + SHRINK_OVERSIZED_AFTER));

    // Suspended, awaited, pending-commit, unframed, or unattached canvases
    // cannot redraw-shrink: rests_at must return None.
    crate::surface::WindowSurface::set_suspended(&told, true);
    assert_eq!(drawing.rests_at(), None);
    crate::surface::WindowSurface::set_suspended(&told, false);

    canvas.framed.await_shown();
    assert_eq!(drawing.rests_at(), None);
    assert!(canvas.framed.take_shown());

    canvas.told().uncommitted = true;
    assert_eq!(drawing.rests_at(), None);
    canvas.told().uncommitted = false;

    canvas.framed.ask(&surface, &drawing.handle);
    assert_eq!(drawing.rests_at(), None);
    canvas.framed.told_shown(2);

    canvas.attached.set(false);
    assert_eq!(drawing.rests_at(), None);
    canvas.attached.set(true);

    // Once active and redrawable, rests_at schedules the shrink redraw.
    assert_eq!(drawing.rests_at(), Some(expired + SHRINK_OVERSIZED_AFTER));

    // Freeing the oversized buffer lets run_idle_cleanup drop it cleanly.
    canvas.buffers.borrow()[0]
        .busy
        .store(false, Ordering::Relaxed);
    assert_eq!(
        drawing.idle_cleanup_at(now),
        Some(expired + SHRINK_OVERSIZED_AFTER)
    );
    let _ = drawing.run_idle_cleanup(now);
    assert!(canvas.buffers.borrow().is_empty());
    assert_eq!(drawing.rests_at(), None);
    assert!(drawing.idle_cleanup_at(now).is_none_or(|at| at > now));
}
