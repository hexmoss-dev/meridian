use std::fmt::Write as _;

use resvg::tiny_skia::Pixmap;

use super::*;
use crate::{
    color_glyphs::{Job, draw},
    gpu,
    raster::Rasterizer,
};

const SIDE: u32 = 48;

fn tree(body: &str) -> usvg::Tree {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16">{body}</svg>"#
    );
    usvg::Tree::from_str(&svg, &usvg::Options::default()).expect("an svg")
}

fn drawn(tree: &usvg::Tree) -> Vec<u8> {
    let painted = painted(tree, (SIDE, SIDE)).expect("painted");
    let mut gpu = crate::gpu::testing::Gpu::any().expect("a GPU");
    let side = SIDE.cast_signed();
    let target = gpu::texture(&mut gpu.renderer, "test", (side, side)).expect("a texture");
    let job = Job {
        painted: &painted,
        target: &target,
        at: (0, 0).into(),
    };
    draw(&mut gpu.renderer, &mut Rasterizer::default(), &[job]).expect("drawn");
    let whole = Rectangle::from_size((side, side).into());
    crate::gpu::testing::read(&mut gpu.renderer, &target, whole)
        .expect("read back")
        .pixels
}

fn rendered(tree: &usvg::Tree) -> Vec<u8> {
    let mut pixmap = Pixmap::new(SIDE, SIDE).expect("a pixmap");
    resvg::render(tree, Transform::from_scale(3.0, 3.0), &mut pixmap.as_mut());
    pixmap.data().to_vec()
}

fn apart(body: &str) -> (f64, f64) {
    let tree = tree(body);
    let (drawn, rendered) = (drawn(&tree), rendered(&tree));
    let differences: Vec<u8> = drawn
        .iter()
        .zip(&rendered)
        .map(|(one, other)| one.abs_diff(*other))
        .collect();
    let mean = differences.iter().map(|&d| f64::from(d)).sum::<f64>() / differences.len() as f64;
    let far = differences.iter().filter(|&&d| d > 6).count() as f64 / differences.len() as f64;
    (mean, far)
}

#[test]
fn what_the_gpu_draws_is_what_resvg_draws() {
    for (what, body) in [
        (
            "a group faded as one",
            r##"<g opacity="0.5"><rect x="1" y="1" width="9" height="9" fill="#e01b24"/><circle cx="10" cy="10" r="5" fill="#3584e4"/></g>"##,
        ),
        (
            "a colour line fading out and reflected",
            r##"<defs><linearGradient id="g" x1="2" y1="0" x2="8" y2="4" gradientUnits="userSpaceOnUse" spreadMethod="reflect"><stop offset="0" stop-color="#ffffff" stop-opacity="1"/><stop offset="1" stop-color="#1a5fb4" stop-opacity="0.1"/></linearGradient></defs><rect width="16" height="16" fill="url(#g)"/>"##,
        ),
        (
            "a colour line round a focal point",
            r##"<defs><radialGradient id="g" cx="8" cy="8" r="7" fx="5" fy="6" gradientUnits="userSpaceOnUse"><stop offset="0.1" stop-color="#f6d32d"/><stop offset="0.9" stop-color="#c01c28"/></radialGradient></defs><circle cx="8" cy="8" r="7" fill="url(#g)"/>"##,
        ),
        (
            "strokes, joined round and dashed",
            r##"<path d="M2 2L14 4L6 14" fill="none" stroke="#2e3436" stroke-width="1.5" stroke-linejoin="round"/><path d="M1 8h14" stroke="#26a269" stroke-width="2" stroke-dasharray="3 1.5" stroke-linecap="round"/>"##,
        ),
        (
            "a ring filled even-odd",
            r##"<path d="M8 1a7 7 0 1 0 0.01 0zM8 4a4 4 0 1 0 0.01 0z" fill="#613583" fill-rule="evenodd"/>"##,
        ),
        (
            "turned and skewed",
            r##"<g transform="rotate(20 8 8) skewX(10)"><rect x="3" y="3" width="10" height="6" rx="2" fill="#986a44"/></g>"##,
        ),
        (
            "clipped to one shape",
            r##"<defs><clipPath id="c"><rect x="3" y="3" width="8" height="8" rx="3"/></clipPath></defs><g clip-path="url(#c)"><rect width="16" height="16" fill="#33d17a"/><circle cx="12" cy="12" r="5" fill="#c64600"/></g>"##,
        ),
        (
            "clipped to two shapes, within another clip",
            r##"<defs><clipPath id="o"><rect width="16" height="9"/></clipPath><clipPath id="c" clip-path="url(#o)"><circle cx="5" cy="8" r="4"/><circle cx="11" cy="8" r="4"/></clipPath></defs><rect width="16" height="16" fill="#1c71d8" clip-path="url(#c)"/>"##,
        ),
    ] {
        let (mean, far) = apart(body);
        assert!(
            mean < 1.0 && far < 0.02,
            "{what}: {mean} apart on average, {far} far"
        );
    }
}

#[test]
fn what_the_painter_cannot_draw_is_left_to_resvg() {
    for body in [
        r#"<defs><mask id="m"><rect width="8" height="16" fill="white"/></mask></defs><rect width="16" height="16" mask="url(#m)"/>"#,
        r#"<defs><filter id="f"><feGaussianBlur stdDeviation="1"/></filter></defs><rect width="16" height="16" filter="url(#f)"/>"#,
        r#"<g style="mix-blend-mode:multiply"><rect width="16" height="16"/></g>"#,
    ] {
        assert!(painted(&tree(body), (SIDE, SIDE)).is_err(), "{body}");
    }
}

#[test]
fn deeply_nested_groups_and_chained_clips_are_left_to_resvg() {
    let mut nested = String::new();
    for _ in 0..128 {
        nested.push_str(r#"<g opacity="0.99">"#);
    }
    nested.push_str(r##"<rect width="16" height="16" fill="#3584e4"/>"##);
    for _ in 0..128 {
        nested.push_str("</g>");
    }
    assert_eq!(painted(&tree(&nested), (SIDE, SIDE)), Err(Unpainted));

    let mut chained = String::from("<defs>");
    for index in 0..70 {
        let clip_attr = if index == 0 {
            String::new()
        } else {
            format!(r#" clip-path="url(#c{})""#, index - 1)
        };
        let _ = write!(
            chained,
            r#"<clipPath id="c{index}"{clip_attr}><rect x="0" y="0" width="8" height="16"/><rect x="8" y="0" width="8" height="16"/></clipPath>"#
        );
    }
    chained.push_str(
        r##"</defs><rect width="16" height="16" fill="#3584e4" clip-path="url(#c69)"/>"##,
    );
    assert_eq!(painted(&tree(&chained), (SIDE, SIDE)), Err(Unpainted));
}

#[test]
fn excessive_clips_are_left_to_resvg() {
    let mut many = String::new();
    for _ in 0..4097 {
        many.push_str(r##"<rect x="0" y="0" width="2" height="2" fill="#3584e4"/>"##);
    }
    assert_eq!(painted(&tree(&many), (SIDE, SIDE)), Err(Unpainted));
}
