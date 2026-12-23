use super::*;
use crate::gpu::testing::Gpu;

fn rasterized(outline: Outline, size: (i32, i32), rule: Rule) -> Vec<u8> {
    let mut gpu = Gpu::any().expect("a GPU");
    let target = gpu::texture_of(
        &mut gpu.renderer,
        "test",
        DrmFourcc::R8,
        (size.0 + 10, size.1 + 10),
    )
    .expect("a texture");
    let lines = outline.lines();
    let shape = Shape {
        lines: &lines,
        size: Size::from(size),
        rule,
    };
    Rasterizer::default()
        .rasterize(&mut gpu.renderer, &target, &[(shape, Point::from((3, 5)))])
        .expect("rasterized");
    let image = crate::gpu::testing::read(
        &mut gpu.renderer,
        &target,
        Rectangle::new((3, 5).into(), size.into()),
    )
    .expect("read back");
    image
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .map(|pixel| pixel[0])
        .collect()
}

fn rectangle(outline: &mut Outline, x: f32, y: f32, width: f32, height: f32) {
    outline.move_to(x, y);
    outline.line_to(x + width, y);
    outline.line_to(x + width, y + height);
    outline.line_to(x, y + height);
    outline.close();
}

#[test]
fn a_rectangle_covers_its_pixels_and_shares_those_at_its_edges() {
    let mut outline = Outline::default();
    rectangle(&mut outline, 2.0, 3.5, 10.25, 4.0);
    let covered = rasterized(outline, (20, 10), Rule::NonZero);
    let at = |x: usize, y: usize| covered[y * 20 + x];
    assert_eq!(at(5, 5), 255);
    assert_eq!(at(1, 5), 0);
    assert_eq!(at(5, 1), 0);
    // Half of row 3, and a quarter of column 12.
    assert!(at(5, 3).abs_diff(128) <= 1, "{}", at(5, 3));
    assert!(at(12, 5).abs_diff(64) <= 1, "{}", at(12, 5));
    assert_eq!(at(13, 5), 0);
}

#[test]
fn a_shape_larger_than_a_tile_is_rasterized_a_tile_at_a_time() {
    let mut outline = Outline::default();
    let (c, r) = (1150.0, 1100.0);
    let k = 0.552_284_8 * r;
    outline.move_to(c + r, c);
    outline.cubic_to(c + r, c + k, c + k, c + r, c, c + r);
    outline.cubic_to(c - k, c + r, c - r, c + k, c - r, c);
    outline.cubic_to(c - r, c - k, c - k, c - r, c, c - r);
    outline.cubic_to(c + k, c - r, c + r, c - k, c + r, c);
    let covered = rasterized(outline, (2300, 2300), Rule::NonZero);
    let at = |x: usize, y: usize| covered[y * 2300 + x];
    // Either side of where tiles meet, across and down.
    assert_eq!(
        [
            at(1023, 1150),
            at(1024, 1150),
            at(1150, 1023),
            at(1150, 1024)
        ],
        [255; 4]
    );
    assert_eq!([at(2100, 1023), at(2100, 1024)], [255; 2]);
    let area: f64 = covered.iter().map(|&value| f64::from(value) / 255.0).sum();
    let expected = std::f64::consts::PI * 1100.0 * 1100.0;
    assert!(
        (area - expected).abs() < expected * 0.001,
        "{area} against {expected}"
    );
}

#[test]
fn a_circle_covers_as_much_as_its_area() {
    let mut outline = Outline::default();
    // Four cubics, the usual approximation of a circle of radius 30
    // about (40, 40).
    let (c, r, k) = (40.0, 30.0, 0.552_284_8 * 30.0);
    outline.move_to(c + r, c);
    outline.cubic_to(c + r, c + k, c + k, c + r, c, c + r);
    outline.cubic_to(c - k, c + r, c - r, c + k, c - r, c);
    outline.cubic_to(c - r, c - k, c - k, c - r, c, c - r);
    outline.cubic_to(c + k, c - r, c + r, c - k, c + r, c);
    let covered = rasterized(outline, (80, 80), Rule::NonZero);
    let area: f64 = covered.iter().map(|&value| f64::from(value) / 255.0).sum();
    let expected = std::f64::consts::PI * 900.0;
    assert!(
        (area - expected).abs() < expected * 0.002,
        "{area} against {expected}"
    );
}

