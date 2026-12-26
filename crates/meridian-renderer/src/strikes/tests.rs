use meridian_text::{Blob, FontData};

use super::*;
use crate::gpu::testing::Gpu;

/// Fonts showing U+1F7E5 as a strike of 64 pixels at ppem 64, its left
/// half red and its right half blue, from 52 pixels above the baseline
/// to 12 below: one keeps it in CBDT, the other in sbix.
pub const FONTS: [&str; 2] = ["strike-cbdt.ttf", "strike-sbix.ttf"];

pub fn face(name: &str) -> Face {
    let path = format!("{}/tests/fonts/{name}", env!("CARGO_MANIFEST_DIR"));
    let bytes = std::fs::read(path).expect("the font");
    Face::of(&FontData::new(Blob::from(bytes), 0), &[]).expect("a face")
}

pub fn square(face: &Face) -> u32 {
    face.font()
        .charmap()
        .map('\u{1F7E5}')
        .expect("in the font")
        .to_u32()
}

fn at(ppem: f32) -> Drawing {
    Drawing {
        ppem,
        stretch: 1.0,
        shift: 0.0,
        foreground: [0.0, 0.0, 0.0, 1.0],
    }
}

#[test]
fn a_strike_is_placed_and_scaled_as_its_metrics_say() {
    for name in FONTS {
        let face = face(name);
        let strike = strike(&face, square(&face), at(32.0)).expect(name);
        assert_eq!(
            strike.bounds,
            Rectangle::new((-1, -27).into(), (34, 34).into()),
            "{name}"
        );
        assert_eq!(
            strike.shown,
            Rectangle::new((1, 1).into(), (32, 32).into()),
            "{name}"
        );
        assert_eq!(strike.size, (64, 64), "{name}");
    }
}

#[test]
fn a_picture_is_halved_while_it_stays_as_large_as_it_is_shown() {
    let mut gpu = Gpu::any().expect("a GPU");
    let face = face(FONTS[0]);
    for (ppem, size) in [(16.0, (16, 16)), (20.0, (32, 32)), (40.0, (64, 64))] {
        let strike = strike(&face, square(&face), at(ppem)).expect("a strike");
        let picture = strike.picture(&mut gpu.renderer).expect("a picture");
        assert_eq!(picture.size(), size, "at {ppem}");
    }
}

#[test]
fn a_png_larger_than_a_strike_is_refused_before_it_is_decoded() {
    let mut png = Vec::new();
    let mut encoder = png::Encoder::new(&mut png, 1 << 20, 1 << 20);
    encoder.set_color(png::ColorType::Rgba);
    let mut writer = encoder.write_header().expect("a header");
    writer
        .write_chunk(png::chunk::IDAT, &[0; 16])
        .expect("the start of its pixels");
    drop(writer);
    assert!(decoded(&png).is_none());
}

#[test]
fn oversized_strike_png_and_scaled_bounds_stay_within_color_glyph_limit() {
    let mut png = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png, 2048, 2048);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().expect("header");
        let mut stream = writer.stream_writer().expect("stream");
        let row = vec![0_u8; 2048 * 4];
        for _ in 0..2048 {
            use std::io::Write as _;
            stream.write_all(&row).expect("row");
        }
        stream.finish().expect("finish");
    }
    assert!(
        decoded(&png).is_none(),
        "2048x2048 strike PNG must be refused before decoding"
    );

    let face = face(FONTS[0]);
    let scaled = strike(&face, square(&face), at(8192.0)).expect("clamped strike");
    assert!(
        scaled.bounds.size.w <= LARGEST && scaled.bounds.size.h <= LARGEST,
        "bounds {:?} must fit within LARGEST ({LARGEST}) including padding",
        scaled.bounds.size
    );
    const { assert!(LARGEST <= 1024) };
}

#[test]
fn a_glyph_without_a_strike_has_none() {
    let face = face(FONTS[0]);
    assert!(strike(&face, 0, at(32.0)).is_none());
}

#[test]
fn a_strike_is_drawn_smaller_in_its_colours() {
    let mut gpu = Gpu::any().expect("a GPU");
    for name in FONTS {
        let face = face(name);
        let strike = strike(&face, square(&face), at(16.0)).expect(name);
        let size = strike.bounds.size;
        let target = gpu::texture(&mut gpu.renderer, "test", (size.w, size.h)).expect("a texture");
        draw(
            &mut gpu.renderer,
            &[Job {
                strike: &strike,
                target: &target,
                at: Point::from((0, 0)),
            }],
        )
        .expect("drawn");
        let image =
            crate::gpu::testing::read(&mut gpu.renderer, &target, Rectangle::from_size(size))
                .expect("read back");
        let pixel = |x: i32, y: i32| {
            let at = ((y * size.w + x) * 4) as usize;
            &image.pixels[at..at + 4]
        };
        assert_eq!(pixel(0, 0), [0; 4], "{name}: the padding is clear");
        assert_eq!(pixel(2, 8), [255, 0, 0, 255], "{name}: the left is red");
        assert_eq!(pixel(15, 8), [0, 0, 255, 255], "{name}: the right is blue");
    }
}
