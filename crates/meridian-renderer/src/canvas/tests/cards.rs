use std::{cell::RefCell, time::Instant};

use meridian_canvas::{
    Channel, Group, Image, NodeData, NodeId, Point as At, Rect, Rectangle as Filled,
};
use meridian_vulkan::Renderer;

use super::{DISPLAY, at_one, node_id, painting_at, shown, tree, written};
use crate::{
    canvas::{
        Spot, elements,
        model::{self, Model, Resources},
    },
    geometry::{Point, Rectangle, Size},
    gpu::testing::Gpu,
    icon::Icons,
    text::Glyphs,
};

fn card_row(row: u32, color: [f32; 4]) -> meridian_canvas::Edit {
    meridian_canvas::Edit::Node {
        id: node_id(10 + row),
        node: NodeData::Rectangle(Filled {
            rect: Rect {
                x: 20.0,
                y: row as f32 * 66.0 + 10.0,
                width: 260.0,
                height: 50.0,
            },
            radii: [0.0; 4],
            color,
            bottom: None,
            border: None,
        }),
    }
}

fn shade(row: u32) -> [f32; 4] {
    let shade = (row % 5) as f32 / 5.0;
    [shade, 1.0 - shade, 0.5, 1.0]
}

fn card(scrolled: f32, more: Vec<(u32, NodeData)>) -> Model {
    let mut edits = vec![
        moved_to(scrolled),
        meridian_canvas::Edit::Node {
            id: node_id(3),
            node: NodeData::Group(Group {
                clip: Some(meridian_canvas::Clip {
                    rect: Rect {
                        x: 10.0,
                        y: 0.0,
                        width: 280.0,
                        height: 40.0 * 66.0,
                    },
                    radii: [12.0; 4],
                    fade: At { x: 0.0, y: 0.0 },
                }),
                ..Group::default()
            }),
        },
    ];
    edits.extend((0..40).map(|row| card_row(row, shade(row))));
    let mut children: Vec<NodeId> = (0..40).map(|row| node_id(10 + row)).collect();
    for (number, node) in more {
        edits.push(meridian_canvas::Edit::Node {
            id: node_id(number),
            node,
        });
        children.push(node_id(number));
    }
    edits.extend([
        meridian_canvas::Edit::Children {
            group: node_id(3),
            children,
        },
        meridian_canvas::Edit::Children {
            group: node_id(2),
            children: vec![node_id(3)],
        },
    ]);
    tree(edits, vec![node_id(2)])
}

fn moved_to(scrolled: f32) -> meridian_canvas::Edit {
    meridian_canvas::Edit::Node {
        id: node_id(2),
        node: NodeData::Group(Group {
            translation: At {
                x: 0.0,
                y: -scrolled,
            },
            ..Group::default()
        }),
    }
}

#[test]
fn a_surface_moving_across_the_output_s_edge_moves_its_group_pictures_whole() {
    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let mut model = tree(
        vec![
            meridian_canvas::Edit::Node {
                id: node_id(2),
                node: NodeData::Group(Group {
                    shadows: vec![meridian_canvas::DropShadow {
                        offset: At { x: 0.0, y: 8.0 },
                        blur: 12.0,
                        color: [0.0, 0.0, 0.0, 0.5],
                    }],
                    ..Group::default()
                }),
            },
            card_row(1, shade(1)),
            meridian_canvas::Edit::Children {
                group: node_id(2),
                children: vec![node_id(11)],
            },
        ],
        vec![node_id(2)],
    );
    let output = Rectangle::from_size(Size::from(DISPLAY));
    let mut at = |x: f64| {
        let mut painting = painting_at(Instant::now(), &drawing);
        painting.area = Some(output);
        let spot = Spot {
            origin: Point::from((x, 0.0)),
            ..at_one()
        };
        let drawn = elements(
            &mut model,
            &Resources::default(),
            &mut gpu.renderer,
            spot,
            painting,
        );
        drawn
            .iter()
            .map(|element| element.geometry)
            .collect::<Vec<_>>()
    };
    let partly_off = at(-150.0);
    let further_off = at(-180.0);
    assert_ne!(partly_off, []);
    let moved: Vec<_> = partly_off
        .iter()
        .map(|place| Rectangle::new((place.loc.x - 30, place.loc.y).into(), place.size))
        .collect();
    assert_eq!(further_off, moved, "the same pictures, moved");
}