#[test]
fn overlapping_contours_cover_by_their_rule() {
    let overlapping = || {
        let mut outline = Outline::default();
        rectangle(&mut outline, 0.0, 0.0, 20.0, 20.0);
        rectangle(&mut outline, 10.0, 10.0, 20.0, 20.0);
        outline
    };
    let nonzero = rasterized(overlapping(), (40, 40), Rule::NonZero);
    let even_odd = rasterized(overlapping(), (40, 40), Rule::EvenOdd);
    let at = |covered: &[u8], x: usize, y: usize| covered[y * 40 + x];
    assert_eq!(at(&nonzero, 15, 15), 255);
    assert_eq!(at(&nonzero, 5, 25), 0);
    assert_eq!(at(&even_odd, 15, 15), 0);
    assert_eq!(at(&even_odd, 5, 5), 255);
    assert_eq!(at(&even_odd, 25, 25), 255);
}

#[test]
fn a_shape_with_more_lines_than_a_draw_takes_is_summed_over_several() {
    const TEETH: i32 = 600;
    let mut outline = Outline::default();
    // A comb of 600 thin teeth across one band, each half a pixel wide.
    outline.move_to(0.0, 0.0);
    for tooth in 0..TEETH {
        let x = tooth as f32;
        outline.line_to(x, 8.0);
        outline.line_to(x + 0.5, 8.0);
        outline.line_to(x + 0.5, 0.0);
        outline.line_to(x + 1.0, 0.0);
    }
    outline.line_to(TEETH as f32, 0.0);
    let covered = rasterized(outline, (600, 10), Rule::NonZero);
    let at = |x: usize, y: usize| covered[y * 600 + x];
    for x in [3, 299, 597] {
        assert!(at(x, 4).abs_diff(128) <= 1, "{x}: {}", at(x, 4));
    }
    assert_eq!(at(300, 9), 0);
}

#[test]
fn gaps_in_scratch_do_not_bleed_into_batched_shapes() {
    let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
    let target = crate::gpu::texture_of(
        &mut gpu.renderer,
        "raster target",
        DrmFourcc::R8,
        (128, 128),
    )
    .expect("target");
    let mut raster = Rasterizer::default();
    // Non-power-of-two height mirrors a shelf batch whose texture
    // coordinates can sample an adjacent gap texel on boundary rows.
    let scratch = raster
        .scratch(&mut gpu.renderer, Size::from((80, 63)))
        .expect("scratch");
    let (sw, sh) = scratch.size();
    for poison in [[f32::NAN; 4], [60_000.0, 0.0, 0.0, 0.0]] {
        let mut frame = gpu.renderer.frame(&scratch, (sw, sh)).expect("frame");
        let proj = [[2.0 / sw as f32, 0.0], [0.0, 2.0 / sh as f32], [-1.0, -1.0]];
        frame.solid(proj, &[[0.0, 0.0, sw as f32, sh as f32]], poison, false);
        frame.finish().expect("poisoned scratch");

        let mut upper = Outline::default();
        rectangle(&mut upper, 2.0, 2.0, 12.0, 12.0);
        let upper_lines = upper.lines();
        let mut lower = Outline::default();
        rectangle(&mut lower, 2.0, 2.0, 16.0, 20.0);
        let lower_lines = lower.lines();
        let shapes = [
            (
                Shape {
                    lines: &upper_lines,
                    size: Size::from((16, 16)),
                    rule: Rule::NonZero,
                },
                Point::from((0, 0)),
            ),
            (
                Shape {
                    lines: &lower_lines,
                    size: Size::from((20, 24)),
                    rule: Rule::NonZero,
                },
                Point::from((0, 25)),
            ),
            (
                Shape {
                    lines: &lower_lines,
                    size: Size::from((20, 24)),
                    rule: Rule::NonZero,
                },
                Point::from((25, 25)),
            ),
        ];
        raster
            .rasterize(&mut gpu.renderer, &target, &shapes)
            .expect("rasterized");

        for origin in [(0, 25), (25, 25)] {
            let image = crate::gpu::testing::read(
                &mut gpu.renderer,
                &target,
                Rectangle::new(origin.into(), (20, 24).into()),
            )
            .expect("read back");
            let pixels: Vec<u8> = image
                .pixels
                .as_chunks::<4>()
                .0
                .iter()
                .map(|pixel| pixel[0])
                .collect();
            for x in 0..20usize {
                assert_eq!(
                    pixels[x], 0,
                    "poison={poison:?} origin={origin:?} top padding x={x}"
                );
                assert_eq!(
                    pixels[23 * 20 + x],
                    0,
                    "poison={poison:?} origin={origin:?} bottom padding x={x}"
                );
            }
            for y in 0..24usize {
                assert_eq!(
                    pixels[y * 20],
                    0,
                    "poison={poison:?} origin={origin:?} left padding y={y}"
                );
                assert_eq!(
                    pixels[y * 20 + 19],
                    0,
                    "poison={poison:?} origin={origin:?} right padding y={y}"
                );
            }
        }
    }
}

