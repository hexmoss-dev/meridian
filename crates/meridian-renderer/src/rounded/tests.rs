use crate::geometry::{Buffer, Transform};

use super::*;
use crate::scene::tests::Picture;

fn shape_point(matrix: Mat3, u: f32, v: f32) -> (f32, f32) {
    let point = matrix * glam::Vec3::new(u, v, 1.0);
    (point.x, point.y)
}

fn sampled(src: Rectangle<f64, Buffer>, transform: Transform) -> Sampled<Picture> {
    Sampled {
        image: Picture(1, (100, 50)),
        src,
        transform,
        content: None,
    }
}

#[test]
fn texture_corners_land_on_the_drawn_box() {
    let matrix = to_shape(
        &sampled(
            Rectangle::from_size((100.0, 50.0).into()),
            Transform::Normal,
        ),
        Rectangle::new((10, 20).into(), (200, 100).into()),
        Rectangle::new((10.0, 20.0).into(), (200.0, 100.0).into()),
    );
    assert_eq!(shape_point(matrix, 0.0, 0.0), (0.0, 0.0));
    assert_eq!(shape_point(matrix, 1.0, 1.0), (200.0, 100.0));
}

#[test]
fn a_cropped_texture_is_placed_by_what_shows() {
    // The right half of the texture, drawn 30 pixels into the shape.
    let matrix = to_shape(
        &sampled(
            Rectangle::new((50.0, 0.0).into(), (50.0, 50.0).into()),
            Transform::Normal,
        ),
        Rectangle::new((30, 0).into(), (50, 50).into()),
        Rectangle::from_size((80.0, 50.0).into()),
    );
    assert_eq!(shape_point(matrix, 0.5, 0.0), (30.0, 0.0));
    assert_eq!(shape_point(matrix, 1.0, 1.0), (80.0, 50.0));
}

#[test]
fn a_flipped_texture_maps_its_left_edge_to_the_right() {
    let matrix = to_shape(
        &sampled(
            Rectangle::from_size((100.0, 50.0).into()),
            Transform::Flipped,
        ),
        Rectangle::from_size((100, 50).into()),
        Rectangle::from_size((100.0, 50.0).into()),
    );
    assert_eq!(shape_point(matrix, 0.0, 0.0), (100.0, 0.0));
    assert_eq!(shape_point(matrix, 1.0, 1.0), (0.0, 50.0));
}

#[test]
fn a_corner_is_cut_no_deeper_than_half_the_shape() {
    for simple in [false, true] {
        let corners = Radii::all(40.0).corners(Rectangle::from_size((100, 20).into()), simple);
        assert_eq!(corners.len(), 4);
        assert!(corners.iter().all(|corner| corner.size == (10, 10).into()));
    }
}

#[test]
fn only_rounded_corners_are_cut_from_what_is_opaque() {
    let shape = Rectangle::from_size((100, 80).into());
    assert_eq!(
        Radii::bottom(15.0).corners(shape, true),
        [
            Rectangle::new((85, 65).into(), (15, 15).into()),
            Rectangle::new((0, 65).into(), (15, 15).into()),
        ]
    );
    assert_eq!(
        Radii::bottom(15.0).corners(shape, false),
        [
            Rectangle::new((79, 59).into(), (21, 21).into()),
            Rectangle::new((0, 59).into(), (21, 21).into()),
        ]
    );
}

#[test]
fn a_surface_moved_is_opaque_only_on_pixels_its_shape_covers() {
    let geometry = Rectangle::from_size((100, 80).into());
    let shape = Rectangle::new((0.5, 0.5).into(), (99.0, 79.0).into());
    let cut = |simple: bool| {
        let mut element = OutputElement::new(Id::new(), geometry, Draw::Solid([1.0; 4]));
        element.opaque = vec![geometry];
        rounded_surface(element, shape, Radii::all(10.0), false, simple, None)
    };
    let simple = cut(true);
    let area: i32 = simple
        .opaque
        .iter()
        .map(|rect| rect.size.w * rect.size.h)
        .sum();
    // The pixels its edges cover half of, and the corners, are left out.
    assert_eq!(area, 98 * 78 - 4 * 10 * 10);
    assert!(!simple.opaque.iter().any(|rect| rect.contains((10, 10))));
    assert!(!simple.opaque.iter().any(|rect| rect.contains((0, 40))));

    let continuous = cut(false);
    let continuous_area: i32 = continuous
        .opaque
        .iter()
        .map(|rect| rect.size.w * rect.size.h)
        .sum();
    assert_eq!(continuous_area, 98 * 78 - 4 * 14 * 14);
    assert!(!continuous.opaque.iter().any(|rect| rect.contains((13, 1))));
}

