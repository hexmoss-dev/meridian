use std::{num::NonZeroU32, time::Instant};

use meridian_canvas::{
    Clip, Contrast, Edit, Glass, Group, NodeData, NodeId, Point as CanvasPoint, Rect,
    Rectangle as CanvasRect,
};
use meridian_renderer::{
    canvas::model::{Model, Pace},
    geometry::{Point, Rectangle, Size},
    glass::Shape,
};
use wayland_client::{
    Connection,
    protocol::{wl_compositor::WlCompositor, wl_shm::WlShm},
};

use super::{
    super::{Bound, Heard, OwnDrawing, Told},
    strips,
};

fn shape(width: i32, height: i32, radii: [i32; 4]) -> Shape {
    Shape {
        rect: Rectangle::new(Point::from((5, 7)), Size::from((width, height))),
        radii,
        opacity: 1.0,
    }
}

#[test]
fn a_square_pane_is_one_strip_and_a_rounded_one_steps_in_at_its_corners() {
    assert_eq!(strips(&shape(10, 6, [0; 4])), [(5, 7, 10, 6)]);
    assert_eq!(
        strips(&shape(10, 8, [3, 0, 3, 0])),
        [
            (6, 7, 9, 1),
            (5, 8, 10, 1),
            (5, 9, 10, 1),
            (5, 10, 10, 2),
            (5, 14, 9, 1),
            (5, 13, 10, 1),
            (5, 12, 10, 1),
        ]
    );
    assert_eq!(strips(&shape(0, 6, [3; 4])), []);
}

fn run_minimal_compositor(mut stream: std::os::unix::net::UnixStream) {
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
            send_global(3, "ext_background_effect_manager_v1", 1);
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

fn clipped_glass_scene_bytes() -> Vec<u8> {
    let id = |n| NodeId(NonZeroU32::new(n).expect("non-zero"));
    let edits = vec![
        Edit::Size {
            width: 200,
            height: 200,
        },
        Edit::Node {
            id: id(1),
            node: NodeData::Group(Group {
                clip: Some(Clip {
                    rect: Rect {
                        x: 0.0,
                        y: 0.0,
                        width: 200.0,
                        height: 100.0,
                    },
                    radii: [0.0; 4],
                    fade: CanvasPoint::default(),
                }),
                ..Group::default()
            }),
        },
        Edit::Node {
            id: id(2),
            node: NodeData::Rectangle(CanvasRect {
                rect: Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 200.0,
                    height: 100.0,
                },
                radii: [0.0; 4],
                color: [1.0, 1.0, 1.0, 1.0],
                bottom: None,
                border: None,
            }),
        },
        Edit::Node {
            id: id(3),
            node: NodeData::Glass(Glass {
                rect: Rect {
                    x: 20.0,
                    y: 80.0,
                    width: 160.0,
                    height: 44.0,
                },
                radii: [12.0; 4],
                contrast: Contrast::Adaptive,
                frost: 2,
                behind_window: false,
                ..Glass::default()
            }),
        },
        Edit::Node {
            id: id(4),
            node: NodeData::Glass(Glass {
                rect: Rect {
                    x: 20.0,
                    y: 80.0,
                    width: 160.0,
                    height: 44.0,
                },
                radii: [12.0; 4],
                contrast: Contrast::Adaptive,
                frost: 2,
                behind_window: true,
                ..Glass::default()
            }),
        },
        Edit::Children {
            group: id(1),
            children: vec![id(2), id(3), id(4)],
        },
        Edit::Root(Some(id(1))),
    ];
    let mut bytes = Vec::new();
    for edit in edits {
        edit.write_within_limits(&mut bytes);
    }
    bytes
}

