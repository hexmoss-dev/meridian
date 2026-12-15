//! Visible-band canvas node emission for [`CodeEditor`](super::CodeEditor):
//! alternating line shading, current-line highlight, search matches,
//! selection, syntax-colored glyph runs, line-number gutter, scrollbar thumbs,
//! and blinking caret.

use meridian_canvas::{Border, Color, NodeData, Point, Rect, Rectangle};
use meridian_style::alpha;
use meridian_text::{Run, Set, Spot};

use super::{
    CodeEditorNode,
    buffer::{CodeBuffer, CodeMatch, CodePos},
    layout::{GUTTER_PAD_RIGHT, ShapedLine, ViewportMetrics, has_vertical_scrollbar},
};
use crate::{
    draw::Drawing,
    tree::{BAR_ROOM, BAR_SHORTEST, BAR_SLIM, Place},
};

const ALT_LINE_ALPHA: f32 = 0.025;
const CURRENT_LINE_ALPHA: f32 = 0.045;
const GUTTER_FILL_ALPHA: f32 = 0.02;
const GUTTER_DIVIDER_ALPHA: f32 = 0.10;
const GUTTER_DIM_ALPHA: f32 = 0.45;
const MATCH_PASSIVE_ALPHA: f32 = 0.25;
const MATCH_ACTIVE_ALPHA: f32 = 0.22;
const MATCH_ACTIVE_BORDER_ALPHA: f32 = 0.90;
const MATCH_ACTIVE_BORDER_WIDTH: f32 = 1.5;
const SCROLLBAR_ALPHA: f32 = 0.32;
const CARET_WIDTH: f32 = 1.5;

fn solid_rect(rect: Rect, radius: f32, color: Color) -> NodeData {
    bordered_rect(rect, radius, color, None)
}

fn bordered_rect(rect: Rect, radius: f32, color: Color, border: Option<Border>) -> NodeData {
    NodeData::Rectangle(Rectangle {
        rect,
        radii: [radius; 4],
        color,
        bottom: None,
        border,
    })
}

fn clipped_rect(x0: f32, y0: f32, x1: f32, y1: f32, min_x: f32, max_x: f32) -> Option<Rect> {
    let left = x0.max(min_x);
    let right = x1.min(max_x);
    if right <= left || y1 <= y0 {
        return None;
    }
    Some(Rect {
        x: left,
        y: y0,
        width: right - left,
        height: y1 - y0,
    })
}

struct VisibleLines {
    cursor: CodePos,
    selection: Option<(CodePos, CodePos)>,
    tops: Vec<(usize, f32, f32)>,
}

pub(crate) fn paint_code_editor<M>(
    drawing: &mut Drawing<'_>,
    editor: &mut CodeEditorNode<M>,
    typing: bool,
    place: Place,
) -> Vec<NodeData> {
    if place.width <= 0.0 || place.height <= 0.0 {
        return Vec::new();
    }
    let metrics = editor.sync_viewport(place.width, place.height, typing, drawing.typesetter);
    let visible = editor.visible_lines();
    if visible.is_empty() {
        return Vec::new();
    }
    let scroll = editor.scroll_offset();
    let text_color = editor
        .spec
        .color
        .map_or(drawing.foreground, |paint| paint.over(drawing.foreground));
    let prepared = collect_visible_lines(editor, visible, metrics.text_width);
    let mut nodes = Vec::new();
    paint_row_backgrounds(
        &editor.spec,
        &prepared.tops,
        prepared.cursor.line,
        scroll.1,
        metrics,
        drawing.foreground,
        &mut nodes,
    );
    paint_editor_overlays_and_text(
        drawing,
        editor,
        prepared.selection.filter(|_| typing),
        &prepared.tops,
        scroll,
        metrics,
        text_color,
        &mut nodes,
    );
    paint_chrome(
        drawing,
        editor,
        &prepared.tops,
        prepared.cursor.line,
        scroll,
        metrics,
        text_color,
        &mut nodes,
    );
    nodes
}

