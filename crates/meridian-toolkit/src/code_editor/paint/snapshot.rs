//! Flat canvas node snapshot painting for code editor unit tests.

use meridian_canvas::{Border, Color, Glyph, NodeData, Point, Rect, Text};
use meridian_style::alpha;

use super::{
    ALT_LINE_ALPHA, CURRENT_LINE_ALPHA, MATCH_ACTIVE_ALPHA, MATCH_ACTIVE_BORDER_ALPHA,
    MATCH_ACTIVE_BORDER_WIDTH, MATCH_PASSIVE_ALPHA, VisibleMatches,
    chrome::{
        GUTTER_DIM_ALPHA, GUTTER_DIVIDER_ALPHA, GUTTER_FILL_ALPHA, format_line_number,
        gutter_vertical_span, scrollbar_nodes,
    },
    clipped_rect, collect_visible_lines, emit_line_boxes, emit_painted_runs,
    emit_painted_underlines, line_selection_slice, solid_rect,
};
use crate::{
    code_editor::{
        CodeEditorNode, CodeEditorSpec, MatchIndex,
        buffer::{CodeBuffer, CodeMatch, CodePos},
        layout::{GUTTER_PAD_RIGHT, GutterDigits, LineLayoutCache, ViewportMetrics},
    },
    draw::Drawing,
    tree::Place,
};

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
    let (vbar, hbar) = scrollbar_nodes(
        scroll,
        metrics,
        editor.spec.word_wrap,
        editor.bars,
        drawing.foreground,
    );
    nodes.extend(vbar);
    nodes.extend(hbar);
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

fn paint_row_backgrounds<M>(
    spec: &CodeEditorSpec<M>,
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
    layout: &LineLayoutCache,
    buffer: &CodeBuffer,
    (scroll_x, scroll_y): (f32, f32),
    metrics: ViewportMetrics,
    nodes: &mut Vec<NodeData>,
) {
    let mut by_line = VisibleMatches::default();
    by_line.collect(matches, index, active, line_tops, buffer);
    let origin_x = metrics.text_x - scroll_x;
    for &(line_idx, line_top, _) in line_tops {
        let segs = by_line.for_line(line_idx);
        if segs.is_empty() {
            continue;
        }
        let Some(shaped) = layout.shaped_line(line_idx) else {
            continue;
        };
        for seg in segs {
            let (color, border) = if seg.active {
                (active_color, Some(active_border))
            } else {
                (passive_color, None)
            };
            emit_line_boxes(
                shaped,
                seg.start_col,
                seg.end_col,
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
    selection: (CodePos, CodePos),
    color: Color,
    line_tops: &[(usize, f32, f32)],
    layout: &LineLayoutCache,
    buffer: &CodeBuffer,
    (scroll_x, scroll_y): (f32, f32),
    metrics: ViewportMetrics,
    nodes: &mut Vec<NodeData>,
) {
    let origin_x = metrics.text_x - scroll_x;
    for &(line_idx, line_top, line_h) in line_tops {
        let Some((col_start, col_end, trailing_newline)) =
            line_selection_slice(Some(selection), line_idx, buffer)
        else {
            continue;
        };
        let Some(shaped) = layout.shaped_line(line_idx) else {
            continue;
        };
        if col_start == col_end && trailing_newline {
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

fn paint_visible_text(
    drawing: &mut Drawing<'_>,
    line_tops: &[(usize, f32, f32)],
    layout: &LineLayoutCache,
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

#[expect(
    clippy::too_many_arguments,
    reason = "gutter rendering requires line geometry, active line, layout cache, and theme colors"
)]
fn paint_gutter(
    drawing: &mut Drawing<'_>,
    layout: &mut LineLayoutCache,
    line_tops: &[(usize, f32, f32)],
    cursor_line: usize,
    scroll_y: f32,
    metrics: ViewportMetrics,
    foreground: Color,
    text_color: Color,
    nodes: &mut Vec<NodeData>,
) {
    let (gutter_top, gutter_height) = gutter_vertical_span(metrics, scroll_y);
    nodes.push(solid_rect(
        Rect {
            x: 0.0,
            y: gutter_top,
            width: metrics.gutter_width,
            height: gutter_height,
        },
        0.0,
        alpha(foreground, GUTTER_FILL_ALPHA),
    ));
    let rule_x = (metrics.gutter_width - 1.0).floor();
    nodes.push(solid_rect(
        Rect {
            x: rule_x,
            y: gutter_top,
            width: 1.0,
            height: gutter_height,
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
        if y + metrics.line_height < gutter_top || y > metrics.height {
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
    let gutter_top = gutter_vertical_span(metrics, scroll_y).0;
    let y_pad = ((metrics.line_height - digits.height) * 0.5).floor();
    let mut buf = [0_u8; 20];
    for &(line_idx, top, _) in line_tops {
        let y = top - scroll_y;
        if y + metrics.line_height < gutter_top || y > metrics.height {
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