fn with_own_canvas(run: impl FnOnce(&OwnDrawing, &super::OwnCanvas)) {
    let (client, server_sock) = std::os::unix::net::UnixStream::pair().expect("socket pair");
    let server = std::thread::spawn(move || run_minimal_compositor(server_sock));
    let connection = Connection::from_socket(client).expect("wayland connection");
    let (globals, queue) =
        wayland_client::globals::registry_queue_init::<Heard>(&connection).expect("registry init");
    let handle = queue.handle();
    let compositor: WlCompositor = globals.bind(&handle, 4..=4, ()).expect("wl_compositor");
    let shm: Option<WlShm> = globals.bind(&handle, 1..=1, ()).ok();
    let surface = compositor.create_surface(&handle, crate::surface::Shared::default());
    let bound = Bound {
        compositor,
        shm,
        dmabuf: None,
        fractional: None,
        viewporter: None,
        effects: None,
        syncobj: None,
        presentation: None,
    };
    let drawing =
        std::rc::Rc::new(OwnDrawing::open(None, bound, &[], handle).expect("own drawing"));
    let canvas = drawing.canvas(&surface, Told::default(), false);
    run(&drawing, &canvas);
    drop(canvas);
    drop(drawing);
    drop(surface);
    drop(queue);
    drop(connection);
    server.join().expect("server thread");
}

#[test]
fn frosted_and_fallback_glass_respect_ancestor_clip_bounds() {
    with_own_canvas(|drawing, canvas| {
        let clip_rect = Rectangle::new(Point::from((0, 0)), Size::from((200, 100)));
        let bytes = clipped_glass_scene_bytes();
        let mut model = Model::default();
        let now = Instant::now();
        model.apply(&bytes, now, Pace::default());

        let elements = {
            let mut renderer = drawing.renderer.borrow_mut();
            canvas.elements(&mut model, &mut renderer, Size::from((200, 200)), 120, now)
        };
        assert!(
            !elements.is_empty(),
            "test scene must emit frosted and fallback glass elements"
        );
        for element in &elements {
            if let Some(area) = element.area() {
                assert!(
                    clip_rect.contains_rect(area),
                    "glass element area {area:?} protrudes outside ancestor clip {clip_rect:?}"
                );
            }
        }
    });
}

#[test]
fn clipped_strips_truncates_and_drops_strips_outside_clip() {
    use meridian_renderer::geometry::Scale;

    let clip = Rectangle::new(Point::from((0, 0)), Size::from((20, 10)));
    assert_eq!(
        super::clipped_strips(&shape(10, 6, [0; 4]), Some(clip), Scale::from(1.0)),
        [(5, 7, 10, 3)]
    );
    let outside = Rectangle::new(Point::from((0, 0)), Size::from((20, 7)));
    assert_eq!(
        super::clipped_strips(&shape(10, 6, [0; 4]), Some(outside), Scale::from(1.0)),
        []
    );
}

fn fading_glass_scene_bytes(group_opacity: f32) -> Vec<u8> {
    let id = |n| NodeId(NonZeroU32::new(n).expect("non-zero"));
    let band_rect = Rect {
        x: 0.0,
        y: 0.0,
        width: 200.0,
        height: 48.0,
    };
    let behind_rect = Rect {
        x: 20.0,
        y: 80.0,
        width: 120.0,
        height: 40.0,
    };
    let edits = vec![
        Edit::Size {
            width: 200,
            height: 200,
        },
        Edit::Node {
            id: id(1),
            node: NodeData::Group(Group::default()),
        },
        Edit::Node {
            id: id(2),
            node: NodeData::Rectangle(CanvasRect {
                rect: Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 200.0,
                    height: 200.0,
                },
                radii: [0.0; 4],
                color: [0.2, 0.4, 0.8, 1.0],
                bottom: None,
                border: None,
            }),
        },
        Edit::Node {
            id: id(3),
            node: NodeData::Group(Group {
                opacity: group_opacity,
                ..Group::default()
            }),
        },
        Edit::Node {
            id: id(4),
            node: NodeData::Glass(Glass {
                rect: band_rect,
                radii: [0.0; 4],
                contrast: Contrast::None,
                frost: 3,
                behind_window: false,
                at_edge: [true; 4],
                ..Glass::default()
            }),
        },
        Edit::Node {
            id: id(5),
            node: NodeData::Rectangle(CanvasRect {
                rect: band_rect,
                radii: [0.0; 4],
                color: [0.1, 0.1, 0.1, 0.6],
                bottom: None,
                border: None,
            }),
        },
        Edit::Node {
            id: id(6),
            node: NodeData::Glass(Glass {
                rect: behind_rect,
                radii: [8.0; 4],
                contrast: Contrast::Adaptive,
                frost: 2,
                behind_window: true,
                ..Glass::default()
            }),
        },
        Edit::Children {
            group: id(3),
            children: vec![id(4), id(5), id(6)],
        },
        Edit::Children {
            group: id(1),
            children: vec![id(2), id(3)],
        },
        Edit::Root(Some(id(1))),
    ];
    let mut bytes = Vec::new();
    for edit in edits {
        edit.write_within_limits(&mut bytes);
    }
    bytes
}

