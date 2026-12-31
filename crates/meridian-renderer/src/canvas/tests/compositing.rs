use std::{
    cell::RefCell,
    time::{Duration, Instant},
};

use meridian_canvas::{Channel, Filter, Group, NodeData, Point as At, Rect, Rectangle as Filled};

use super::{DISPLAY, at_one, node_id, painting_at, shown, tree, written};
use crate::{
    canvas::{
        Layer, Layers, Painting, Shapes, Spot,
        builder::Building,
        elements,
        layer::Look,
        model::{self, Model, PICTURES_KEPT_FOR, Resources},
        node::look,
        reach::Reach,
        surface::whole,
        transform::Placing,
    },
    geometry::{Point, Rectangle, Scale, Size},
    gpu::testing::Gpu,
    icon::Icons,
    rounded::Radii,
    text::Glyphs,
};

#[test]
fn glass_in_a_cut_group_is_cut_where_the_canvas_shows_stretched() {
    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let resources = Resources::default();
    let cut = meridian_canvas::Clip {
        rect: Rect {
            x: 20.0,
            y: 20.0,
            width: 200.0,
            height: 200.0,
        },
        radii: [0.0; 4],
        fade: At { x: 0.0, y: 0.0 },
    };
    let glass = meridian_canvas::Glass {
        rect: Rect {
            x: 40.0,
            y: 40.0,
            width: 100.0,
            height: 100.0,
        },
        radii: [0.0; 4],
        opacity: 1.0,
        contrast: meridian_canvas::Contrast::None,
        frost: 3,
        fade: 0.0,
        at_edge: [false; 4],
        behind_window: false,
    };
    let edits = vec![
        meridian_canvas::Edit::Node {
            id: node_id(2),
            node: NodeData::Group(Group {
                clip: Some(cut),
                ..Group::default()
            }),
        },
        meridian_canvas::Edit::Node {
            id: node_id(3),
            node: NodeData::Glass(glass),
        },
        meridian_canvas::Edit::Children {
            group: node_id(2),
            children: vec![node_id(3)],
        },
    ];
    let mut model = tree(edits, vec![node_id(2)]);
    let spot = Spot {
        origin: Point::from((500.0, 300.0)),
        scale: Scale::from(1.0),
        alpha: 1.0,
    };
    let painting = Painting {
        stretch: Scale::from(0.5),
        ..painting_at(Instant::now(), &drawing)
    };
    let drawn = elements(&mut model, &resources, &mut gpu.renderer, spot, painting);
    let pane = model.glass.first().expect("a pane");
    let mark = drawn
        .iter()
        .find(|element| element.id == pane.id)
        .expect("its mark");
    let rect = pane.placed.rect;
    let middle = Point::from((
        rect.loc.x + rect.size.w / 2.0,
        rect.loc.y + rect.size.h / 2.0,
    ));
    assert!(
        mark.clip.is_none_or(|clip| clip.to_f64().contains(middle)),
        "the pane at {rect:?} is cut to {:?}",
        mark.clip
    );
}

#[test]
fn a_canvas_cut_to_a_fractional_window_shape_matches_one_picture_and_keeps_interior_direct() {
    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let resources = Resources::default();
    let now = Instant::now();
    let make_model = || {
        tree(
            vec![
                meridian_canvas::Edit::Node {
                    id: node_id(2),
                    node: NodeData::Rectangle(Filled {
                        rect: Rect {
                            x: 0.0,
                            y: 0.0,
                            width: 300.0,
                            height: 200.0,
                        },
                        radii: [0.0; 4],
                        color: [0.2, 0.5, 0.9, 1.0],
                        bottom: None,
                        border: None,
                    }),
                },
                meridian_canvas::Edit::Node {
                    id: node_id(3),
                    node: NodeData::Rectangle(Filled {
                        rect: Rect {
                            x: 40.0,
                            y: 30.0,
                            width: 220.0,
                            height: 140.0,
                        },
                        radii: [8.0; 4],
                        color: [0.95, 0.3, 0.2, 1.0],
                        bottom: None,
                        border: None,
                    }),
                },
            ],
            vec![node_id(2), node_id(3)],
        )
    };
    let spot = Spot {
        origin: Point::from((50.25, 40.5)),
        scale: Scale::from(1.75),
        alpha: 1.0,
    };
    let shape_rect = Rectangle::new((50.25, 40.5).into(), (525.0, 350.0).into());
    let radii = Radii::all(12.0 * 1.75);
    let painting = Painting {
        shape: Some((shape_rect, radii)),
        ..painting_at(now, &drawing)
    };
    let mut model = make_model();
    let drawn = elements(&mut model, &resources, &mut gpu.renderer, spot, painting);
    // Interior elements stay direct instead of flattening into one full-window picture.
    assert!(
        drawn.len() > 4,
        "expected four corners and direct interior elements, got {}",
        drawn.len()
    );
    let actual = shown(&mut gpu, drawn);

    // Compare against a single full-window offscreen layer cut to the edge-rounded shape.
    let mut ref_model = make_model();
    let unshaped = elements(
        &mut ref_model,
        &resources,
        &mut gpu.renderer,
        spot,
        painting_at(now, &drawing),
    );
    let loc = shape_rect.loc.to_i32_round();
    let end = (shape_rect.loc + shape_rect.size.to_point()).to_i32_round();
    let snapped = Rectangle::new(loc, (end - loc).to_size());
    let look = Look {
        clip: Some((snapped.to_f64(), radii)),
        blur: (0.0, 0.0),
        brightness: 1.0,
        saturation: 1.0,
        shadows: Vec::new(),
        fade: [0.0; 4],
        opacity: 1.0,
    };
    let surface = spot.physical(whole(&ref_model));
    let mut ref_layer = Layer::default();
    let ref_elems = ref_layer
        .elements(&mut gpu.renderer, unshaped, &look, (surface, false), "ref")
        .expect("ref layer");
    let expected = shown(&mut gpu, ref_elems);
    let max_diff = actual
        .iter()
        .zip(&expected)
        .map(|(&a, &b)| a.abs_diff(b))
        .max()
        .unwrap_or(0);
    assert!(
        max_diff <= 1,
        "fractional cut_to differs from single picture by {max_diff}"
    );
}

#[test]
fn a_faded_group_with_disjoint_elements_or_single_text_skips_offscreen_picture() {
    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let mut resources = Resources::default();
    let (_, mut text_data) = written(&mut resources);
    // Extend glyphs past a single RUN chunk within the 300px canvas width
    // so the text emits multiple glyph-run elements.
    if let NodeData::Text(text) = &mut text_data {
        let base = text.glyphs.clone();
        text.glyphs.clear();
        for row in 0..8 {
            for (i, g) in base.iter().enumerate() {
                text.glyphs.push(meridian_canvas::Glyph {
                    id: g.id,
                    offset: At {
                        x: i as f32 * 9.0,
                        y: row as f32 * 18.0,
                    },
                });
            }
        }
    }
    let mut model = tree(
        vec![
            meridian_canvas::Edit::Node {
                id: node_id(2),
                node: NodeData::Group(Group {
                    opacity: 0.65,
                    ..Group::default()
                }),
            },
            meridian_canvas::Edit::Node {
                id: node_id(3),
                node: NodeData::Rectangle(Filled {
                    rect: Rect {
                        x: 10.0,
                        y: 10.0,
                        width: 40.0,
                        height: 40.0,
                    },
                    radii: [0.0; 4],
                    color: [1.0, 0.0, 0.0, 1.0],
                    bottom: None,
                    border: None,
                }),
            },
            meridian_canvas::Edit::Node {
                id: node_id(4),
                node: NodeData::Rectangle(Filled {
                    rect: Rect {
                        x: 80.0,
                        y: 10.0,
                        width: 40.0,
                        height: 40.0,
                    },
                    radii: [0.0; 4],
                    color: [0.0, 1.0, 0.0, 1.0],
                    bottom: None,
                    border: None,
                }),
            },
            meridian_canvas::Edit::Children {
                group: node_id(2),
                children: vec![node_id(3), node_id(4)],
            },
            meridian_canvas::Edit::Node {
                id: node_id(5),
                node: NodeData::Group(Group {
                    opacity: 0.65,
                    ..Group::default()
                }),
            },
            meridian_canvas::Edit::Node {
                id: node_id(6),
                node: text_data,
            },
            meridian_canvas::Edit::Children {
                group: node_id(5),
                children: vec![node_id(6)],
            },
        ],
        vec![node_id(2), node_id(5)],
    );
    let drawn = elements(
        &mut model,
        &resources,
        &mut gpu.renderer,
        at_one(),
        painting_at(Instant::now(), &drawing),
    );
    assert!(
        drawn.len() >= 4,
        "expected direct elements, got {}",
        drawn.len()
    );
    assert!(
        model.pictures.layers.until(PICTURES_KEPT_FOR).is_none(),
        "expected no offscreen group picture for disjoint elements or single faded text"
    );
}

#[test]
fn nested_scaled_groups_bound_cumulative_scale_and_blur() {
    let scaled = Group {
        scale: At {
            x: meridian_canvas::limits::SCALE,
            y: meridian_canvas::limits::SCALE,
        },
        ..Group::default()
    };
    let blurred = Group {
        filter: Some(Filter {
            blur: 100.0,
            brightness: 1.0,
            saturation: 1.0,
        }),
        ..scaled.clone()
    };
    let placed = Placing {
        offset: (0.0, 0.0),
        scale: (1.0, 1.0),
    }
    .within(&scaled)
    .within(&scaled)
    .within(&blurred);
    let max_scale = f64::from(meridian_canvas::limits::SCALE);
    assert!(
        placed.scale.0 <= max_scale && placed.scale.1 <= max_scale,
        "cumulative scale {:?} exceeded {max_scale}",
        placed.scale
    );
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let group_look = look(
        &blurred,
        placed,
        at_one(),
        painting_at(Instant::now(), &drawing),
        [0.0; 4],
    );
    let max_blur = f64::from(meridian_canvas::limits::BLUR);
    assert!(
        group_look.blur.0 <= max_blur && group_look.blur.1 <= max_blur,
        "blur {:?} exceeded {max_blur}",
        group_look.blur
    );
}

#[test]
fn nested_scaled_groups_with_blur_draw_without_overflow() {
    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let scaled = Group {
        scale: At {
            x: meridian_canvas::limits::SCALE,
            y: meridian_canvas::limits::SCALE,
        },
        ..Group::default()
    };
    let blurred = Group {
        filter: Some(Filter {
            blur: 0.01,
            brightness: 1.0,
            saturation: 1.0,
        }),
        ..scaled.clone()
    };
    let rect = Filled {
        rect: Rect {
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
        },
        radii: [0.0; 4],
        color: [1.0, 0.0, 0.0, 1.0],
        bottom: None,
        border: None,
    };
    let mut edits: Vec<_> = (2..=5)
        .map(|id| meridian_canvas::Edit::Node {
            id: node_id(id),
            node: NodeData::Group(scaled.clone()),
        })
        .collect();
    edits.push(meridian_canvas::Edit::Node {
        id: node_id(6),
        node: NodeData::Group(blurred),
    });
    edits.push(meridian_canvas::Edit::Node {
        id: node_id(7),
        node: NodeData::Rectangle(rect),
    });
    edits.extend((2..=6).map(|id| meridian_canvas::Edit::Children {
        group: node_id(id),
        children: vec![node_id(id + 1)],
    }));
    let mut model = tree(edits, vec![node_id(2)]);
    let drawn = elements(
        &mut model,
        &Resources::default(),
        &mut gpu.renderer,
        at_one(),
        painting_at(Instant::now(), &drawing),
    );
    assert!(!drawn.is_empty());
}

#[test]
fn a_turned_group_entering_a_clipped_parent_is_not_culled() {
    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let clipped = Group {
        clip: Some(meridian_canvas::Clip {
            rect: Rect {
                x: 160.0,
                y: 0.0,
                width: 160.0,
                height: 240.0,
            },
            radii: [0.0; 4],
            fade: At { x: 0.0, y: 0.0 },
        }),
        ..Group::default()
    };
    let turned = Group {
        translation: At { x: 160.0, y: 120.0 },
        pivot: At { x: 0.0, y: 0.0 },
        turn: 90.0,
        ..Group::default()
    };
    let rect = Filled {
        rect: Rect {
            x: -60.0,
            y: -100.0,
            width: 40.0,
            height: 40.0,
        },
        radii: [0.0; 4],
        color: [1.0, 0.0, 0.0, 1.0],
        bottom: None,
        border: None,
    };
    let mut model = tree(
        vec![
            meridian_canvas::Edit::Node {
                id: node_id(2),
                node: NodeData::Group(clipped),
            },
            meridian_canvas::Edit::Node {
                id: node_id(3),
                node: NodeData::Group(turned),
            },
            meridian_canvas::Edit::Node {
                id: node_id(4),
                node: NodeData::Rectangle(rect),
            },
            meridian_canvas::Edit::Children {
                group: node_id(3),
                children: vec![node_id(4)],
            },
            meridian_canvas::Edit::Children {
                group: node_id(2),
                children: vec![node_id(3)],
            },
        ],
        vec![node_id(2)],
    );
    let mut painting = painting_at(Instant::now(), &drawing);
    painting.area = Some(Rectangle::new((160, 0).into(), (160, 240).into()));
    let drawn = elements(
        &mut model,
        &Resources::default(),
        &mut gpu.renderer,
        at_one(),
        painting,
    );
    let pixels = shown(&mut gpu, drawn);
    let at = ((80 * DISPLAY.0 + 240) * 4) as usize;
    assert_eq!(
        &pixels[at..at + 4],
        &[255, 0, 0, 255],
        "rotated group inside clipped parent was culled"
    );
}

fn zero_scale_animated_model(now: Instant) -> Model {
    let ancestor = Group {
        scale: At { x: 0.0, y: 1.0 },
        ..Group::default()
    };
    let child = Group {
        scale: At { x: 0.5, y: 0.5 },
        ..Group::default()
    };
    let rect = Filled {
        rect: Rect {
            x: 0.0,
            y: 0.0,
            width: 80.0,
            height: 60.0,
        },
        radii: [8.0; 4],
        color: [1.0, 0.0, 0.0, 1.0],
        bottom: None,
        border: None,
    };
    let mut model = tree(
        vec![
            meridian_canvas::Edit::Node {
                id: node_id(2),
                node: NodeData::Group(ancestor),
            },
            meridian_canvas::Edit::Node {
                id: node_id(3),
                node: NodeData::Group(child),
            },
            meridian_canvas::Edit::Node {
                id: node_id(4),
                node: NodeData::Rectangle(rect),
            },
            meridian_canvas::Edit::Children {
                group: node_id(3),
                children: vec![node_id(4)],
            },
            meridian_canvas::Edit::Children {
                group: node_id(2),
                children: vec![node_id(3)],
            },
        ],
        vec![node_id(2)],
    );
    let mut bytes = Vec::new();
    meridian_canvas::Edit::Animate(meridian_canvas::Animation {
        node: node_id(3),
        channel: Channel::Scale,
        target: [1.0, 1.0, 0.0, 0.0],
        velocity: None,
        curve: meridian_canvas::Curve::Spring { response: 1.0 },
        cookie: 0,
    })
    .write(&mut bytes);
    model.apply(&bytes, now, model::Pace::default());
    model
}

#[test]
fn zero_scale_ancestor_disables_resize_without_nan() {
    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let now = Instant::now();
    let mut model = zero_scale_animated_model(now);

    let later = now + std::time::Duration::from_millis(50);
    let content = &model.tree.get(node_id(3)).expect("child group").data;
    let NodeData::Group(animated) = model.shown(node_id(3), content, later).into_owned() else {
        panic!("expected child group");
    };

    let resources = Resources::default();
    let mut layers = Layers::default();
    let mut shapes = Shapes::default();
    let mut group_cache = super::super::builder::GroupCache::default();
    let bounds = Rectangle::from_size(Size::from(DISPLAY));
    let building = Building {
        canvas: &model,
        resources: &resources,
        layers: &mut layers,
        shapes: &mut shapes,
        group_cache: &mut group_cache,
        emitted_images: Vec::new(),
        baked_live_slot: false,
        glass: Vec::new(),
        glass_ids: foldhash::HashSet::default(),
        renderer: &mut gpu.renderer,
        spot: at_one(),
        painting: painting_at(later, &drawing),
        bounds,
        surface: bounds,
        spinning: false,
        cuts: Vec::new(),
        clips: Vec::new(),
        stuck: Vec::new(),
        reach: Reach::new(&model, later),
        in_tiles: false,
        in_flight: false,
        glass_coverage: crate::ink_shadow::GlassCoverage::default(),
        group_opacity: 1.0,
        own_underlay: 0,
    };
    for ancestor_scale in [(0.0, 1.0), (1.0, 0.0)] {
        let placing = Placing {
            offset: (0.0, 0.0),
            scale: ancestor_scale,
        };
        assert!(
            building.resize(node_id(3), &animated, placing).is_none(),
            "zero-scale ancestor {ancestor_scale:?} must not produce a resize transform"
        );
    }
    drop(building);

    let drawn = elements(
        &mut model,
        &resources,
        &mut gpu.renderer,
        at_one(),
        painting_at(later, &drawing),
    );
    assert!(drawn.is_empty());
}

