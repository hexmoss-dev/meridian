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

#[test]
fn frosted_and_fallback_glass_respect_ancestor_clip_bounds() {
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

    drop(canvas);
    drop(drawing);
    drop(surface);
    drop(queue);
    drop(connection);
    server.join().expect("server thread");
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

#[test]
fn adaptive_contrast_veil_stays_neutral_for_external_compositor_fallback() {
    use meridian_renderer::glass::pane::Contrast as RendererContrast;

    assert_eq!(RendererContrast::Adaptive.veil(), None);
    assert_eq!(RendererContrast::Dark.veil(), Some([0.0, 0.0, 0.0, 0.6]));
    assert_eq!(RendererContrast::Light.veil(), Some([0.6, 0.6, 0.6, 0.6]));
}