#[test]
fn a_card_shows_what_changed_in_it_in_sight_or_out_of_it() {
    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let resources = Resources::default();
    let now = Instant::now();
    let mut pixels_of = |model: &mut Model| {
        let drawn = elements(
            model,
            &resources,
            &mut gpu.renderer,
            at_one(),
            painting_at(now, &drawing),
        );
        shown(&mut gpu, drawn)
    };
    let mut model = card(0.0, Vec::new());
    // Its second tile drawn, then kept out of sight.
    for scrolled in [0.0, 300.0, 0.0] {
        model
            .tree
            .apply(moved_to(scrolled), &mut Vec::new())
            .expect("moved");
        pixels_of(&mut model);
    }
    let red = [1.0, 0.0, 0.0, 1.0];
    let blue = [0.0, 0.0, 1.0, 1.0];
    model
        .tree
        .apply(card_row(3, red), &mut Vec::new())
        .expect("set");
    model
        .tree
        .apply(card_row(10, blue), &mut Vec::new())
        .expect("set");
    let mut fresh = card(0.0, vec![]);
    fresh
        .tree
        .apply(card_row(3, red), &mut Vec::new())
        .expect("set");
    fresh
        .tree
        .apply(card_row(10, blue), &mut Vec::new())
        .expect("set");
    assert!(
        pixels_of(&mut model) == pixels_of(&mut fresh),
        "a row in sight changed"
    );
    model
        .tree
        .apply(moved_to(300.0), &mut Vec::new())
        .expect("moved");
    fresh
        .tree
        .apply(moved_to(300.0), &mut Vec::new())
        .expect("moved");
    let mut drawn_once = card(300.0, vec![]);
    drawn_once
        .tree
        .apply(card_row(3, red), &mut Vec::new())
        .expect("set");
    drawn_once
        .tree
        .apply(card_row(10, blue), &mut Vec::new())
        .expect("set");
    let expected = pixels_of(&mut drawn_once);
    assert!(
        pixels_of(&mut model) == expected,
        "a row changed out of sight comes into it"
    );
}

#[test]
fn a_card_shows_an_image_it_holds_as_the_image_changes() {
    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let now = Instant::now();
    let image = NodeData::Image(Image {
        rect: Rect {
            x: 40.0,
            y: 100.0,
            width: 80.0,
            height: 80.0,
        },
        image: meridian_canvas::ImageId(1),
        source: None,
        radii: [0.0; 4],
        blocks: 0,
        transform: meridian_canvas::Transform::Normal,
        tint: None,
    });
    let filled =
        |renderer: &mut Renderer, resources: &mut Resources, [blue, green, red]: [u8; 3]| {
            let pixels: Vec<u8> = [blue, green, red, 255].repeat(16 * 16);
            let texture = renderer
                .import_memory(
                    &pixels,
                    drm_fourcc::DrmFourcc::Argb8888 as u32,
                    (16, 16),
                    64,
                    false,
                )
                .expect("an image");
            resources.set_image(
                1,
                model::Image {
                    texture,
                    held: None,
                    content: None,
                },
            );
        };
    let mut resources = Resources::default();
    filled(&mut gpu.renderer, &mut resources, [0, 0, 255]);
    let mut model = card(0.0, vec![(60, image.clone())]);
    let drawn = elements(
        &mut model,
        &resources,
        &mut gpu.renderer,
        at_one(),
        painting_at(now, &drawing),
    );
    let before = shown(&mut gpu, drawn);
    filled(&mut gpu.renderer, &mut resources, [255, 0, 0]);
    let drawn = elements(
        &mut model,
        &resources,
        &mut gpu.renderer,
        at_one(),
        painting_at(now, &drawing),
    );
    let after = shown(&mut gpu, drawn);
    let mut fresh = card(0.0, vec![(60, image)]);
    let drawn = elements(
        &mut fresh,
        &resources,
        &mut gpu.renderer,
        at_one(),
        painting_at(now, &drawing),
    );
    assert!(after != before, "the image changed");
    assert!(
        after == shown(&mut gpu, drawn),
        "it shows the image as it is"
    );
}