#[expect(
    clippy::too_many_arguments,
    reason = "draws gutter and scrollbar overlays using shared viewport metrics"
)]
fn paint_chrome<M>(
    drawing: &mut Drawing<'_>,
    editor: &CodeEditorNode<M>,
    tops: &[(usize, f32, f32)],
    cursor_line: usize,
    scroll: (f32, f32),
    metrics: ViewportMetrics,
    text_color: Color,
    nodes: &mut Vec<NodeData>,
) {
    if editor.spec.show_line_numbers && metrics.gutter_width > 0.0 {
        paint_gutter(
            drawing,
            tops,
            cursor_line,
            scroll.1,
            metrics,
            editor.layout.font(),
            drawing.foreground,
            text_color,
            nodes,
        );
    }
    paint_scrollbars(
        scroll,
        metrics,
        editor.spec.word_wrap,
        drawing.foreground,
        nodes,
    );
}

fn collect_visible_lines<M>(
    editor: &mut CodeEditorNode<M>,
    visible: std::ops::Range<usize>,
    text_width: f32,
) -> VisibleLines {
    let state = editor.spec.handle.borrow();
    let cursor = state.buffer.cursor();
    let selection = state.buffer.selection();
    let mut tops = Vec::with_capacity(visible.len());
    for line_idx in visible {
        let line_top =
            editor
                .layout
                .line_top(&state.buffer, line_idx, editor.spec.word_wrap, text_width);
        let shaped_h = editor
            .layout
            .shaped_line(line_idx)
            .map_or(editor.layout.line_height(), |line| line.editable.height());
        tops.push((line_idx, line_top, shaped_h));
    }
    VisibleLines {
        cursor,
        selection,
        tops,
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "draws match highlights, selection, and text while borrowing editor handle once"
)]
fn paint_editor_overlays_and_text<M>(
    drawing: &mut Drawing<'_>,
    editor: &CodeEditorNode<M>,
    selection: Option<(CodePos, CodePos)>,
    line_tops: &[(usize, f32, f32)],
    scroll: (f32, f32),
    metrics: ViewportMetrics,
    text_color: Color,
    nodes: &mut Vec<NodeData>,
) {
    let state = editor.spec.handle.borrow();
    paint_match_highlights(
        &editor.spec.highlights,
        editor.spec.active_match,
        (
            alpha(editor.spec.warning_color, MATCH_PASSIVE_ALPHA),
            alpha(editor.spec.accent_color, MATCH_ACTIVE_ALPHA),
            Border {
                width: MATCH_ACTIVE_BORDER_WIDTH,
                color: alpha(editor.spec.accent_color, MATCH_ACTIVE_BORDER_ALPHA),
            },
        ),
        line_tops,
        &editor.layout,
        &state.buffer,
        scroll,
        metrics,
        nodes,
    );
    if let Some(sel) = selection {
        paint_selection(
            sel,
            drawing.selection,
            line_tops,
            &editor.layout,
            &state.buffer,
            scroll,
            metrics,
            nodes,
        );
    }
    paint_visible_text(
        drawing,
        line_tops,
        &editor.layout,
        scroll,
        metrics,
        text_color,
        nodes,
    );
}

pub(crate) fn paint_code_editor_caret<M>(
    drawing: &mut Drawing<'_>,
    editor: &mut CodeEditorNode<M>,
    place: Place,
) -> Option<NodeData> {
    if place.width <= 0.0 || place.height <= 0.0 || editor.spec.read_only {
        return None;
    }
    let metrics = editor.current_metrics(place.width, place.height, drawing.typesetter);
    let (scroll_x, scroll_y) = editor.scroll_offset();
    let (caret_x, caret_y, caret_h) = {
        let state = editor.spec.handle.borrow();
        editor.layout.caret_geometry(
            &state.buffer,
            editor.spec.word_wrap,
            metrics.text_width,
            editor.spec.highlighter.as_ref(),
            &mut editor.highlights,
            state.preedit.as_ref(),
            drawing.typesetter,
        )
    };
    let screen_x = (metrics.text_x + caret_x - scroll_x).round();
    let screen_y = caret_y - scroll_y;
    if screen_x < metrics.gutter_width
        || screen_x > place.width
        || screen_y + caret_h <= 0.0
        || screen_y >= place.height
    {
        return None;
    }
    let color = editor
        .spec
        .color
        .map_or(drawing.foreground, |paint| paint.over(drawing.foreground));
    Some(solid_rect(
        Rect {
            x: screen_x,
            y: screen_y,
            width: CARET_WIDTH,
            height: caret_h,
        },
        0.0,
        color,
    ))
}