fn assert_band_and_card_alpha(
    elements: &[meridian_renderer::OutputElement],
    expected_alpha: f32,
    min_band_elements: usize,
) {
    let frosted_band: Vec<_> = elements
        .iter()
        .filter(|el| el.geometry.loc.y == 0 && el.geometry.size.h == 48 && el.alpha > 0.0)
        .collect();
    assert!(
        frosted_band.len() >= min_band_elements,
        "expected >= {min_band_elements} frosted band elements, got {}",
        frosted_band.len()
    );
    assert!(
        frosted_band
            .iter()
            .all(|el| (el.alpha - expected_alpha).abs() < 1e-3),
        "frosted band must honor ancestor opacity {expected_alpha}"
    );
    let fallback_card: Vec<_> = elements
        .iter()
        .filter(|el| el.geometry.loc.y == 80 && el.geometry.size.h == 40 && el.alpha > 0.0)
        .collect();
    assert!(!fallback_card.is_empty());
    assert!(
        fallback_card
            .iter()
            .all(|el| (el.alpha - expected_alpha).abs() < 1e-3),
        "fallback glass must honor ancestor opacity {expected_alpha}"
    );
}

#[test]
fn frosted_and_fallback_glass_honor_ancestor_group_opacity() {
    with_own_canvas(|drawing, canvas| {
        let now = Instant::now();
        let render_at = |opacity: f32| {
            let bytes = fading_glass_scene_bytes(opacity);
            let mut model = Model::default();
            model.apply(&bytes, now, Pace::default());
            let mut renderer = drawing.renderer.borrow_mut();
            canvas.elements(&mut model, &mut renderer, Size::from((200, 200)), 120, now)
        };

        assert_band_and_card_alpha(&render_at(0.4), 0.4, 2);
        assert_band_and_card_alpha(&render_at(1.0), 1.0, 1);

        let hidden = render_at(0.0);
        let visible_glass = hidden.iter().any(|el| {
            ((el.geometry.loc.y == 0 && el.geometry.size.h == 48)
                || (el.geometry.loc.y == 80 && el.geometry.size.h == 40))
                && el.alpha > 0.0
        });
        assert!(!visible_glass, "zero-opacity group must emit no glass");
    });
}

#[test]
fn adaptive_contrast_veil_stays_neutral_for_external_compositor_fallback() {
    use meridian_renderer::glass::pane::Contrast as RendererContrast;

    assert_eq!(RendererContrast::Adaptive.veil(), None);
    assert_eq!(RendererContrast::Dark.veil(), Some([0.0, 0.0, 0.0, 0.6]));
    assert_eq!(RendererContrast::Light.veil(), Some([0.6, 0.6, 0.6, 0.6]));
}

fn glass_pill_edit(id_num: u32, x: f32, width: f32) -> Edit {
    Edit::Node {
        id: NodeId(NonZeroU32::new(id_num).expect("non-zero")),
        node: NodeData::Glass(Glass {
            rect: Rect {
                x,
                y: 8.0,
                width,
                height: 32.0,
            },
            radii: [16.0; 4],
            contrast: Contrast::Adaptive,
            frost: 2,
            behind_window: false,
            ..Glass::default()
        }),
    }
}

