use std::{cell::RefCell, time::Instant};

use meridian_canvas::{Contrast, Edit, Glass, Group, NodeData, Rect, Rectangle as Filled};
use meridian_vulkan::Texture;

use super::{DISPLAY, Model, Painting, Resources, Spot, elements, node_id, painting_at, shown};
use crate::{
    OutputElement,
    canvas::layer::{Layer, Look},
    geometry::{Point, Rectangle, Scale, Size, Transform},
    gpu::{self, testing::Gpu},
    icon::Icons,
    rounded::Radii,
    scene::{self, Draw, Element, Id},
    text::Glyphs,
};

fn plain_look() -> Look {
    Look {
        clip: None,
        blur: (0.0, 0.0),
        brightness: 1.0,
        saturation: 1.0,
        shadows: Vec::new(),
        fade: [0.0; 4],
        opacity: 1.0,
    }
}

fn texture_of(element: &OutputElement) -> (&Texture, Rectangle<f64, crate::geometry::Buffer>) {
    match &element.draw {
        Draw::Texture(sampled)
        | Draw::Effect {
            input: scene::Input::Texture(sampled),
            ..
        } => (&sampled.image, sampled.src),
        other => panic!("expected textured element, got {other:?}"),
    }
}

fn apply_edits(model: &mut Model, edits: &[Edit]) {
    for edit in edits {
        model
            .tree
            .apply(edit.clone(), &mut Vec::new())
            .expect("applied");
    }
}

fn rect(x: f32, y: f32, width: f32, height: f32) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}

fn fill_node(bounds: Rect, color: [f32; 4]) -> NodeData {
    NodeData::Rectangle(Filled {
        rect: bounds,
        radii: [0.0; 4],
        color,
        bottom: None,
        border: None,
    })
}

fn glass_node(bounds: Rect, radii: [f32; 4], frost: u8) -> NodeData {
    NodeData::Glass(Glass {
        rect: bounds,
        radii,
        opacity: 1.0,
        contrast: Contrast::Dark,
        frost,
        fade: 0.0,
        at_edge: [false; 4],
        behind_window: false,
    })
}

fn pixel(pixels: &[u8], width: i32, x: i32, y: i32) -> [u8; 4] {
    let offset = (y as usize * width as usize + x as usize) * 4;
    pixels[offset..offset + 4].try_into().expect("rgba")
}

fn step_growth_elements(id_a: Id, id_b: Id, width: i32) -> Vec<OutputElement> {
    vec![
        Element::new(
            id_b,
            Rectangle::new((width - 40, 0).into(), (40, 400).into()),
            Draw::Solid([1.0, 0.0, 0.0, 1.0]),
        ),
        Element::new(
            id_a,
            Rectangle::new((0, 0).into(), (80, 400).into()),
            Draw::Solid([0.0, 0.5, 1.0, 1.0]),
        ),
    ]
}

