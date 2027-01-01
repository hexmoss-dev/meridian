//! Canvas node emission for [`RichText`](super::RichText): inline code chips,
//! custom span backgrounds, search highlights, selection fills, mixed-color
//! glyph runs, underlines, strikethroughs, and baseline-aligned inline boxes.

use meridian_canvas::{Color, NodeData, Point, Rect, Rectangle};
use meridian_style::alpha;
use meridian_text::{Run, Set, Spot};

use super::{
    RichDrawContext, RichSegment, RichTextNode,
    layout::{SpotIndex, merged_spot_boxes},
};
use crate::{draw::Drawing, tree::Place, view::Align};

const CODE_CHIP_ALPHA: f32 = 0.08;
const CODE_CHIP_RADIUS: f32 = 4.0;
const BG_RADIUS: f32 = 2.0;
const MATCH_PASSIVE_ALPHA: f32 = 0.25;
const MATCH_ACTIVE_ALPHA: f32 = 0.42;
const MATCH_ADAPTED_PASSIVE_ALPHA: f32 = 0.22;
const MATCH_ADAPTED_ACTIVE_ALPHA: f32 = 0.42;
const MATCH_ADAPTED_FALLBACK_PASSIVE_ALPHA: f32 = 0.16;
const MATCH_ADAPTED_FALLBACK_ACTIVE_ALPHA: f32 = 0.30;
const HIGHLIGHT_GROUND_CONTRAST: f32 = 3.0;
const OPPOSITE_GROUND_CONTRAST: f32 = 2.5;

fn highlight_fill(
    base: Color,
    default_alpha: f32,
    active: bool,
    foreground: Color,
    ground: Color,
) -> Color {
    const WHITE: Color = [1.0, 1.0, 1.0, 1.0];
    const BLACK: Color = [0.0, 0.0, 0.0, 1.0];
    if !crate::draw::on_colored_surface(foreground, ground)
        && meridian_style::contrast_ratio(base, ground) >= HIGHLIGHT_GROUND_CONTRAST
    {
        return alpha(base, default_alpha);
    }
    let opposite = if meridian_style::contrast_ratio(foreground, BLACK)
        >= meridian_style::contrast_ratio(foreground, WHITE)
    {
        BLACK
    } else {
        WHITE
    };
    if meridian_style::contrast_ratio(opposite, ground) >= OPPOSITE_GROUND_CONTRAST {
        let opacity = if active {
            MATCH_ADAPTED_ACTIVE_ALPHA
        } else {
            MATCH_ADAPTED_PASSIVE_ALPHA
        };
        alpha(opposite, opacity)
    } else {
        let opacity = if active {
            MATCH_ADAPTED_FALLBACK_ACTIVE_ALPHA
        } else {
            MATCH_ADAPTED_FALLBACK_PASSIVE_ALPHA
        };
        alpha(foreground, opacity)
    }
}

fn solid_rect(rect: Rect, radius: f32, color: Color) -> NodeData {
    NodeData::Rectangle(Rectangle {
        rect,
        radii: [radius; 4],
        color,
        bottom: None,
        border: None,
    })
}

pub(crate) fn paint_rich_text<M>(
    drawing: &mut Drawing<'_>,
    rich: &mut RichTextNode<M>,
    typing: bool,
    place: Place,
    aligned: [Align; 2],
) -> Vec<NodeData> {
    if place.width <= 0.0 || place.height <= 0.0 {
        return Vec::new();
    }
    rich.fit(place.width, drawing.typesetter);
    let Some((ox, oy)) = rich.origin(place.width, place.height, aligned) else {
        return Vec::new();
    };
    let Some((set, spot_index)) = rich.shown_spots() else {
        return Vec::new();
    };
    let origin = Point { x: ox, y: oy };
    let base_color = rich
        .spec
        .color
        .map_or(drawing.foreground, |paint| paint.over(drawing.foreground));
    let mut nodes = Vec::new();
    paint_run_backgrounds(
        rich,
        set,
        spot_index,
        origin,
        drawing.foreground,
        &mut nodes,
    );
    paint_search_highlights(
        rich,
        set,
        spot_index,
        origin,
        (
            highlight_fill(
                drawing.signals[1],
                MATCH_PASSIVE_ALPHA,
                false,
                base_color,
                drawing.ground,
            ),
            highlight_fill(
                rich.spec.accent_color,
                MATCH_ACTIVE_ALPHA,
                true,
                base_color,
                drawing.ground,
            ),
        ),
        &mut nodes,
    );
    if typing && rich.spec.selectable {
        paint_selection(rich, origin, drawing.selection, &mut nodes);
    }
    paint_styled_glyphs(drawing, rich, set, origin, base_color, &mut nodes);
    paint_decorations(rich, set, origin, base_color, drawing.link, &mut nodes);
    paint_inline_boxes(
        rich,
        set,
        origin,
        base_color,
        drawing.link,
        drawing.scale,
        &mut nodes,
    );
    nodes
}