fn green_pixels(pixels: &[u8], width: i32, (x0, y0, x1, y1): (i32, i32, i32, i32)) -> usize {
    (y0..y1)
        .flat_map(|y| (x0..x1).map(move |x| ((y * width + x) * 4 + 1) as usize))
        .filter(|&offset| pixels[offset] > 100)
        .count()
}

fn turned_bar_group(at: (f32, f32), turn: f32) -> meridian_canvas::Edit {
    meridian_canvas::Edit::Node {
        id: node_id(3),
        node: NodeData::Group(Group {
            translation: At { x: at.0, y: at.1 },
            turn,
            pivot: At { x: 8.0, y: 8.0 },
            opacity: 0.62,
            ..Group::default()
        }),
    }
}

fn tiled_turned_bar_model((width, height): (u32, u32), at: (f32, f32), scroll_y: f32) -> Model {
    let mut model = Model::default();
    let mut effects = Vec::new();
    let clip = meridian_canvas::Clip {
        rect: Rect {
            x: 0.0,
            y: 0.0,
            width: width as f32,
            height: height as f32,
        },
        radii: [8.0; 4],
        fade: At { x: 0.0, y: 16.0 },
    };
    let bar = Filled {
        rect: Rect {
            x: 1.0,
            y: 5.0,
            width: 14.0,
            height: 6.0,
        },
        radii: [0.0; 4],
        color: [0.0, 1.0, 0.0, 1.0],
        bottom: None,
        border: None,
    };
    let backdrop = Filled {
        rect: Rect {
            x: 0.0,
            y: -20.0,
            width: width as f32,
            height: 1400.0,
        },
        radii: [0.0; 4],
        color: [0.0, 0.0, 0.2, 1.0],
        bottom: None,
        border: None,
    };
    for edit in [
        meridian_canvas::Edit::Size { width, height },
        meridian_canvas::Edit::Node {
            id: node_id(1),
            node: NodeData::Group(Group {
                clip: Some(clip),
                ..Group::default()
            }),
        },
        meridian_canvas::Edit::Node {
            id: node_id(2),
            node: NodeData::Group(Group {
                translation: At {
                    x: 0.0,
                    y: scroll_y,
                },
                ..Group::default()
            }),
        },
        turned_bar_group(at, 90.0),
        meridian_canvas::Edit::Node {
            id: node_id(4),
            node: NodeData::Rectangle(bar),
        },
        meridian_canvas::Edit::Children {
            group: node_id(3),
            children: vec![node_id(4)],
        },
        meridian_canvas::Edit::Node {
            id: node_id(5),
            node: NodeData::Rectangle(backdrop),
        },
        meridian_canvas::Edit::Children {
            group: node_id(2),
            children: vec![node_id(5), node_id(3)],
        },
        meridian_canvas::Edit::Children {
            group: node_id(1),
            children: vec![node_id(2)],
        },
        meridian_canvas::Edit::Root(Some(node_id(1))),
    ] {
        model.tree.apply(edit, &mut effects).expect("applied");
    }
    model
}

fn tile_texture_at(
    elements: &[crate::OutputElement],
    origin: Point<i32, crate::geometry::Physical>,
) -> meridian_vulkan::Texture {
    elements
        .iter()
        .find_map(|element| {
            (element.geometry.loc == origin).then(|| match &element.draw {
                crate::scene::Draw::Texture(sampled)
                | crate::scene::Draw::Effect {
                    input: crate::scene::Input::Texture(sampled),
                    ..
                } => sampled.image.clone(),
                crate::scene::Draw::Solid(_) | crate::scene::Draw::Effect { .. } => {
                    panic!("expected tiled texture element")
                }
            })
        })
        .expect("matching tile element")
}

#[test]
fn turned_group_renders_in_offset_tile_and_tile_seam() {
    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let resources = Resources::default();
    let now = Instant::now();

    let mut offset_tile = tiled_turned_bar_model((1000, 1000), (640.0, 640.0), 0.0);
    let drawn = elements(
        &mut offset_tile,
        &resources,
        &mut gpu.renderer,
        at_one(),
        painting_at(now, &drawing),
    );
    assert!(drawn.iter().all(|element| element.kind() != "turned"));
    let pixels = shown(&mut gpu, drawn);
    assert!(green_pixels(&pixels, DISPLAY.0, (646, 641, 650, 644)) > 0);
    assert_eq!(green_pixels(&pixels, DISPLAY.0, (641, 646, 644, 650)), 0);

    let mut scaled_tile = tiled_turned_bar_model((650, 650), (400.0, 400.0), 0.0);
    let spot = Spot {
        origin: Point::from((20.0, 30.0)),
        scale: Scale::from(1.75),
        alpha: 1.0,
    };
    let drawn = elements(
        &mut scaled_tile,
        &resources,
        &mut gpu.renderer,
        spot,
        painting_at(now, &drawing),
    );
    let pixels = shown(&mut gpu, drawn);
    assert!(green_pixels(&pixels, DISPLAY.0, (716, 726, 756, 766)) > 0);

    let mut straddling = tiled_turned_bar_model((1000, 1000), (504.0, 504.0), 0.0);
    let drawn = elements(
        &mut straddling,
        &resources,
        &mut gpu.renderer,
        at_one(),
        painting_at(now, &drawing),
    );
    let pixels = shown(&mut gpu, drawn);
    assert!(green_pixels(&pixels, DISPLAY.0, (509, 505, 515, 512)) > 0);
    assert!(green_pixels(&pixels, DISPLAY.0, (509, 512, 515, 519)) > 0);
}

fn read_tile_pixels(
    gpu: &mut Gpu,
    drawn: &[crate::OutputElement],
    origin: Point<i32, crate::geometry::Physical>,
) -> (i32, Vec<u8>) {
    let tile = tile_texture_at(drawn, origin);
    let (raw_w, raw_h) = tile.size();
    let (tile_w, tile_h) = (raw_w.cast_signed(), raw_h.cast_signed());
    let pixels = crate::gpu::testing::read(
        &mut gpu.renderer,
        &tile,
        Rectangle::from_size(Size::from((tile_w, tile_h))),
    )
    .expect("read tile")
    .pixels;
    (tile_w, pixels)
}

#[test]
fn turned_group_renders_in_scrolled_tile_overhang_past_surface_bounds() {
    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let resources = Resources::default();
    let now = Instant::now();

    let mut overhang = tiled_turned_bar_model((600, 400), (80.0, 450.0), -10.0);
    let drawn = elements(
        &mut overhang,
        &resources,
        &mut gpu.renderer,
        at_one(),
        painting_at(now, &drawing),
    );
    let (tile_w, pixels) = read_tile_pixels(&mut gpu, &drawn, Point::from((0, -10)));
    assert!(green_pixels(&pixels, tile_w, (86, 451, 90, 454)) > 0);
    assert_eq!(green_pixels(&pixels, tile_w, (81, 456, 84, 460)), 0);
}

#[test]
fn resizing_group_renders_in_scrolled_tile_overhang_past_surface_bounds() {
    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let resources = Resources::default();
    let now = Instant::now();

    let mut overhang = tiled_turned_bar_model((600, 400), (80.0, 450.0), -10.0);
    let mut bytes = Vec::new();
    meridian_canvas::Edit::Node {
        id: node_id(3),
        node: NodeData::Group(Group {
            translation: At { x: 80.0, y: 450.0 },
            scale: At { x: 0.5, y: 0.5 },
            opacity: 0.62,
            ..Group::default()
        }),
    }
    .write(&mut bytes);
    meridian_canvas::Edit::Animate(meridian_canvas::Animation {
        node: node_id(3),
        channel: Channel::Scale,
        target: [1.0, 1.0, 0.0, 0.0],
        velocity: None,
        curve: meridian_canvas::Curve::Spring { response: 1.0 },
        cookie: 1,
    })
    .write(&mut bytes);
    overhang.apply(&bytes, now, model::Pace::default());

    let drawn = elements(
        &mut overhang,
        &resources,
        &mut gpu.renderer,
        at_one(),
        painting_at(now + std::time::Duration::from_millis(50), &drawing),
    );
    let (tile_w, pixels) = read_tile_pixels(&mut gpu, &drawn, Point::from((0, -10)));
    assert!(green_pixels(&pixels, tile_w, (80, 450, 96, 466)) > 0);
}

fn held_bytes(renderer: &meridian_vulkan::Renderer, what: &str) -> u64 {
    renderer
        .gpu_memory()
        .0
        .iter()
        .filter(|entry| entry.what == what)
        .map(|entry| entry.bytes)
        .sum()
}

fn drain_gpu(renderer: &mut meridian_vulkan::Renderer) {
    renderer.flush().expect("flush");
    while renderer.running() {
        renderer.cleanup();
        std::thread::yield_now();
    }
}

fn apply_edits(model: &mut Model, edits: &[meridian_canvas::Edit], now: Instant) {
    let mut bytes = Vec::new();
    for edit in edits {
        edit.write(&mut bytes);
    }
    let (_, refused) = model.apply(&bytes, now, model::Pace::default());
    assert!(refused.is_none(), "edits refused: {refused:?}");
}

fn empty_model(width: u32, height: u32, now: Instant) -> Model {
    let mut model = Model::default();
    apply_edits(
        &mut model,
        &[
            meridian_canvas::Edit::Size { width, height },
            meridian_canvas::Edit::Node {
                id: node_id(1),
                node: NodeData::Group(Group::default()),
            },
            meridian_canvas::Edit::Root(Some(node_id(1))),
        ],
        now,
    );
    model
}

fn solid_node(id: u32, rect: Rect, color: [f32; 4]) -> meridian_canvas::Edit {
    meridian_canvas::Edit::Node {
        id: node_id(id),
        node: NodeData::Rectangle(Filled {
            rect,
            radii: [0.0; 4],
            color,
            bottom: None,
            border: None,
        }),
    }
}

fn page_group_edits(base: u32, rect: Rect, opacity: f32) -> Vec<meridian_canvas::Edit> {
    vec![
        meridian_canvas::Edit::Node {
            id: node_id(base),
            node: NodeData::Group(Group {
                opacity,
                clip: Some(meridian_canvas::Clip {
                    rect,
                    radii: [12.0; 4],
                    fade: At { x: 0.0, y: 0.0 },
                }),
                ..Group::default()
            }),
        },
        solid_node(base + 1, rect, [0.3, 0.5, 0.8, 1.0]),
        meridian_canvas::Edit::Children {
            group: node_id(base),
            children: vec![node_id(base + 1)],
        },
    ]
}

fn nested_cards_model(count: u32, now: Instant) -> Model {
    let mut model = empty_model(800, 600, now);
    let mut edits = vec![
        meridian_canvas::Edit::Node {
            id: node_id(2),
            node: NodeData::Group(Group::default()),
        },
        meridian_canvas::Edit::Children {
            group: node_id(1),
            children: vec![node_id(2)],
        },
    ];
    let mut cards = Vec::new();
    for card_idx in 0..count {
        let base = 100 + card_idx * 2;
        let rect = Rect {
            x: 0.0,
            y: card_idx as f32 * 520.0,
            width: 800.0,
            height: 500.0,
        };
        edits.extend(page_group_edits(base, rect, 1.0));
        cards.push(node_id(base));
    }
    edits.push(meridian_canvas::Edit::Children {
        group: node_id(2),
        children: cards,
    });
    apply_edits(&mut model, &edits, now);
    model
}

#[test]
fn destroyed_group_nodes_release_cached_layers_immediately() {
    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let resources = Resources::default();
    let now = Instant::now();
    let page_rect = Rect {
        x: 0.0,
        y: 0.0,
        width: 900.0,
        height: 700.0,
    };
    let mut model = empty_model(900, 700, now);
    let mut first_page_bytes = 0;
    for page in 0..5_u32 {
        let base = 10 + page * 10;
        let mut edits = page_group_edits(base, page_rect, 1.0);
        edits.push(meridian_canvas::Edit::Children {
            group: node_id(1),
            children: vec![node_id(base)],
        });
        if page > 0 {
            let prev = 10 + (page - 1) * 10;
            edits.push(meridian_canvas::Edit::Destroy(node_id(prev)));
            edits.push(meridian_canvas::Edit::Destroy(node_id(prev + 1)));
        }
        apply_edits(&mut model, &edits, now);
        let _ = elements(
            &mut model,
            &resources,
            &mut gpu.renderer,
            at_one(),
            painting_at(now, &drawing),
        );
        drain_gpu(&mut gpu.renderer);
        let bytes = held_bytes(&gpu.renderer, "group tile");
        if page == 0 {
            first_page_bytes = bytes;
            assert!(first_page_bytes > 0);
        } else {
            assert_eq!(bytes, first_page_bytes);
        }
    }
    apply_edits(
        &mut model,
        &[
            meridian_canvas::Edit::Children {
                group: node_id(1),
                children: Vec::new(),
            },
            meridian_canvas::Edit::Destroy(node_id(50)),
            meridian_canvas::Edit::Destroy(node_id(51)),
        ],
        now,
    );
    drain_gpu(&mut gpu.renderer);
    assert_eq!(held_bytes(&gpu.renderer, "group tile"), 0);
}

#[test]
fn settled_direct_group_releases_transition_picture_immediately() {
    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let resources = Resources::default();
    let now = Instant::now();
    let rect = Rect {
        x: 0.0,
        y: 0.0,
        width: 800.0,
        height: 600.0,
    };
    let mut model = empty_model(800, 600, now);
    apply_edits(
        &mut model,
        &[
            meridian_canvas::Edit::Node {
                id: node_id(2),
                node: NodeData::Group(Group {
                    opacity: 0.5,
                    ..Group::default()
                }),
            },
            solid_node(3, rect, [0.2, 0.4, 0.8, 1.0]),
            solid_node(4, rect, [0.8, 0.2, 0.3, 0.5]),
            meridian_canvas::Edit::Children {
                group: node_id(2),
                children: vec![node_id(3), node_id(4)],
            },
            meridian_canvas::Edit::Children {
                group: node_id(1),
                children: vec![node_id(2)],
            },
        ],
        now,
    );
    let _ = elements(
        &mut model,
        &resources,
        &mut gpu.renderer,
        at_one(),
        painting_at(now, &drawing),
    );
    assert!(held_bytes(&gpu.renderer, "group picture") > 0);
    apply_edits(
        &mut model,
        &[meridian_canvas::Edit::Node {
            id: node_id(2),
            node: NodeData::Group(Group {
                opacity: 1.0,
                ..Group::default()
            }),
        }],
        now,
    );
    let _ = elements(
        &mut model,
        &resources,
        &mut gpu.renderer,
        at_one(),
        painting_at(now, &drawing),
    );
    drain_gpu(&mut gpu.renderer);
    assert_eq!(held_bytes(&gpu.renderer, "group picture"), 0);
}

#[test]
fn cached_elements_hit_does_not_pin_inactive_layers_forever() {
    use std::time::Duration;

    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let resources = Resources::default();
    let start = Instant::now();
    let rect = Rect {
        x: 0.0,
        y: 0.0,
        width: 200.0,
        height: 200.0,
    };
    let mut model = empty_model(400, 400, start);
    let mut edits = page_group_edits(10, rect, 1.0);
    edits.extend(page_group_edits(20, rect, 1.0));
    edits.push(meridian_canvas::Edit::Children {
        group: node_id(1),
        children: vec![node_id(10), node_id(20)],
    });
    apply_edits(&mut model, &edits, start);
    let _ = elements(
        &mut model,
        &resources,
        &mut gpu.renderer,
        at_one(),
        painting_at(start, &drawing),
    );
    let both = held_bytes(&gpu.renderer, "group tile");
    assert!(both > 0);

    apply_edits(
        &mut model,
        &[meridian_canvas::Edit::Node {
            id: node_id(20),
            node: NodeData::Group(Group {
                opacity: 0.0,
                ..Group::default()
            }),
        }],
        start + Duration::from_millis(100),
    );
    for step in 1..=2 {
        let t = start + Duration::from_millis(100 * step);
        let _ = elements(
            &mut model,
            &resources,
            &mut gpu.renderer,
            at_one(),
            painting_at(t, &drawing),
        );
    }
    assert!(model.pictures.elements.is_some());
    for sec in (2..=14).step_by(2) {
        let t = start + Duration::from_secs(sec);
        let _ = elements(
            &mut model,
            &resources,
            &mut gpu.renderer,
            at_one(),
            painting_at(t, &drawing),
        );
    }
    drain_gpu(&mut gpu.renderer);
    let after = held_bytes(&gpu.renderer, "group tile");
    assert!(
        after < both,
        "inactive layer stayed pinned ({after} vs {both})"
    );
}

