use std::{cell::RefCell, time::Instant};

use meridian_canvas::{Point as At, Rect, Shadow};

use super::{Painting, Placing, Spot, cast, spread_radius};
use crate::{
    geometry::{Point, Rectangle, Scale, Size, Transform},
    gpu::{self, testing::Gpu},
    icon::Icons,
    scene,
    target::Target,
    text::Glyphs,
};

const SIZE: (i32, i32) = (200, 160);

fn rounded(inset: bool, spread: f32) -> Shadow {
    Shadow {
        rect: Rect {
            x: 40.0,
            y: 40.0,
            width: 120.0,
            height: 80.0,
        },
        radii: [24.0; 4],
        offset: At { x: 0.0, y: 0.0 },
        blur: 16.0,
        spread,
        color: [0.0, 0.0, 0.0, 1.0],
        inset,
    }
}

fn drawn(shadow: &Shadow) -> Vec<u8> {
    let mut gpu = Gpu::any().expect("a GPU");
    let spot = Spot {
        origin: Point::from((0.0, 0.0)),
        scale: Scale::from(1.0),
        alpha: 1.0,
    };
    let whole = Placing {
        offset: (0.0, 0.0),
        scale: (1.0, 1.0),
    };
    let (glyphs, icons, raster) = (Glyphs::default(), Icons::default(), RefCell::default());
    let painting = Painting {
        now: Instant::now(),
        target: &Target::SDR,
        area: None,
        glyphs: &glyphs,
        icons: &icons,
        raster: &raster,
        shape: None,
        stretch: Scale::from(1.0),
        stretch_resolution: 1.0,
        display: false,
        defer_glass_corners: false,
    };
    let element = cast(scene::Id::new(), shadow, whole, spot, painting).expect("a shadow");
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
    image
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .map(|pixel| pixel[3])
        .collect()
}

fn within(
    (x, y): (f64, f64),
    (left, top, width, height): (f64, f64, f64, f64),
    radius: f64,
) -> bool {
    let (right, bottom) = (left + width, top + height);
    if x < left || x > right || y < top || y > bottom {
        return false;
    }
    let near_x = x.clamp(left + radius, right - radius);
    let near_y = y.clamp(top + radius, bottom - radius);
    (x - near_x).hypot(y - near_y) <= radius
}

fn blurred(p: (f64, f64), shape: (f64, f64, f64, f64), radius: f64, deviation: f64) -> f64 {
    const STEP: f64 = 0.1;
    let reach = (5.0 * deviation / STEP).ceil() as i32;
    let mut sum = 0.0;
    for j in -reach..=reach {
        for i in -reach..=reach {
            let (dx, dy) = (f64::from(i) * STEP, f64::from(j) * STEP);
            if within((p.0 + dx, p.1 + dy), shape, radius) {
                sum += (-(dx * dx + dy * dy) / (2.0 * deviation * deviation)).exp();
            }
        }
    }
    sum * STEP * STEP / (2.0 * std::f64::consts::PI * deviation * deviation)
}

fn deviation() -> f64 {
    (8.0_f64 * 8.0 + 1.0 / 12.0).sqrt()
}

#[test]
fn a_rounded_shadow_is_the_gaussian_blur_of_its_shape() {
    let alpha = drawn(&rounded(false, 0.0));
    let shape = (40.0, 40.0, 120.0, 80.0);
    for (x, y) in [
        (30, 30),
        (34, 36),
        (36, 20),
        (20, 36),
        (24, 80),
        (100, 30),
        (165, 125),
        (170, 100),
        (8, 8),
    ] {
        let expected = blurred(
            (f64::from(x) + 0.5, f64::from(y) + 0.5),
            shape,
            24.0,
            deviation(),
        );
        let seen = alpha[(y * SIZE.0 + x) as usize];
        let expected = (expected * 255.0).round() as i32;
        assert!(
            (i32::from(seen) - expected).abs() <= 2,
            "at ({x}, {y}): {seen}, expected {expected}"
        );
    }
    // None under the rectangle.
    assert_eq!(alpha[(80 * SIZE.0 + 100) as usize], 0);
}

