use meridian_canvas::{Color, Point};
use meridian_style::Style;

use crate::{
    surface::{Bounds, WindowSurface},
    tree::{Node, Place},
    view::{Fill, Paint},
};

#[derive(Clone, Copy)]
pub(in crate::app) struct WindowOpaqueContext {
    pub(in crate::app) shows: bool,
    pub(in crate::app) fading: bool,
    pub(in crate::app) content: Bounds,
    pub(in crate::app) square_window: bool,
    pub(in crate::app) window_corners: u32,
    pub(in crate::app) blurs_behind_window: bool,
}

pub(super) fn sync_window_opaque<M>(
    surface: &WindowSurface,
    root: &Node<M>,
    style: &Style,
    shows: bool,
    fading: bool,
    content: Place,
) {
    let state = surface.state();
    let square_window = state.fullscreen || state.maximized || surface.layout_tiled();
    let bounds = (
        content.x.round() as i32,
        content.y.round() as i32,
        content.width.round() as i32,
        content.height.round() as i32,
    );
    let opaque = window_opaque_region(
        root,
        style,
        WindowOpaqueContext {
            shows,
            fading,
            content: bounds,
            square_window,
            window_corners: surface.window_corners(),
            blurs_behind_window: surface.blurs_behind_window(),
        },
    );
    surface.set_opaque_region(opaque);
}

pub(in crate::app) fn window_opaque_region<M>(
    root: &Node<M>,
    style: &Style,
    ctx: WindowOpaqueContext,
) -> Option<Vec<Bounds>> {
    let (x, y, width, height) = ctx.content;
    if !ctx.shows || ctx.fading || width <= 0 || height <= 0 {
        return None;
    }
    if ctx.blurs_behind_window && has_behind_window_glass(root) {
        return None;
    }
    let content = Place {
        x: x as f32,
        y: y as f32,
        width: width as f32,
        height: height as f32,
    };
    let mut cover = OpaqueCover::default();
    collect_opaque_cover(
        root,
        style,
        style.card.foreground,
        content,
        content,
        [0.0; 4],
        true,
        ctx.blurs_behind_window,
        &mut cover,
    );
    let content_radii = cover.covering_radii(content)?;
    let insets = corner_insets(
        content_radii,
        style,
        (width, height),
        ctx.square_window,
        ctx.window_corners,
    );
    inscribed_opaque_rects((x, y, width, height), insets)
}

#[derive(Default)]
struct OpaqueCover {
    full_radii: Option<[f32; 4]>,
    x_spans: Vec<(f32, f32)>,
    y_spans: Vec<(f32, f32)>,
}

impl OpaqueCover {
    fn record_full(&mut self, radii: [f32; 4]) {
        self.full_radii = Some(match self.full_radii {
            Some(prev) => [
                prev[0].min(radii[0]),
                prev[1].min(radii[1]),
                prev[2].min(radii[2]),
                prev[3].min(radii[3]),
            ],
            None => radii,
        });
    }

    fn covering_radii(&mut self, content: Place) -> Option<[f32; 4]> {
        if spans_cover(&mut self.x_spans, content.x, content.x + content.width)
            || spans_cover(&mut self.y_spans, content.y, content.y + content.height)
        {
            return Some([0.0; 4]);
        }
        self.full_radii
    }
}

fn node_eligible_for_opaque(look: &crate::view::Look, blurs_behind_window: bool) -> bool {
    let glass_ok = match look.glass {
        None => true,
        Some(glass) => !blurs_behind_window && glass.behind_window && glass.opacity >= 1.0,
    };
    look.opacity >= 1.0
        && glass_ok
        && (look.scale - 1.0).abs() <= f32::EPSILON
        && look.turn.abs() <= f32::EPSILON
        && look.offset == Point::default()
}

fn record_node_cover(
    bounds: Place,
    content: Place,
    radii: [f32; 4],
    cover: &mut OpaqueCover,
) -> bool {
    if covers_rect(bounds, content) {
        cover.record_full(radii);
        return radii.iter().all(|&r| r <= 0.0);
    }
    if radii.iter().all(|&r| r <= 0.0) {
        if covers_vertical(bounds, content) {
            cover.x_spans.push((bounds.x, bounds.x + bounds.width));
        }
        if covers_horizontal(bounds, content) {
            cover.y_spans.push((bounds.y, bounds.y + bounds.height));
        }
    }
    false
}

#[expect(
    clippy::too_many_arguments,
    reason = "recursive walk threads inherited foreground, target content, clip, radii, and blur fallback"
)]
fn collect_opaque_cover<M>(
    node: &Node<M>,
    style: &Style,
    inherited_fg: Color,
    content: Place,
    clip: Place,
    clip_radii: [f32; 4],
    is_root: bool,
    blurs_behind_window: bool,
    cover: &mut OpaqueCover,
) {
    let look = &node.look;
    if !node_eligible_for_opaque(look, blurs_behind_window) {
        return;
    }
    let bounds = if is_root && (node.place.width <= 0.0 || node.place.height <= 0.0) {
        let margin = node.layout.margin;
        Place {
            x: content.x + margin.left,
            y: content.y + margin.top,
            width: (content.width - margin.left - margin.right).max(0.0),
            height: (content.height - margin.top - margin.bottom).max(0.0),
        }
    } else {
        intersect_place(node.place, clip)
    };
    if bounds.width <= 0.0 || bounds.height <= 0.0 {
        return;
    }
    let fg = resolve_foreground(look.foreground, inherited_fg, style);
    let node_radii = look.drawn_radii(bounds.width, bounds.height);
    let effective_radii = max_radii(clip_radii, node_radii);
    let solid_glass_fallback = !blurs_behind_window
        && look
            .glass
            .is_some_and(|glass| glass.behind_window && glass.opacity >= 1.0);
    if (fill_is_opaque(look.fill, fg, style) || solid_glass_fallback)
        && record_node_cover(bounds, content, effective_radii, cover)
    {
        return;
    }
    let (child_clip, child_radii) = if look.clip {
        if node_radii.iter().any(|&r| r > 0.0) && !covers_rect(bounds, content) {
            return;
        }
        (bounds, effective_radii)
    } else {
        (clip, clip_radii)
    };
    for child in &node.children {
        if node.shown.shows(child) {
            collect_opaque_cover(
                child,
                style,
                fg,
                content,
                child_clip,
                child_radii,
                false,
                blurs_behind_window,
                cover,
            );
        }
    }
}