#[test]
fn scrolling_past_many_nested_clipped_groups_bounds_inactive_tile_vram() {
    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let resources = Resources::default();
    let now = Instant::now();
    let mut model = nested_cards_model(24, now);
    let mut peak = 0_u64;
    for step in 0..24_u32 {
        apply_edits(
            &mut model,
            &[meridian_canvas::Edit::Node {
                id: node_id(2),
                node: NodeData::Group(Group {
                    translation: At {
                        x: 0.0,
                        y: -(step as f32 * 520.0),
                    },
                    ..Group::default()
                }),
            }],
            now,
        );
        let _ = elements(
            &mut model,
            &resources,
            &mut gpu.renderer,
            at_one(),
            painting_at(now, &drawing),
        );
        drain_gpu(&mut gpu.renderer);
        peak = peak.max(held_bytes(&gpu.renderer, "group tile"));
    }
    assert!(
        peak <= 16 << 20,
        "nested clipped cards peaked at {peak} bytes"
    );
}

#[test]
fn off_viewport_tiles_evict_relative_to_clip_and_keep_near_margin() {
    let mut gpu = Gpu::any().expect("a GPU");
    let look = Look {
        clip: Some((
            Rectangle::new((0.0, 0.0).into(), (400.0, 300.0).into()),
            Radii::all(12.0),
        )),
        blur: (0.0, 0.0),
        brightness: 1.0,
        saturation: 1.0,
        fade: [0.0; 4],
        shadows: Vec::new(),
        opacity: 1.0,
    };
    let bounds = Rectangle::from_size(Size::from((2400, 600)));
    let id = crate::scene::Id::new();
    let mut layer = Layer::default();
    for step in 0..8_i32 {
        let origin_x = -step * 512;
        let inner = vec![crate::scene::Element::new(
            id,
            Rectangle::new((origin_x, 0).into(), (5000, 300).into()),
            crate::scene::Draw::Solid([0.1, 0.7, 0.3, 1.0]),
        )];
        let _ = layer
            .tiled(
                &mut gpu.renderer,
                &inner,
                &look,
                (Point::from((origin_x, 0)), bounds),
                None,
            )
            .expect("tiled");
    }
    drain_gpu(&mut gpu.renderer);
    let tile_count: usize = gpu
        .renderer
        .gpu_memory()
        .0
        .iter()
        .filter(|entry| entry.what == "group tile")
        .map(|entry| entry.textures)
        .sum();
    assert!(
        tile_count <= 3,
        "expected <= 3 tiles around narrow clip, kept {tile_count}"
    );
}

#[test]
fn faded_canvas_picture_is_released_after_transient_ttl() {
    use std::time::Duration;

    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let resources = Resources::default();
    let start = Instant::now();
    let rect = Rect {
        x: 0.0,
        y: 0.0,
        width: 400.0,
        height: 300.0,
    };
    let mut model = empty_model(400, 300, start);
    apply_edits(
        &mut model,
        &[
            solid_node(2, rect, [0.4, 0.4, 0.9, 1.0]),
            meridian_canvas::Edit::Children {
                group: node_id(1),
                children: vec![node_id(2)],
            },
        ],
        start,
    );
    let faded_spot = Spot {
        alpha: 0.5,
        ..at_one()
    };
    let _ = elements(
        &mut model,
        &resources,
        &mut gpu.renderer,
        faded_spot,
        painting_at(start, &drawing),
    );
    assert!(held_bytes(&gpu.renderer, "faded canvas") > 0);
    let later = start + Duration::from_secs(3);
    let _ = elements(
        &mut model,
        &resources,
        &mut gpu.renderer,
        at_one(),
        painting_at(later, &drawing),
    );
    model.let_go_of_pictures(later);
    drain_gpu(&mut gpu.renderer);
    assert_eq!(held_bytes(&gpu.renderer, "faded canvas"), 0);
}

fn dock_magnification_model(icon_names: &[&str], rest_scale: f32, now: Instant) -> Model {
    let mut model = empty_model(1440, 240, now);
    let mut edits = Vec::new();
    let mut top_children = Vec::new();
    for (index, name) in icon_names.iter().enumerate() {
        let base = 100 + index as u32 * 10;
        let x = 120.0 + index as f32 * 70.0;
        edits.extend([
            meridian_canvas::Edit::Node {
                id: node_id(base),
                node: NodeData::Group(Group {
                    translation: At { x, y: 80.0 },
                    ..Group::default()
                }),
            },
            meridian_canvas::Edit::Node {
                id: node_id(base + 1),
                node: NodeData::Group(Group {
                    scale: At {
                        x: rest_scale,
                        y: rest_scale,
                    },
                    ..Group::default()
                }),
            },
            meridian_canvas::Edit::Node {
                id: node_id(base + 2),
                node: NodeData::Icon(meridian_canvas::Icon {
                    rect: Rect {
                        x: 0.0,
                        y: 0.0,
                        width: 112.0,
                        height: 112.0,
                    },
                    names: vec![(*name).to_owned()],
                    palette: [[1.0; 4]; 4],
                }),
            },
            meridian_canvas::Edit::Node {
                id: node_id(base + 3),
                node: NodeData::Group(Group {
                    opacity: 0.45,
                    ..Group::default()
                }),
            },
            meridian_canvas::Edit::Node {
                id: node_id(base + 4),
                node: NodeData::Rectangle(Filled {
                    rect: Rect {
                        x: 52.0,
                        y: 116.0,
                        width: 8.0,
                        height: 4.0,
                    },
                    radii: [2.0; 4],
                    color: [1.0, 1.0, 1.0, 1.0],
                    bottom: None,
                    border: None,
                }),
            },
            meridian_canvas::Edit::Children {
                group: node_id(base + 3),
                children: vec![node_id(base + 4)],
            },
            meridian_canvas::Edit::Children {
                group: node_id(base + 1),
                children: vec![node_id(base + 2), node_id(base + 3)],
            },
            meridian_canvas::Edit::Children {
                group: node_id(base),
                children: vec![node_id(base + 1)],
            },
        ]);
        top_children.push(node_id(base));
    }
    edits.push(meridian_canvas::Edit::Children {
        group: node_id(1),
        children: top_children,
    });
    apply_edits(&mut model, &edits, now);
    model
}

struct MagnificationMotionStats {
    extra_icon_rasters: u64,
    peak_group_picture_bytes: u64,
    offscreen_runs: usize,
    offscreen_scene_runs: usize,
    offscreen_gpu_us: u128,
    max_icon_width: i32,
}

fn dock_scale_edits(
    count: usize,
    rest_scale: f32,
    step: u64,
    steps: u64,
) -> Vec<meridian_canvas::Edit> {
    let focus = step as f32 * (count as f32 / steps as f32);
    (0..count)
        .map(|index| {
            let base = 100 + index as u32 * 10;
            let distance = (focus - index as f32).abs();
            let bump = if distance < 2.5 {
                f32::midpoint((std::f32::consts::PI * distance / 2.5).cos(), 1.0)
            } else {
                0.0
            };
            let target = if step == steps / 2 && index == count / 2 {
                1.03
            } else {
                rest_scale + (1.0 - rest_scale) * bump
            };
            meridian_canvas::Edit::Animate(meridian_canvas::Animation {
                node: node_id(base + 1),
                channel: Channel::Scale,
                target: [target, target, 0.0, 0.0],
                velocity: None,
                curve: meridian_canvas::Curve::Spring { response: 0.06 },
                cookie: 0,
            })
        })
        .collect()
}

fn run_dock_magnification_motion(
    model: &mut Model,
    resources: &Resources,
    gpu: &mut Gpu,
    drawing: &(Glyphs, Icons, RefCell<crate::raster::Rasterizer>),
    spot: Spot,
    (icon_count, rest_scale, start, steps): (usize, f32, Instant, u64),
) -> (MagnificationMotionStats, Instant) {
    use std::time::Duration;

    let taken_before = drawing.1.taken();
    let mut stats = MagnificationMotionStats {
        extra_icon_rasters: 0,
        peak_group_picture_bytes: 0,
        offscreen_runs: 0,
        offscreen_scene_runs: 0,
        offscreen_gpu_us: 0,
        max_icon_width: 0,
    };
    let mut now = start;
    for step in 0..steps {
        now = start + Duration::from_millis((step + 1) * 8);
        let edits = dock_scale_edits(icon_count, rest_scale, step, steps);
        apply_edits(model, &edits, now);
        drawing.1.prepare("no-such-theme");
        let drawn = elements(
            model,
            resources,
            &mut gpu.renderer,
            spot,
            painting_at(now, drawing),
        );
        for element in &drawn {
            if element.kind() != "rounded_rect" {
                stats.max_icon_width = stats.max_icon_width.max(element.geometry.size.w);
            }
        }
        let _ = drawing
            .1
            .take_up(&mut gpu.renderer, &mut drawing.2.borrow_mut());
        drain_gpu(&mut gpu.renderer);
        stats.peak_group_picture_bytes = stats
            .peak_group_picture_bytes
            .max(held_bytes(&gpu.renderer, "group picture"));
        for (_, took) in gpu.renderer.take_gpu_runs().into_iter().flatten() {
            for (run, duration) in took.passes {
                if run.what != meridian_vulkan::UPLOADS {
                    stats.offscreen_runs += 1;
                    stats.offscreen_gpu_us += duration.as_micros();
                    stats.offscreen_scene_runs += usize::from(run.what == "scene");
                }
            }
        }
    }
    stats.extra_icon_rasters = drawing.1.taken() - taken_before;
    (stats, now)
}

#[test]
fn dock_magnification_motion_avoids_re_rasterization_and_offscreen_layers() {
    const ICONS: [&str; 8] = [
        "go-next-symbolic",
        "go-previous-symbolic",
        "go-up-symbolic",
        "go-down-symbolic",
        "list-add-symbolic",
        "list-remove-symbolic",
        "window-close-symbolic",
        "system-search-symbolic",
    ];
    let rest_scale = 64.0_f32 / 112.0;
    let mut gpu = Gpu::any().expect("a GPU");
    gpu.renderer.time_passes(true);
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let resources = Resources::default();
    let start = Instant::now();
    let spot = Spot {
        origin: Point::from((0.0, 0.0)),
        scale: Scale::from(1.75),
        alpha: 1.0,
    };
    let mut model = dock_magnification_model(&ICONS, rest_scale, start);

    drawing.1.prepare("no-such-theme");
    let _ = elements(
        &mut model,
        &resources,
        &mut gpu.renderer,
        spot,
        painting_at(start, &drawing),
    );
    let (warm_taken, _) = drawing
        .1
        .take_up(&mut gpu.renderer, &mut drawing.2.borrow_mut());
    assert_eq!(warm_taken, ICONS.len());
    let warm_elements = elements(
        &mut model,
        &resources,
        &mut gpu.renderer,
        spot,
        painting_at(start, &drawing),
    );
    assert_eq!(warm_elements.len(), ICONS.len() * 2);
    drain_gpu(&mut gpu.renderer);
    let _ = gpu.renderer.take_gpu_runs();

    let (stats, _) = run_dock_magnification_motion(
        &mut model,
        &resources,
        &mut gpu,
        &drawing,
        spot,
        (ICONS.len(), rest_scale, start, 32),
    );
    assert!(
        stats.max_icon_width >= 180,
        "expected icons to magnify near 196 px at peak, got {}",
        stats.max_icon_width
    );
    assert_eq!(
        stats.extra_icon_rasters, 0,
        "magnifying dock icons must not rasterize extra sizes"
    );
    assert_eq!(
        stats.peak_group_picture_bytes, 0,
        "magnifying icon groups must not allocate offscreen group pictures"
    );
    assert_eq!(
        stats.offscreen_runs,
        0,
        "magnifying dock motion must emit zero offscreen GPU runs (scene={}, gpu_ms={:.3})",
        stats.offscreen_scene_runs,
        stats.offscreen_gpu_us as f64 / 1000.0
    );
    assert!(
        model.pictures.layers.until(PICTURES_KEPT_FOR).is_none(),
        "no group layers should be created for direct-scaled dock icons"
    );
}

#[test]
fn wide_dock_magnification_reuses_power_of_two_buckets_without_offscreen_layers() {
    const ICONS: [&str; 4] = [
        "go-next-symbolic",
        "go-previous-symbolic",
        "go-up-symbolic",
        "go-down-symbolic",
    ];
    let rest_scale = 0.4_f32;
    let mut gpu = Gpu::any().expect("a GPU");
    gpu.renderer.time_passes(true);
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let resources = Resources::default();
    let start = Instant::now();
    let spot = Spot {
        origin: Point::from((0.0, 0.0)),
        scale: Scale::from(1.75),
        alpha: 1.0,
    };
    let mut model = dock_magnification_model(&ICONS, rest_scale, start);

    drawing.1.prepare("no-such-theme");
    let _ = elements(
        &mut model,
        &resources,
        &mut gpu.renderer,
        spot,
        painting_at(start, &drawing),
    );
    let _ = drawing
        .1
        .take_up(&mut gpu.renderer, &mut drawing.2.borrow_mut());
    drain_gpu(&mut gpu.renderer);
    let _ = gpu.renderer.take_gpu_runs();

    let (first, after_first) = run_dock_magnification_motion(
        &mut model,
        &resources,
        &mut gpu,
        &drawing,
        spot,
        (ICONS.len(), rest_scale, start, 24),
    );
    assert!(
        first.extra_icon_rasters <= ICONS.len() as u64,
        "first 2.5x cycle should at most populate the 1.0x bucket once per icon, got {}",
        first.extra_icon_rasters
    );
    assert_eq!(first.peak_group_picture_bytes, 0);

    let (second, _) = run_dock_magnification_motion(
        &mut model,
        &resources,
        &mut gpu,
        &drawing,
        spot,
        (ICONS.len(), rest_scale, after_first, 24),
    );
    assert_eq!(
        second.extra_icon_rasters, 0,
        "repeated 2.5x magnification must reuse warm 0.5x and 1.0x buckets"
    );
    assert_eq!(second.peak_group_picture_bytes, 0);
    assert_eq!(second.offscreen_runs, 0);
}

#[test]
fn scaling_group_with_text_keeps_offscreen_resize_picture() {
    use std::time::Duration;

    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let mut resources = Resources::default();
    let (text_id, text_node) = written(&mut resources);
    let now = Instant::now();
    let mut model = empty_model(400, 300, now);
    apply_edits(
        &mut model,
        &[
            meridian_canvas::Edit::Node {
                id: node_id(2),
                node: NodeData::Group(Group {
                    scale: At { x: 0.5, y: 0.5 },
                    ..Group::default()
                }),
            },
            meridian_canvas::Edit::Node {
                id: node_id(text_id),
                node: text_node,
            },
            meridian_canvas::Edit::Children {
                group: node_id(2),
                children: vec![node_id(text_id)],
            },
            meridian_canvas::Edit::Children {
                group: node_id(1),
                children: vec![node_id(2)],
            },
            meridian_canvas::Edit::Animate(meridian_canvas::Animation {
                node: node_id(2),
                channel: Channel::Scale,
                target: [1.0, 1.0, 0.0, 0.0],
                velocity: None,
                curve: meridian_canvas::Curve::Spring { response: 0.3 },
                cookie: 0,
            }),
        ],
        now,
    );
    let _ = elements(
        &mut model,
        &resources,
        &mut gpu.renderer,
        at_one(),
        painting_at(now + Duration::from_millis(50), &drawing),
    );
    assert!(
        held_bytes(&gpu.renderer, "group picture") > 0,
        "scaling group containing text must keep offscreen resize picture"
    );
}