#[test]
fn a_tinted_image_recolors_its_alpha_mask_to_the_requested_ink() {
    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let now = Instant::now();
    // 16x16 mask: left half opaque, right half transparent (BGRA premultiplied).
    let mut pixels = Vec::with_capacity(16 * 16 * 4);
    for _y in 0..16 {
        for x in 0..16 {
            if x < 8 {
                pixels.extend_from_slice(&[0, 0, 0, 255]);
            } else {
                pixels.extend_from_slice(&[0, 0, 0, 0]);
            }
        }
    }
    let texture = gpu
        .renderer
        .import_memory(
            &pixels,
            drm_fourcc::DrmFourcc::Argb8888 as u32,
            (16, 16),
            64,
            false,
        )
        .expect("mask texture");
    let mut resources = Resources::default();
    resources.set_image(
        1,
        model::Image {
            texture,
            held: None,
            content: None,
        },
    );
    let draw_with = |gpu: &mut Gpu, tint: [f32; 4]| {
        let mut model = card(
            0.0,
            vec![(
                60,
                NodeData::Image(Image {
                    rect: Rect {
                        x: 40.0,
                        y: 100.0,
                        width: 64.0,
                        height: 64.0,
                    },
                    image: meridian_canvas::ImageId(1),
                    source: Some(Rect {
                        x: 0.0,
                        y: 0.0,
                        width: 16.0,
                        height: 16.0,
                    }),
                    radii: [0.0; 4],
                    blocks: 0,
                    transform: meridian_canvas::Transform::Normal,
                    tint: Some(tint),
                }),
            )],
        );
        let drawn = elements(
            &mut model,
            &resources,
            &mut gpu.renderer,
            at_one(),
            painting_at(now, &drawing),
        );
        shown(gpu, drawn)
    };
    let dark = draw_with(&mut gpu, [0.1, 0.2, 0.8, 1.0]);
    let light = draw_with(&mut gpu, [0.9, 0.85, 0.2, 1.0]);
    let at = |buf: &[u8], x: usize, y: usize| {
        let i = (y * DISPLAY.0 as usize + x) * 4;
        [buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]
    };
    let dark_left = at(&dark, 56, 132);
    let light_left = at(&light, 56, 132);
    let dark_right = at(&dark, 88, 132);
    assert!(
        dark_left[2] > 180 && dark_left[0] < 40,
        "left half draws in dark blue tint: {dark_left:?}"
    );
    assert!(
        light_left[0] > 200 && light_left[1] > 190 && light_left[2] < 70,
        "left half switches to light yellow tint: {light_left:?}"
    );
    assert_eq!(
        dark_right,
        at(&light, 88, 132),
        "transparent mask half preserves backdrop unchanged"
    );
}

#[test]
fn what_a_card_holds_that_goes_on_by_itself_is_drawn_every_time() {
    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let resources = Resources::default();
    let rect = Rect {
        x: 40.0,
        y: 100.0,
        width: 60.0,
        height: 60.0,
    };
    let spinner = NodeData::Spinner(meridian_canvas::Spinner {
        rect,
        color: [1.0; 4],
    });
    let glass = NodeData::Glass(meridian_canvas::Glass {
        rect,
        radii: [8.0; 4],
        opacity: 1.0,
        contrast: meridian_canvas::Contrast::None,
        frost: 1,
        fade: 0.0,
        at_edge: [false; 4],
        behind_window: false,
    });
    let start = Instant::now();
    let mut spinning = card(0.0, vec![(60, spinner)]);
    let mut glazed = card(0.0, vec![(60, glass)]);
    for frame in 0..3 {
        let now = start + std::time::Duration::from_millis(frame * 16);
        for model in [&mut spinning, &mut glazed] {
            elements(
                model,
                &resources,
                &mut gpu.renderer,
                at_one(),
                painting_at(now, &drawing),
            );
        }
        assert!(spinning.spinning, "the spinner turns at frame {frame}");
        assert_eq!(glazed.glass.len(), 1, "the glass shows at frame {frame}");
    }
}