#[test]
fn stretched_whole_layer_reuses_backing_texture_across_one_pixel_growth_and_clears_shrink() {
    let mut gpu = Gpu::any().expect("a GPU");
    let look = plain_look();
    let bounds = Rectangle::from_size(Size::from((1000, 600)));
    let (id_a, id_b) = (Id::new(), Id::new());
    let mut layer = Layer::default();

    let mut prev_texture: Option<Texture> = None;
    let mut reallocs = 0usize;
    for width in 280..=295 {
        let drawn = layer
            .elements(
                &mut gpu.renderer,
                step_growth_elements(id_a, id_b, width),
                &look,
                (bounds, true),
                "stretched canvas",
            )
            .expect("stretched layer");
        assert_eq!(drawn.len(), 1);
        assert_eq!(drawn[0].geometry.size, Size::from((width, 400)));
        let (texture, src) = texture_of(&drawn[0]);
        assert_eq!(src.size, Size::from((f64::from(width), 400.0)));
        if let Some(prev) = &prev_texture
            && !Texture::same(prev, texture)
        {
            reallocs += 1;
        }
        prev_texture = Some(texture.clone());
    }
    assert!(
        reallocs <= 1,
        "1 px bounding-box growth over 16 frames must reuse backing texture (got {reallocs} reallocs)"
    );

    let shrunk = layer
        .elements(
            &mut gpu.renderer,
            vec![
                Element::new(
                    id_b,
                    Rectangle::new((160, 0).into(), (40, 400).into()),
                    Draw::Solid([0.0, 1.0, 0.0, 1.0]),
                ),
                Element::new(
                    id_a,
                    Rectangle::new((0, 0).into(), (160, 400).into()),
                    Draw::Solid([0.0, 0.0, 1.0, 1.0]),
                ),
            ],
            &look,
            (bounds, true),
            "stretched canvas",
        )
        .expect("shrunk layer");
    let (shrunk_tex, shrunk_src) = texture_of(&shrunk[0]);
    assert!(Texture::same(
        prev_texture.as_ref().expect("prev"),
        shrunk_tex
    ));
    assert_eq!(shrunk_src.size, Size::from((200.0, 400.0)));
    let (tex_w, tex_h) = shrunk_tex.size();
    let backing_pixels = crate::gpu::testing::read(
        &mut gpu.renderer,
        shrunk_tex,
        Rectangle::from_size(Size::from((tex_w.cast_signed(), tex_h.cast_signed()))),
    )
    .expect("read backing")
    .pixels;
    assert_eq!(
        pixel(&backing_pixels, tex_w.cast_signed(), 220, 100),
        [0, 0, 0, 0],
        "stale pixels past shrunk sub-rect must be cleared"
    );

    let tiny = layer
        .elements(
            &mut gpu.renderer,
            vec![Element::new(
                id_a,
                Rectangle::new((0, 0).into(), (40, 40).into()),
                Draw::Solid([1.0, 1.0, 1.0, 1.0]),
            )],
            &look,
            (bounds, true),
            "stretched canvas",
        )
        .expect("tiny layer");
    let (tiny_tex, _) = texture_of(&tiny[0]);
    assert!(
        tiny_tex.size().0 < 280 && tiny_tex.size().1 < 400,
        "dramatic shrink must release oversized backing texture, got {:?}",
        tiny_tex.size()
    );
}

#[test]
fn upscaled_stretched_sub_rect_clamps_transparent_backing_padding() {
    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let resources = Resources::default();
    let now = Instant::now();
    let mut model = Model::default();
    apply_edits(
        &mut model,
        &[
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
                node: fill_node(rect(0.0, 0.0, 150.0, 150.0), [1.0, 0.0, 0.0, 1.0]),
            },
            Edit::Node {
                id: node_id(3),
                node: fill_node(rect(50.0, 50.0, 100.0, 100.0), [1.0, 0.0, 0.0, 1.0]),
            },
            Edit::Children {
                group: node_id(1),
                children: vec![node_id(2), node_id(3)],
            },
            Edit::Root(Some(node_id(1))),
        ],
    );
    let spot = Spot {
        origin: Point::from((0.0, 0.0)),
        scale: Scale::from(2.0),
        alpha: 1.0,
    };
    let painting = Painting {
        stretch: Scale::from(2.0),
        ..painting_at(now, &drawing)
    };
    let upscaled = elements(&mut model, &resources, &mut gpu.renderer, spot, painting);
    let target = gpu::texture(&mut gpu.renderer, "upscale-test", (400, 400)).expect("target");
    scene::draw_into(
        &mut gpu.renderer,
        &target,
        upscaled,
        Size::from((400, 400)),
        Transform::Normal,
        [0.0; 4],
    )
    .expect("drawn");
    let pixels = crate::gpu::testing::read(
        &mut gpu.renderer,
        &target,
        Rectangle::from_size(Size::from((400, 400))),
    )
    .expect("read")
    .pixels;
    assert_eq!(
        pixel(&pixels, 400, 299, 150),
        [255, 0, 0, 255],
        "upscaled sub-rect right edge must not bleed transparent backing padding"
    );
    assert_eq!(
        pixel(&pixels, 400, 150, 299),
        [255, 0, 0, 255],
        "upscaled sub-rect bottom edge must not bleed transparent backing padding"
    );
}