fn paint_run_backgrounds<M>(
    rich: &RichTextNode<M>,
    set: &Set,
    spot_index: &SpotIndex,
    origin: Point,
    foreground: Color,
    nodes: &mut Vec<NodeData>,
) {
    let default_chip = alpha(foreground, CODE_CHIP_ALPHA);
    for seg in &rich.doc.segments {
        let RichSegment::Text { style, .. } = rich.spec.runs[seg.run_index].segment() else {
            continue;
        };
        let (fill, radius) = match (style.background, style.code) {
            (Some(bg), true) => (bg, CODE_CHIP_RADIUS),
            (Some(bg), false) => (bg, BG_RADIUS),
            (None, true) => (default_chip, CODE_CHIP_RADIUS),
            (None, false) => continue,
        };
        let pad_x = if style.code { 1.5 } else { 0.0 };
        for [x0, y0, x1, y1] in
            merged_spot_boxes(&set.spots, spot_index, std::slice::from_ref(&seg.shaped))
        {
            let left = (origin.x + x0 - pad_x).max(0.0);
            let right = origin.x + x1 + pad_x;
            if right > left && y1 > y0 {
                nodes.push(solid_rect(
                    Rect {
                        x: left,
                        y: origin.y + y0,
                        width: right - left,
                        height: y1 - y0,
                    },
                    radius,
                    fill,
                ));
            }
        }
    }
}

fn paint_search_highlights<M>(
    rich: &RichTextNode<M>,
    set: &Set,
    spot_index: &SpotIndex,
    origin: Point,
    (passive, active): (Color, Color),
    nodes: &mut Vec<NodeData>,
) {
    if rich.spec.highlights.is_empty() {
        return;
    }
    for (idx, plain_range) in rich.spec.highlights.iter().enumerate() {
        let shaped_ranges = rich.doc.plain_range_to_shaped(plain_range.clone());
        let color = if rich.spec.active_highlight == Some(idx) {
            active
        } else {
            passive
        };
        for [x0, y0, x1, y1] in merged_spot_boxes(&set.spots, spot_index, &shaped_ranges) {
            if x1 > x0 && y1 > y0 {
                nodes.push(solid_rect(
                    Rect {
                        x: origin.x + x0,
                        y: origin.y + y0,
                        width: x1 - x0,
                        height: y1 - y0,
                    },
                    BG_RADIUS,
                    color,
                ));
            }
        }
    }
}

fn paint_selection<M>(
    rich: &RichTextNode<M>,
    origin: Point,
    selection_color: Color,
    nodes: &mut Vec<NodeData>,
) {
    for [x0, y0, x1, y1] in rich.selection_boxes() {
        if x1 > x0 && y1 > y0 {
            nodes.push(solid_rect(
                Rect {
                    x: origin.x + x0,
                    y: origin.y + y0,
                    width: x1 - x0,
                    height: y1 - y0,
                },
                BG_RADIUS,
                selection_color,
            ));
        }
    }
}

fn color_for_byte<M>(
    rich: &RichTextNode<M>,
    byte_start: usize,
    base_color: Color,
    link_color: Color,
) -> Color {
    let Some(seg) = rich.doc.segment_for_shaped(byte_start) else {
        return base_color;
    };
    match rich.spec.runs[seg.run_index].segment() {
        RichSegment::Text { style, .. } => {
            if let Some(explicit) = style.color {
                explicit
            } else if style.link.is_some() {
                link_color
            } else {
                base_color
            }
        }
        RichSegment::InlineBox { link, .. } => {
            if link.is_some() {
                link_color
            } else {
                base_color
            }
        }
    }
}

fn paint_styled_glyphs<M>(
    drawing: &mut Drawing<'_>,
    rich: &RichTextNode<M>,
    set: &Set,
    origin: Point,
    base_color: Color,
    nodes: &mut Vec<NodeData>,
) {
    let uniform_color = rich.spec.runs.iter().all(|run| match run.segment() {
        RichSegment::Text { style, .. } => style.color.is_none() && style.link.is_none(),
        RichSegment::InlineBox { .. } => true,
    });
    if uniform_color {
        nodes.extend(drawing.glyphs(set, origin, base_color));
        return;
    }
    let mut buckets: Vec<(Color, Set)> = Vec::new();
    for run in &set.runs {
        if run.glyphs.is_empty() {
            continue;
        }
        let mut per_bucket: Vec<Vec<meridian_text::Glyph>> = vec![Vec::new(); buckets.len()];
        for glyph in &run.glyphs {
            let color = color_for_byte(rich, glyph.start, base_color, drawing.link);
            let idx = bucket_index(&mut buckets, color, set);
            if per_bucket.len() < buckets.len() {
                per_bucket.resize_with(buckets.len(), Vec::new);
            }
            per_bucket[idx].push(*glyph);
        }
        for (idx, glyphs) in per_bucket.into_iter().enumerate() {
            if !glyphs.is_empty() {
                buckets[idx].1.runs.push(Run {
                    glyphs,
                    ..run.clone()
                });
            }
        }
    }
    for (color, bucket_set) in &buckets {
        nodes.extend(drawing.glyphs(bucket_set, origin, *color));
    }
}