#[test]
fn a_continuous_surface_in_place_blends_all_along_its_bend() {
    use crate::{
        geometry::Size,
        gpu::{self, testing::Gpu},
        scene::{self, Tracker},
    };
    const SIZE: (i32, i32) = (60, 60);
    let mut gpu = Gpu::any().expect("a GPU");
    gpu.renderer.simple_corners = false;
    let whole = Rectangle::from_size(Size::from(SIZE));
    let white = gpu::texture(&mut gpu.renderer, "white", SIZE).expect("a texture");
    scene::draw_into(
        &mut gpu.renderer,
        &white,
        vec![OutputElement::new(Id::new(), whole, Draw::Solid([1.0; 4]))],
        Size::from(SIZE),
        Transform::Normal,
        [0.0; 4],
    )
    .expect("filled");
    let mut surface = OutputElement::new(
        Id::new(),
        whole,
        Draw::Texture(Sampled {
            image: white,
            src: Rectangle::from_size((60.0, 60.0).into()),
            transform: Transform::Normal,
            content: None,
        }),
    );
    surface.opaque = vec![whole];
    let surface = rounded_surface(surface, whole.to_f64(), Radii::all(20.0), true, false, None);
    let mut backdrop = OutputElement::new(Id::new(), whole, Draw::Solid([1.0, 0.0, 0.0, 1.0]));
    backdrop.opaque = vec![whole];
    let target = gpu::texture(&mut gpu.renderer, "target", SIZE).expect("a texture");
    let mut tracker = Tracker::default();
    let drawn = tracker.frame(vec![surface, backdrop], Size::from(SIZE), 0, [0.0; 4]);
    let mut frame = gpu
        .renderer
        .frame(&target, (SIZE.0.cast_unsigned(), SIZE.1.cast_unsigned()))
        .expect("frame");
    scene::draw(
        &mut frame,
        &drawn,
        Size::from(SIZE),
        Transform::Normal,
        [0.0; 4],
    )
    .expect("drawn");
    frame.finish().expect("finished");
    let image = crate::gpu::testing::read(&mut gpu.renderer, &target, whole).expect("read");
    let pixel = |x: i32, y: i32| {
        let at = usize::try_from((y * SIZE.0 + x) * 4).expect("within");
        [image.pixels[at], image.pixels[at + 1], image.pixels[at + 2]]
    };
    // Past 20 and inside 28, the bend still lets the red backdrop show.
    let [r, g, b] = pixel(21, 0);
    assert_eq!(r, 0xFF, "at (21, 0): [{r}, {g}, {b}]");
    assert!(g < 0xFA && g == b, "at (21, 0): [{r}, {g}, {b}]");
    assert_eq!(pixel(30, 0), [0xFF, 0xFF, 0xFF]);
}