fn island_plate_edits(group_id: u32, x: f32, width: f32) -> [meridian_canvas::Edit; 4] {
    let rect = Rect {
        x: 0.0,
        y: 0.0,
        width,
        height: 68.0,
    };
    [
        meridian_canvas::Edit::Node {
            id: node_id(group_id),
            node: NodeData::Group(Group {
                translation: At { x, y: 100.0 },
                ..Group::default()
            }),
        },
        meridian_canvas::Edit::Node {
            id: node_id(group_id + 1),
            node: NodeData::Glass(meridian_canvas::Glass {
                rect,
                radii: [20.0; 4],
                opacity: 1.0,
                contrast: meridian_canvas::Contrast::Dark,
                frost: 3,
                fade: 0.0,
                at_edge: [false; 4],
                behind_window: false,
            }),
        },
        meridian_canvas::Edit::Node {
            id: node_id(group_id + 2),
            node: NodeData::Rectangle(Filled {
                rect,
                radii: [20.0; 4],
                color: [0.1, 0.1, 0.1, 0.4],
                bottom: None,
                border: None,
            }),
        },
        meridian_canvas::Edit::Children {
            group: node_id(group_id),
            children: vec![node_id(group_id + 1), node_id(group_id + 2)],
        },
    ]
}

fn animate_island_plate(group_id: u32, x: f32, width: f32) -> [meridian_canvas::Edit; 3] {
    let curve = meridian_canvas::Curve::Spring { response: 0.2 };
    let bounds = [0.0, 0.0, width, 68.0];
    [
        meridian_canvas::Edit::Animate(meridian_canvas::Animation {
            node: node_id(group_id),
            channel: Channel::Translation,
            target: [x, 100.0, 0.0, 0.0],
            velocity: None,
            curve,
            cookie: 0,
        }),
        meridian_canvas::Edit::Animate(meridian_canvas::Animation {
            node: node_id(group_id + 1),
            channel: Channel::Bounds,
            target: bounds,
            velocity: None,
            curve,
            cookie: 0,
        }),
        meridian_canvas::Edit::Animate(meridian_canvas::Animation {
            node: node_id(group_id + 2),
            channel: Channel::Bounds,
            target: bounds,
            velocity: None,
            curve,
            cookie: 0,
        }),
    ]
}

fn two_island_model(start: Instant) -> Model {
    let mut model = empty_model(1646, 200, start);
    let mut init = Vec::new();
    init.extend(island_plate_edits(10, 550.0, 412.2));
    init.extend(island_plate_edits(20, 974.2, 122.0));
    init.push(meridian_canvas::Edit::Children {
        group: node_id(1),
        children: vec![node_id(10), node_id(20)],
    });
    apply_edits(&mut model, &init, start);
    model
}

#[test]
fn animating_glass_islands_keep_stationary_edges_and_gap_steady_while_resting_snaps() {
    use std::time::Duration;

    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let resources = Resources::default();
    let spot = Spot {
        origin: Point::from((0.0, 0.0)),
        scale: Scale::from(1.75),
        alpha: 1.0,
    };
    let start = Instant::now();
    let dt = Duration::from_micros(8333);
    let mut model = two_island_model(start);

    // Phase 1: expand Island 0 left while keeping its right edge fixed at 962.2 (1683.85 phys).
    apply_edits(&mut model, &animate_island_plate(10, 500.0, 462.2), start);
    let mut max_stationary_drift = 0.0_f64;
    for step in 1..=24 {
        let drawn = elements(
            &mut model,
            &resources,
            &mut gpu.renderer,
            spot,
            painting_at(start + dt * step, &drawing),
        );
        let right = model.glass[0].placed.rect.loc.x + model.glass[0].placed.rect.size.w;
        max_stationary_drift = max_stationary_drift.max((right - 962.2 * 1.75).abs());
        let rect_right = drawn
            .iter()
            .find(|element| element.geometry.size.w > 500)
            .map(|element| element.geometry.loc.x + element.geometry.size.w)
            .expect("island 0 fill rect");
        assert_eq!(rect_right, 1684, "rect right edge jumped at step {step}");
    }
    assert!(
        max_stationary_drift < 0.05,
        "stationary right edge wobbled by {max_stationary_drift:.3} phys px"
    );

    // Phase 2: expand Island 0 right and slide Island 1 right keeping 12.0 logical px gap.
    let phase2 = start + Duration::from_secs(1);
    let mut move_both = Vec::new();
    move_both.extend(animate_island_plate(10, 480.3, 501.9));
    move_both.extend(animate_island_plate(20, 994.2, 122.0));
    apply_edits(&mut model, &move_both, phase2);
    let mut max_gap_drift = 0.0_f64;
    for step in 1..=24 {
        let _ = elements(
            &mut model,
            &resources,
            &mut gpu.renderer,
            spot,
            painting_at(phase2 + dt * step, &drawing),
        );
        let right0 = model.glass[0].placed.rect.loc.x + model.glass[0].placed.rect.size.w;
        let left1 = model.glass[1].placed.rect.loc.x;
        max_gap_drift = max_gap_drift.max(((left1 - right0) - 12.0 * 1.75).abs());
    }
    assert!(
        max_gap_drift < 0.05,
        "gap between animating islands jittered by {max_gap_drift:.3} phys px"
    );

    // Once settled at a fractional position, the resting group snaps to whole pixels.
    let settled = phase2 + Duration::from_secs(2);
    model.settle(settled, |_| {});
    let _ = elements(
        &mut model,
        &resources,
        &mut gpu.renderer,
        spot,
        painting_at(settled, &drawing),
    );
    let resting_left = model.glass[0].placed.rect.loc.x;
    assert!(
        (resting_left - resting_left.round()).abs() < 1e-6,
        "resting glass island should snap to whole output pixels, got {resting_left}"
    );
}

fn texture_content_counts(
    elements: &[crate::OutputElement],
) -> Vec<(crate::scene::Id, Option<u64>)> {
    use crate::scene::{Draw, Input};
    elements
        .iter()
        .filter_map(|el| match &el.draw {
            Draw::Texture(s)
            | Draw::Effect {
                input: Input::Texture(s),
                ..
            } => Some((el.id, s.content.as_ref().map(|c| c.count))),
            _ => None,
        })
        .collect()
}

fn tiled_scroll_model(start: Instant) -> Model {
    use meridian_canvas::Clip;

    let mut model = Model::default();
    let clip_rect = Rect {
        x: 0.0,
        y: 0.0,
        width: 400.0,
        height: 400.0,
    };
    let card_rect = Rect {
        x: 0.0,
        y: 0.0,
        width: 400.0,
        height: 900.0,
    };
    apply_edits(
        &mut model,
        &[
            meridian_canvas::Edit::Size {
                width: 400,
                height: 400,
            },
            meridian_canvas::Edit::Node {
                id: node_id(1),
                node: NodeData::Group(Group {
                    clip: Some(Clip {
                        rect: clip_rect,
                        radii: [12.0; 4],
                        fade: At { x: 0.0, y: 16.0 },
                    }),
                    ..Group::default()
                }),
            },
            meridian_canvas::Edit::Node {
                id: node_id(2),
                node: NodeData::Group(Group::default()),
            },
            meridian_canvas::Edit::Node {
                id: node_id(3),
                node: NodeData::Rectangle(Filled {
                    rect: card_rect,
                    radii: [12.0; 4],
                    color: [0.2, 0.3, 0.4, 1.0],
                    bottom: None,
                    border: None,
                }),
            },
            meridian_canvas::Edit::Children {
                group: node_id(2),
                children: vec![node_id(3)],
            },
            meridian_canvas::Edit::Children {
                group: node_id(1),
                children: vec![node_id(2)],
            },
            meridian_canvas::Edit::Root(Some(node_id(1))),
        ],
        start,
    );
    model
}

fn glide_scroll_child(model: &mut Model, target_y: f32, at: Instant) {
    apply_edits(
        model,
        &[meridian_canvas::Edit::Animate(meridian_canvas::Animation {
            node: node_id(2),
            channel: Channel::Translation,
            target: [0.0, target_y, 0.0, 0.0],
            velocity: None,
            curve: meridian_canvas::Curve::Spring { response: 0.3 },
            cookie: 0,
        })],
        at,
    );
}

#[test]
fn tiled_scroll_glide_reuses_cached_tiles_without_redrawing_every_frame() {
    use std::time::Duration;

    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let resources = Resources::default();
    let start = Instant::now();
    let mut model = tiled_scroll_model(start);
    let spot = at_one();

    let first = elements(
        &mut model,
        &resources,
        &mut gpu.renderer,
        spot,
        painting_at(start, &drawing),
    );
    let tile_count_before = texture_content_counts(&first);
    assert!(!tile_count_before.is_empty(), "expected tiled scroll layer");

    glide_scroll_child(&mut model, -80.0, start);
    for step in 1..=5 {
        let now = start + Duration::from_millis(step * 16);
        let frame = elements(
            &mut model,
            &resources,
            &mut gpu.renderer,
            spot,
            painting_at(now, &drawing),
        );
        assert_eq!(
            texture_content_counts(&frame),
            tile_count_before,
            "step {step}: tiled scroll glide must reuse cached tiles without re-rasterizing"
        );
    }
}

#[test]
fn tiled_scroll_glide_updates_edge_fade_across_glide_and_after_settling() {
    use std::time::Duration;

    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let resources = Resources::default();
    let start = Instant::now();
    let mut model = tiled_scroll_model(start);
    let spot = at_one();
    let top_edge_alpha = |gpu: &mut Gpu, drawn: Vec<crate::OutputElement>| -> u8 {
        let pixels = shown(gpu, drawn);
        pixels[(2 * DISPLAY.0 as usize + 200) * 4 + 3]
    };

    let _ = elements(
        &mut model,
        &resources,
        &mut gpu.renderer,
        spot,
        painting_at(start, &drawing),
    );
    glide_scroll_child(&mut model, -80.0, start);
    let _ = elements(
        &mut model,
        &resources,
        &mut gpu.renderer,
        spot,
        painting_at(start + Duration::from_millis(16), &drawing),
    );
    let settled_down = start + Duration::from_secs(2);
    model.settle(settled_down, |_| {});
    let at_bottom = elements(
        &mut model,
        &resources,
        &mut gpu.renderer,
        spot,
        painting_at(settled_down, &drawing),
    );
    let down_alpha = top_edge_alpha(&mut gpu, at_bottom);
    assert!(
        down_alpha < 120,
        "settled scrolled-down view must retain top edge fade, got alpha={down_alpha}"
    );

    glide_scroll_child(&mut model, 0.0, settled_down);
    let _ = elements(
        &mut model,
        &resources,
        &mut gpu.renderer,
        spot,
        painting_at(settled_down + Duration::from_millis(16), &drawing),
    );
    let settled_top = settled_down + Duration::from_secs(2);
    model.settle(settled_top, |_| {});
    let back_at_top = elements(
        &mut model,
        &resources,
        &mut gpu.renderer,
        spot,
        painting_at(settled_top, &drawing),
    );
    let top_alpha = top_edge_alpha(&mut gpu, back_at_top);
    assert!(
        top_alpha >= 250,
        "settled return to top must clear top edge fade instead of restoring stale mid-glide fade, got alpha={top_alpha}"
    );
}

#[test]
fn stretched_rounded_canvas_rounds_directly_without_corner_layers() {
    use crate::scene::Draw;
    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let resources = Resources::default();
    let mut model = Model::default();
    let now = Instant::now();
    apply_edits(
        &mut model,
        &[
            meridian_canvas::Edit::Size {
                width: 400,
                height: 300,
            },
            meridian_canvas::Edit::Node {
                id: node_id(1),
                node: NodeData::Rectangle(Filled {
                    rect: Rect {
                        x: 0.0,
                        y: 0.0,
                        width: 400.0,
                        height: 300.0,
                    },
                    radii: [0.0; 4],
                    color: [0.2, 0.4, 0.8, 1.0],
                    bottom: None,
                    border: None,
                }),
            },
            meridian_canvas::Edit::Root(Some(node_id(1))),
        ],
        now,
    );

    for step in 0..5 {
        let s = 0.85 - f64::from(step) * 0.05;
        let spot = Spot {
            origin: Point::from((50.0, 40.0)),
            scale: Scale::from(s),
            alpha: 1.0,
        };
        let shape = (
            Rectangle::new((50.0, 40.0).into(), (400.0 * s, 300.0 * s).into()),
            Radii::all(15.0 * s),
        );
        let painting = Painting {
            shape: Some(shape),
            stretch: Scale::from(s),
            ..painting_at(now, &drawing)
        };
        let drawn = elements(&mut model, &resources, &mut gpu.renderer, spot, painting);
        assert!(!drawn.is_empty());
        assert!(
            model.pictures.shaped.is_empty(),
            "step {step}: stretched rounded canvas must not allocate corner layers"
        );
        assert!(
            drawn
                .iter()
                .any(|el| matches!(el.draw, Draw::Effect { .. })),
            "step {step}: stretched texture must carry rounded_texture shader directly"
        );
    }
}

fn tiled_glass_scroll_model(start: Instant) -> Model {
    use meridian_canvas::{Clip, Contrast, Glass};

    let mut model = Model::default();
    let clip_rect = Rect {
        x: 0.0,
        y: 0.0,
        width: 400.0,
        height: 400.0,
    };
    let card = |y: f32, color: [f32; 4]| {
        NodeData::Rectangle(Filled {
            rect: Rect {
                x: 16.0,
                y,
                width: 368.0,
                height: 220.0,
            },
            radii: [12.0; 4],
            color,
            bottom: None,
            border: None,
        })
    };
    let glass_pill = |y: f32| {
        NodeData::Glass(Glass {
            rect: Rect {
                x: 240.0,
                y,
                width: 120.0,
                height: 36.0,
            },
            radii: [18.0; 4],
            opacity: 1.0,
            contrast: Contrast::Dark,
            frost: 3,
            fade: 0.0,
            at_edge: [false; 4],
            behind_window: false,
        })
    };
    apply_edits(
        &mut model,
        &[
            meridian_canvas::Edit::Size {
                width: 400,
                height: 400,
            },
            meridian_canvas::Edit::Node {
                id: node_id(1),
                node: NodeData::Group(Group {
                    clip: Some(Clip {
                        rect: clip_rect,
                        radii: [12.0; 4],
                        fade: At { x: 0.0, y: 16.0 },
                    }),
                    ..Group::default()
                }),
            },
            meridian_canvas::Edit::Node {
                id: node_id(2),
                node: NodeData::Group(Group {
                    translation: At { x: 0.0, y: -10.0 },
                    ..Group::default()
                }),
            },
            meridian_canvas::Edit::Node {
                id: node_id(3),
                node: card(18.0, [0.2, 0.3, 0.4, 1.0]),
            },
            meridian_canvas::Edit::Node {
                id: node_id(4),
                node: glass_pill(82.0),
            },
            meridian_canvas::Edit::Node {
                id: node_id(5),
                node: card(262.0, [0.3, 0.25, 0.45, 1.0]),
            },
            meridian_canvas::Edit::Node {
                id: node_id(6),
                node: glass_pill(702.0),
            },
            meridian_canvas::Edit::Node {
                id: node_id(7),
                node: card(742.0, [0.2, 0.4, 0.3, 1.0]),
            },
            meridian_canvas::Edit::Children {
                group: node_id(2),
                children: vec![node_id(3), node_id(4), node_id(5), node_id(6), node_id(7)],
            },
            meridian_canvas::Edit::Children {
                group: node_id(1),
                children: vec![node_id(2)],
            },
            meridian_canvas::Edit::Root(Some(node_id(1))),
        ],
        start,
    );
    model
}

fn set_scroll_y(model: &mut Model, y: f32, at: Instant) {
    apply_edits(
        model,
        &[meridian_canvas::Edit::Node {
            id: node_id(2),
            node: NodeData::Group(Group {
                translation: At { x: 0.0, y },
                ..Group::default()
            }),
        }],
        at,
    );
}