#[test]
fn a_row_on_its_way_in_a_card_is_drawn_where_it_is() {
    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let resources = Resources::default();
    let now = Instant::now();
    let mut model = card(0.0, Vec::new());
    elements(
        &mut model,
        &resources,
        &mut gpu.renderer,
        at_one(),
        painting_at(now, &drawing),
    );
    let mut bytes = Vec::new();
    meridian_canvas::Edit::Animate(meridian_canvas::Animation {
        node: node_id(12),
        channel: Channel::Bounds,
        target: [120.0, 142.0, 100.0, 50.0],
        velocity: None,
        curve: meridian_canvas::Curve::Spring { response: 1.0 },
        cookie: 0,
    })
    .write(&mut bytes);
    model.apply(&bytes, now, model::Pace::default());
    let sooner = now + std::time::Duration::from_millis(100);
    elements(
        &mut model,
        &resources,
        &mut gpu.renderer,
        at_one(),
        painting_at(sooner, &drawing),
    );
    let later = now + std::time::Duration::from_millis(200);
    let row = &model.tree.get(node_id(12)).expect("the row").data;
    let shown_row = model.shown(node_id(12), row, later).into_owned();
    let drawn = elements(
        &mut model,
        &resources,
        &mut gpu.renderer,
        at_one(),
        painting_at(later, &drawing),
    );
    let mut fresh = card(0.0, Vec::new());
    fresh
        .tree
        .apply(
            meridian_canvas::Edit::Node {
                id: node_id(12),
                node: shown_row,
            },
            &mut Vec::new(),
        )
        .expect("set");
    let expected = elements(
        &mut fresh,
        &resources,
        &mut gpu.renderer,
        at_one(),
        painting_at(later, &drawing),
    );
    assert!(shown(&mut gpu, drawn) == shown(&mut gpu, expected));
}

#[test]
fn a_card_moved_by_part_of_a_pixel_is_drawn_where_it_is() {
    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let mut resources = Resources::default();
    let text = written(&mut resources);
    let now = Instant::now();
    let mut model = card(0.0, vec![text.clone()]);
    elements(
        &mut model,
        &resources,
        &mut gpu.renderer,
        at_one(),
        painting_at(now, &drawing),
    );
    let half = Spot {
        origin: Point::from((0.5, 0.5)),
        ..at_one()
    };
    let drawn = elements(
        &mut model,
        &resources,
        &mut gpu.renderer,
        half,
        painting_at(now, &drawing),
    );
    let expected = elements(
        &mut card(0.0, vec![text]),
        &resources,
        &mut gpu.renderer,
        half,
        painting_at(now, &drawing),
    );
    assert!(shown(&mut gpu, drawn) == shown(&mut gpu, expected));
}

fn shadowed_card_model(flush_top_hover: bool) -> Model {
    use meridian_canvas::{Clip, Edit, Shadow};

    let whole = Rect {
        x: 0.0,
        y: 0.0,
        width: 240.0,
        height: 160.0,
    };
    let mut edits = vec![
        Edit::Node {
            id: node_id(2),
            node: NodeData::Group(Group {
                translation: At { x: 30.0, y: 20.0 },
                ..Group::default()
            }),
        },
        Edit::Node {
            id: node_id(3),
            node: NodeData::Shadow(Shadow {
                rect: whole,
                radii: [12.0; 4],
                offset: At { x: 0.0, y: 2.0 },
                blur: 8.0,
                spread: 0.0,
                color: [0.0, 0.0, 0.0, 0.16],
                inset: false,
            }),
        },
        Edit::Node {
            id: node_id(4),
            node: NodeData::Rectangle(Filled {
                rect: whole,
                radii: [12.0; 4],
                color: [0.96, 0.96, 0.98, 1.0],
                bottom: None,
                border: None,
            }),
        },
        Edit::Node {
            id: node_id(5),
            node: NodeData::Group(Group {
                clip: Some(Clip {
                    rect: whole,
                    radii: [12.0; 4],
                    fade: At { x: 0.0, y: 0.0 },
                }),
                ..Group::default()
            }),
        },
        Edit::Node {
            id: node_id(6),
            node: NodeData::Rectangle(Filled {
                rect: Rect {
                    x: 16.0,
                    y: 16.0,
                    width: 208.0,
                    height: 128.0,
                },
                radii: [0.0; 4],
                color: [0.2, 0.4, 0.8, 1.0],
                bottom: None,
                border: None,
            }),
        },
    ];
    let mut cut_children = vec![node_id(6)];
    if flush_top_hover {
        edits.push(Edit::Node {
            id: node_id(7),
            node: NodeData::Rectangle(Filled {
                rect: Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 240.0,
                    height: 44.0,
                },
                radii: [0.0; 4],
                color: [0.9, 0.2, 0.2, 1.0],
                bottom: None,
                border: None,
            }),
        });
        cut_children.insert(0, node_id(7));
    }
    edits.push(Edit::Children {
        group: node_id(5),
        children: cut_children,
    });
    edits.push(Edit::Children {
        group: node_id(2),
        children: vec![node_id(3), node_id(4), node_id(5)],
    });
    tree(edits, vec![node_id(2)])
}