fn shaded(angle: f64) -> impl Fn(i32, i32) -> [u8; 3] {
    use crate::{
        geometry::Size,
        gpu::{self, testing::Gpu},
        scene,
    };
    const SIZE: (i32, i32) = (100, 50);
    let mut gpu = Gpu::any().expect("a GPU");
    let area = Rectangle::from_size((100.0, 50.0).into());
    let element = RoundedRect::new(Id::new(), area, [1.0, 0.0, 0.0, 1.0], Radii::all(0.0), 1.0)
        .shaded_along([0.0, 0.0, 1.0, 1.0], angle)
        .element(Scale::from(1.0));
    let texture = gpu::texture(&mut gpu.renderer, "test", SIZE).expect("a texture");
    scene::draw_into(
        &mut gpu.renderer,
        &texture,
        vec![element],
        Size::from(SIZE),
        Transform::Normal,
        [0.0; 4],
    )
    .expect("drawn");
    let image = crate::gpu::testing::read(
        &mut gpu.renderer,
        &texture,
        Rectangle::from_size(Size::from(SIZE)),
    )
    .expect("read back");
    move |x, y| {
        let at = usize::try_from((y * SIZE.0 + x) * 4).expect("within");
        [image.pixels[at], image.pixels[at + 1], image.pixels[at + 2]]
    }
}

fn corner(simple: bool) -> impl Fn(i32, i32) -> u8 {
    use crate::{
        geometry::Size,
        gpu::{self, testing::Gpu},
        scene,
    };
    const SIZE: (i32, i32) = (60, 60);
    let mut gpu = Gpu::any().expect("a GPU");
    gpu.renderer.simple_corners = simple;
    let area = Rectangle::from_size((60.0, 60.0).into());
    let element = RoundedRect::new(Id::new(), area, [1.0; 4], Radii::all(20.0), 1.0)
        .element(Scale::from(1.0));
    let texture = gpu::texture(&mut gpu.renderer, "test", SIZE).expect("a texture");
    scene::draw_into(
        &mut gpu.renderer,
        &texture,
        vec![element],
        Size::from(SIZE),
        Transform::Normal,
        [0.0; 4],
    )
    .expect("drawn");
    let image = crate::gpu::testing::read(
        &mut gpu.renderer,
        &texture,
        Rectangle::from_size(Size::from(SIZE)),
    )
    .expect("read back");
    move |x, y| image.pixels[usize::try_from((y * SIZE.0 + x) * 4 + 3).expect("within")]
}

#[test]
fn simple_corners_are_circular_arcs_and_continuous_ones_ease_into_the_sides() {
    let (simple, continuous) = (corner(true), corner(false));
    let (arc, curve) = (simple(16, 0), continuous(16, 0));
    assert!(arc > curve + 0x40, "the arc at {arc}, the curve at {curve}");
    assert_eq!(simple(22, 0), 0xFF, "past the arc the edge is straight");
    assert!(continuous(22, 0) < 0xFF, "the curve still bends at 22");
    assert_eq!(simple(1, 1), 0, "outside the arc");
    assert!(simple(10, 10).abs_diff(continuous(10, 10)) < 0x10);
}

fn cut_short() -> impl Fn(i32, i32) -> u8 {
    use crate::{
        geometry::Size,
        gpu::{self, testing::Gpu},
        scene,
    };
    const SIZE: (i32, i32) = (40, 40);
    let mut gpu = Gpu::any().expect("a GPU");
    let whole = Rectangle::from_size(Size::from(SIZE));
    let source = gpu::texture(&mut gpu.renderer, "source", SIZE).expect("a texture");
    scene::draw_into(
        &mut gpu.renderer,
        &source,
        vec![OutputElement::new(Id::new(), whole, Draw::Solid([1.0; 4]))],
        Size::from(SIZE),
        Transform::Normal,
        [0.0; 4],
    )
    .expect("filled");
    let element = OutputElement::new(
        Id::new(),
        whole,
        Draw::Texture(Sampled {
            image: source,
            src: Rectangle::from_size((40.0, 40.0).into()),
            transform: Transform::Normal,
            content: None,
        }),
    );
    let shape = Rectangle::from_size((39.25, 40.0).into());
    let element = rounded_surface(element, shape, Radii::all(10.0), false, false, None);
    let target = gpu::texture(&mut gpu.renderer, "target", SIZE).expect("a texture");
    scene::draw_into(
        &mut gpu.renderer,
        &target,
        vec![element],
        Size::from(SIZE),
        Transform::Normal,
        [0.0; 4],
    )
    .expect("drawn");
    let image = crate::gpu::testing::read(&mut gpu.renderer, &target, whole).expect("read");
    move |x, y| image.pixels[usize::try_from((y * SIZE.0 + x) * 4 + 3).expect("within")]
}