#[test]
fn an_inset_shadow_is_what_the_blur_of_its_hole_leaves() {
    let alpha = drawn(&rounded(true, 6.0));
    // Shrunk by 6, the hole's corners are rounded by 18.
    let hole = (46.0, 46.0, 108.0, 68.0);
    for (x, y) in [
        (52, 52),
        (50, 50),
        (48, 80),
        (100, 44),
        (100, 60),
        (150, 110),
        (100, 80),
    ] {
        let expected = 1.0
            - blurred(
                (f64::from(x) + 0.5, f64::from(y) + 0.5),
                hole,
                18.0,
                deviation(),
            );
        let seen = alpha[(y * SIZE.0 + x) as usize];
        let expected = (expected * 255.0).round() as i32;
        assert!(
            (i32::from(seen) - expected).abs() <= 2,
            "at ({x}, {y}): {seen}, expected {expected}"
        );
    }
    assert_eq!(alpha[(30 * SIZE.0 + 100) as usize], 0);
}

#[test]
fn a_spread_keeps_a_square_corner_square_and_rounds_a_round_one_on() {
    assert!((spread_radius(0.0, 8.0)).abs() < f32::EPSILON);
    assert!((spread_radius(24.0, 8.0) - 32.0).abs() < 1e-5);
    assert!((spread_radius(24.0, -6.0) - 18.0).abs() < 1e-5);
    assert!((spread_radius(2.0, -6.0)).abs() < f32::EPSILON);
    // Below the spread, the corner grows by less, smoothly from none.
    let small = spread_radius(2.0, 8.0);
    assert!(small > 2.0 && small < 10.0, "{small}");
}

fn test_image_resources(gpu: &mut Gpu) -> super::Resources {
    use drm_fourcc::DrmFourcc;

    let pixels = vec![0xFF_u8; 100 * 80 * 4];
    let mut resources = super::Resources::default();
    for (handle, fourcc) in [(1, DrmFourcc::Xrgb8888), (2, DrmFourcc::Argb8888)] {
        let texture = gpu
            .renderer
            .import_memory(pixels.as_slice(), fourcc as u32, (100, 80), 100 * 4, false)
            .expect("test texture");
        resources.set_image(
            handle,
            crate::canvas::model::Image {
                texture,
                held: None,
                content: None,
            },
        );
    }
    resources
}

#[test]
fn opaque_image_populates_element_opaque_for_square_and_rounded_corners_only() {
    use meridian_canvas::{Image, ImageId};

    let mut gpu = Gpu::any().expect("a GPU");
    let resources = test_image_resources(&mut gpu);
    let spot = Spot {
        origin: Point::from((0.0, 0.0)),
        scale: Scale::from(1.0),
        alpha: 1.0,
    };
    let placing = Placing {
        offset: (0.0, 0.0),
        scale: (1.0, 1.0),
    };
    let build = |handle, radii, blocks| {
        let spec = Image {
            rect: Rect {
                x: 10.0,
                y: 20.0,
                width: 100.0,
                height: 80.0,
            },
            image: ImageId(handle),
            source: None,
            radii,
            blocks,
            transform: meridian_canvas::Transform::Normal,
            tint: None,
        };
        super::picture(&resources, scene::Id::new(), &spec, placing, spot).expect("image element")
    };

    let square = build(1, [0.0; 4], 0);
    assert_eq!(square.opaque, vec![square.geometry]);

    let rounded = build(1, [12.0; 4], 0);
    assert_ne!(rounded.opaque, Vec::new());
    assert!(
        rounded
            .opaque
            .iter()
            .all(|rect| rounded.geometry.contains_rect(*rect)),
        "rounded opaque rects must stay inside geometry"
    );
    assert!(
        !rounded
            .opaque
            .iter()
            .any(|rect| rect.contains_rect(rounded.geometry)),
        "rounded corners must be excluded from element.opaque"
    );

    assert_eq!(build(1, [0.0; 4], 8).opaque, Vec::new());
    assert_eq!(build(2, [0.0; 4], 0).opaque, Vec::new());
}