#[test]
fn tiled_scroll_with_glass_controls_reuses_cached_tiles_across_glide_and_scroll_edits() {
    use std::time::Duration;

    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let resources = Resources::default();
    let start = Instant::now();
    let mut model = tiled_glass_scroll_model(start);
    let spot = Spot {
        origin: Point::from((0.0, 0.0)),
        scale: Scale::from(1.75),
        alpha: 1.0,
    };

    let first = elements(
        &mut model,
        &resources,
        &mut gpu.renderer,
        spot,
        painting_at(start, &drawing),
    );
    let counts0 = texture_content_counts(&first);
    assert!(!counts0.is_empty(), "expected tiled scroll runs");
    assert_eq!(model.glass.len(), 1, "first tile should include top glass");
    let glass_y0 = model.glass[0].placed.rect.loc.y;

    glide_scroll_child(&mut model, -60.0, start);
    for step in 1..=5 {
        let now = start + Duration::from_millis(step * 16);
        let frame = elements(
            &mut model,
            &resources,
            &mut gpu.renderer,
            spot,
            painting_at(now, &drawing),
        );
        assert_eq!(
            texture_content_counts(&frame),
            counts0,
            "glide step {step}: glass scroll view must reuse cached tiles"
        );
        assert_eq!(model.glass.len(), 1);
        assert!(model.glass[0].placed.rect.loc.y < glass_y0);
    }

    let edited = start + Duration::from_secs(2);
    model.settle(edited, |_| {});
    set_scroll_y(&mut model, -40.0, edited);
    let after_edit = elements(
        &mut model,
        &resources,
        &mut gpu.renderer,
        spot,
        painting_at(edited, &drawing),
    );
    assert_eq!(
        texture_content_counts(&after_edit),
        counts0,
        "translation-only scroll edit must reuse cached tiles"
    );
    assert!((model.glass[0].placed.rect.loc.y - (glass_y0 - 30.0 * 1.75)).abs() < 1.0);

    let deep = edited + Duration::from_millis(50);
    set_scroll_y(&mut model, -420.0, deep);
    let entered = elements(
        &mut model,
        &resources,
        &mut gpu.renderer,
        spot,
        painting_at(deep, &drawing),
    );
    let counts_deep = texture_content_counts(&entered);
    assert!(
        model
            .glass
            .iter()
            .any(|pane| pane.placed.rect.loc.y > 200.0)
    );
    glide_scroll_child(&mut model, -460.0, deep);
    for step in 1..=3 {
        let now = deep + Duration::from_millis(step * 16);
        let frame = elements(
            &mut model,
            &resources,
            &mut gpu.renderer,
            spot,
            painting_at(now, &drawing),
        );
        assert_eq!(
            texture_content_counts(&frame),
            counts_deep,
            "deep glide step {step}: lower tiles with second glass pill must stay cached"
        );
    }
}

fn spin_button_edits() -> [meridian_canvas::Edit; 4] {
    use meridian_canvas::{Clip, Contrast, Edit, Glass};
    let spin = Rect {
        x: 0.0,
        y: 0.0,
        width: 64.0,
        height: 28.0,
    };
    [
        Edit::Node {
            id: node_id(7),
            node: NodeData::Group(Group {
                translation: At { x: 502.0, y: 110.0 },
                clip: Some(Clip {
                    rect: spin,
                    radii: [10.0; 4],
                    fade: At { x: 0.0, y: 0.0 },
                }),
                ..Group::default()
            }),
        },
        Edit::Node {
            id: node_id(8),
            node: NodeData::Rectangle(Filled {
                rect: spin,
                radii: [10.0; 4],
                color: [0.0, 0.0, 0.0, 0.10],
                bottom: None,
                border: None,
            }),
        },
        Edit::Node {
            id: node_id(9),
            node: NodeData::Glass(Glass {
                rect: spin,
                radii: [10.0; 4],
                opacity: 1.0,
                contrast: Contrast::Light,
                frost: 2,
                fade: 0.0,
                at_edge: [false; 4],
                behind_window: false,
            }),
        },
        Edit::Children {
            group: node_id(7),
            children: vec![node_id(8), node_id(9)],
        },
    ]
}

fn settings_card_list_model(start: Instant, scroll_y: f32) -> Model {
    use meridian_canvas::{Border, Clip, Edit};

    let rect = |x, y, width, height| Rect {
        x,
        y,
        width,
        height,
    };
    let fill = |id, r, radii, color, border| Edit::Node {
        id: node_id(id),
        node: NodeData::Rectangle(Filled {
            rect: r,
            radii,
            color,
            bottom: None,
            border,
        }),
    };
    let group_node = |id, translation, clip_spec: Option<(Rect, [f32; 4])>| Edit::Node {
        id: node_id(id),
        node: NodeData::Group(Group {
            translation,
            clip: clip_spec.map(|(r, radii)| Clip {
                rect: r,
                radii,
                fade: At { x: 0.0, y: 0.0 },
            }),
            ..Group::default()
        }),
    };
    let card = rect(0.0, 0.0, 652.0, 149.0);
    let mut edits = vec![
        Edit::Size {
            width: 1646,
            height: 1029,
        },
        group_node(
            1,
            At { x: 0.0, y: 0.0 },
            Some((rect(0.0, 0.0, 1646.0, 1029.0), [0.0; 4])),
        ),
        group_node(
            2,
            At {
                x: 0.0,
                y: scroll_y,
            },
            None,
        ),
        group_node(3, At { x: 617.0, y: 613.0 }, Some((card, [18.0; 4]))),
        fill(
            4,
            card,
            [18.0; 4],
            [0.93, 0.95, 0.96, 1.0],
            Some(Border {
                width: 1.0,
                color: [0.0, 0.0, 0.0, 0.12],
            }),
        ),
        fill(
            5,
            rect(0.0, 0.0, card.width, 44.0),
            [18.0, 18.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, 0.04],
            None,
        ),
        fill(
            6,
            rect(0.0, 49.0, card.width, 1.0),
            [0.0; 4],
            [0.0, 0.0, 0.0, 0.08],
            None,
        ),
    ];
    edits.extend(spin_button_edits());
    edits.extend([
        Edit::Children {
            group: node_id(3),
            children: vec![node_id(4), node_id(5), node_id(6), node_id(7)],
        },
        Edit::Children {
            group: node_id(2),
            children: vec![node_id(3)],
        },
        Edit::Children {
            group: node_id(1),
            children: vec![node_id(2)],
        },
        Edit::Root(Some(node_id(1))),
    ]);
    let mut model = Model::default();
    apply_edits(&mut model, &edits, start);
    model
}

#[test]
fn self_rounded_card_list_and_spin_button_draw_directly_without_tiles_at_fractional_scale() {
    use meridian_canvas::{Animation, Channel, Curve};
    use std::time::Duration;

    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let resources = Resources::default();
    let start = Instant::now();
    let mut model = settings_card_list_model(start, 0.0);
    let spot = Spot {
        origin: Point::from((0.0, 0.0)),
        scale: Scale::from(1.75),
        alpha: 1.0,
    };

    // Animate top-row hover tint while scrolling (including partially off the top edge).
    apply_edits(
        &mut model,
        &[meridian_canvas::Edit::Animate(Animation {
            node: node_id(5),
            channel: Channel::Color,
            target: [0.0, 0.0, 0.0, 0.0],
            velocity: None,
            curve: Curve::Spring { response: 0.25 },
            cookie: 1,
        })],
        start,
    );
    for (step, scroll_y) in [(0, 0.0_f32), (1, -640.0_f32)] {
        if step > 0 {
            set_scroll_y(&mut model, scroll_y, start + Duration::from_millis(16));
        }
        let drawn = elements(
            &mut model,
            &resources,
            &mut gpu.renderer,
            spot,
            painting_at(start + Duration::from_millis(step * 16 + 8), &drawing),
        );
        assert!(
            texture_content_counts(&drawn).is_empty(),
            "step {step} (scroll_y={scroll_y}): self-rounded CardList and SpinButton must draw directly without offscreen tiles"
        );
        assert!(
            model.pictures.layers.active_keys().is_empty(),
            "step {step}: direct CardList and SpinButton must allocate zero group layers"
        );
    }

    // Adding an opaque unrounded child touching a corner must still keep rounded clipping.
    let square_at = start + Duration::from_millis(64);
    apply_edits(
        &mut model,
        &[
            meridian_canvas::Edit::Node {
                id: node_id(10),
                node: NodeData::Rectangle(Filled {
                    rect: Rect {
                        x: 0.0,
                        y: 0.0,
                        width: 120.0,
                        height: 60.0,
                    },
                    radii: [0.0; 4],
                    color: [0.9, 0.2, 0.1, 1.0],
                    bottom: None,
                    border: None,
                }),
            },
            meridian_canvas::Edit::Children {
                group: node_id(3),
                children: vec![node_id(4), node_id(10)],
            },
        ],
        square_at,
    );
    set_scroll_y(&mut model, 0.0, square_at);
    let clipped = elements(
        &mut model,
        &resources,
        &mut gpu.renderer,
        spot,
        painting_at(square_at, &drawing),
    );
    assert!(
        !texture_content_counts(&clipped).is_empty(),
        "unrounded child touching CardList corner must still route through rounded clipping"
    );
}

#[test]
fn stretched_static_canvas_preserves_content_stamp_across_overview_scale() {
    use meridian_canvas::Edit;

    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let resources = Resources::default();
    let mut model = Model::default();
    let now = Instant::now();
    let box_node = |color| {
        NodeData::Rectangle(Filled {
            rect: Rect {
                x: 0.0,
                y: 0.0,
                width: 400.0,
                height: 300.0,
            },
            radii: [0.0; 4],
            color,
            bottom: None,
            border: None,
        })
    };
    apply_edits(
        &mut model,
        &[
            Edit::Size {
                width: 400,
                height: 300,
            },
            Edit::Node {
                id: node_id(1),
                node: box_node([0.2, 0.4, 0.8, 1.0]),
            },
            Edit::Root(Some(node_id(1))),
        ],
        now,
    );

    let base_scale = 1.75;
    let draw_at = |model: &mut Model, gpu: &mut Gpu, origin, s: f64| {
        let spot = Spot {
            origin,
            scale: Scale::from(base_scale * s),
            alpha: 1.0,
        };
        let painting = Painting {
            stretch: Scale::from(s),
            ..painting_at(now, &drawing)
        };
        let _ = elements(model, &resources, &mut gpu.renderer, spot, painting);
    };
    draw_at(&mut model, &mut gpu, Point::from((0.0, 0.0)), 1.0);
    let stamp0 = model
        .content_stamp
        .expect("static canvas at rest must have a content_stamp");
    assert!(!model.stretched);

    for s in [0.85_f64, 0.42, 0.65] {
        draw_at(&mut model, &mut gpu, Point::from((80.0, 60.0)), s);
        assert!(model.stretched);
        assert_eq!(
            model.content_stamp,
            Some(stamp0),
            "stretched static canvas at scale {s} must keep the same content_stamp"
        );
    }

    apply_edits(
        &mut model,
        &[Edit::Node {
            id: node_id(1),
            node: box_node([0.8, 0.2, 0.2, 1.0]),
        }],
        now,
    );
    draw_at(&mut model, &mut gpu, Point::from((80.0, 60.0)), 0.42);
    assert_ne!(
        model.content_stamp,
        Some(stamp0),
        "content edit while stretched must update content_stamp"
    );
}

fn radii_morph_edits() -> Vec<meridian_canvas::Edit> {
    use meridian_canvas::{Animation, Clip, Contrast, Curve, Edit, Glass, Image, Shadow};

    let rect = Rect {
        x: 20.0,
        y: 20.0,
        width: 80.0,
        height: 80.0,
    };
    let animate = |id: u32, target: [f32; 4]| {
        Edit::Animate(Animation {
            node: node_id(id),
            channel: Channel::Radii,
            target,
            velocity: None,
            curve: Curve::Spring { response: 0.25 },
            cookie: 0,
        })
    };
    vec![
        Edit::Size {
            width: 240,
            height: 240,
        },
        Edit::Node {
            id: node_id(1),
            node: NodeData::Group(Group {
                clip: Some(Clip {
                    rect: Rect {
                        x: 0.0,
                        y: 0.0,
                        width: 240.0,
                        height: 240.0,
                    },
                    radii: [0.0; 4],
                    fade: At::default(),
                }),
                ..Group::default()
            }),
        },
        Edit::Node {
            id: node_id(2),
            node: NodeData::Rectangle(Filled {
                rect,
                radii: [0.0; 4],
                color: [0.0, 1.0, 0.0, 1.0],
                bottom: None,
                border: None,
            }),
        },
        Edit::Node {
            id: node_id(3),
            node: NodeData::Shadow(Shadow {
                rect,
                radii: [0.0; 4],
                offset: At::default(),
                blur: 4.0,
                spread: 0.0,
                color: [0.0, 0.0, 0.0, 0.5],
                inset: false,
            }),
        },
        Edit::Node {
            id: node_id(4),
            node: NodeData::Glass(Glass {
                rect,
                radii: [0.0; 4],
                opacity: 1.0,
                contrast: Contrast::None,
                frost: 2,
                fade: 0.0,
                at_edge: [false; 4],
                behind_window: false,
            }),
        },
        Edit::Node {
            id: node_id(5),
            node: NodeData::Image(Image {
                rect,
                image: meridian_canvas::ImageId(1),
                source: None,
                radii: [0.0; 4],
                blocks: 0,
                transform: meridian_canvas::Transform::Normal,
                tint: None,
            }),
        },
        Edit::Children {
            group: node_id(1),
            children: vec![node_id(3), node_id(2), node_id(4), node_id(5)],
        },
        Edit::Root(Some(node_id(1))),
        animate(1, [20.0; 4]),
        animate(2, [32.0; 4]),
        animate(3, [24.0; 4]),
        animate(4, [24.0; 4]),
        animate(5, [28.0; 4]),
    ]
}

#[test]
fn radii_channel_smoothly_morphs_rectangle_shadow_glass_image_and_group_clip() {
    use std::time::Duration;

    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let mut resources = Resources::default();
    let tex = crate::gpu::texture(&mut gpu.renderer, "img", (64, 64)).expect("texture");
    resources.set_image(
        1,
        crate::canvas::model::Image {
            texture: tex,
            held: None,
            content: None,
        },
    );
    let mut model = Model::default();
    let start = Instant::now();
    apply_edits(&mut model, &radii_morph_edits(), start);

    let mid = start + Duration::from_millis(60);
    let end = start + Duration::from_secs(2);
    for (id, target) in [(1, 20.0), (2, 32.0), (3, 24.0), (4, 24.0), (5, 28.0)] {
        let node = model.tree.get(node_id(id)).expect("node");
        let mid_radii = model
            .shown(node_id(id), &node.data, mid)
            .channel(Channel::Radii)
            .expect("radii");
        assert!(
            mid_radii[0] > 1.0 && mid_radii[0] < target - 1.0,
            "node {id} mid radii should interpolate smoothly: {mid_radii:?}"
        );
        let end_radii = model
            .shown(node_id(id), &node.data, end)
            .channel(Channel::Radii)
            .expect("radii");
        assert_eq!(end_radii, [target; 4]);
    }

    let _ = elements(
        &mut model,
        &resources,
        &mut gpu.renderer,
        at_one(),
        painting_at(mid, &drawing),
    );
    let mid_glass_r = model.glass[0].placed.radii[0];
    assert!(
        mid_glass_r > 1.0 && mid_glass_r < 23.0,
        "glass pane radii must animate mid-flight: {mid_glass_r}"
    );
    let _ = elements(
        &mut model,
        &resources,
        &mut gpu.renderer,
        at_one(),
        painting_at(end, &drawing),
    );
    assert!((model.glass[0].placed.radii[0] - 24.0).abs() < 1e-3);
}

fn stretched_box_node(color: [f32; 4]) -> NodeData {
    NodeData::Rectangle(Filled {
        rect: Rect {
            x: 0.0,
            y: 0.0,
            width: 400.0,
            height: 300.0,
        },
        radii: [0.0; 4],
        color,
        bottom: None,
        border: None,
    })
}

fn stretched_cache_edits(color: [f32; 4]) -> Vec<meridian_canvas::Edit> {
    use meridian_canvas::{Contrast, Edit, Glass};

    vec![
        Edit::Size {
            width: 400,
            height: 300,
        },
        Edit::Node {
            id: node_id(1),
            node: NodeData::Group(Group::default()),
        },
        Edit::Node {
            id: node_id(2),
            node: stretched_box_node(color),
        },
        Edit::Node {
            id: node_id(3),
            node: NodeData::Glass(Glass {
                rect: Rect {
                    x: 20.0,
                    y: 10.0,
                    width: 200.0,
                    height: 40.0,
                },
                radii: [12.0; 4],
                opacity: 1.0,
                contrast: Contrast::Dark,
                frost: 3,
                fade: 0.0,
                at_edge: [false; 4],
                behind_window: false,
            }),
        },
        Edit::Children {
            group: node_id(1),
            children: vec![node_id(2), node_id(3)],
        },
        Edit::Root(Some(node_id(1))),
    ]
}