#[test]
fn a_pixel_the_edge_of_a_shape_passes_through_is_cut_by_it() {
    let alpha = cut_short();
    assert_eq!(alpha(38, 20), 0xFF, "inside");
    let edge = alpha(39, 20);
    assert!(edge > 0x10 && edge < 0x80, "the edge's pixel at {edge}");
    assert!(alpha(39, 1) < 0x08, "the corner's at {}", alpha(39, 1));
}

#[test]
fn a_shape_shades_from_corner_to_corner_along_its_angle() {
    let same_within_dither =
        |a: [u8; 3], b: [u8; 3]| a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 1);
    let across = shaded(0.0);
    assert!(across(0, 25)[0] > 0xF0 && across(99, 25)[2] > 0xF0);
    assert!(
        same_within_dither(across(50, 0), across(50, 49)),
        "the same all the way down: {:?} vs {:?}",
        across(50, 0),
        across(50, 49)
    );
    let down = shaded(90.0);
    assert!(down(50, 0)[0] > 0xF0 && down(50, 49)[2] > 0xF0);
    assert!(
        same_within_dither(down(0, 25), down(99, 25)),
        "the same all the way across: {:?} vs {:?}",
        down(0, 25),
        down(99, 25)
    );
    // Diagonally, its corners are its ends, the top right further
    // along than the bottom left.
    let diagonal = shaded(45.0);
    assert!(diagonal(0, 0)[0] > 0xF0 && diagonal(99, 49)[2] > 0xF0);
    assert!(diagonal(99, 0)[2] > diagonal(0, 49)[2]);
}

#[test]
fn fractional_width_pill_keeps_circular_pill_corners() {
    for (size, radius, scale) in [
        ((180.25, 44.0), 22.0, 1.0),
        ((180.25, 34.0), 17.0, 1.25),
        ((180.75, 44.0), 22.0, 1.5),
    ] {
        let area = Rectangle::from_size(size.into());
        let element = RoundedRect::new(Id::new(), area, [1.0; 4], Radii::all(radius), 1.0)
            .element(Scale::from(scale));
        let Draw::Effect { params, .. } = &element.draw else {
            panic!("expected rounded rect effect");
        };
        // `Params` starts with color(16), bottom(16), direction(8), shape_size(8), radii(16).
        let shape_w = f32::from_ne_bytes(params[40..44].try_into().unwrap());
        let shape_h = f32::from_ne_bytes(params[44..48].try_into().unwrap());
        let shorter_half = shape_w.min(shape_h) / 2.0;
        for corner in 0..4 {
            let start = 48 + corner * 4;
            let r = f32::from_ne_bytes(params[start..start + 4].try_into().unwrap());
            assert!(
                r >= shorter_half - 0.01,
                "size={size:?} scale={scale}: corner {corner} radius {r} < {shorter_half}"
            );
        }
    }
}

#[test]
fn fractional_in_place_rounded_surface_excludes_partial_edge_from_opaque() {
    let mut element = Element::new(
        Id::new(),
        Rectangle::new((10, 20).into(), (40, 30).into()),
        Draw::Solid([1.0; 4]),
    );
    element.opaque = vec![element.geometry];
    // Fractional left/right edges (as at fractional output or thumbnail scales).
    let shape = Rectangle::new((10.25, 20.0).into(), (39.5, 30.0).into());
    let cut = rounded_surface(element, shape, Radii::all(4.0), true, false, None);
    assert!(
        cut.opaque.iter().all(|rect| rect.loc.x >= 11),
        "left partial pixel x=10 must stay blended: {:?}",
        cut.opaque
    );
    assert!(
        cut.opaque.iter().all(|rect| rect.loc.x + rect.size.w <= 49),
        "right partial pixel x=49 must stay blended: {:?}",
        cut.opaque
    );
}