fn sparse_above_glass_model() -> Model {
    let mut model = Model::default();
    apply_edits(
        &mut model,
        &[
            Edit::Size {
                width: 1000,
                height: 800,
            },
            Edit::Node {
                id: node_id(1),
                node: NodeData::Group(Group::default()),
            },
            Edit::Node {
                id: node_id(2),
                node: fill_node(rect(0.0, 0.0, 1000.0, 800.0), [0.1, 0.12, 0.16, 1.0]),
            },
            Edit::Node {
                id: node_id(3),
                node: glass_node(rect(12.0, 12.0, 180.0, 776.0), [8.0; 4], 3),
            },
            Edit::Node {
                id: node_id(4),
                node: glass_node(rect(760.0, 12.0, 228.0, 48.0), [8.0; 4], 3),
            },
            Edit::Node {
                id: node_id(5),
                node: fill_node(rect(20.0, 20.0, 164.0, 760.0), [0.9, 0.2, 0.2, 1.0]),
            },
            Edit::Node {
                id: node_id(6),
                node: fill_node(rect(768.0, 20.0, 96.0, 32.0), [0.2, 0.8, 0.3, 1.0]),
            },
            Edit::Node {
                id: node_id(7),
                node: fill_node(rect(880.0, 20.0, 96.0, 32.0), [0.2, 0.4, 0.9, 1.0]),
            },
            Edit::Children {
                group: node_id(1),
                children: (2..=7).map(node_id).collect(),
            },
            Edit::Root(Some(node_id(1))),
        ],
    );
    model
}

#[test]
fn sparse_above_glass_elements_split_into_disjoint_stretched_textures() {
    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let resources = Resources::default();
    let now = Instant::now();
    let mut model = sparse_above_glass_model();

    let spot = Spot {
        origin: Point::from((0.0, 0.0)),
        scale: Scale::from(0.75),
        alpha: 0.8,
    };
    let shape = (
        Rectangle::new((0.0, 0.0).into(), (750.0, 600.0).into()),
        Radii::all(16.0),
    );
    let painting = Painting {
        stretch: Scale::from(0.75),
        shape: Some(shape),
        ..painting_at(now, &drawing)
    };
    let drawn = elements(&mut model, &resources, &mut gpu.renderer, spot, painting);
    let total_stretched_bytes: u64 = model.pictures.stretched.iter().map(Layer::bytes).sum();
    let unsplit_union_bytes = 956_u64 * 760 * 4;
    assert!(
        total_stretched_bytes < unsplit_union_bytes / 2,
        "sparse sidebar + toolbar above glass must split instead of baking one full-window texture: got {total_stretched_bytes} bytes vs unsplit {unsplit_union_bytes}"
    );
    assert_eq!(model.glass.len(), 2);

    let pixels = shown(&mut gpu, drawn);
    let sidebar_px = pixel(&pixels, DISPLAY.0, 60, 200);
    let left_button_px = pixel(&pixels, DISPLAY.0, 600, 26);
    let right_button_px = pixel(&pixels, DISPLAY.0, 690, 26);
    assert!(
        sidebar_px[0] > sidebar_px[1] && sidebar_px[0] > 150,
        "{sidebar_px:?}"
    );
    assert!(
        left_button_px[1] > left_button_px[0] && left_button_px[1] > 120,
        "{left_button_px:?}"
    );
    assert!(
        right_button_px[2] > right_button_px[0] && right_button_px[2] > 140,
        "{right_button_px:?}"
    );
}

fn overlapping_above_glass_model() -> Model {
    let mut model = Model::default();
    apply_edits(
        &mut model,
        &[
            Edit::Size {
                width: 600,
                height: 600,
            },
            Edit::Node {
                id: node_id(1),
                node: NodeData::Group(Group::default()),
            },
            Edit::Node {
                id: node_id(2),
                node: fill_node(rect(0.0, 0.0, 600.0, 600.0), [0.1, 0.1, 0.1, 1.0]),
            },
            Edit::Node {
                id: node_id(3),
                node: glass_node(rect(20.0, 20.0, 560.0, 560.0), [0.0; 4], 2),
            },
            Edit::Node {
                id: node_id(4),
                node: fill_node(rect(40.0, 40.0, 400.0, 400.0), [1.0, 0.0, 0.0, 0.5]),
            },
            Edit::Node {
                id: node_id(5),
                node: fill_node(rect(160.0, 160.0, 400.0, 400.0), [0.0, 0.0, 1.0, 0.5]),
            },
            Edit::Children {
                group: node_id(1),
                children: (2..=5).map(node_id).collect(),
            },
            Edit::Root(Some(node_id(1))),
        ],
    );
    model
}