#[test]
fn rounded_clip_skips_offscreen_tiles_when_children_clear_corners_and_re_enables_on_hover() {
    use meridian_canvas::Edit;

    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let resources = Resources::default();
    let now = Instant::now();
    let tile_textures = |renderer: &meridian_vulkan::Renderer| -> usize {
        renderer
            .gpu_memory()
            .0
            .iter()
            .filter(|entry| entry.what == "group tile" || entry.what == "group picture")
            .map(|entry| entry.textures)
            .sum()
    };

    for simple_corners in [false, true] {
        gpu.renderer.simple_corners = simple_corners;
        let mut model = shadowed_card_model(false);
        let drawn = elements(
            &mut model,
            &resources,
            &mut gpu.renderer,
            at_one(),
            painting_at(now, &drawing),
        );
        gpu.renderer.flush().expect("flush");
        gpu.renderer.cleanup();
        assert_eq!(
            tile_textures(&gpu.renderer),
            0,
            "inset children clearing rounded corners must not allocate offscreen tiles (simple={simple_corners})"
        );
        let direct_pixels = shown(&mut gpu, drawn);

        // Hovered top row touches the top rounded corners -> allocates tiles and clips corners.
        let mut hovered = shadowed_card_model(true);
        let hover_drawn = elements(
            &mut hovered,
            &resources,
            &mut gpu.renderer,
            at_one(),
            painting_at(now, &drawing),
        );
        gpu.renderer.flush().expect("flush");
        gpu.renderer.cleanup();
        assert!(
            tile_textures(&gpu.renderer) > 0,
            "flush child touching rounded corners must engage rounded clip tiles"
        );
        let hover_pixels = shown(&mut gpu, hover_drawn);
        // The outermost top-left corner pixel (30, 20) must NOT show the red hover fill.
        let corner_offset = ((20 * DISPLAY.0 + 30) * 4) as usize;
        assert!(
            hover_pixels[corner_offset] < 180,
            "rounded clip must mask the corner pixel of flush hover fill: {:?}",
            &hover_pixels[corner_offset..corner_offset + 4]
        );
        // Removing the flush hover child drops the offscreen tile layer again and restores exact pixels.
        hovered
            .tree
            .apply(
                Edit::Children {
                    group: node_id(5),
                    children: vec![node_id(6)],
                },
                &mut Vec::new(),
            )
            .expect("unhover");
        let unhovered = elements(
            &mut hovered,
            &resources,
            &mut gpu.renderer,
            at_one(),
            painting_at(now, &drawing),
        );
        gpu.renderer.flush().expect("flush");
        while gpu.renderer.running() {
            gpu.renderer.cleanup();
            std::thread::yield_now();
        }
        gpu.renderer.cleanup();
        assert_eq!(tile_textures(&gpu.renderer), 0);
        assert_eq!(shown(&mut gpu, unhovered), direct_pixels);
    }
    gpu.renderer.simple_corners = false;
}
