use meridian_text::{Blob, FontData};
use skrifa::MetadataProvider;

use super::*;

const EMOJI: &str = "/usr/share/fonts/google-noto-color-emoji-fonts/Noto-COLRv1.ttf";

fn emoji() -> Face {
    let bytes = std::fs::read(EMOJI).expect("Noto Color Emoji installed");
    Face::of(&FontData::new(Blob::from(bytes), 0), &[]).expect("a face")
}

fn glyph(face: &Face, character: char) -> u32 {
    face.font()
        .charmap()
        .map(character)
        .expect("in the font")
        .to_u32()
}

const AT_64: Drawing = Drawing {
    ppem: 64.0,
    stretch: 1.0,
    shift: 0.0,
    foreground: [0.0, 0.0, 0.0, 1.0],
};

#[test]
fn a_face_is_painted_in_its_pixels() {
    let face = emoji();
    let grinning = glyph(&face, '😀');
    assert!(colored(&face, grinning));
    let painted = paint(&face, grinning, AT_64).expect("painted");
    // Noto draws its faces about an em across, sitting near the
    // baseline.
    let size = painted.bounds.size;
    assert!(
        (60..=84).contains(&size.w) && (60..=84).contains(&size.h),
        "{size:?}"
    );
    assert!(painted.bounds.loc.y < -40 && painted.bounds.loc.y + size.h > 0);
    assert!(!painted.foreground);
    let mut radial = false;
    let mut stack = painted.items.iter().collect::<Vec<_>>();
    while let Some(item) = stack.pop() {
        match item {
            Item::Fill { clips, brush } => {
                radial |= matches!(brush.kind, Kind::Radial { .. });
                for &clip in clips {
                    let extent = painted.clips[clip].extent;
                    assert!(extent.loc.x >= 0 && extent.loc.y >= 0, "{extent:?}");
                }
            }
            Item::Layer { items, .. } => stack.extend(items),
        }
    }
    assert!(radial, "a face shaded round");
}

#[test]
fn every_colour_glyph_of_noto_is_worked_out() {
    let face = emoji();
    let font = face.font();
    let count = font.maxp().expect("maxp").num_glyphs();
    let mut painted = 0;
    let mut composites = 0;
    for glyph in 0..u32::from(count) {
        if !colored(&face, glyph) {
            continue;
        }
        let worked = paint(
            &face,
            glyph,
            Drawing {
                ppem: 16.0,
                ..AT_64
            },
        );
        let worked = worked.unwrap_or_else(|| panic!("glyph {glyph} worked out"));
        painted += 1;
        let mut stack = worked.items.iter().collect::<Vec<_>>();
        while let Some(item) = stack.pop() {
            if let Item::Layer { mode, items, .. } = item {
                composites += usize::from(*mode != CompositeMode::SrcOver);
                stack.extend(items);
            }
        }
    }
    assert!(painted > 3000, "{painted}");
    assert!(composites > 0);
}

fn gpu() -> crate::gpu::testing::Gpu {
    crate::gpu::testing::Gpu::any().expect("a GPU")
}

fn rectangle(x0: f32, y0: f32, x1: f32, y1: f32) -> Clip {
    let mut outline = Outline::default();
    outline.move_to(x0, y0);
    outline.line_to(x1, y0);
    outline.line_to(x1, y1);
    outline.line_to(x0, y1);
    let lines = outline.lines();
    let extent = extent(&lines).expect("lines");
    Clip {
        lines,
        extent,
        rule: Rule::NonZero,
    }
}

fn solid(color: [f32; 4]) -> Brush {
    Brush {
        kind: Kind::Solid,
        stops: vec![(0.0, color)],
        extend: Extend::Pad,
        inverse: Transform::IDENTITY,
    }
}

fn fill(clips: Vec<usize>, brush: Brush) -> Item {
    Item::Fill { clips, brush }
}

fn drawn(clips: Vec<Clip>, items: Vec<Item>) -> Vec<[u8; 4]> {
    let painted = Painted {
        bounds: Rectangle::from_size((16, 16).into()),
        clips,
        items,
        foreground: false,
    };
    let mut gpu = gpu();
    let target = gpu::texture(&mut gpu.renderer, "test", (16, 16)).expect("a texture");
    draw(
        &mut gpu.renderer,
        &mut Rasterizer::default(),
        &[Job {
            painted: &painted,
            target: &target,
            at: Point::from((0, 0)),
        }],
    )
    .expect("drawn");
    let image = crate::gpu::testing::read(
        &mut gpu.renderer,
        &target,
        Rectangle::from_size((16, 16).into()),
    )
    .expect("read back");
    image
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .map(|pixel| [pixel[0], pixel[1], pixel[2], pixel[3]])
        .collect()
}

fn at(pixels: &[[u8; 4]], x: usize, y: usize) -> [u8; 4] {
    pixels[y * 16 + x]
}