#[test]
fn faded_skips_rounded_shader_for_tiles_clear_of_corners_and_fade() {
    let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
    let abgr = u32::from_le_bytes(*b"AB24");
    let texture = gpu
        .renderer
        .create_texture(abgr, (64, 64), "tile")
        .expect("tile");
    let sampled = Sampled {
        image: texture,
        src: Rectangle::from_size((64.0, 64.0).into()),
        transform: crate::geometry::Transform::Normal,
        content: None,
    };
    let clip = Rectangle::new((0.0, 0.0).into(), (1000.0, 1000.0).into());
    let radii = Radii::all(16.0);
    // Interior tile well clear of corners and 20 px top/bottom fade emits plain Draw::Texture.
    let interior = Rectangle::new((200, 200).into(), (512, 512).into());
    assert!(matches!(
        faded(
            sampled.clone(),
            interior,
            Some((clip, radii)),
            [0.0, 0.0, 20.0, 20.0],
            None,
        ),
        Draw::Texture(_)
    ));
    // Corner tile keeps rounded_texture shader.
    let corner = Rectangle::new((0, 0).into(), (512, 512).into());
    assert!(matches!(
        faded(sampled.clone(), corner, Some((clip, radii)), [0.0; 4], None,),
        Draw::Effect { .. }
    ));
    // Tile touching top fade keeps rounded_texture shader.
    let faded_top = Rectangle::new((200, 0).into(), (512, 512).into());
    assert!(matches!(
        faded(
            sampled.clone(),
            faded_top,
            Some((clip, radii)),
            [0.0, 0.0, 20.0, 0.0],
            None,
        ),
        Draw::Effect { .. }
    ));

    // Color-converted interior tile zeroes fade when shape is elided so
    // rounded_texture_converted does not multiply color by 0.
    let conversion = Conversion {
        transfer: (9.0, 0.0),
        source: [0.2, 80.0, 80.0],
        matrix: Mat3::IDENTITY.to_cols_array(),
        output: [0.2, 80.0, 80.0],
        output_luma: [0.2126, 0.7152, 0.0722],
    };
    let Draw::Effect { shader, params, .. } = faded(
        sampled,
        interior,
        Some((clip, radii)),
        [16.0, 16.0, 20.0, 20.0],
        Some(conversion),
    ) else {
        panic!("color conversion must keep rounded_texture_converted shader");
    };
    assert_eq!(shader.name, rounded_texture_converted::SHADER.name);
    assert_eq!(
        &params[80..96],
        &[0u8; 16],
        "elided shape on color-converted tile must zero fade"
    );
}

#[test]
fn mixed_whole_axis_straight_edges_and_self_rounded_shapes_avoid_false_corner_hits() {
    let clip_rect = Rectangle::new((1080.0, 1072.0).into(), (1141.0, 260.75).into());
    let clip_radii = Radii::all(31.5);
    // Whole-X separator away from corners inside a fractional-height card stays uncut.
    let separator = Rectangle::new((1080, 1158).into(), (1141, 2).into());
    assert!(rect_uncut_by_rounded(
        separator, clip_rect, clip_radii, false
    ));
    // A solid rect on the fractional bottom edge (0.25 px past clip) stays cut.
    let bottom_bar = Rectangle::new((1150, 1332).into(), (200, 1).into());
    assert!(!rect_uncut_by_rounded(
        bottom_bar, clip_rect, clip_radii, false
    ));

    // Card's own rounded fill (snapped to 1141x261) matches clip corners.
    let card_rect = Rectangle::new((1080, 1072).into(), (1141, 261).into());
    assert!(rounded_shape_uncut_by_rounded(
        card_rect,
        (card_rect.to_f64(), clip_radii, 1.0),
        (clip_rect, clip_radii),
        false,
    ));

    // Short top-row hover wash (h=77, alpha=0.04) is accepted, while an opaque
    // short rect with a noticeably tighter squircle span stays clipped.
    let short_row = Rectangle::new((1080, 1072).into(), (1141, 77).into());
    let top_radii = Radii {
        top_left: 31.5,
        top_right: 31.5,
        bottom_right: 0.0,
        bottom_left: 0.0,
    };
    assert!(rounded_shape_uncut_by_rounded(
        short_row,
        (short_row.to_f64(), top_radii, 0.04),
        (clip_rect, clip_radii),
        false,
    ));
    assert!(!rounded_shape_uncut_by_rounded(
        short_row,
        (short_row.to_f64(), top_radii, 1.0),
        (clip_rect, clip_radii),
        false,
    ));

    // A rounded rect extending past the clip edge or using smaller radii stays clipped.
    let wider = Rectangle::new((1078.0, 1072.0).into(), (1145.0, 261.0).into());
    assert!(!rounded_shape_uncut_by_rounded(
        card_rect,
        (wider, clip_radii, 1.0),
        (clip_rect, clip_radii),
        false,
    ));
    assert!(!rounded_shape_uncut_by_rounded(
        card_rect,
        (card_rect.to_f64(), Radii::all(12.0), 1.0),
        (clip_rect, clip_radii),
        false,
    ));
}