fn paint_row_backgrounds<M>(
    spec: &super::CodeEditorSpec<M>,
    line_tops: &[(usize, f32, f32)],
    cursor_line: usize,
    scroll_y: f32,
    metrics: ViewportMetrics,
    foreground: Color,
    nodes: &mut Vec<NodeData>,
) {
    let row_x = metrics.gutter_width;
    let row_w = (metrics.width - row_x).max(0.0);
    if row_w <= 0.0 {
        return;
    }
    let alt_color = alpha(foreground, ALT_LINE_ALPHA);
    let cur_color = alpha(foreground, CURRENT_LINE_ALPHA);
    for &(line_idx, top, height) in line_tops {
        let y = top - scroll_y;
        if y + height < 0.0 || y > metrics.height {
            continue;
        }
        if spec.shade_alternate_lines && line_idx % 2 == 1 {
            nodes.push(solid_rect(
                Rect {
                    x: row_x,
                    y,
                    width: row_w,
                    height,
                },
                0.0,
                alt_color,
            ));
        }
        if spec.highlight_current_line && line_idx == cursor_line {
            nodes.push(solid_rect(
                Rect {
                    x: row_x,
                    y,
                    width: row_w,
                    height,
                },
                0.0,
                cur_color,
            ));
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "match highlight rendering needs match list, colors, visible geometry, and layout cache"
)]
fn paint_match_highlights(
    matches: &[CodeMatch],
    active: Option<usize>,
    (passive_color, active_color, active_border): (Color, Color, Border),
    line_tops: &[(usize, f32, f32)],
    layout: &super::layout::LineLayoutCache,
    buffer: &CodeBuffer,
    (scroll_x, scroll_y): (f32, f32),
    metrics: ViewportMetrics,
    nodes: &mut Vec<NodeData>,
) {
    if matches.is_empty() || line_tops.is_empty() {
        return;
    }
    let first_vis = line_tops[0].0;
    let last_vis = line_tops[line_tops.len() - 1].0;
    let origin_x = metrics.text_x - scroll_x;
    for (idx, hit) in matches.iter().enumerate() {
        let (start, end) = if hit.start <= hit.end {
            (hit.start, hit.end)
        } else {
            (hit.end, hit.start)
        };
        if end.line < first_vis || start.line > last_vis {
            continue;
        }
        let (color, border) = if active == Some(idx) {
            (active_color, Some(active_border))
        } else {
            (passive_color, None)
        };
        for &(line_idx, line_top, _) in line_tops {
            if line_idx < start.line || line_idx > end.line {
                continue;
            }
            let Some(shaped) = layout.shaped_line(line_idx) else {
                continue;
            };
            let line_len = buffer.line(line_idx).map_or(0, str::len);
            let seg_start = if line_idx == start.line { start.col } else { 0 };
            let seg_end = if line_idx == end.line {
                end.col
            } else {
                line_len
            };
            emit_line_boxes(
                shaped,
                seg_start,
                seg_end,
                (origin_x, line_top - scroll_y),
                (metrics.gutter_width, metrics.width),
                color,
                border,
                nodes,
            );
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "selection rendering needs range, color, visible geometry, and layout cache"
)]
fn paint_selection(
    (sel_start, sel_end): (CodePos, CodePos),
    color: Color,
    line_tops: &[(usize, f32, f32)],
    layout: &super::layout::LineLayoutCache,
    buffer: &CodeBuffer,
    (scroll_x, scroll_y): (f32, f32),
    metrics: ViewportMetrics,
    nodes: &mut Vec<NodeData>,
) {
    let origin_x = metrics.text_x - scroll_x;
    for &(line_idx, line_top, line_h) in line_tops {
        if line_idx < sel_start.line || line_idx > sel_end.line {
            continue;
        }
        let Some(shaped) = layout.shaped_line(line_idx) else {
            continue;
        };
        let line_len = buffer.line(line_idx).map_or(0, str::len);
        let col_start = if line_idx == sel_start.line {
            sel_start.col
        } else {
            0
        };
        let col_end = if line_idx == sel_end.line {
            sel_end.col
        } else {
            line_len
        };
        if col_start == col_end && line_idx < sel_end.line {
            if let Some(rect) = clipped_rect(
                origin_x,
                line_top - scroll_y,
                origin_x + 6.0,
                line_top - scroll_y + line_h,
                metrics.gutter_width,
                metrics.width,
            ) {
                nodes.push(solid_rect(rect, 2.0, color));
            }
        } else {
            emit_line_boxes(
                shaped,
                col_start,
                col_end,
                (origin_x, line_top - scroll_y),
                (metrics.gutter_width, metrics.width),
                color,
                None,
                nodes,
            );
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "emits clipped highlight rectangles with optional outline border"
)]
fn emit_line_boxes(
    shaped: &ShapedLine,
    raw_start: usize,
    raw_end: usize,
    (origin_x, origin_y): (f32, f32),
    (min_x, max_x): (f32, f32),
    color: Color,
    border: Option<Border>,
    nodes: &mut Vec<NodeData>,
) {
    for [x0, y0, x1, y1] in shaped.boxes_for_raw(raw_start, raw_end) {
        if let Some(rect) = clipped_rect(
            origin_x + x0,
            origin_y + y0,
            origin_x + x1,
            origin_y + y1,
            min_x,
            max_x,
        ) {
            nodes.push(bordered_rect(rect, 2.0, color, border));
        }
    }
}

fn paint_visible_text(
    drawing: &mut Drawing<'_>,
    line_tops: &[(usize, f32, f32)],
    layout: &super::layout::LineLayoutCache,
    (scroll_x, scroll_y): (f32, f32),
    metrics: ViewportMetrics,
    text_color: Color,
    nodes: &mut Vec<NodeData>,
) {
    let origin_x = metrics.text_x - scroll_x;
    for &(line_idx, line_top, line_h) in line_tops {
        let y = line_top - scroll_y;
        if y + line_h < 0.0 || y > metrics.height {
            continue;
        }
        let Some(shaped) = layout.shaped_line(line_idx) else {
            continue;
        };
        let Some(set) = shaped.editable.single_set() else {
            continue;
        };
        let origin = Point { x: origin_x, y };
        let needs_horizontal_clip = scroll_x > 0.0 || origin_x + set.width > metrics.width + 24.0;
        let clipped_set;
        let active_set = if needs_horizontal_clip {
            clipped_set = clip_set_horizontally(set, origin_x, metrics.gutter_width, metrics.width);
            &clipped_set
        } else {
            set
        };
        if shaped.color_spans.is_empty() {
            nodes.extend(drawing.glyphs(active_set, origin, text_color));
        } else {
            nodes.extend(drawing.styled_glyphs(
                active_set,
                origin,
                text_color,
                &[],
                &shaped.color_spans,
                1.0,
            ));
        }
        if let Some(range) = shaped.preedit_display.clone() {
            for [x0, _, x1, y1] in shaped.editable.boxes(range) {
                if let Some(rect) = clipped_rect(
                    origin_x + x0,
                    y + y1 - 1.0,
                    origin_x + x1,
                    y + y1,
                    metrics.gutter_width,
                    metrics.width,
                ) {
                    nodes.push(solid_rect(rect, 0.0, text_color));
                }
            }
        }
    }
}

fn clip_set_horizontally(set: &Set, origin_x: f32, min_x: f32, max_x: f32) -> Set {
    let runs: Vec<Run> = set
        .runs
        .iter()
        .filter_map(|run| {
            let glyphs: Vec<_> = run
                .glyphs
                .iter()
                .copied()
                .filter(|glyph| {
                    let gx = origin_x + glyph.x;
                    gx >= min_x && gx <= max_x + 24.0
                })
                .collect();
            (!glyphs.is_empty()).then(|| {
                let mut kept = run.clone();
                kept.glyphs = glyphs;
                kept
            })
        })
        .collect();
    let spots: Vec<Spot> = set
        .spots
        .iter()
        .filter(|spot| origin_x + spot.right >= min_x && origin_x + spot.left <= max_x + 24.0)
        .cloned()
        .collect();
    Set {
        width: set.width,
        height: set.height,
        baseline: set.baseline,
        runs,
        spots,
        inline_boxes: Vec::new(),
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "gutter rendering requires line geometry, active line, font, and theme colors"
)]
fn paint_gutter(
    drawing: &mut Drawing<'_>,
    line_tops: &[(usize, f32, f32)],
    cursor_line: usize,
    scroll_y: f32,
    metrics: ViewportMetrics,
    font: &meridian_text::Font,
    foreground: Color,
    text_color: Color,
    nodes: &mut Vec<NodeData>,
) {
    nodes.push(solid_rect(
        Rect {
            x: 0.0,
            y: 0.0,
            width: metrics.gutter_width,
            height: metrics.height,
        },
        0.0,
        alpha(foreground, GUTTER_FILL_ALPHA),
    ));
    let rule_x = (metrics.gutter_width - 1.0).floor();
    nodes.push(solid_rect(
        Rect {
            x: rule_x,
            y: 0.0,
            width: 1.0,
            height: metrics.height,
        },
        0.0,
        alpha(foreground, GUTTER_DIVIDER_ALPHA),
    ));
    let num_font = font.clone().tabular();
    let dim_color = alpha(text_color, GUTTER_DIM_ALPHA);
    for &(line_idx, top, _) in line_tops {
        let y = top - scroll_y;
        if y + metrics.line_height < 0.0 || y > metrics.height {
            continue;
        }
        let label = (line_idx + 1).to_string();
        let num_set = drawing.typesetter.set(&label, &num_font, None);
        let num_x = (rule_x - GUTTER_PAD_RIGHT - num_set.width).max(2.0).floor();
        let num_y = y + ((metrics.line_height - num_set.height) * 0.5).floor();
        let color = if line_idx == cursor_line {
            text_color
        } else {
            dim_color
        };
        nodes.extend(drawing.glyphs(&num_set, Point { x: num_x, y: num_y }, color));
    }
}

fn paint_scrollbars(
    (scroll_x, scroll_y): (f32, f32),
    metrics: ViewportMetrics,
    word_wrap: bool,
    foreground: Color,
    nodes: &mut Vec<NodeData>,
) {
    let thumb_color = alpha(foreground, SCROLLBAR_ALPHA);
    let radius = BAR_SLIM * 0.5;
    if has_vertical_scrollbar(metrics.total_height, metrics.height) {
        let track = (metrics.height - BAR_ROOM * 2.0).max(1.0);
        let ratio = (metrics.height / metrics.total_height.max(1.0)).clamp(0.0, 1.0);
        let len = (track * ratio).clamp(BAR_SHORTEST.min(track), track);
        let travel = (track - len).max(0.0);
        let pos = BAR_ROOM + travel * (scroll_y / metrics.max_scroll_y).clamp(0.0, 1.0);
        nodes.push(solid_rect(
            Rect {
                x: (metrics.width - BAR_ROOM - BAR_SLIM).max(0.0),
                y: pos,
                width: BAR_SLIM,
                height: len,
            },
            radius,
            thumb_color,
        ));
    }
    if !word_wrap && metrics.max_scroll_x > 0.5 && metrics.text_width > BAR_SHORTEST {
        let track = (metrics.text_width - BAR_ROOM * 2.0).max(1.0);
        let total_w = metrics.text_width + metrics.max_scroll_x;
        let ratio = (metrics.text_width / total_w.max(1.0)).clamp(0.0, 1.0);
        let len = (track * ratio).clamp(BAR_SHORTEST.min(track), track);
        let travel = (track - len).max(0.0);
        let pos = metrics.gutter_width
            + BAR_ROOM
            + travel * (scroll_x / metrics.max_scroll_x).clamp(0.0, 1.0);
        nodes.push(solid_rect(
            Rect {
                x: pos,
                y: (metrics.height - BAR_ROOM - BAR_SLIM).max(0.0),
                width: len,
                height: BAR_SLIM,
            },
            radius,
            thumb_color,
        ));
    }
}