fn near(got: [u8; 4], wanted: [f32; 4]) -> bool {
    got.iter()
        .zip(wanted)
        .all(|(got, wanted)| (f32::from(*got) - wanted * 255.0).abs() <= 2.0)
}

#[test]
fn a_fill_paints_what_its_clips_all_cover() {
    let pixels = drawn(
        vec![
            rectangle(2.0, 2.0, 10.0, 10.0),
            rectangle(6.0, 0.0, 16.0, 16.0),
        ],
        vec![fill(vec![0, 1], solid([0.0, 0.0, 1.0, 1.0]))],
    );
    assert_eq!(at(&pixels, 7, 5), [0, 0, 255, 255]);
    assert_eq!(at(&pixels, 3, 5), [0; 4], "outside the second");
    assert_eq!(at(&pixels, 12, 5), [0; 4], "outside the first");
    let half = rectangle(0.0, 0.0, 4.5, 16.0);
    let pixels = drawn(vec![half], vec![fill(vec![0], solid([1.0, 0.0, 0.0, 1.0]))]);
    assert!(
        near(at(&pixels, 4, 8), [0.5, 0.0, 0.0, 0.5]),
        "{:?}",
        at(&pixels, 4, 8)
    );
}

#[test]
fn gradients_run_along_their_colour_lines() {
    let whole = || vec![rectangle(0.0, 0.0, 16.0, 16.0)];
    let line = |kind, extend| Brush {
        kind,
        stops: vec![(0.0, [1.0, 0.0, 0.0, 1.0]), (1.0, [0.0, 0.0, 1.0, 1.0])],
        extend,
        inverse: Transform::IDENTITY,
    };
    let linear = Kind::Linear {
        from: [0.0, 0.0],
        to: [16.0, 0.0],
    };
    let pixels = drawn(whole(), vec![fill(vec![0], line(linear, Extend::Pad))]);
    // Pixel 7's center is at 7.5: 7.5/16 of the way.
    let t = 7.5 / 16.0;
    assert!(
        near(at(&pixels, 7, 3), [1.0 - t, 0.0, t, 1.0]),
        "{:?}",
        at(&pixels, 7, 3)
    );
    let half = Kind::Linear {
        from: [0.0, 0.0],
        to: [8.0, 0.0],
    };
    let pixels = drawn(whole(), vec![fill(vec![0], line(half, Extend::Reflect))]);
    // At 11.5, reflected back to 4.5 of 8.
    let t = 4.5 / 8.0;
    assert!(
        near(at(&pixels, 11, 3), [1.0 - t, 0.0, t, 1.0]),
        "{:?}",
        at(&pixels, 11, 3)
    );
    let radial = Kind::Radial {
        from: [8.0, 8.0],
        from_radius: 0.0,
        to: [8.0, 8.0],
        to_radius: 8.0,
    };
    let pixels = drawn(whole(), vec![fill(vec![0], line(radial, Extend::Pad))]);
    let t = (0.5_f32 * 0.5 + 4.5 * 4.5).sqrt() / 8.0;
    assert!(
        near(at(&pixels, 12, 7), [1.0 - t, 0.0, t, 1.0]),
        "{:?}",
        at(&pixels, 12, 7)
    );
    // Clockwise from the right, up being up: straight down the grid is
    // a quarter turn on.
    let sweep = Kind::Sweep {
        center: [8.0, 8.0],
        start: 0.0,
        end: 360.0,
    };
    let mut brush = line(sweep, Extend::Pad);
    // The glyph's pixels run down where the font's grid runs up.
    brush.inverse = Transform {
        yy: -1.0,
        dy: 16.0,
        ..Transform::IDENTITY
    };
    let pixels = drawn(whole(), vec![fill(vec![0], brush)]);
    let below = at(&pixels, 8, 14);
    let t = (90.0 - (0.5_f32 / 6.5).atan().to_degrees()) / 360.0;
    assert!(near(below, [1.0 - t, 0.0, t, 1.0]), "{below:?} for {t}");
}