#[test]
fn extent_rejects_non_finite_y_coordinates() {
    assert_eq!(extent(&[[0.0, f32::INFINITY, 10.0, 10.0]]), None);
    assert_eq!(extent(&[[0.0, -f32::INFINITY, 10.0, 10.0]]), None);
    assert_eq!(extent(&[[0.0, 0.0, 10.0, f32::INFINITY]]), None);
}

#[test]
fn flatten_quad_and_cubic_match_outline_and_respect_tolerance() {
    let mut quad_pts = Vec::new();
    flatten_quad((0.0, 0.0), (10.0, 20.0), (20.0, 0.0), |x, y| {
        quad_pts.push((x, y));
    });
    assert!(quad_pts.len() > 1);
    let last = quad_pts.last().copied().expect("quad endpoint");
    assert!((last.0 - 20.0).abs() < 1e-4 && last.1.abs() < 1e-4);

    let mut outline = Outline::default();
    outline.move_to(0.0, 0.0);
    outline.quad_to(10.0, 20.0, 20.0, 0.0);
    let lines = outline.lines();
    let non_horizontal: Vec<_> = std::iter::once((0.0, 0.0))
        .chain(quad_pts.iter().copied())
        .collect::<Vec<_>>()
        .windows(2)
        .filter(|pair| (pair[0].1 - pair[1].1).abs() > 0.0)
        .map(|pair| [pair[0].0, pair[0].1, pair[1].0, pair[1].1])
        .collect();
    assert_eq!(lines.len(), non_horizontal.len());
    for (line, expected) in lines.iter().zip(&non_horizontal) {
        for idx in 0..4 {
            assert!((line[idx] - expected[idx]).abs() < 1e-5);
        }
    }

    let mut cubic_pts = Vec::new();
    flatten_cubic(
        (0.0, 0.0),
        (0.0, 30.0),
        (30.0, 30.0),
        (30.0, 10.0),
        |x, y| cubic_pts.push((x, y)),
    );
    assert!(cubic_pts.len() > 1);
    let last = cubic_pts.last().copied().expect("cubic endpoint");
    assert!((last.0 - 30.0).abs() < 1e-4 && (last.1 - 10.0).abs() < 1e-4);

    // Collinear curve collapses to a single step.
    let mut straight = Vec::new();
    flatten_quad((0.0, 0.0), (5.0, 5.0), (10.0, 10.0), |x, y| {
        straight.push((x, y));
    });
    assert_eq!(straight.len(), 1);
}
