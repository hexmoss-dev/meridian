//! Turns the strokes of a symbolic icon into filled outlines with the
//! stroker resvg draws them with, as symbolic coloring fills every shape:
//! filled nonzero, they cover what the strokes did, crossings and retraced
//! lines too.

use std::fmt::Write as _;

use resvg::usvg::{
    self, Node, Paint,
    tiny_skia_path::{Path, PathSegment, PathStroker, Point, Transform},
};

/// `svg` with every stroke an outline; as it is when it strokes nothing.
pub fn outlined(name: &str, svg: &str) -> String {
    if !svg.contains("stroke") {
        return svg.to_owned();
    }
    let tree = usvg::Tree::from_str(svg, &usvg::Options::default())
        .unwrap_or_else(|error| panic!("{name} does not read as SVG: {error}"));
    let mut body = String::new();
    group(tree.root(), &mut body, name);
    let size = tree.size();
    let (w, h) = (size.width(), size.height());
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" \
         viewBox=\"0 0 {w} {h}\">{body}</svg>\n"
    )
}

fn group(group: &usvg::Group, out: &mut String, name: &str) {
    assert!(
        group.clip_path().is_none() && group.mask().is_none() && group.filters().is_empty(),
        "{name}: a clip, mask or filter"
    );
    let opacity = group.opacity().get();
    if opacity < 1.0 {
        let _ = write!(out, "<g opacity=\"{}\">", number(opacity));
    }
    for child in group.children() {
        match child {
            Node::Group(inner) => self::group(inner, out, name),
            Node::Path(path) if path.is_visible() => {
                if path.paint_order() == usvg::PaintOrder::FillAndStroke {
                    fill(path, out, name);
                    stroke(path, out, name);
                } else {
                    stroke(path, out, name);
                    fill(path, out, name);
                }
            }
            Node::Path(_) => {}
            _ => panic!("{name}: an image or text"),
        }
    }
    if opacity < 1.0 {
        out.push_str("</g>");
    }
}

fn fill(path: &usvg::Path, out: &mut String, name: &str) {
    let Some(fill) = path.fill() else { return };
    let rule = match fill.rule() {
        usvg::FillRule::EvenOdd => " fill-rule=\"evenodd\"",
        usvg::FillRule::NonZero => "",
    };
    let data = path
        .data()
        .clone()
        .transform(path.abs_transform())
        .expect("a transform that keeps the shape");
    shape(&data, fill.paint(), fill.opacity().get(), rule, out, name);
}

fn stroke(path: &usvg::Path, out: &mut String, name: &str) {
    let Some(stroke) = path.stroke() else { return };
    let mut style = stroke.to_tiny_skia();
    assert!(style.dash.is_none(), "{name}: a dashed stroke");
    // Fine enough for the largest an icon is drawn, 512 pixels from 16.
    let resolution = PathStroker::compute_resolution_scale(&Transform::from_scale(64.0, 64.0));
    let transform = path.abs_transform();
    let (sx, sy) = (
        transform.sx.hypot(transform.ky),
        transform.kx.hypot(transform.sy),
    );
    assert!((sx - sy).abs() < 1e-4, "{name}: a stroke scaled unevenly");
    style.width *= sx;
    let data = path
        .data()
        .clone()
        .transform(transform)
        .expect("a transform that keeps the shape");
    let outline = data
        .stroke(&style, resolution)
        .unwrap_or_else(|| panic!("{name}: a stroke covering nothing"));
    shape(
        &outline,
        stroke.paint(),
        stroke.opacity().get(),
        "",
        out,
        name,
    );
}

fn shape(data: &Path, paint: &Paint, opacity: f32, rule: &str, out: &mut String, name: &str) {
    let Paint::Color(color) = paint else {
        panic!("{name}: a paint other than a colour")
    };
    let mut d = String::new();
    let p = |point: Point| format!("{} {}", number(point.x), number(point.y));
    for segment in data.segments() {
        let _ = match segment {
            PathSegment::MoveTo(to) => write!(d, "M{}", p(to)),
            PathSegment::LineTo(to) => write!(d, "L{}", p(to)),
            PathSegment::QuadTo(control, to) => write!(d, "Q{} {}", p(control), p(to)),
            PathSegment::CubicTo(first, second, to) => {
                write!(d, "C{} {} {}", p(first), p(second), p(to))
            }
            PathSegment::Close => write!(d, "Z"),
        };
    }
    let alpha = if opacity < 1.0 {
        format!(" fill-opacity=\"{}\"", number(opacity))
    } else {
        String::new()
    };
    let _ = write!(
        out,
        "<path d=\"{d}\" fill=\"#{:02x}{:02x}{:02x}\"{alpha}{rule}/>",
        color.red, color.green, color.blue
    );
}

fn number(value: f32) -> String {
    let text = format!("{value:.3}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" {
        "0".to_owned()
    } else {
        text.to_owned()
    }
}