#[test]
fn overlapping_above_glass_elements_stay_merged_and_preserve_blend_order() {
    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let resources = Resources::default();
    let now = Instant::now();
    let mut model = overlapping_above_glass_model();

    let spot = Spot {
        origin: Point::from((0.0, 0.0)),
        scale: Scale::from(1.0),
        alpha: 1.0,
    };
    let painting = Painting {
        stretch: Scale::from(0.5),
        ..painting_at(now, &drawing)
    };
    let drawn = elements(&mut model, &resources, &mut gpu.renderer, spot, painting);
    let textured_layers = model
        .pictures
        .stretched
        .iter()
        .filter(|layer| layer.bytes() > 0)
        .count();
    assert_eq!(
        textured_layers, 1,
        "overlapping above-glass elements must stay merged in one layer"
    );
    let pixels = shown(&mut gpu, drawn);
    let red_only = pixel(&pixels, DISPLAY.0, 100, 100);
    let overlap = pixel(&pixels, DISPLAY.0, 300, 300);
    let blue_only = pixel(&pixels, DISPLAY.0, 500, 500);
    assert!(red_only[0] > red_only[2], "red region: {red_only:?}");
    assert!(
        overlap[2] > overlap[0],
        "upper translucent blue must blend over lower red at overlap center: {overlap:?}"
    );
    assert!(blue_only[2] > blue_only[0], "blue region: {blue_only:?}");
}

#[test]
fn split_sparse_clusters_bounds_disjoint_icon_grid_within_frame_budget() {
    let all = Rectangle::from_size(Size::from((1000, 600)));
    let elements: Vec<OutputElement> = (0..120)
        .map(|i| {
            let col = i % 15;
            let row = i / 15;
            Element::new(
                Id::new(),
                Rectangle::new((col * 48 + 8, row * 48 + 8).into(), (16, 16).into()),
                Draw::Solid([0.2, 0.5, 0.9, 1.0]),
            )
        })
        .collect();
    let started = Instant::now();
    let clusters = crate::canvas::surface::split_sparse_clusters(elements, all);
    let elapsed = started.elapsed();
    let total: usize = clusters.iter().map(Vec::len).sum();
    assert_eq!(total, 120);
    assert!(
        elapsed < std::time::Duration::from_millis(5),
        "120 disjoint icons took {elapsed:?}, exceeding 5 ms budget"
    );
}

#[test]
fn split_sparse_clusters_handles_512_disjoint_icons_fast_with_exact_sparse_geometry() {
    // 512 disjoint icons in a 32x16 dense grid must complete in < 5 ms.
    let grid_all = Rectangle::from_size(Size::from((2000, 1200)));
    let grid: Vec<OutputElement> = (0..512)
        .map(|i| {
            let col = i % 32;
            let row = i / 32;
            Element::new(
                Id::new(),
                Rectangle::new((col * 48 + 8, row * 48 + 8).into(), (16, 16).into()),
                Draw::Solid([0.2, 0.5, 0.9, 1.0]),
            )
        })
        .collect();
    let started = Instant::now();
    let grid_clusters = crate::canvas::surface::split_sparse_clusters(grid, grid_all);
    let elapsed = started.elapsed();
    assert_eq!(grid_clusters.iter().map(Vec::len).sum::<usize>(), 512);
    assert!(
        elapsed < std::time::Duration::from_millis(5),
        "512 disjoint icons took {elapsed:?}, exceeding 5 ms budget"
    );

    // 512 icons grouped into 4 well-separated corners must split into 4 exact
    // disjoint clusters with identical bounding boxes and element counts.
    let sparse_all = Rectangle::from_size(Size::from((2000, 2000)));
    let corners = [(20, 20), (1700, 20), (20, 1700), (1700, 1700)];
    let mut sparse = Vec::with_capacity(512);
    for (ox, oy) in corners {
        for i in 0..128 {
            let col = i % 16;
            let row = i / 16;
            sparse.push(Element::new(
                Id::new(),
                Rectangle::new((ox + col * 14, oy + row * 14).into(), (10, 10).into()),
                Draw::Solid([0.8, 0.4, 0.2, 1.0]),
            ));
        }
    }
    let started = Instant::now();
    let split = crate::canvas::surface::split_sparse_clusters(sparse, sparse_all);
    let sparse_elapsed = started.elapsed();
    assert!(
        sparse_elapsed < std::time::Duration::from_millis(5),
        "512 sparse corner icons took {sparse_elapsed:?}"
    );
    assert_eq!(split.len(), 4, "4 sparse corners must yield 4 clusters");
    for cluster in &split {
        assert_eq!(cluster.len(), 128);
    }
    let mut boxes: Vec<Rectangle<i32, crate::geometry::Physical>> = split
        .iter()
        .map(|cluster| {
            cluster
                .iter()
                .filter_map(Element::area)
                .reduce(Rectangle::merge)
                .expect("cluster bbox")
        })
        .collect();
    boxes.sort_by_key(|rect| (rect.loc.x, rect.loc.y));
    let expected = vec![
        Rectangle::new((20, 20).into(), (220, 108).into()),
        Rectangle::new((20, 1700).into(), (220, 108).into()),
        Rectangle::new((1700, 20).into(), (220, 108).into()),
        Rectangle::new((1700, 1700).into(), (220, 108).into()),
    ];
    assert_eq!(boxes, expected);
}