#[test]
fn stretched_canvas_caches_runs_across_overview_scales_and_invalidates_on_edit() {
    use meridian_canvas::Edit;

    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let resources = Resources::default();
    let mut model = Model::default();
    let now = Instant::now();
    apply_edits(
        &mut model,
        &stretched_cache_edits([0.2, 0.4, 0.8, 1.0]),
        now,
    );

    let draw_stretched = |model: &mut Model, gpu: &mut Gpu, origin: (f64, f64), s: f64| {
        let spot = Spot {
            origin: Point::from(origin),
            scale: Scale::from(2.0 * s),
            alpha: 1.0,
        };
        let painting = Painting {
            stretch: Scale::from(s),
            ..painting_at(now, &drawing)
        };
        elements(model, &resources, &mut gpu.renderer, spot, painting)
    };

    let els1 = draw_stretched(&mut model, &mut gpu, (40.0, 20.0), 0.5);
    let stamp1 = model
        .pictures
        .stretched_cache
        .as_ref()
        .expect("stretched cache populated")
        .stamp;
    assert_eq!(model.glass.len(), 1);
    assert!((model.glass[0].placed.rect.loc.x - 60.0).abs() < 1e-3);
    assert!((model.glass[0].placed.rect.size.w - 200.0).abs() < 1e-3);

    let els2 = draw_stretched(&mut model, &mut gpu, (120.0, 80.0), 0.75);
    assert_eq!(
        model.pictures.stretched_cache.as_ref().map(|c| c.stamp),
        Some(stamp1)
    );
    assert_eq!(els1.len(), els2.len());
    assert!((model.glass[0].placed.rect.loc.x - 150.0).abs() < 1e-3);
    assert!((model.glass[0].placed.rect.size.w - 300.0).abs() < 1e-3);

    apply_edits(
        &mut model,
        &[Edit::Node {
            id: node_id(2),
            node: stretched_box_node([0.8, 0.2, 0.2, 1.0]),
        }],
        now,
    );
    assert!(model.pictures.stretched_cache.is_none());
    let _ = draw_stretched(&mut model, &mut gpu, (120.0, 80.0), 0.75);
    let stamp2 = model
        .pictures
        .stretched_cache
        .as_ref()
        .expect("rebuilt stretched cache")
        .stamp;
    assert_ne!(stamp1, stamp2);
}

fn glass_pill_pair(
    first_id: u32,
    rect: Rect,
    color: [f32; 4],
    behind_window: bool,
) -> [meridian_canvas::Edit; 2] {
    use meridian_canvas::{Contrast, Edit, Glass};
    [
        Edit::Node {
            id: node_id(first_id),
            node: NodeData::Glass(Glass {
                rect,
                radii: [8.0; 4],
                opacity: 1.0,
                contrast: Contrast::Dark,
                frost: 3,
                fade: 0.0,
                at_edge: [false; 4],
                behind_window,
            }),
        },
        Edit::Node {
            id: node_id(first_id + 1),
            node: NodeData::Rectangle(Filled {
                rect,
                radii: [8.0; 4],
                color,
                bottom: None,
                border: None,
            }),
        },
    ]
}

fn disjoint_sibling_pills_model(now: Instant) -> Model {
    use meridian_canvas::Edit;
    let mut edits = vec![
        Edit::Size {
            width: 600,
            height: 300,
        },
        Edit::Node {
            id: node_id(1),
            node: NodeData::Group(Group::default()),
        },
        Edit::Node {
            id: node_id(2),
            node: NodeData::Rectangle(Filled {
                rect: Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 600.0,
                    height: 300.0,
                },
                radii: [0.0; 4],
                color: [0.12, 0.14, 0.18, 1.0],
                bottom: None,
                border: None,
            }),
        },
    ];
    let mut children = vec![node_id(2)];
    for i in 0..6u32 {
        let base = 10 + i * 2;
        let rect = Rect {
            x: 16.0 + i as f32 * 92.0,
            y: 12.0,
            width: 76.0,
            height: 36.0,
        };
        edits.extend(glass_pill_pair(base, rect, [0.4, 0.4, 0.4, 0.35], false));
        children.push(node_id(base));
        children.push(node_id(base + 1));
    }
    edits.push(Edit::Children {
        group: node_id(1),
        children,
    });
    edits.push(Edit::Root(Some(node_id(1))));
    let mut model = Model::default();
    apply_edits(&mut model, &edits, now);
    model
}

fn stacked_glass_model(now: Instant) -> Model {
    use meridian_canvas::Edit;
    let band = Rect {
        x: 0.0,
        y: 0.0,
        width: 400.0,
        height: 56.0,
    };
    let pill = Rect {
        x: 20.0,
        y: 10.0,
        width: 120.0,
        height: 36.0,
    };
    let mut edits = vec![
        Edit::Size {
            width: 400,
            height: 300,
        },
        Edit::Node {
            id: node_id(1),
            node: NodeData::Group(Group::default()),
        },
        Edit::Node {
            id: node_id(2),
            node: stretched_box_node([0.14, 0.16, 0.20, 1.0]),
        },
    ];
    edits.extend(glass_pill_pair(3, band, [0.2, 0.2, 0.2, 0.4], false));
    edits.extend(glass_pill_pair(5, pill, [0.8, 0.2, 0.2, 0.5], false));
    edits.push(Edit::Children {
        group: node_id(1),
        children: (2..=6).map(node_id).collect(),
    });
    edits.push(Edit::Root(Some(node_id(1))));
    let mut model = Model::default();
    apply_edits(&mut model, &edits, now);
    model
}

#[test]
fn stretched_disjoint_sibling_glass_pills_group_into_two_layers_while_stacked_panes_separate() {
    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let resources = Resources::default();
    let now = Instant::now();
    let spot = Spot {
        origin: Point::from((40.0, 20.0)),
        scale: Scale::from(1.0),
        alpha: 1.0,
    };
    let painting = Painting {
        stretch: Scale::from(0.5),
        ..painting_at(now, &drawing)
    };

    let mut disjoint = disjoint_sibling_pills_model(now);
    let drawn_disjoint = elements(&mut disjoint, &resources, &mut gpu.renderer, spot, painting);
    assert_eq!(disjoint.glass.len(), 6);
    let textured_disjoint = disjoint
        .pictures
        .stretched
        .iter()
        .filter(|layer| layer.bytes() > 0)
        .count();
    assert_eq!(
        textured_disjoint, 1,
        "6 disjoint sibling glass pills over a single opaque solid background must keep the solid raw and allocate only 1 textured layer for above"
    );
    assert!(
        drawn_disjoint
            .iter()
            .any(|el| matches!(el.draw, crate::scene::Draw::Solid(_))),
        "single opaque solid stretched run must emit raw Draw::Solid so uniform_solid_below hits"
    );
    assert!(
        disjoint
            .glass
            .iter()
            .all(|pane| drawn_disjoint.iter().any(|el| el.id == pane.id)),
        "all 6 live glass markers must remain present in the scene list"
    );

    let mut stacked = stacked_glass_model(now);
    let drawn_stacked = elements(&mut stacked, &resources, &mut gpu.renderer, spot, painting);
    assert_eq!(stacked.glass.len(), 2);
    let textured_stacked = stacked
        .pictures
        .stretched
        .iter()
        .filter(|layer| layer.bytes() > 0)
        .count();
    assert_eq!(
        textured_stacked, 2,
        "overlapping stacked glass panes over a single opaque solid background must separate into 2 textured foreground layers plus raw solid"
    );
    let pos = |id| {
        drawn_stacked
            .iter()
            .position(|el| el.id == id)
            .expect("pos")
    };
    assert!(
        pos(stacked.glass[1].id) < pos(stacked.glass[0].id),
        "upper pill marker must remain ahead of lower header band marker"
    );
}

fn deferred_sidebar_model(with_glass: bool) -> Model {
    let mut edits = vec![meridian_canvas::Edit::Node {
        id: node_id(2),
        node: NodeData::Rectangle(Filled {
            rect: Rect {
                x: 0.0,
                y: 0.0,
                width: 240.0,
                height: 180.0,
            },
            radii: [0.0; 4],
            color: [0.88, 0.90, 0.94, 1.0],
            bottom: None,
            border: None,
        }),
    }];
    let mut children = vec![node_id(2)];
    if with_glass {
        edits.push(meridian_canvas::Edit::Node {
            id: node_id(3),
            node: NodeData::Glass(meridian_canvas::Glass {
                rect: Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 110.0,
                    height: 180.0,
                },
                radii: [0.0; 4],
                opacity: 1.0,
                contrast: meridian_canvas::Contrast::None,
                frost: 4,
                fade: 0.0,
                at_edge: [true; 4],
                behind_window: true,
            }),
        });
        edits.push(meridian_canvas::Edit::Node {
            id: node_id(4),
            node: NodeData::Rectangle(Filled {
                rect: Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 110.0,
                    height: 180.0,
                },
                radii: [0.0; 4],
                color: [0.88, 0.90, 0.94, 0.84],
                bottom: None,
                border: None,
            }),
        });
        children.extend([node_id(3), node_id(4)]);
    }
    tree(edits, children)
}

#[test]
fn deferred_glass_corners_compose_once_and_restore_from_element_cache() {
    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let resources = Resources::default();
    let now = Instant::now();
    let spot = Spot {
        origin: Point::from((40.0, 40.0)),
        scale: Scale::from(1.0),
        alpha: 1.0,
    };
    let shape = (
        Rectangle::new((40.0, 40.0).into(), (240.0, 180.0).into()),
        Radii::all(15.0),
    );
    let painting = Painting {
        shape: Some(shape),
        defer_glass_corners: true,
        ..painting_at(now, &drawing)
    };

    let mut plain_model = deferred_sidebar_model(false);
    let plain_els = elements(
        &mut plain_model,
        &resources,
        &mut gpu.renderer,
        spot,
        painting,
    );
    assert!(!plain_model.has_pending_corners());
    let plain_px = shown(&mut gpu, plain_els);

    let mut deferred_model = deferred_sidebar_model(true);
    let mut cached_px = Vec::new();
    // Run three consecutive identical frames so frame 3 exercises the cached
    // element list hit and confirms `pending_corners` restores across cache hits.
    for frame in 0..3 {
        let mut els = elements(
            &mut deferred_model,
            &resources,
            &mut gpu.renderer,
            spot,
            painting,
        );
        assert!(
            deferred_model.has_pending_corners(),
            "frame {frame} must carry pending corners"
        );
        let splice = crate::canvas::shape_corners(&mut deferred_model, &mut gpu.renderer, &mut els)
            .expect("shape_corners must resolve deferred corners");
        assert!(splice.old_len > 0);
        assert!(!deferred_model.has_pending_corners());
        cached_px = shown(&mut gpu, els);
    }

    let mut max_diff = 0_u8;
    for y in 36..80 {
        for x in 36..80 {
            let offset = ((y * DISPLAY.0 + x) * 4) as usize;
            for ch in 0..4 {
                max_diff = max_diff.max(plain_px[offset + ch].abs_diff(cached_px[offset + ch]));
            }
        }
    }
    assert!(
        max_diff <= 1,
        "deferred single-mask glass corner must match single-layer corner, max_diff={max_diff}"
    );
}

#[test]
fn deferred_glass_corners_preserve_rotation_and_local_corner_cutouts() {
    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let resources = Resources::default();
    let now = Instant::now();
    let spot = Spot {
        origin: Point::from((40.0, 40.0)),
        scale: Scale::from(1.0),
        alpha: 1.0,
    };
    let shape = (
        Rectangle::new((40.0, 40.0).into(), (240.0, 180.0).into()),
        Radii::all(15.0),
    );
    let painting = Painting {
        shape: Some(shape),
        defer_glass_corners: true,
        ..painting_at(now, &drawing)
    };
    let mut rot = crate::scene::Rotation::new(0.18, Point::from((160.0, 130.0)));
    rot.clip = Some(Rectangle::new((0, 0).into(), (DISPLAY.0, DISPLAY.1).into()));

    let mut plain_model = deferred_sidebar_model(false);
    let mut plain_els = elements(
        &mut plain_model,
        &resources,
        &mut gpu.renderer,
        spot,
        painting,
    );
    for element in &mut plain_els {
        element.compose_rotation(rot);
    }
    let plain_px = shown(&mut gpu, plain_els);

    let mut deferred_model = deferred_sidebar_model(true);
    let mut deferred_els = elements(
        &mut deferred_model,
        &resources,
        &mut gpu.renderer,
        spot,
        painting,
    );
    assert!(deferred_model.has_pending_corners());
    for element in &mut deferred_els {
        element.compose_rotation(rot);
    }
    let splice =
        crate::canvas::shape_corners(&mut deferred_model, &mut gpu.renderer, &mut deferred_els)
            .expect("shape_corners must resolve rotated deferred corners");
    assert!(splice.new_len > 0);
    for element in &deferred_els[splice.start..splice.start + splice.new_len] {
        assert_eq!(
            element.rotation,
            Some(rot),
            "every element emitted by shape_corners must preserve rotation and screen clip"
        );
    }
    let deferred_px = shown(&mut gpu, deferred_els);

    let mut max_diff = 0_u8;
    for y in 16..240 {
        for x in 16..300 {
            let offset = ((y * DISPLAY.0 + x) * 4) as usize;
            for ch in 0..4 {
                max_diff = max_diff.max(plain_px[offset + ch].abs_diff(deferred_px[offset + ch]));
            }
        }
    }
    assert!(
        max_diff <= 2,
        "rotated deferred glass corners must match rotated reference rendering, max_diff={max_diff}"
    );
}

#[test]
fn rim_nodes_set_glass_skip_below_for_preceding_outer_shadow_and_rim() {
    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let resources = Resources::default();
    let card_rect = Rect {
        x: 40.0,
        y: 40.0,
        width: 140.0,
        height: 100.0,
    };
    let radii = [14.5; 4];
    let mut glass_model = tree(
        vec![
            meridian_canvas::Edit::Node {
                id: node_id(2),
                node: NodeData::Shadow(meridian_canvas::Shadow {
                    rect: card_rect,
                    radii,
                    offset: At { x: 0.0, y: 4.0 },
                    blur: 12.0,
                    spread: 0.0,
                    color: [0.0, 0.0, 0.0, 0.3],
                    inset: false,
                }),
            },
            meridian_canvas::Edit::Node {
                id: node_id(3),
                node: NodeData::Rim(meridian_canvas::Rim {
                    rect: card_rect,
                    radii,
                    color: [0.0, 0.0, 0.0, 0.45],
                    bottom: None,
                    outer: true,
                }),
            },
            meridian_canvas::Edit::Node {
                id: node_id(4),
                node: NodeData::Glass(meridian_canvas::Glass {
                    rect: card_rect,
                    radii,
                    opacity: 1.0,
                    contrast: meridian_canvas::Contrast::None,
                    frost: 3,
                    fade: 0.0,
                    at_edge: [true; 4],
                    behind_window: false,
                }),
            },
            meridian_canvas::Edit::Node {
                id: node_id(5),
                node: NodeData::Rectangle(Filled {
                    rect: card_rect,
                    radii,
                    color: [0.14, 0.15, 0.17, 0.80],
                    bottom: None,
                    border: None,
                }),
            },
            meridian_canvas::Edit::Node {
                id: node_id(6),
                node: NodeData::Rim(meridian_canvas::Rim {
                    rect: card_rect,
                    radii,
                    color: [1.0, 1.0, 1.0, 0.22],
                    bottom: Some([1.0, 1.0, 1.0, 0.10]),
                    outer: false,
                }),
            },
        ],
        vec![node_id(2), node_id(3), node_id(4), node_id(5), node_id(6)],
    );
    let _ = elements(
        &mut glass_model,
        &resources,
        &mut gpu.renderer,
        at_one(),
        painting_at(Instant::now(), &drawing),
    );
    assert_eq!(glass_model.glass.len(), 1);
    assert_eq!(glass_model.glass[0].skip_below, 2);
}