fn header_with_pills_bytes(width: u32, offset_x: f32) -> Vec<u8> {
    let id = |n| NodeId(NonZeroU32::new(n).expect("non-zero"));
    let half = width as f32 / 2.0;
    let rect_node = |n, x, color| Edit::Node {
        id: id(n),
        node: NodeData::Rectangle(CanvasRect {
            rect: Rect {
                x,
                y: 0.0,
                width: half,
                height: 240.0,
            },
            radii: [0.0; 4],
            color,
            bottom: None,
            border: None,
        }),
    };
    let edits = vec![
        Edit::Size { width, height: 240 },
        Edit::Node {
            id: id(1),
            node: NodeData::Group(Group::default()),
        },
        rect_node(2, 0.0, [0.15, 0.25, 0.55, 1.0]),
        rect_node(3, half, [0.55, 0.25, 0.15, 1.0]),
        Edit::Node {
            id: id(4),
            node: NodeData::Glass(Glass {
                rect: Rect {
                    x: 0.0,
                    y: 0.0,
                    width: width as f32,
                    height: 48.0,
                },
                radii: [0.0; 4],
                contrast: Contrast::None,
                frost: 2,
                at_edge: [true; 4],
                behind_window: false,
                ..Glass::default()
            }),
        },
        glass_pill_edit(5, 12.0 + offset_x, 64.0),
        glass_pill_edit(6, 92.0 + offset_x, 88.0),
        glass_pill_edit(7, 200.0 + offset_x, 72.0),
        Edit::Children {
            group: id(1),
            children: vec![id(2), id(3), id(4), id(5), id(6), id(7)],
        },
        Edit::Root(Some(id(1))),
    ];
    let mut bytes = Vec::new();
    for edit in edits {
        edit.write_within_limits(&mut bytes);
    }
    bytes
}

#[test]
fn header_band_and_sibling_glass_pills_share_one_clustered_backdrop_and_pool_spares() {
    with_own_canvas(|drawing, canvas| {
        let now = Instant::now();
        let mut model = Model::default();
        model.apply(&header_with_pills_bytes(400, 0.0), now, Pace::default());
        let elements = {
            let mut renderer = drawing.renderer.borrow_mut();
            canvas.elements(&mut model, &mut renderer, Size::from((400, 240)), 120, now)
        };
        assert_eq!(
            canvas.frosted.borrow().backdrop_count(),
            1,
            "header band + 3 sibling pills must coalesce into one shared backdrop"
        );
        assert_eq!(canvas.frosted.borrow().solid_backdrop_count(), 0);
        let has_opaque_inside = elements.iter().any(|el| {
            el.geometry.loc.y >= 0
                && el.geometry.loc.y + el.geometry.size.h <= 48
                && matches!(
                    &el.draw,
                    meridian_renderer::scene::Draw::Effect { shader, .. }
                        if shader.name == meridian_renderer::gpu::programs::glass_inside::SHADER.name
                )
                && !el.opaque.is_empty()
        });
        assert!(
            has_opaque_inside,
            "opaque-backed frosted header band must keep glass_inside opaque"
        );

        // Removing all panes parks the released backdrop in the spare pool.
        let id = NodeId(NonZeroU32::new(1).expect("non-zero"));
        let mut empty_bytes = Vec::new();
        for edit in [
            Edit::Size {
                width: 400,
                height: 240,
            },
            Edit::Children {
                group: id,
                children: Vec::new(),
            },
            Edit::Root(Some(id)),
        ] {
            edit.write_within_limits(&mut empty_bytes);
        }
        model.apply(&empty_bytes, now, Pace::default());
        {
            let mut renderer = drawing.renderer.borrow_mut();
            let _ = canvas.elements(&mut model, &mut renderer, Size::from((400, 240)), 120, now);
        }
        assert_eq!(canvas.frosted.borrow().backdrop_count(), 0);
        assert_eq!(canvas.frosted.borrow().spare_count(), 1);

        // Re-adding the header band reuses the pooled spare backdrop instead of allocating.
        model.apply(&header_with_pills_bytes(400, 0.0), now, Pace::default());
        {
            let mut renderer = drawing.renderer.borrow_mut();
            let _ = canvas.elements(&mut model, &mut renderer, Size::from((400, 240)), 120, now);
        }
        assert_eq!(canvas.frosted.borrow().backdrop_count(), 1);
        assert_eq!(canvas.frosted.borrow().spare_count(), 0);
    });
}