#[test]
fn resting_elements_and_shaped_corners_survive_stretched_round_trip() {
    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let resources = Resources::default();
    let now = Instant::now();
    let mut model = sparse_above_glass_model();

    let resting_spot = Spot {
        origin: Point::from((0.0, 0.0)),
        scale: Scale::from(1.0),
        alpha: 1.0,
    };
    let resting_shape = (
        Rectangle::new((0.0, 0.0).into(), (1000.0, 800.0).into()),
        Radii::all(16.0),
    );
    let resting_painting = Painting {
        shape: Some(resting_shape),
        ..painting_at(now, &drawing)
    };
    // Two identical resting frames promote `pictures.elements` and populate `pictures.shaped`.
    let _ = elements(
        &mut model,
        &resources,
        &mut gpu.renderer,
        resting_spot,
        resting_painting,
    );
    let rest_before = elements(
        &mut model,
        &resources,
        &mut gpu.renderer,
        resting_spot,
        resting_painting,
    );
    assert!(model.pictures.elements.is_some());
    assert!(!model.pictures.shaped.is_empty());
    let shaped_bytes_before: Vec<u64> = model
        .pictures
        .shaped
        .iter()
        .flatten()
        .map(Layer::bytes)
        .collect();
    assert!(shaped_bytes_before.iter().any(|&bytes| bytes > 0));

    let stretched_spot = Spot {
        origin: Point::from((40.0, 30.0)),
        scale: Scale::from(0.4),
        alpha: 1.0,
    };
    let stretched_shape = (
        Rectangle::new((40.0, 30.0).into(), (400.0, 320.0).into()),
        Radii::all(6.4),
    );
    let stretched_painting = Painting {
        shape: Some(stretched_shape),
        stretch: Scale::from(0.4),
        stretch_resolution: 0.5,
        ..painting_at(now, &drawing)
    };
    let _ = elements(
        &mut model,
        &resources,
        &mut gpu.renderer,
        stretched_spot,
        stretched_painting,
    );
    assert!(
        model.pictures.elements.is_some(),
        "stretched frames must preserve resting CachedElements"
    );
    assert!(
        !model.pictures.shaped.is_empty(),
        "round_stretched must preserve resting window corner layers"
    );

    let rest_after = elements(
        &mut model,
        &resources,
        &mut gpu.renderer,
        resting_spot,
        resting_painting,
    );
    let ids_before: Vec<Id> = rest_before.iter().map(|el| el.id).collect();
    let ids_after: Vec<Id> = rest_after.iter().map(|el| el.id).collect();
    assert_eq!(ids_before, ids_after);
    let shaped_bytes_after: Vec<u64> = model
        .pictures
        .shaped
        .iter()
        .flatten()
        .map(Layer::bytes)
        .collect();
    assert_eq!(shaped_bytes_before, shaped_bytes_after);
}