#[test]
fn layers_merge_down_as_their_modes_say() {
    let whole = || {
        vec![
            rectangle(0.0, 0.0, 16.0, 16.0),
            rectangle(0.0, 0.0, 8.0, 16.0),
        ]
    };
    let merged = |mode, backdrop: [f32; 4], source: [f32; 4]| {
        let items = vec![Item::Layer {
            mode: CompositeMode::SrcOver,
            clips: Vec::new(),
            items: vec![
                fill(vec![0], solid(backdrop)),
                Item::Layer {
                    mode,
                    clips: vec![1],
                    items: vec![fill(vec![0], solid(source))],
                    opacity: 1.0,
                },
            ],
            opacity: 1.0,
        }];
        drawn(whole(), items)
    };
    let red = [1.0, 0.0, 0.0, 1.0];
    let half_blue = [0.0, 0.0, 0.5, 0.5];
    // In: the source where the backdrop is; past the clip, the backdrop.
    let pixels = merged(CompositeMode::SrcIn, [0.0, 0.0, 0.0, 0.5], red);
    assert!(
        near(at(&pixels, 3, 3), [0.5, 0.0, 0.0, 0.5]),
        "{:?}",
        at(&pixels, 3, 3)
    );
    assert!(near(at(&pixels, 12, 3), [0.0, 0.0, 0.0, 0.5]));
    let pixels = merged(
        CompositeMode::Multiply,
        [0.5, 1.0, 0.25, 1.0],
        [0.5, 0.5, 1.0, 1.0],
    );
    assert!(
        near(at(&pixels, 3, 3), [0.25, 0.5, 0.25, 1.0]),
        "{:?}",
        at(&pixels, 3, 3)
    );
    // Soft light of 0.75 over 0.25: 0.25 + 0.5 (D(0.25) - 0.25), D(0.25)
    // being 0.5.
    let pixels = merged(
        CompositeMode::SoftLight,
        [0.25, 0.25, 0.25, 1.0],
        [0.75, 0.75, 0.75, 1.0],
    );
    assert!(
        near(at(&pixels, 3, 3), [0.375, 0.375, 0.375, 1.0]),
        "{:?}",
        at(&pixels, 3, 3)
    );
    let pixels = merged(CompositeMode::Xor, red, half_blue);
    assert!(
        near(at(&pixels, 3, 3), [0.5, 0.0, 0.0, 0.5]),
        "{:?}",
        at(&pixels, 3, 3)
    );
    let pixels = merged(
        CompositeMode::Screen,
        [0.5, 0.0, 1.0, 1.0],
        [0.5, 0.5, 0.0, 1.0],
    );
    assert!(
        near(at(&pixels, 3, 3), [0.75, 0.5, 1.0, 1.0]),
        "{:?}",
        at(&pixels, 3, 3)
    );
}

#[test]
fn a_face_is_drawn_in_its_colours() {
    let face = emoji();
    let painted = paint(&face, glyph(&face, '😀'), AT_64).expect("painted");
    let size = painted.bounds.size;
    let mut gpu = gpu();
    let target = gpu::texture(&mut gpu.renderer, "test", (size.w, size.h)).expect("a texture");
    draw(
        &mut gpu.renderer,
        &mut Rasterizer::default(),
        &[Job {
            painted: &painted,
            target: &target,
            at: Point::from((0, 0)),
        }],
    )
    .expect("drawn");
    let image = crate::gpu::testing::read(&mut gpu.renderer, &target, Rectangle::from_size(size))
        .expect("read back");
    if let Some(out) = std::env::var_os("MERIDIAN_COLOR_GLYPH_PNG") {
        let file = std::fs::File::create(out).expect("a file");
        let mut encoder = png::Encoder::new(file, image.width, image.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder
            .write_header()
            .and_then(|mut writer| writer.write_image_data(&image.pixels))
            .expect("written");
    }
    let pixel = |x: i32, y: i32| {
        let at = ((y * size.w + x) * 4) as usize;
        &image.pixels[at..at + 4]
    };
    assert_eq!(pixel(0, 0), [0; 4], "a corner is clear");
    // Its forehead is yellow and opaque.
    let forehead = pixel(size.w / 2, size.h / 5);
    assert_eq!(forehead[3], 255, "{forehead:?}");
    assert!(
        forehead[0] > 200 && forehead[1] > 140 && forehead[2] < 100,
        "{forehead:?}"
    );
}

#[test]
fn an_affine_undone_gives_back_its_points() {
    let transform = Transform {
        xx: 2.0,
        yx: 0.5,
        xy: -1.0,
        yy: 3.0,
        dx: 7.0,
        dy: -4.0,
    };
    let inverse = inverted(transform).expect("invertible");
    let (x, y) = transform.transform(3.0, 5.0);
    let (back_x, back_y) = inverse.transform(x, y);
    assert!((back_x - 3.0).abs() < 1e-4 && (back_y - 5.0).abs() < 1e-4);
    assert!(
        inverted(Transform {
            yy: 0.0,
            xy: 0.0,
            ..transform
        })
        .is_none()
    );
}

#[test]
fn oversized_and_deeply_nested_color_glyphs_are_refused() {
    let face = emoji();
    assert!(
        paint(
            &face,
            glyph(&face, '😀'),
            Drawing {
                ppem: 1200.0,
                ..AT_64
            }
        )
        .is_none(),
        "color glyph wider than 1024 px must be refused by paint"
    );

    let mut nested = vec![fill(vec![0], solid([1.0, 0.0, 0.0, 1.0]))];
    for _ in 0..10 {
        nested = vec![Item::Layer {
            mode: CompositeMode::Multiply,
            clips: Vec::new(),
            items: nested,
            opacity: 1.0,
        }];
    }
    let pixels = drawn(vec![rectangle(0.0, 0.0, 16.0, 16.0)], nested);
    assert_eq!(
        at(&pixels, 8, 8),
        [0; 4],
        "glyph exceeding composite depth cap must be skipped without allocating scratch levels"
    );
}