#[test]
fn uniform_solid_below_uses_solid_backdrop_fast_path_and_preserves_opaque_inside() {
    with_own_canvas(|drawing, canvas| {
        let now = Instant::now();
        let bytes = fading_glass_scene_bytes(1.0);
        let mut model = Model::default();
        model.apply(&bytes, now, Pace::default());
        let elements = {
            let mut renderer = drawing.renderer.borrow_mut();
            canvas.elements(&mut model, &mut renderer, Size::from((200, 200)), 120, now)
        };
        assert_eq!(canvas.frosted.borrow().backdrop_count(), 1);
        assert_eq!(
            canvas.frosted.borrow().solid_backdrop_count(),
            1,
            "glass over uniform opaque solid must take the 1x1 solid backdrop fast path"
        );
        let opaque_band = elements.iter().any(|el| {
            el.geometry.loc.y >= 0
                && el.geometry.loc.y + el.geometry.size.h <= 48
                && matches!(
                    &el.draw,
                    meridian_renderer::scene::Draw::Effect { shader, .. }
                        if shader.name == meridian_renderer::gpu::programs::glass_inside::SHADER.name
                )
                && !el.opaque.is_empty()
        });
        assert!(
            opaque_band,
            "opaque-backed solid-path glass must keep glass_inside opaque"
        );
    });
}

#[test]
fn translucent_backed_frosted_glass_clears_inside_opaque() {
    with_own_canvas(|drawing, canvas| {
        let now = Instant::now();
        let id = |n| NodeId(NonZeroU32::new(n).expect("non-zero"));
        let edits = vec![
            Edit::Size {
                width: 200,
                height: 200,
            },
            Edit::Node {
                id: id(1),
                node: NodeData::Group(Group::default()),
            },
            Edit::Node {
                id: id(2),
                node: NodeData::Rectangle(CanvasRect {
                    rect: Rect {
                        x: 0.0,
                        y: 0.0,
                        width: 200.0,
                        height: 200.0,
                    },
                    radii: [0.0; 4],
                    color: [0.2, 0.4, 0.8, 0.5],
                    bottom: None,
                    border: None,
                }),
            },
            Edit::Node {
                id: id(3),
                node: NodeData::Glass(Glass {
                    rect: Rect {
                        x: 0.0,
                        y: 0.0,
                        width: 200.0,
                        height: 48.0,
                    },
                    radii: [0.0; 4],
                    contrast: Contrast::None,
                    frost: 2,
                    at_edge: [true; 4],
                    behind_window: false,
                    ..Glass::default()
                }),
            },
            Edit::Children {
                group: id(1),
                children: vec![id(2), id(3)],
            },
            Edit::Root(Some(id(1))),
        ];
        let mut bytes = Vec::new();
        for edit in edits {
            edit.write_within_limits(&mut bytes);
        }
        let mut model = Model::default();
        model.apply(&bytes, now, Pace::default());
        let elements = {
            let mut renderer = drawing.renderer.borrow_mut();
            canvas.elements(&mut model, &mut renderer, Size::from((200, 200)), 120, now)
        };
        let glass_inside_opaque = elements.iter().any(|el| {
            matches!(
                &el.draw,
                meridian_renderer::scene::Draw::Effect { shader, .. }
                    if shader.name == meridian_renderer::gpu::programs::glass_inside::SHADER.name
            ) && !el.opaque.is_empty()
        });
        assert!(
            !glass_inside_opaque,
            "translucent-backed frosted glass must not mark glass_inside opaque"
        );
    });
}