#[test]
fn rounded_surface_clips_and_converts_solid_elements_on_hdr_output() {
    let hdr = crate::color::Description::hdr(0.005, 1000.0, 203.0);
    let conversion =
        Conversion::between(&crate::color::OUTPUT, &hdr).expect("HDR conversion exists");
    let source_color = [1.0, 0.5, 0.25, 1.0];
    let expected_color = conversion.apply(source_color);

    let whole = Rectangle::from_size((100, 80).into());
    let mut cornered = OutputElement::new(Id::new(), whole, Draw::Solid(source_color));
    cornered.opaque = vec![whole];
    let cut = rounded_surface(
        cornered,
        whole.to_f64(),
        Radii::all(16.0),
        false,
        false,
        Some(conversion),
    );
    let Draw::Effect { shader, .. } = &cut.draw else {
        panic!("solid element touching rounded corners must use rounded_rect shader on HDR");
    };
    assert_eq!(shader.name, rounded_rect::SHADER.name);
    let (drawn_color, is_square) = uniform_rounded_fill(&cut.draw).expect("uniform rounded fill");
    assert!(!is_square);
    assert_eq!(
        drawn_color.map(f32::to_bits),
        expected_color.map(f32::to_bits)
    );

    let interior = Rectangle::new((30, 30).into(), (40, 20).into());
    let mut inner_element = OutputElement::new(Id::new(), interior, Draw::Solid(source_color));
    inner_element.opaque = vec![interior];
    let interior_cut = rounded_surface(
        inner_element,
        whole.to_f64(),
        Radii::all(10.0),
        false,
        false,
        Some(conversion),
    );
    assert!(
        matches!(
            interior_cut.draw,
            Draw::Solid(color)
                if color.map(f32::to_bits) == expected_color.map(f32::to_bits)
        ),
        "interior solid element must stay Draw::Solid with converted HDR color"
    );
}