#[test]
fn stretch_resolution_downscales_stretched_backing_and_separates_cache_stamps() {
    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let resources = Resources::default();
    let now = Instant::now();
    let mut model = Model::default();
    apply_edits(
        &mut model,
        &[
            Edit::Size {
                width: 800,
                height: 600,
            },
            Edit::Node {
                id: node_id(1),
                node: NodeData::Group(Group::default()),
            },
            Edit::Node {
                id: node_id(2),
                node: fill_node(rect(0.0, 0.0, 400.0, 600.0), [0.9, 0.15, 0.15, 1.0]),
            },
            Edit::Node {
                id: node_id(3),
                node: fill_node(rect(400.0, 0.0, 400.0, 600.0), [0.15, 0.3, 0.9, 1.0]),
            },
            Edit::Children {
                group: node_id(1),
                children: vec![node_id(2), node_id(3)],
            },
            Edit::Root(Some(node_id(1))),
        ],
    );
    // `spot.scale = 0.5` with `stretch = 0.5` implies canonical `own_scale = 1.0` (800x600).
    let spot = Spot {
        origin: Point::from((0.0, 0.0)),
        scale: Scale::from(0.5),
        alpha: 1.0,
    };
    let half = Painting {
        stretch: Scale::from(0.5),
        stretch_resolution: 0.5,
        ..painting_at(now, &drawing)
    };
    let half_drawn = elements(&mut model, &resources, &mut gpu.renderer, spot, half);
    let half_bytes: u64 = model.pictures.stretched.iter().map(Layer::bytes).sum();
    let (half_tex, half_src) = texture_of(&half_drawn[0]);
    assert_eq!(half_tex.size(), (400, 300));
    assert_eq!(half_src.size, Size::from((400.0, 300.0)));
    assert_eq!(half_drawn[0].geometry.size, Size::from((400, 300)));

    let pixels = shown(&mut gpu, half_drawn);
    let left_px = pixel(&pixels, DISPLAY.0, 100, 150);
    let right_px = pixel(&pixels, DISPLAY.0, 300, 150);
    assert!(left_px[0] > 200 && left_px[2] < 80, "{left_px:?}");
    assert!(right_px[2] > 200 && right_px[0] < 80, "{right_px:?}");

    let full = Painting {
        stretch: Scale::from(0.5),
        stretch_resolution: 1.0,
        ..painting_at(now, &drawing)
    };
    let full_drawn = elements(&mut model, &resources, &mut gpu.renderer, spot, full);
    let full_bytes: u64 = model.pictures.stretched.iter().map(Layer::bytes).sum();
    assert!(
        half_bytes * 2 < full_bytes,
        "0.5x stretch_resolution must shrink backing bytes: half={half_bytes}, full={full_bytes}"
    );
    let (full_tex, _) = texture_of(&full_drawn[0]);
    assert_eq!(full_tex.size(), (800, 600));
}

#[test]
fn oversized_stretched_layer_tiles_below_shared_block_cap_without_seams() {
    let mut gpu = Gpu::any().expect("a GPU");
    let drawing = (Glyphs::default(), Icons::default(), RefCell::default());
    let resources = Resources::default();
    let now = Instant::now();
    let mut model = Model::default();
    apply_edits(
        &mut model,
        &[
            Edit::Size {
                width: 1400,
                height: 900,
            },
            Edit::Node {
                id: node_id(1),
                node: NodeData::Group(Group::default()),
            },
            Edit::Node {
                id: node_id(2),
                node: fill_node(rect(0.0, 0.0, 700.0, 900.0), [0.85, 0.2, 0.2, 1.0]),
            },
            Edit::Node {
                id: node_id(3),
                node: fill_node(rect(700.0, 0.0, 700.0, 900.0), [0.2, 0.85, 0.2, 1.0]),
            },
            Edit::Children {
                group: node_id(1),
                children: vec![node_id(2), node_id(3)],
            },
            Edit::Root(Some(node_id(1))),
        ],
    );
    let spot = Spot {
        origin: Point::from((0.0, 0.0)),
        scale: Scale::from(0.5),
        alpha: 1.0,
    };
    let painting = Painting {
        stretch: Scale::from(0.5),
        stretch_resolution: 1.0,
        ..painting_at(now, &drawing)
    };
    let drawn = elements(&mut model, &resources, &mut gpu.renderer, spot, painting);
    assert_eq!(model.pictures.stretched.len(), 1);
    assert!(
        drawn.len() >= 2,
        "1400x900 backing (> 2.5 MiB) must split into < 4 MiB shared-heap tiles, got {}",
        drawn.len()
    );
    for element in &drawn {
        let (tex, _) = texture_of(element);
        let (w, h) = tex.size();
        assert!(
            u64::from(w) * u64::from(h) * 4 < (4 << 20),
            "every stretched tile must stay strictly below 4 MiB SMALLEST_BLOCK: {w}x{h}"
        );
    }
    let pixels = shown(&mut gpu, drawn);
    // Seam sits at scaled x = 350; check both sides stay solid with zero gap.
    for x in [348, 349] {
        let px = pixel(&pixels, DISPLAY.0, x, 200);
        assert!(px[0] > 180 && px[3] == 255, "left of seam at x={x}: {px:?}");
    }
    for x in [350, 351] {
        let px = pixel(&pixels, DISPLAY.0, x, 200);
        assert!(
            px[1] > 180 && px[3] == 255,
            "right of seam at x={x}: {px:?}"
        );
    }
}