fn test_glass_pane(
    id: meridian_renderer::scene::Id,
    rect: Rectangle<f64, meridian_renderer::geometry::Physical>,
    skip_below: usize,
) -> meridian_renderer::canvas::GlassPane {
    use meridian_renderer::glass::pane::{Contrast as RendererContrast, Placed};

    meridian_renderer::canvas::GlassPane {
        id,
        placed: Placed {
            rect,
            radii: [0.0; 4],
            opacity: 1.0,
            fade: 0.0,
            scale: 1.0,
            at_edge: [true; 4],
        },
        shape: Shape {
            rect: Rectangle::new(
                Point::from((rect.loc.x as i32, rect.loc.y as i32)),
                Size::from((rect.size.w as i32, rect.size.h as i32)),
            ),
            radii: [0; 4],
            opacity: 1.0,
        },
        contrast: RendererContrast::Adaptive,
        frost: 2,
        behind_window: false,
        clip: None,
        skip_below,
        room: None,
    }
}

fn test_solid_element(
    id: meridian_renderer::scene::Id,
    loc: (i32, i32),
    size: (i32, i32),
    color: [f32; 4],
    opaque: bool,
) -> meridian_renderer::OutputElement {
    let geometry = Rectangle::new(Point::from(loc), Size::from(size));
    let mut el = meridian_renderer::OutputElement::new(
        id,
        geometry,
        meridian_renderer::scene::Draw::Solid(color),
    );
    if opaque {
        el.opaque = vec![geometry];
    }
    el
}

#[test]
fn multi_member_cluster_shifts_behind_index_past_lower_member_spliced_elements() {
    use std::collections::HashSet;

    use meridian_renderer::scene::{Draw, Id};

    use super::{
        cluster::{PaneCluster, PreparedPane},
        frost_cluster,
    };

    with_own_canvas(|drawing, canvas| {
        let window = Rectangle::from_size(Size::from((240, 200)));
        let (upper_id, lower_id) = (Id::default(), Id::default());
        let upper_rect = Rectangle::new(Point::from((12.0, 8.0)), Size::from((64.0, 32.0)));
        let lower_rect = Rectangle::new(Point::from((0.0, 0.0)), Size::from((240.0, 48.0)));
        let upper_pane = test_glass_pane(upper_id, upper_rect, 0);
        let lower_pane = test_glass_pane(lower_id, lower_rect, 1);
        let blur = (2, 1.0);
        let needed = Rectangle::from_size(Size::from((240, 80)));
        let cluster = PaneCluster {
            anchor: lower_id,
            members: vec![
                PreparedPane {
                    pane: &lower_pane,
                    index: 1,
                    behind: 3,
                    placed: lower_pane.placed,
                    blur,
                    extent: lower_rect.to_i32_up(),
                    clip: None,
                    needed,
                },
                PreparedPane {
                    pane: &upper_pane,
                    index: 0,
                    behind: 1,
                    placed: upper_pane.placed,
                    blur,
                    extent: upper_rect.to_i32_up(),
                    clip: None,
                    needed: upper_rect.to_i32_up(),
                },
            ],
            needed,
            blur,
        };
        let mut elements = vec![
            test_solid_element(upper_id, (12, 8), (64, 32), [0.0; 4], false),
            test_solid_element(lower_id, (0, 0), (240, 48), [0.0; 4], false),
            test_solid_element(Id::default(), (0, 0), (240, 80), [0.2, 0.2, 0.2, 1.0], true),
            test_solid_element(
                Id::default(),
                (0, 0),
                (120, 200),
                [0.1, 0.2, 0.5, 0.5],
                false,
            ),
            test_solid_element(
                Id::default(),
                (120, 0),
                (120, 200),
                [0.5, 0.2, 0.1, 0.5],
                false,
            ),
        ];

        {
            let mut frosted = canvas.frosted.borrow_mut();
            let mut renderer = drawing.renderer.borrow_mut();
            let (mut active_anchors, mut active_panes) = (HashSet::new(), HashSet::new());
            let spliced = frost_cluster(
                &mut frosted,
                &mut renderer,
                &mut elements,
                &cluster,
                (window, 1.0, 0.5, false, false, Instant::now()),
                (&mut active_anchors, &mut active_panes),
            );
            assert!(
                spliced.iter().any(|&(idx, added)| idx == 1 && added > 0),
                "lower rimmed member must splice >1 element"
            );
        }
        let upper_inside_opaque = elements.iter().any(|el| {
            el.geometry.loc.x >= 12
                && el.geometry.loc.x + el.geometry.size.w <= 76
                && matches!(
                    &el.draw,
                    Draw::Effect { shader, .. }
                        if shader.name == meridian_renderer::gpu::programs::glass_inside::SHADER.name
                )
                && !el.opaque.is_empty()
        });
        assert!(
            !upper_inside_opaque,
            "upper cluster member must not read the shifted skipped opaque element as below-cluster backing"
        );
    });
}

