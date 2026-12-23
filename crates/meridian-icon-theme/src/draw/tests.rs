use std::collections::HashSet;

use resvg::usvg;

use super::*;

const MAX_CLIPS: usize = 4;
const MAX_STOPS: usize = 32;

pub(crate) fn assert_no_unused_defs(label: &str, doc: &str) {
    let mut ids = HashSet::new();
    let mut rest = doc;
    while let Some((_, after_open)) = rest.split_once("<defs>") {
        let (defs, after_close) = after_open
            .split_once("</defs>")
            .unwrap_or_else(|| panic!("{label}: unclosed <defs>"));
        for part in defs.split(r#" id=""#).skip(1) {
            let (id, _) = part
                .split_once('"')
                .unwrap_or_else(|| panic!("{label}: unclosed id attribute"));
            assert!(ids.insert(id), "{label}: duplicate <defs> id `{id}`");
            let url_ref = format!("url(#{id})");
            let href_ref = format!("href=\"#{id}\"");
            assert!(
                doc.contains(&url_ref) || doc.contains(&href_ref),
                "{label}: unused <defs> id `{id}`"
            );
        }
        rest = after_close;
    }
}

fn check_paint(label: &str, paint: &usvg::Paint) {
    match paint {
        usvg::Paint::Color(_) => {}
        usvg::Paint::LinearGradient(gradient) => {
            assert!(
                gradient.stops().len() <= MAX_STOPS,
                "{label}: linear gradient `{}` exceeds {MAX_STOPS} stops",
                gradient.id()
            );
            let zero_len =
                (gradient.x1() - gradient.x2()).hypot(gradient.y1() - gradient.y2()) < f32::EPSILON;
            if zero_len {
                assert!(
                    !matches!(
                        gradient.spread_method(),
                        usvg::SpreadMethod::Reflect | usvg::SpreadMethod::Repeat
                    ),
                    "{label}: zero-length repeating linear gradient `{}`",
                    gradient.id()
                );
            }
        }
        usvg::Paint::RadialGradient(gradient) => {
            assert!(
                gradient.stops().len() <= MAX_STOPS,
                "{label}: radial gradient `{}` exceeds {MAX_STOPS} stops",
                gradient.id()
            );
        }
        usvg::Paint::Pattern(_) => panic!("{label}: pattern paint forces resvg fallback"),
    }
}

fn check_clip_group(label: &str, group: &usvg::Group) {
    for node in group.children() {
        if let usvg::Node::Group(inner) = node {
            assert!(
                inner.clip_path().is_none(),
                "{label}: nested clip-path inside <clipPath> forces resvg fallback"
            );
            check_clip_group(label, inner);
        }
    }
}

fn check_clip(label: &str, clip: &usvg::ClipPath, depth: usize) {
    assert!(
        depth <= MAX_CLIPS,
        "{label}: chained clipPath depth exceeds {MAX_CLIPS}"
    );
    check_clip_group(label, clip.root());
    if let Some(inner) = clip.clip_path() {
        check_clip(label, inner, depth + 1);
    }
}

fn check_group(label: &str, group: &usvg::Group) {
    assert!(
        group.filters().is_empty(),
        "{label}: SVG filter forces resvg fallback"
    );
    assert!(
        group.mask().is_none(),
        "{label}: SVG mask forces resvg fallback"
    );
    assert!(
        group.blend_mode() == usvg::BlendMode::Normal,
        "{label}: non-normal blend mode forces resvg fallback"
    );
    if let Some(clip) = group.clip_path() {
        check_clip(label, clip, 1);
    }
    for node in group.children() {
        match node {
            usvg::Node::Group(inner) => check_group(label, inner),
            usvg::Node::Path(path) => {
                if let Some(fill) = path.fill() {
                    check_paint(label, fill.paint());
                }
                if let Some(stroke) = path.stroke() {
                    check_paint(label, stroke.paint());
                }
            }
            usvg::Node::Text(text) => check_group(label, text.flattened()),
            usvg::Node::Image(_) => panic!("{label}: embedded image forces resvg fallback"),
        }
    }
}

pub(crate) fn assert_gpu_paintable(label: &str, tree: &usvg::Tree) {
    check_group(label, tree.root());
}

pub(crate) fn ink_bounds(group: &usvg::Group) -> Option<usvg::Rect> {
    let mut found: Option<usvg::Rect> = None;
    for child in group.children() {
        let bounds = match child {
            usvg::Node::Group(inner) => ink_bounds(inner),
            usvg::Node::Path(path) => path.abs_stroke_bounding_box(),
            _ => child.abs_bounding_box(),
        };
        let Some(bounds) = bounds else { continue };
        found = Some(match found {
            Some(rect) => usvg::Rect::from_ltrb(
                rect.left().min(bounds.left()),
                rect.top().min(bounds.top()),
                rect.right().max(bounds.right()),
                rect.bottom().max(bounds.bottom()),
            )
            .expect("union of two valid bounding boxes"),
            None => bounds,
        });
    }
    found
}

#[test]
fn numbers_read_as_the_drawings_wrote_them() {
    assert_eq!(f2(0.125), "0.12");
    assert_eq!(f2(12.345), "12.35");
    assert_eq!(f2(4.0), "4");
    assert_eq!(f2(-0.001), "-0");
    assert_eq!(g(0.783_201_4 * 5.5), "4.30761");
    assert_eq!(g(14.5), "14.5");
    assert_eq!(num(27.5), "27.5");
    assert_eq!(num(-7.0), "-7");
}

#[test]
fn a_rounded_rectangle_starts_at_its_top_right_corner() {
    assert!(rr(4.0, 9.0, 24.0, 13.0, 4.5).starts_with("M23.5 9L24.9 9.05L25.7 9.18"));
    assert_eq!(
        circ(32.0, 38.0, 2.0),
        "M30 38a2 2 0 1 0 4 0a2 2 0 1 0 -4 0Z"
    );
}
