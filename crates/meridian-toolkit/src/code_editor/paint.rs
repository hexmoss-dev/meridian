//! Visible-band canvas node emission for [`CodeEditor`](super::CodeEditor):
//! alternating line shading, current-line highlight, search matches,
//! selection, syntax-colored glyph runs, line-number gutter, scrollbar thumbs,
//! and blinking caret.

use meridian_canvas::{Border, Color, Glyph, NodeData, Point, Rect, Rectangle, Text};
use meridian_style::alpha;

use super::{
    CodeEditorBars, CodeEditorNode, MatchIndex,
    buffer::{CodeBuffer, CodeMatch, CodePos},
    layout::{GUTTER_PAD_RIGHT, GutterDigits, ScrollbarTrack, ShapedLine, ViewportMetrics},
};
use crate::{
    draw::{Drawing, PaintedRun, PaintedUnderline},
    tree::{BAR_ROOM, BAR_SLIM, BAR_WIDE, Place},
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
    editor: &mut CodeEditorNode<M>,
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
            &mut editor.layout,
            tops,
            cursor_line,
            scroll.1,
            metrics,
            drawing.foreground,
            text_color,
            nodes,
        );
    }
    paint_scrollbars(
        scroll,
        metrics,
        editor.spec.word_wrap,
        editor.bars,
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
    let tops =
        editor
            .layout
            .collect_line_tops(&state.buffer, visible, editor.spec.word_wrap, text_width);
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
        editor.match_index,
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
    index: MatchIndex,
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
    let start_idx = if index.sorted {
        matches
            .partition_point(|hit| hit.start.line.saturating_add(index.max_line_span) < first_vis)
    } else {
        0
    };
    for (rel_idx, hit) in matches[start_idx..].iter().enumerate() {
        let idx = start_idx + rel_idx;
        let (start, end) = if hit.start <= hit.end {
            (hit.start, hit.end)
        } else {
            (hit.end, hit.start)
        };
        if index.sorted && start.line > last_vis {
            break;
        }
        if end.line < first_vis || start.line > last_vis {
            continue;
        }
        let (color, border) = if active == Some(idx) {
            (active_color, Some(active_border))
        } else {
            (passive_color, None)
        };
        let seg_first = start.line.max(first_vis);
        let seg_last = end.line.min(last_vis);
        for &(line_idx, line_top, _) in &line_tops[(seg_first - first_vis)..=(seg_last - first_vis)]
        {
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
    let clip_right = metrics.width + 24.0;
    for &(line_idx, line_top, line_h) in line_tops {
        let y = line_top - scroll_y;
        if y + line_h < 0.0 || y > metrics.height {
            continue;
        }
        let Some(shaped) = layout.shaped_line(line_idx) else {
            continue;
        };
        let origin = Point { x: origin_x, y };
        let clip_x = (scroll_x > 0.0 || origin_x + shaped.editable.width() > clip_right)
            .then_some((metrics.gutter_width, clip_right));
        emit_painted_runs(
            drawing,
            &shaped.painted_runs,
            origin,
            clip_x,
            text_color,
            nodes,
        );
        emit_painted_underlines(
            &shaped.painted_underlines,
            origin,
            clip_x,
            text_color,
            nodes,
        );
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

fn emit_painted_runs(
    drawing: &mut Drawing<'_>,
    runs: &[PaintedRun],
    origin: Point,
    clip_x: Option<(f32, f32)>,
    text_color: Color,
    nodes: &mut Vec<NodeData>,
) {
    for run in runs {
        let glyphs = match clip_x {
            Some((min_x, max_x)) => {
                let filtered: Vec<Glyph> = run
                    .glyphs
                    .iter()
                    .copied()
                    .filter(|glyph| {
                        let gx = origin.x + glyph.offset.x;
                        gx >= min_x && gx <= max_x
                    })
                    .collect();
                if filtered.is_empty() {
                    continue;
                }
                filtered
            }
            None => run.glyphs.clone(),
        };
        let Some(font) = drawing
            .fonts
            .font(drawing.typesetter, &run.font, &run.coords)
        else {
            continue;
        };
        nodes.push(NodeData::Text(Text {
            origin,
            font,
            size: run.size,
            color: run.color.unwrap_or(text_color),
            skew: run.skew,
            embolden: run.embolden,
            glyphs,
        }));
    }
}

fn emit_painted_underlines(
    underlines: &[PaintedUnderline],
    origin: Point,
    clip_x: Option<(f32, f32)>,
    text_color: Color,
    nodes: &mut Vec<NodeData>,
) {
    for line in underlines {
        let color = line.color.unwrap_or(text_color);
        let rect = match clip_x {
            Some((min_x, max_x)) => {
                let Some(clipped) = clipped_rect(
                    origin.x + line.left,
                    origin.y + line.top,
                    origin.x + line.right,
                    origin.y + line.top + line.size,
                    min_x,
                    max_x,
                ) else {
                    continue;
                };
                clipped
            }
            None => Rect {
                x: origin.x + line.left,
                y: origin.y + line.top,
                width: line.right - line.left,
                height: line.size,
            },
        };
        nodes.push(solid_rect(rect, 0.0, color));
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "gutter rendering requires line geometry, active line, layout cache, and theme colors"
)]
fn paint_gutter(
    drawing: &mut Drawing<'_>,
    layout: &mut super::layout::LineLayoutCache,
    line_tops: &[(usize, f32, f32)],
    cursor_line: usize,
    scroll_y: f32,
    metrics: ViewportMetrics,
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
    let dim_color = alpha(text_color, GUTTER_DIM_ALPHA);
    if let Some(digits) = layout.gutter_digits(drawing.typesetter) {
        paint_gutter_fast(
            drawing,
            digits,
            line_tops,
            cursor_line,
            scroll_y,
            rule_x,
            metrics,
            text_color,
            dim_color,
            nodes,
        );
        return;
    }
    let num_font = layout.font().clone().tabular();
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

#[expect(
    clippy::too_many_arguments,
    reason = "batched gutter digit emission needs cached digits, visible line positions, and theme colors"
)]
fn paint_gutter_fast(
    drawing: &mut Drawing<'_>,
    digits: &GutterDigits,
    line_tops: &[(usize, f32, f32)],
    cursor_line: usize,
    scroll_y: f32,
    rule_x: f32,
    metrics: ViewportMetrics,
    text_color: Color,
    dim_color: Color,
    nodes: &mut Vec<NodeData>,
) {
    let Some(font) = drawing
        .fonts
        .font(drawing.typesetter, &digits.font, &digits.coords)
    else {
        return;
    };
    let mut dim_glyphs = Vec::with_capacity(line_tops.len() * 5);
    let mut active_glyphs = Vec::with_capacity(8);
    let y_pad = ((metrics.line_height - digits.height) * 0.5).floor();
    let mut buf = [0_u8; 20];
    for &(line_idx, top, _) in line_tops {
        let y = top - scroll_y;
        if y + metrics.line_height < 0.0 || y > metrics.height {
            continue;
        }
        let slice = format_line_number(line_idx + 1, &mut buf);
        let num_x = (rule_x - GUTTER_PAD_RIGHT - slice.len() as f32 * digits.digit_advance)
            .max(2.0)
            .floor();
        let num_y = y + y_pad;
        let target = if line_idx == cursor_line {
            &mut active_glyphs
        } else {
            &mut dim_glyphs
        };
        for (col, &digit) in slice.iter().enumerate() {
            let d = usize::from(digit);
            target.push(Glyph {
                id: digits.glyph_ids[d],
                offset: Point {
                    x: num_x + col as f32 * digits.digit_advance,
                    y: num_y + digits.glyph_y[d],
                },
            });
        }
    }
    for (color, glyphs) in [(dim_color, dim_glyphs), (text_color, active_glyphs)] {
        if !glyphs.is_empty() {
            nodes.push(NodeData::Text(Text {
                origin: Point::default(),
                font,
                size: digits.size,
                color,
                skew: digits.skew,
                embolden: digits.embolden,
                glyphs,
            }));
        }
    }
}

fn format_line_number(mut value: usize, buf: &mut [u8; 20]) -> &[u8] {
    let mut pos = buf.len();
    loop {
        pos -= 1;
        buf[pos] = (value % 10) as u8;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    &buf[pos..]
}

fn paint_scrollbars(
    (scroll_x, scroll_y): (f32, f32),
    metrics: ViewportMetrics,
    word_wrap: bool,
    bars: CodeEditorBars,
    foreground: Color,
    nodes: &mut Vec<NodeData>,
) {
    let thumb_color = alpha(foreground, SCROLLBAR_ALPHA);
    if let Some(track) = ScrollbarTrack::vertical(metrics, scroll_y) {
        let thick = if bars.v_wide() { BAR_WIDE } else { BAR_SLIM };
        nodes.push(solid_rect(
            Rect {
                x: (metrics.width - BAR_ROOM - thick).max(0.0),
                y: track.thumb_start,
                width: thick,
                height: track.thumb_len,
            },
            thick * 0.5,
            thumb_color,
        ));
    }
    if let Some(track) = ScrollbarTrack::horizontal(metrics, scroll_x, word_wrap) {
        let thick = if bars.h_wide() { BAR_WIDE } else { BAR_SLIM };
        nodes.push(solid_rect(
            Rect {
                x: track.thumb_start,
                y: (metrics.height - BAR_ROOM - thick).max(0.0),
                width: track.thumb_len,
                height: thick,
            },
            thick * 0.5,
            thumb_color,
        ));
    }
}