#[test]
fn rim_nodes_render_logical_outer_hairline_and_vertical_inner_gradient() {
    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let resources = Resources::default();
    let now = Instant::now();
    let card_rect = Rect {
        x: 40.0,
        y: 40.0,
        width: 140.0,
        height: 100.0,
    };
    let radii = [14.5; 4];

    for scale in [1_i32, 2_i32] {
        let mut opaque_model = tree(
            vec![
                meridian_canvas::Edit::Node {
                    id: node_id(2),
                    node: NodeData::Rectangle(Filled {
                        rect: Rect {
                            x: 0.0,
                            y: 0.0,
                            width: 240.0,
                            height: 200.0,
                        },
                        radii: [0.0; 4],
                        color: [0.65, 0.65, 0.65, 1.0],
                        bottom: None,
                        border: None,
                    }),
                },
                meridian_canvas::Edit::Node {
                    id: node_id(3),
                    node: NodeData::Rim(meridian_canvas::Rim {
                        rect: card_rect,
                        radii,
                        color: [0.0, 0.0, 0.0, 0.45],
                        bottom: None,
                        outer: true,
                    }),
                },
                meridian_canvas::Edit::Node {
                    id: node_id(4),
                    node: NodeData::Rectangle(Filled {
                        rect: card_rect,
                        radii,
                        color: [0.14, 0.15, 0.17, 1.0],
                        bottom: None,
                        border: None,
                    }),
                },
                meridian_canvas::Edit::Node {
                    id: node_id(5),
                    node: NodeData::Rim(meridian_canvas::Rim {
                        rect: card_rect,
                        radii,
                        color: [1.0, 1.0, 1.0, 0.22],
                        bottom: Some([1.0, 1.0, 1.0, 0.10]),
                        outer: false,
                    }),
                },
            ],
            vec![node_id(2), node_id(3), node_id(4), node_id(5)],
        );
        let spot = Spot {
            origin: Point::from((0.0, 0.0)),
            scale: Scale::from(f64::from(scale)),
            alpha: 1.0,
        };
        let drawn = elements(
            &mut opaque_model,
            &resources,
            &mut gpu.renderer,
            spot,
            painting_at(now, &drawing),
        );
        let pixels = shown(&mut gpu, drawn);
        let luma = |x: i32, y: i32| pixels[((y * DISPLAY.0 + x) * 4) as usize];
        let mid_x = 110 * scale;
        let top_y = 40 * scale;
        let bot_y = 140 * scale - 1;
        let bg = luma(10, 10);
        for px in 1..=scale {
            let outer_px = luma(mid_x, top_y - px);
            assert!(
                outer_px + 30 < bg,
                "scale={scale}: -{px} physical px outside top edge must draw logical outer hairline (outer={outer_px}, bg={bg})"
            );
        }
        let past_outer = luma(mid_x, top_y - scale - 1);
        assert!(
            past_outer.abs_diff(bg) <= 1,
            "scale={scale}: past 1 logical px outside top edge must remain backdrop (past={past_outer}, bg={bg})"
        );
        let top_rim = luma(mid_x, top_y);
        let bot_rim = luma(mid_x, bot_y);
        let interior = luma(mid_x, 90 * scale);
        assert!(
            top_rim > bot_rim + 8 && bot_rim > interior + 8,
            "scale={scale}: inner rim must form a top-brighter vertical gradient (top={top_rim}, bot={bot_rim}, interior={interior})"
        );
    }
}

#[test]
fn fractional_scale_glass_pane_aligns_with_fill_and_rim_bounds() {
    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let resources = Resources::default();
    let now = Instant::now();
    let card_rect = Rect {
        x: 1.0,
        y: 1.0,
        width: 195.0,
        height: 151.0,
    };
    let radii = [15.0; 4];

    for scale in [1.25_f64, 1.5, 1.75] {
        let mut model = tree(
            vec![
                meridian_canvas::Edit::Node {
                    id: node_id(2),
                    node: NodeData::Rim(meridian_canvas::Rim {
                        rect: card_rect,
                        radii,
                        color: [0.0, 0.0, 0.0, 0.90],
                        bottom: None,
                        outer: true,
                    }),
                },
                meridian_canvas::Edit::Node {
                    id: node_id(3),
                    node: NodeData::Glass(meridian_canvas::Glass {
                        rect: card_rect,
                        radii,
                        opacity: 1.0,
                        contrast: meridian_canvas::Contrast::None,
                        frost: 3,
                        fade: 0.0,
                        at_edge: [true; 4],
                        behind_window: false,
                    }),
                },
                meridian_canvas::Edit::Node {
                    id: node_id(4),
                    node: NodeData::Rectangle(Filled {
                        rect: card_rect,
                        radii,
                        color: [0.14, 0.15, 0.17, 0.80],
                        bottom: None,
                        border: None,
                    }),
                },
                meridian_canvas::Edit::Node {
                    id: node_id(5),
                    node: NodeData::Rim(meridian_canvas::Rim {
                        rect: card_rect,
                        radii,
                        color: [1.0, 1.0, 1.0, 0.38],
                        bottom: Some([1.0, 1.0, 1.0, 0.28]),
                        outer: false,
                    }),
                },
            ],
            vec![node_id(2), node_id(3), node_id(4), node_id(5)],
        );
        let spot = Spot {
            origin: Point::from((0.0, 0.0)),
            scale: Scale::from(scale),
            alpha: 1.0,
        };
        let drawn = elements(
            &mut model,
            &resources,
            &mut gpu.renderer,
            spot,
            painting_at(now, &drawing),
        );
        let pane = model.glass.first().expect("glass pane");
        let marker_pos = drawn
            .iter()
            .position(|el| el.id == pane.id)
            .expect("glass marker");
        // Front-to-back order: inner_rim (marker-2), fill (marker-1), marker, outer_rim (marker+1).
        let fill_rect = drawn[marker_pos - 1].geometry.to_f64();
        let inner_rim_rect = drawn[marker_pos - 2].geometry.to_f64();
        assert_eq!(
            pane.placed.rect, fill_rect,
            "scale={scale}: glass rect must match snapped fill rect"
        );
        assert_eq!(
            pane.placed.rect, inner_rim_rect,
            "scale={scale}: glass rect must match snapped inner rim rect"
        );
    }
}

fn glass_underlay_card_model() -> Model {
    let bg_rect = Rect {
        x: 0.0,
        y: 0.0,
        width: 240.0,
        height: 180.0,
    };
    let card_rect = Rect {
        x: 40.0,
        y: 40.0,
        width: 140.0,
        height: 100.0,
    };
    let radii = [14.0; 4];
    tree(
        vec![
            meridian_canvas::Edit::Node {
                id: node_id(2),
                node: NodeData::Rectangle(Filled {
                    rect: bg_rect,
                    radii: [0.0; 4],
                    color: [0.2, 0.4, 0.8, 1.0],
                    bottom: None,
                    border: None,
                }),
            },
            meridian_canvas::Edit::Node {
                id: node_id(3),
                node: NodeData::Shadow(meridian_canvas::Shadow {
                    rect: card_rect,
                    radii,
                    offset: At { x: 0.0, y: 4.0 },
                    blur: 12.0,
                    spread: 0.0,
                    color: [0.0, 0.0, 0.0, 0.3],
                    inset: false,
                }),
            },
            meridian_canvas::Edit::Node {
                id: node_id(4),
                node: NodeData::Rim(meridian_canvas::Rim {
                    rect: card_rect,
                    radii,
                    color: [0.0, 0.0, 0.0, 0.45],
                    bottom: None,
                    outer: true,
                }),
            },
            meridian_canvas::Edit::Node {
                id: node_id(5),
                node: NodeData::Glass(meridian_canvas::Glass {
                    rect: card_rect,
                    radii,
                    opacity: 1.0,
                    contrast: meridian_canvas::Contrast::None,
                    frost: 3,
                    fade: 0.0,
                    at_edge: [true; 4],
                    behind_window: false,
                }),
            },
            meridian_canvas::Edit::Node {
                id: node_id(6),
                node: NodeData::Rectangle(Filled {
                    rect: card_rect,
                    radii,
                    color: [0.14, 0.15, 0.17, 0.80],
                    bottom: None,
                    border: None,
                }),
            },
        ],
        vec![node_id(2), node_id(3), node_id(4), node_id(5), node_id(6)],
    )
}

#[test]
fn stretched_and_faded_canvas_split_glass_underlay_and_update_skip_below() {
    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let resources = Resources::default();
    let now = Instant::now();

    let mut stretched_model = glass_underlay_card_model();
    for pass in 0..2 {
        let drawn = elements(
            &mut stretched_model,
            &resources,
            &mut gpu.renderer,
            at_one(),
            Painting {
                stretch: Scale::from(0.5),
                ..painting_at(now, &drawing)
            },
        );
        let pane = stretched_model.glass.first().expect("glass pane");
        let marker_pos = drawn
            .iter()
            .position(|el| el.id == pane.id)
            .expect("glass marker");
        assert_eq!(
            pane.skip_below, 1,
            "pass {pass}: collapsed underlay must update skip_below to 1"
        );
        let behind = marker_pos + 1 + pane.skip_below;
        assert!(
            behind < drawn.len() && drawn[behind].id != stretched_model.floor,
            "pass {pass}: skip_below must land on the background element"
        );
    }

    let mut faded_model = glass_underlay_card_model();
    let faded_spot = Spot {
        alpha: 0.5,
        ..at_one()
    };
    let drawn = elements(
        &mut faded_model,
        &resources,
        &mut gpu.renderer,
        faded_spot,
        painting_at(now, &drawing),
    );
    let pane = faded_model.glass.first().expect("glass pane");
    let marker_pos = drawn
        .iter()
        .position(|el| el.id == pane.id)
        .expect("glass marker");
    assert_eq!(
        pane.skip_below, 1,
        "faded underlay must update skip_below to 1"
    );
    let behind = marker_pos + 1 + pane.skip_below;
    assert!(
        behind < drawn.len() && drawn[behind].id != faded_model.floor,
        "faded skip_below must land on the faded background run"
    );
}

#[test]
fn turned_group_rotates_glass_marker_with_group_pivot_and_angle() {
    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let resources = Resources::default();
    let now = Instant::now();
    let mut model = empty_model(320, 240, now);
    apply_edits(
        &mut model,
        &[
            meridian_canvas::Edit::Node {
                id: node_id(2),
                node: NodeData::Group(Group {
                    translation: At { x: 40.0, y: 30.0 },
                    pivot: At { x: 100.0, y: 60.0 },
                    turn: 2.0,
                    ..Group::default()
                }),
            },
            meridian_canvas::Edit::Node {
                id: node_id(3),
                node: NodeData::Glass(meridian_canvas::Glass {
                    rect: Rect {
                        x: 0.0,
                        y: 0.0,
                        width: 200.0,
                        height: 120.0,
                    },
                    radii: [12.0; 4],
                    opacity: 1.0,
                    fade: 0.0,
                    contrast: meridian_canvas::Contrast::Dark,
                    frost: 3,
                    behind_window: true,
                    at_edge: [false; 4],
                }),
            },
            meridian_canvas::Edit::Node {
                id: node_id(4),
                node: NodeData::Rectangle(Filled {
                    rect: Rect {
                        x: 0.0,
                        y: 0.0,
                        width: 200.0,
                        height: 120.0,
                    },
                    radii: [12.0; 4],
                    color: [1.0, 1.0, 1.0, 0.2],
                    bottom: None,
                    border: None,
                }),
            },
            meridian_canvas::Edit::Children {
                group: node_id(2),
                children: vec![node_id(3), node_id(4)],
            },
            meridian_canvas::Edit::Children {
                group: node_id(1),
                children: vec![node_id(2)],
            },
        ],
        now,
    );
    let spot = Spot {
        origin: Point::from((20.0, 10.0)),
        scale: Scale::from(2.0),
        alpha: 1.0,
    };
    let drawn = elements(
        &mut model,
        &resources,
        &mut gpu.renderer,
        spot,
        painting_at(now, &drawing),
    );
    assert_eq!(model.glass.len(), 1);
    let glass_id = model.glass[0].id;
    let marker = drawn
        .iter()
        .find(|el| el.id == glass_id)
        .expect("glass marker emitted");
    let rot = marker
        .rotation
        .expect("glass marker inside turned group must carry group rotation");
    assert!(
        (rot.radians - 2.0_f32.to_radians()).abs() < 1e-5,
        "unexpected glass rotation angle: {}",
        rot.radians
    );
    // Physical pivot = spot.origin + (translation + pivot) * spot.scale
    //                = (20 + 140 * 2, 10 + 90 * 2) = (300, 190).
    assert!((rot.pivot.x - 300.0).abs() < 1e-4 && (rot.pivot.y - 190.0).abs() < 1e-4);
}

fn animate_edit(
    node: u32,
    channel: Channel,
    target: [f32; 4],
    response: f32,
) -> meridian_canvas::Edit {
    meridian_canvas::Edit::Animate(meridian_canvas::Animation {
        node: node_id(node),
        channel,
        target,
        velocity: None,
        curve: meridian_canvas::Curve::Spring { response },
        cookie: 0,
    })
}

#[test]
fn interrupted_fade_in_to_fade_out_keeps_resting_one_scale_picture() {
    use std::time::Duration;

    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let mut resources = Resources::default();
    let (text_id, text_node) = written(&mut resources);
    let start = Instant::now();
    let mut model = empty_model(400, 300, start);
    apply_edits(
        &mut model,
        &[
            meridian_canvas::Edit::Node {
                id: node_id(2),
                node: NodeData::Group(Group {
                    scale: At { x: 0.92, y: 0.92 },
                    opacity: 0.0,
                    ..Group::default()
                }),
            },
            meridian_canvas::Edit::Node {
                id: node_id(text_id),
                node: text_node,
            },
            meridian_canvas::Edit::Children {
                group: node_id(2),
                children: vec![node_id(text_id)],
            },
            meridian_canvas::Edit::Children {
                group: node_id(1),
                children: vec![node_id(2)],
            },
            animate_edit(2, Channel::Scale, [1.0, 1.0, 0.0, 0.0], 0.3),
            animate_edit(2, Channel::Opacity, [1.0, 0.0, 0.0, 0.0], 0.3),
        ],
        start,
    );
    let mid = start + Duration::from_millis(60);
    let _ = elements(
        &mut model,
        &resources,
        &mut gpu.renderer,
        at_one(),
        painting_at(mid, &drawing),
    );
    apply_edits(
        &mut model,
        &[
            animate_edit(2, Channel::Scale, [0.92, 0.92, 0.0, 0.0], 0.2),
            animate_edit(2, Channel::Opacity, [0.0, 0.0, 0.0, 0.0], 0.2),
        ],
        mid,
    );
    let out_t = mid + Duration::from_millis(20);
    let content = &model.tree.get(node_id(2)).expect("group").data;
    let NodeData::Group(shown_group) = model.shown(node_id(2), content, out_t).into_owned() else {
        panic!("expected group");
    };
    let (mut layers, mut shapes) = (Layers::default(), Shapes::default());
    let mut group_cache = super::super::builder::GroupCache::default();
    let bounds = Rectangle::from_size(Size::from((400, 300)));
    let building = Building {
        canvas: &model,
        resources: &resources,
        layers: &mut layers,
        shapes: &mut shapes,
        group_cache: &mut group_cache,
        emitted_images: Vec::new(),
        baked_live_slot: false,
        glass: Vec::new(),
        glass_ids: foldhash::HashSet::default(),
        renderer: &mut gpu.renderer,
        spot: at_one(),
        painting: painting_at(out_t, &drawing),
        bounds,
        surface: bounds,
        spinning: false,
        cuts: Vec::new(),
        clips: Vec::new(),
        stuck: Vec::new(),
        reach: Reach::new(&model, out_t),
        in_tiles: false,
        glass_coverage: crate::ink_shadow::GlassCoverage::default(),
        group_opacity: 1.0,
        own_underlay: 0,
        in_flight: false,
    };
    let (seen, _) = building
        .resize(
            node_id(2),
            &shown_group,
            Placing {
                offset: (0.0, 0.0),
                scale: (1.0, 1.0),
            },
        )
        .expect("resize active during interrupted fade-out");
    assert!(
        (seen.scale.0 - 1.0).abs() < 1e-5 && (seen.scale.1 - 1.0).abs() < 1e-5,
        "interrupted Fade::In -> Fade::Out must rasterize at resting 1.0x scale, got {:?}",
        seen.scale
    );
}

#[test]
fn content_stamp_ignores_spot_alpha_while_cached_elements_tracks_alpha() {
    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let resources = Resources::default();
    let now = Instant::now();
    let mut model = empty_model(240, 160, now);
    apply_edits(
        &mut model,
        &[
            meridian_canvas::Edit::Node {
                id: node_id(2),
                node: NodeData::Rectangle(Filled {
                    rect: Rect {
                        x: 10.0,
                        y: 10.0,
                        width: 200.0,
                        height: 120.0,
                    },
                    radii: [0.0; 4],
                    color: [0.2, 0.4, 0.8, 1.0],
                    bottom: None,
                    border: None,
                }),
            },
            meridian_canvas::Edit::Children {
                group: node_id(1),
                children: vec![node_id(2)],
            },
        ],
        now,
    );

    let full = elements(
        &mut model,
        &resources,
        &mut gpu.renderer,
        Spot {
            alpha: 1.0,
            ..at_one()
        },
        painting_at(now, &drawing),
    );
    let stamp_full = model.content_stamp.expect("stamp at alpha=1");
    assert_eq!(model.surface_alpha, 1.0);
    assert!((full[0].alpha - 1.0).abs() < 1e-5);

    let faded = elements(
        &mut model,
        &resources,
        &mut gpu.renderer,
        Spot {
            alpha: 0.62,
            ..at_one()
        },
        painting_at(now, &drawing),
    );
    assert_eq!(
        model.content_stamp,
        Some(stamp_full),
        "content_stamp must stay invariant across surface alpha fades"
    );
    assert!((model.surface_alpha - 0.62).abs() < 1e-5);
    assert!(
        (faded[0].alpha - 0.62).abs() < 1e-4,
        "CachedElements must still reflect updated spot.alpha, got {}",
        faded[0].alpha
    );
}