fn bucket_index(buckets: &mut Vec<(Color, Set)>, color: Color, template: &Set) -> usize {
    let key = color.map(f32::to_bits);
    if let Some(idx) = buckets
        .iter()
        .position(|(existing, _)| existing.map(f32::to_bits) == key)
    {
        return idx;
    }
    buckets.push((
        color,
        Set {
            width: template.width,
            height: template.height,
            baseline: template.baseline,
            runs: Vec::new(),
            spots: Vec::new(),
            inline_boxes: Vec::new(),
        },
    ));
    buckets.len() - 1
}

fn paint_decorations<M>(
    rich: &RichTextNode<M>,
    set: &Set,
    origin: Point,
    base_color: Color,
    link_color: Color,
    nodes: &mut Vec<NodeData>,
) {
    let hovered_range = rich
        .hovered_link
        .and_then(|idx| rich.doc.links.get(idx))
        .map(|entry| entry.shaped.clone());
    let mut underlines: Vec<(Color, Vec<&Spot>)> = Vec::new();
    let mut strikes: Vec<(Color, Vec<&Spot>)> = Vec::new();
    for spot in &set.spots {
        if spot.text.is_empty() {
            continue;
        }
        let Some(seg) = rich.doc.segment_for_shaped(spot.text.start) else {
            continue;
        };
        let color = color_for_byte(rich, spot.text.start, base_color, link_color);
        let is_hovered_link = hovered_range
            .as_ref()
            .is_some_and(|range| range.start <= spot.text.start && spot.text.end <= range.end);
        let (has_underline, has_strike) = match rich.spec.runs[seg.run_index].segment() {
            RichSegment::Text { style, .. } => {
                (style.underline || is_hovered_link, style.strikethrough)
            }
            RichSegment::InlineBox { .. } => (is_hovered_link, false),
        };
        if has_underline {
            crate::draw::push_spot_bucket(&mut underlines, color, spot);
        }
        if has_strike {
            crate::draw::push_spot_bucket(&mut strikes, color, spot);
        }
    }
    emit_decoration_lines(
        &underlines,
        origin,
        |spot| (spot.underline, spot.underline_size),
        nodes,
    );
    emit_decoration_lines(
        &strikes,
        origin,
        |spot| (spot.strikethrough, spot.strikethrough_size),
        nodes,
    );
}

fn emit_decoration_lines(
    buckets: &[(Color, Vec<&Spot>)],
    origin: Point,
    metric: impl Fn(&Spot) -> (f32, f32),
    nodes: &mut Vec<NodeData>,
) {
    for (color, spots) in buckets {
        for (left, right, top, thickness) in crate::draw::decoration_lines(spots, &metric) {
            if right > left {
                nodes.push(solid_rect(
                    Rect {
                        x: origin.x + left,
                        y: origin.y + top,
                        width: right - left,
                        height: thickness,
                    },
                    0.0,
                    *color,
                ));
            }
        }
    }
}

fn paint_inline_boxes<M>(
    rich: &RichTextNode<M>,
    set: &Set,
    origin: Point,
    base_color: Color,
    link_color: Color,
    scale: f32,
    nodes: &mut Vec<NodeData>,
) {
    for placed in &set.inline_boxes {
        let Ok(run_idx) = usize::try_from(placed.id) else {
            continue;
        };
        let Some(run) = rich.spec.runs.get(run_idx) else {
            continue;
        };
        let RichSegment::InlineBox { link, paint, .. } = run.segment() else {
            continue;
        };
        let rect = Rect {
            x: origin.x + placed.x,
            y: origin.y + placed.y,
            width: placed.width,
            height: placed.height,
        };
        let foreground = if link.is_some() {
            link_color
        } else {
            base_color
        };
        let mut cx = RichDrawContext {
            nodes,
            foreground,
            scale,
            baseline: rect.y + placed.baseline,
            rect,
        };
        paint(&mut cx, rect);
    }
}