fn max_radii(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [
        a[0].max(b[0]),
        a[1].max(b[1]),
        a[2].max(b[2]),
        a[3].max(b[3]),
    ]
}

fn intersect_place(a: Place, b: Place) -> Place {
    let x0 = a.x.max(b.x);
    let y0 = a.y.max(b.y);
    let x1 = (a.x + a.width).min(b.x + b.width);
    let y1 = (a.y + a.height).min(b.y + b.height);
    Place {
        x: x0,
        y: y0,
        width: (x1 - x0).max(0.0),
        height: (y1 - y0).max(0.0),
    }
}

fn covers_horizontal(bounds: Place, content: Place) -> bool {
    bounds.x <= content.x + 0.5 && bounds.x + bounds.width >= content.x + content.width - 0.5
}

fn covers_vertical(bounds: Place, content: Place) -> bool {
    bounds.y <= content.y + 0.5 && bounds.y + bounds.height >= content.y + content.height - 0.5
}

fn covers_rect(bounds: Place, content: Place) -> bool {
    covers_horizontal(bounds, content) && covers_vertical(bounds, content)
}

fn spans_cover(spans: &mut [(f32, f32)], start: f32, end: f32) -> bool {
    if spans.is_empty() || end <= start {
        return false;
    }
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut covered = start;
    for &(lo, hi) in spans.iter() {
        if lo > covered + 0.5 {
            return false;
        }
        if hi > covered {
            covered = hi;
        }
        if covered >= end - 0.5 {
            return true;
        }
    }
    covered >= end - 0.5
}

fn resolve_foreground(foreground: Option<Paint>, inherited: Color, style: &Style) -> Color {
    foreground.map_or(inherited, |paint| paint.in_style(style).over(inherited))
}

fn fill_is_opaque(fill: Option<Fill>, foreground: Color, style: &Style) -> bool {
    match fill {
        Some(Fill::Paint(paint)) => paint.in_style(style).over(foreground)[3] >= 1.0,
        Some(Fill::Gradient { top, bottom }) => top[3] >= 1.0 && bottom[3] >= 1.0,
        None => false,
    }
}

fn has_behind_window_glass<M>(node: &Node<M>) -> bool {
    if node.look.opacity <= 0.0 {
        return false;
    }
    if node
        .look
        .glass
        .is_some_and(|glass| glass.behind_window && glass.opacity > 0.0)
    {
        return true;
    }
    node.children
        .iter()
        .filter(|child| node.shown.shows(child))
        .any(has_behind_window_glass)
}

fn corner_insets(
    content_radii: [f32; 4],
    style: &Style,
    (width, height): (i32, i32),
    square_window: bool,
    window_corners: u32,
) -> [i32; 4] {
    let (w, h) = (width as f32, height as f32);
    let shorter_half = w.min(h) * 0.5;
    let to_span = |radius: f32| {
        if radius <= 0.0 {
            0.0
        } else if style.simple_corners || radius >= shorter_half - 0.01 {
            radius.min(shorter_half)
        } else {
            (radius * meridian_style::CONTINUOUS).min(shorter_half)
        }
    };
    let window_span = if square_window {
        0.0
    } else {
        let base = if window_corners == 0 {
            meridian_style::WINDOW_RADIUS
        } else {
            window_corners as f32
        };
        to_span((base * style.corner_scale).max(0.0))
    };
    content_radii.map(|radius| {
        let span = window_span.max(to_span(radius.max(0.0)));
        if span <= 0.0 {
            0
        } else {
            (span.ceil() as i32).saturating_add(1)
        }
    })
}

fn inscribed_opaque_rects(
    (x, y, width, height): Bounds,
    [tl, tr, br, bl]: [i32; 4],
) -> Option<Vec<Bounds>> {
    if tl == 0 && tr == 0 && br == 0 && bl == 0 {
        return Some(vec![(x, y, width, height)]);
    }
    let top = tl.max(tr);
    let bottom = bl.max(br);
    let left = tl.max(bl);
    let right = tr.max(br);
    let mut rects = Vec::with_capacity(2);
    if let Some(band_h) = height.checked_sub(top.saturating_add(bottom))
        && band_h > 0
    {
        rects.push((x, y.saturating_add(top), width, band_h));
    }
    if let Some(band_w) = width.checked_sub(left.saturating_add(right))
        && band_w > 0
    {
        rects.push((x.saturating_add(left), y, band_w, height));
    }
    (!rects.is_empty()).then_some(rects)
}