#[test]
fn animating_glass_card_records_room_and_skips_offscreen_layer_for_single_shadow_run() {
    use std::time::Duration;

    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let mut resources = Resources::default();
    let (text_id, text_node) = written(&mut resources);
    let now = Instant::now();
    let card = Rect {
        x: 40.0,
        y: 40.0,
        width: 300.0,
        height: 200.0,
    };
    let mut model = empty_model(420, 320, now);
    apply_edits(
        &mut model,
        &[
            meridian_canvas::Edit::Node {
                id: node_id(2),
                node: NodeData::Group(Group {
                    scale: At { x: 0.90, y: 0.90 },
                    opacity: 0.0,
                    pivot: At { x: 190.0, y: 140.0 },
                    ..Group::default()
                }),
            },
            meridian_canvas::Edit::Node {
                id: node_id(3),
                node: NodeData::Shadow(meridian_canvas::Shadow {
                    rect: card,
                    radii: [20.0; 4],
                    offset: At { x: 0.0, y: 8.0 },
                    blur: 24.0,
                    spread: 0.0,
                    color: [0.0, 0.0, 0.0, 0.35],
                    inset: false,
                }),
            },
            meridian_canvas::Edit::Node {
                id: node_id(4),
                node: NodeData::Glass(meridian_canvas::Glass {
                    rect: card,
                    radii: [20.0; 4],
                    opacity: 1.0,
                    contrast: meridian_canvas::Contrast::Dark,
                    frost: 3,
                    fade: 0.0,
                    at_edge: [false; 4],
                    behind_window: true,
                }),
            },
            meridian_canvas::Edit::Node {
                id: node_id(text_id),
                node: text_node,
            },
            meridian_canvas::Edit::Children {
                group: node_id(2),
                children: vec![node_id(3), node_id(4), node_id(text_id)],
            },
            meridian_canvas::Edit::Children {
                group: node_id(1),
                children: vec![node_id(2)],
            },
            animate_edit(2, Channel::Scale, [1.0, 1.0, 0.0, 0.0], 0.25),
            animate_edit(2, Channel::Opacity, [1.0, 0.0, 0.0, 0.0], 0.25),
        ],
        now,
    );

    let drawn = elements(
        &mut model,
        &resources,
        &mut gpu.renderer,
        at_one(),
        painting_at(now + Duration::from_millis(30), &drawing),
    );
    assert_eq!(model.glass.len(), 1);
    let pane = &model.glass[0];
    let room = pane.room.expect("animating glass pane must record room");
    let resting = Rectangle::new((40, 40).into(), (300, 200).into());
    assert!(
        room.contains_rect(resting),
        "pane.room {room:?} must cover full resting card {resting:?}"
    );
    assert!(
        room.contains_rect(pane.placed.extent().to_i32_up()),
        "pane.room {room:?} must cover current animated extent {:?}",
        pane.placed.extent()
    );
    assert!(
        drawn.iter().any(|el| matches!(
            &el.draw,
            crate::scene::Draw::Effect { shader, .. }
                if shader.name == crate::gpu::programs::box_shadow::SHADER.name
        )),
        "single box_shadow run below glass must bypass offscreen Layer and emit box_shadow shader directly"
    );
}

#[derive(Debug)]
struct SlotDropFlag(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl meridian_vulkan::Fenced for SlotDropFlag {
    fn fenced(&self, _sync_file: std::os::fd::BorrowedFd<'_>) -> bool {
        true
    }
}

impl Drop for SlotDropFlag {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::Release);
    }
}

fn make_live_slot_resources(
    gpu: &mut Gpu,
) -> (
    Resources,
    meridian_vulkan::Texture,
    std::sync::Arc<std::sync::atomic::AtomicBool>,
    std::sync::Arc<std::sync::atomic::AtomicBool>,
) {
    use std::sync::{Arc, atomic::AtomicBool};

    use drm_fourcc::DrmFourcc;

    let fourcc = DrmFourcc::Xrgb8888 as u32;
    let tex_a = gpu
        .renderer
        .import_memory(
            vec![0x11_u8; 64 * 64 * 4].as_slice(),
            fourcc,
            (64, 64),
            64 * 4,
            false,
        )
        .expect("tex_a");
    let tex_b = gpu
        .renderer
        .import_memory(
            vec![0x22_u8; 64 * 64 * 4].as_slice(),
            fourcc,
            (64, 64),
            64 * 4,
            false,
        )
        .expect("tex_b");
    let mut resources = Resources::default();
    for (handle, texture) in [(1, tex_a), (2, tex_b.clone())] {
        resources.set_image(
            handle,
            crate::canvas::model::Image {
                texture,
                held: None,
                content: None,
            },
        );
    }
    resources.create_image_slot(10);
    let dropped_a = Arc::new(AtomicBool::new(false));
    let dropped_b = Arc::new(AtomicBool::new(false));
    assert!(resources.present_slot(
        10,
        1,
        Some(crate::scene::Held::new(SlotDropFlag(Arc::clone(
            &dropped_a
        )))),
        Vec::new(),
    ));
    (resources, tex_b, dropped_a, dropped_b)
}

fn make_video_and_sibling_models(now: Instant) -> (Model, Model) {
    use meridian_canvas::{Image, ImageId};

    let mut video_model = empty_model(200, 120, now);
    apply_edits(
        &mut video_model,
        &[
            meridian_canvas::Edit::Node {
                id: node_id(2),
                node: NodeData::Image(Image {
                    rect: Rect {
                        x: 0.0,
                        y: 0.0,
                        width: 64.0,
                        height: 64.0,
                    },
                    image: ImageId(10),
                    source: None,
                    radii: [0.0; 4],
                    blocks: 0,
                    transform: meridian_canvas::Transform::Normal,
                    tint: None,
                }),
            },
            meridian_canvas::Edit::Children {
                group: node_id(1),
                children: vec![node_id(2)],
            },
        ],
        now,
    );
    let mut sibling_model = empty_model(200, 120, now);
    apply_edits(
        &mut sibling_model,
        &[
            meridian_canvas::Edit::Node {
                id: node_id(2),
                node: NodeData::Rectangle(Filled {
                    rect: Rect {
                        x: 0.0,
                        y: 0.0,
                        width: 100.0,
                        height: 60.0,
                    },
                    radii: [8.0; 4],
                    color: [0.2, 0.4, 0.6, 1.0],
                    bottom: None,
                    border: None,
                }),
            },
            meridian_canvas::Edit::Children {
                group: node_id(1),
                children: vec![node_id(2)],
            },
        ],
        now,
    );
    (video_model, sibling_model)
}

#[test]
fn cached_elements_supports_held_live_slots_and_isolates_unrelated_canvases() {
    use std::sync::{Arc, atomic::Ordering};

    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let now = Instant::now();
    let (mut resources, tex_b, dropped_a, dropped_b) = make_live_slot_resources(&mut gpu);
    let (mut video_model, mut sibling_model) = make_video_and_sibling_models(now);

    for frame in 0..2 {
        let t = now + Duration::from_millis(frame * 16);
        let _ = elements(
            &mut video_model,
            &resources,
            &mut gpu.renderer,
            at_one(),
            painting_at(t, &drawing),
        );
        let _ = elements(
            &mut sibling_model,
            &resources,
            &mut gpu.renderer,
            at_one(),
            painting_at(t, &drawing),
        );
    }
    let video_cache = video_model
        .pictures
        .elements
        .as_ref()
        .expect("canvas carrying Held live image slot must populate CachedElements");
    assert!(video_cache.elements.iter().all(|el| el.held.is_none()));
    assert!(sibling_model.pictures.elements.is_some());
    let video_stamp_before = video_model.content_stamp;
    let sibling_stamp_before = sibling_model.content_stamp;
    let changes_before = resources.changes();

    assert!(resources.present_slot(
        10,
        2,
        Some(crate::scene::Held::new(SlotDropFlag(Arc::clone(
            &dropped_b
        )))),
        Vec::new(),
    ));
    assert_eq!(resources.changes(), changes_before);
    assert!(dropped_a.load(Ordering::Acquire));

    let frame3 = elements(
        &mut video_model,
        &resources,
        &mut gpu.renderer,
        at_one(),
        painting_at(now + Duration::from_millis(32), &drawing),
    );
    assert!(video_model.pictures.elements.is_some());
    assert_ne!(video_model.content_stamp, video_stamp_before);
    let image_el = frame3
        .iter()
        .find(|el| matches!(&el.draw, crate::scene::Draw::Texture(_)))
        .expect("live image element");
    assert!(image_el.held.is_some());
    assert_eq!(image_el.content_count(), Some(2));
    assert!(crate::scene::Image::same(
        &image_el.draw.sampled().expect("sampled").image,
        &tex_b
    ));
    drop(frame3);
    assert!(!dropped_b.load(Ordering::Acquire));

    let sibling_frame3 = elements(
        &mut sibling_model,
        &resources,
        &mut gpu.renderer,
        at_one(),
        painting_at(now + Duration::from_millis(32), &drawing),
    );
    assert_eq!(sibling_model.content_stamp, sibling_stamp_before);
    assert!(sibling_model.pictures.elements.is_some());
    assert!(!sibling_frame3.is_empty());
}

fn static_group_and_caret_model(now: Instant) -> Model {
    let mut model = empty_model(320, 160, now);
    apply_edits(
        &mut model,
        &[
            meridian_canvas::Edit::Node {
                id: node_id(2),
                node: NodeData::Group(Group::default()),
            },
            meridian_canvas::Edit::Node {
                id: node_id(3),
                node: NodeData::Rectangle(Filled {
                    rect: Rect {
                        x: 10.0,
                        y: 10.0,
                        width: 140.0,
                        height: 60.0,
                    },
                    radii: [12.0; 4],
                    color: [0.2, 0.3, 0.8, 1.0],
                    bottom: None,
                    border: None,
                }),
            },
            meridian_canvas::Edit::Children {
                group: node_id(2),
                children: vec![node_id(3)],
            },
            meridian_canvas::Edit::Node {
                id: node_id(4),
                node: NodeData::Rectangle(Filled {
                    rect: Rect {
                        x: 170.0,
                        y: 20.0,
                        width: 2.0,
                        height: 24.0,
                    },
                    radii: [0.0; 4],
                    color: [1.0, 1.0, 1.0, 1.0],
                    bottom: None,
                    border: None,
                }),
            },
            meridian_canvas::Edit::Children {
                group: node_id(1),
                children: vec![node_id(2), node_id(4)],
            },
            meridian_canvas::Edit::Animate(meridian_canvas::Animation {
                node: node_id(4),
                channel: Channel::Color,
                target: [1.0, 1.0, 1.0, 0.0],
                velocity: None,
                curve: meridian_canvas::Curve::Spring { response: 0.5 },
                cookie: 0,
            }),
        ],
        now,
    );
    model
}

#[test]
fn static_group_subtree_cache_reuses_unchanged_elements_and_ptr_eq_during_animation() {
    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let resources = Resources::default();
    let now = Instant::now();
    let mut model = static_group_and_caret_model(now);
    assert!(model.animating());

    let frame1 = elements(
        &mut model,
        &resources,
        &mut gpu.renderer,
        at_one(),
        painting_at(now, &drawing),
    );
    let frame2 = elements(
        &mut model,
        &resources,
        &mut gpu.renderer,
        at_one(),
        painting_at(now + Duration::from_millis(50), &drawing),
    );
    assert!(model.pictures.elements.is_none());

    let params_of = |drawn: &[crate::OutputElement]| {
        drawn
            .iter()
            .find_map(|el| match &el.draw {
                crate::scene::Draw::Effect { params, .. } => Some(std::rc::Rc::clone(params)),
                _ => None,
            })
            .expect("rounded rect Draw::Effect")
    };
    let p1 = params_of(&frame1);
    let p2 = params_of(&frame2);
    assert!(std::rc::Rc::ptr_eq(&p1, &p2));

    apply_edits(
        &mut model,
        &[meridian_canvas::Edit::Node {
            id: node_id(3),
            node: NodeData::Rectangle(Filled {
                rect: Rect {
                    x: 10.0,
                    y: 10.0,
                    width: 140.0,
                    height: 60.0,
                },
                radii: [12.0; 4],
                color: [0.8, 0.2, 0.2, 1.0],
                bottom: None,
                border: None,
            }),
        }],
        now + Duration::from_millis(66),
    );
    let frame3 = elements(
        &mut model,
        &resources,
        &mut gpu.renderer,
        at_one(),
        painting_at(now + Duration::from_millis(66), &drawing),
    );
    let p3 = params_of(&frame3);
    assert!(!std::rc::Rc::ptr_eq(&p2, &p3));
}

fn blurred_child_group_model(now: Instant) -> Model {
    let mut model = empty_model(320, 160, now);
    apply_edits(
        &mut model,
        &[
            meridian_canvas::Edit::Node {
                id: node_id(2),
                node: NodeData::Group(Group::default()),
            },
            meridian_canvas::Edit::Node {
                id: node_id(3),
                node: NodeData::Group(Group {
                    filter: Some(Filter {
                        blur: 4.0,
                        brightness: 1.0,
                        saturation: 1.0,
                    }),
                    ..Group::default()
                }),
            },
            meridian_canvas::Edit::Node {
                id: node_id(4),
                node: NodeData::Rectangle(Filled {
                    rect: Rect {
                        x: 10.0,
                        y: 10.0,
                        width: 100.0,
                        height: 60.0,
                    },
                    radii: [0.0; 4],
                    color: [0.2, 0.5, 0.8, 1.0],
                    bottom: None,
                    border: None,
                }),
            },
            meridian_canvas::Edit::Children {
                group: node_id(3),
                children: vec![node_id(4)],
            },
            meridian_canvas::Edit::Children {
                group: node_id(2),
                children: vec![node_id(3)],
            },
            meridian_canvas::Edit::Node {
                id: node_id(5),
                node: NodeData::Rectangle(Filled {
                    rect: Rect {
                        x: 160.0,
                        y: 20.0,
                        width: 2.0,
                        height: 24.0,
                    },
                    radii: [0.0; 4],
                    color: [1.0, 1.0, 1.0, 1.0],
                    bottom: None,
                    border: None,
                }),
            },
            meridian_canvas::Edit::Children {
                group: node_id(1),
                children: vec![node_id(2), node_id(5)],
            },
            meridian_canvas::Edit::Animate(meridian_canvas::Animation {
                node: node_id(5),
                channel: Channel::Color,
                target: [1.0, 1.0, 1.0, 0.0],
                velocity: None,
                curve: meridian_canvas::Curve::Spring { response: 0.5 },
                cookie: 0,
            }),
        ],
        now,
    );
    model
}

#[test]
fn group_cache_misses_when_referenced_layer_is_evicted() {
    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let resources = Resources::default();
    let now = Instant::now();
    let mut model = blurred_child_group_model(now);

    let frame1 = elements(
        &mut model,
        &resources,
        &mut gpu.renderer,
        at_one(),
        painting_at(now, &drawing),
    );
    let tex1 = frame1
        .iter()
        .find_map(|el| el.draw.sampled().map(|sampled| sampled.image.clone()))
        .expect("blurred child group texture");
    assert!(model.pictures.layers.has_all(&[(node_id(3), 0)]));

    model.pictures.layers.let_go(
        now + PICTURES_KEPT_FOR + Duration::from_secs(1),
        PICTURES_KEPT_FOR,
    );
    assert!(!model.pictures.layers.has_all(&[(node_id(3), 0)]));

    let frame2 = elements(
        &mut model,
        &resources,
        &mut gpu.renderer,
        at_one(),
        painting_at(now + Duration::from_millis(16), &drawing),
    );
    let tex2 = frame2
        .iter()
        .find_map(|el| el.draw.sampled().map(|sampled| sampled.image.clone()))
        .expect("rebuilt blurred child group texture");
    assert!(
        model.pictures.layers.has_all(&[(node_id(3), 0)]),
        "evicted child layer must be rebuilt when GroupCache misses"
    );
    assert!(
        !crate::scene::Image::same(&tex1, &tex2),
        "GroupCache must not return a stale texture from an evicted RunLayer"
    );
}