#[test]
fn unfrosted_intra_window_glass_uses_solid_fallback_even_with_background_effect() {
    use std::sync::{Arc, atomic::AtomicBool};

    use meridian_renderer::{
        geometry::Scale, glass::pane::Contrast as RendererContrast, scene::Id,
    };
    use wayland_protocols::ext::background_effect::v1::client::ext_background_effect_manager_v1::ExtBackgroundEffectManagerV1;

    let (client, server_sock) = std::os::unix::net::UnixStream::pair().expect("socket pair");
    let server = std::thread::spawn(move || run_minimal_compositor(server_sock));
    let connection = Connection::from_socket(client).expect("wayland connection");
    let (globals, queue) =
        wayland_client::globals::registry_queue_init::<Heard>(&connection).expect("registry init");
    let handle = queue.handle();
    let compositor: WlCompositor = globals.bind(&handle, 4..=4, ()).expect("wl_compositor");
    let shm: Option<WlShm> = globals.bind(&handle, 1..=1, ()).ok();
    let blurs = Arc::new(AtomicBool::new(true));
    let manager: ExtBackgroundEffectManagerV1 = globals
        .bind(&handle, 1..=1, Arc::clone(&blurs))
        .expect("ext_background_effect_manager_v1");
    let surface = compositor.create_surface(&handle, crate::surface::Shared::default());
    let bound = Bound {
        compositor,
        shm,
        dmabuf: None,
        fractional: None,
        viewporter: None,
        effects: Some((manager, blurs)),
        syncobj: None,
        presentation: None,
    };
    let drawing =
        std::rc::Rc::new(OwnDrawing::open(None, bound, &[], handle).expect("own drawing"));
    drawing.look.borrow_mut().glass = [0.16, 0.17, 0.20, 1.0];
    let canvas = drawing.canvas(&surface, Told::default(), false);

    let (intra_id, behind_id) = (Id::default(), Id::default());
    let intra_rect = Rectangle::new(Point::from((16.0, 140.0)), Size::from((200.0, 44.0)));
    let behind_rect = Rectangle::new(Point::from((0.0, 0.0)), Size::from((80.0, 200.0)));
    let intra_pane = test_glass_pane(intra_id, intra_rect, 0);
    let mut behind_pane = test_glass_pane(behind_id, behind_rect, 0);
    behind_pane.behind_window = true;
    behind_pane.contrast = RendererContrast::Dark;

    let mut elements = vec![
        test_solid_element(intra_id, (16, 140), (0, 0), [0.0; 4], false),
        test_solid_element(behind_id, (0, 0), (0, 0), [0.0; 4], false),
    ];
    canvas.glass(
        &mut elements,
        &[intra_pane, behind_pane],
        Scale::from(1.0),
        false,
    );

    assert!(
        !elements[0].opaque.is_empty() && elements[0].geometry.size == Size::from((200, 44)),
        "unfrosted intra-window glass must receive opaque fallback backing even when ext_background_effect is bound"
    );
    assert_eq!(
        *canvas.blurred.borrow(),
        vec![(0, 0, 80, 200)],
        "only behind_window panes may be submitted to ext_background_effect"
    );
    assert_eq!(elements[1].geometry.size, Size::from((80, 200)));

    drop(canvas);
    drop(drawing);
    drop(surface);
    drop(queue);
    drop(connection);
    server.join().expect("server thread");
}