#[test]
fn short_continuous_squircle_rims_keep_uniform_corner_thickness() {
    use crate::{
        geometry::Size,
        gpu::{self, testing::Gpu},
        scene,
    };

    // 1-item menu geometry (190x42 logical, r=15 -> span 21 == height/2) at 2x:
    // dual-SDF outsetting clamps the grown outer box while leaving the card
    // unclamped, bulging the outer rim at 45 degrees by +12.2%.
    const SIZE: (i32, i32) = (400, 110);
    let mut gpu = Gpu::any().expect("a GPU");
    gpu.renderer.simple_corners = false;
    let card = Rectangle::new((5.0, 5.0).into(), (190.0, 42.0).into());
    let radii = Radii::all(15.0);
    let scale = Scale::from(2.0);
    let outer = RoundedRect::new(Id::new(), card, [1.0; 4], radii, 1.0)
        .outlined(1.0, 0.0)
        .element(scale);
    let inner = RoundedRect::new(Id::new(), card, [1.0; 4], radii, 1.0)
        .hollowed([1.0; 4])
        .element(scale);

    let read_alpha = |gpu: &mut Gpu, element: OutputElement| {
        let target = gpu::texture(&mut gpu.renderer, "short-rim", SIZE).expect("tex");
        scene::draw_into(
            &mut gpu.renderer,
            &target,
            vec![element],
            Size::from(SIZE),
            Transform::Normal,
            [0.0; 4],
        )
        .expect("draw");
        let image = crate::gpu::testing::read(
            &mut gpu.renderer,
            &target,
            Rectangle::from_size(Size::from(SIZE)),
        )
        .expect("read");
        move |x: i32, y: i32| {
            f64::from(image.pixels[usize::try_from((y * SIZE.0 + x) * 4 + 3).expect("within")])
                / 255.0
        }
    };

    for (label, element, expected_px) in [("outer", outer, 2.0), ("inner", inner, 2.0)] {
        let alpha = read_alpha(&mut gpu, element);
        // Integrate alpha across straight top edge (x = 200) and along the
        // 45-degree corner diagonal from (10, 10) inward (step sqrt(2) px).
        let straight: f64 = (6..16).map(|y| alpha(200, y)).sum();
        let diag: f64 =
            (0..22).map(|k| alpha(8 + k, 8 + k)).sum::<f64>() * std::f64::consts::SQRT_2;
        assert!(
            (straight - expected_px).abs() <= 0.08,
            "{label}: straight thickness={straight:.3}, expected={expected_px}"
        );
        assert!(
            (diag - straight).abs() <= 0.12,
            "{label}: 45-deg corner thickness={diag:.3} diverges from straight={straight:.3}"
        );
    }
}

#[test]
fn outlined_hairline_pads_diagonal_corner_aa_and_element_in_snaps_edges() {
    use crate::{
        gpu::{self, testing::Gpu},
        scene,
    };

    let mut gpu = Gpu::any().expect("a GPU");
    let card = Rectangle::new((10.0, 10.0).into(), (40.0, 40.0).into());
    let at_1x = RoundedRect::new(Id::new(), card, [0.0, 0.0, 0.0, 1.0], Radii::default(), 1.0)
        .outlined_hairline(1.0, 1.0)
        .element(Scale::from(1.0));
    assert_eq!(
        at_1x.geometry,
        Rectangle::new((8, 8).into(), (44, 44).into())
    );

    let at_2x = RoundedRect::new(Id::new(), card, [0.0, 0.0, 0.0, 1.0], Radii::default(), 1.0)
        .outlined_hairline(1.0, 1.0)
        .element(Scale::from(2.0));
    assert_eq!(
        at_2x.geometry,
        Rectangle::new((17, 17).into(), (86, 86).into())
    );

    // The diagonal AA fringe of a square hairline reaches past 1 px around the
    // outer corner and must not be hard-clipped by the quad bounds.
    let target = gpu::texture(&mut gpu.renderer, "square-hairline-aa", (64, 64)).expect("tex");
    scene::draw_into(
        &mut gpu.renderer,
        &target,
        vec![at_1x],
        (64, 64).into(),
        Transform::Normal,
        [0.0; 4],
    )
    .expect("draw");
    let image = gpu::testing::read(
        &mut gpu.renderer,
        &target,
        Rectangle::from_size((64, 64).into()),
    )
    .expect("read");
    let fringe_alpha = image.pixels[((9 * 64 + 8) * 4 + 3) as usize];
    assert!(
        fringe_alpha > 0,
        "diagonal AA pixel at (8, 9) must stay inside padded outline quad"
    );

    // At 1.5x, (101, 101, 801, 501) snaps edges to (152..1353, 152..903) -> size (1201, 751),
    // whereas to_physical_precise_round produces size (1202, 752).
    let fractional = Rectangle::new((101.0, 101.0).into(), (801.0, 501.0).into());
    let snapped = Rectangle::new((152, 152).into(), (1201, 751).into());
    let rect =
        RoundedRect::new(Id::new(), fractional, [1.0; 4], Radii::all(15.0), 1.0).hollowed([1.0; 4]);
    assert_eq!(rect.element_in(snapped, Scale::from(1.5)).geometry, snapped);
}
