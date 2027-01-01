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

struct PaintFrame<'a> {
    line_tops: &'a [(usize, f32, f32)],
    scroll: (f32, f32),
    metrics: ViewportMetrics,
    nodes: &'a mut Vec<NodeData>,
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
    let mut frame = PaintFrame {
        line_tops: &prepared.tops,
        scroll,
        metrics,
        nodes: &mut nodes,
    };
    paint_row_backgrounds(
        &editor.spec,
        &mut frame,
        prepared.cursor.line,
        drawing.foreground,
    );
    paint_editor_overlays_and_text(
        drawing,
        editor,
        prepared.selection.filter(|_| typing),
        &mut frame,
        text_color,
    );
    paint_chrome(
        drawing,
        editor,
        &mut frame,
        prepared.cursor.line,
        text_color,
    );
    nodes
}

fn paint_chrome<M>(
    drawing: &mut Drawing<'_>,
    editor: &mut CodeEditorNode<M>,
    frame: &mut PaintFrame<'_>,
    cursor_line: usize,
    text_color: Color,
) {
    if editor.spec.show_line_numbers && frame.metrics.gutter_width > 0.0 {
        paint_gutter(
            drawing,
            &mut editor.layout,
            frame,
            cursor_line,
            (drawing.foreground, text_color),
        );
    }
    let (vbar, hbar) = scrollbar_nodes(
        frame.scroll,
        frame.metrics,
        editor.spec.word_wrap,
        editor.bars,
        drawing.foreground,
    );
    frame.nodes.extend(vbar);
    frame.nodes.extend(hbar);
}

fn paint_editor_overlays_and_text<M>(
    drawing: &mut Drawing<'_>,
    editor: &CodeEditorNode<M>,
    selection: Option<(CodePos, CodePos)>,
    frame: &mut PaintFrame<'_>,
    text_color: Color,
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
        &editor.layout,
        &state.buffer,
        frame,
    );
    if let Some(sel) = selection {
        paint_selection(sel, drawing.selection, &editor.layout, &state.buffer, frame);
    }
    paint_visible_text(drawing, &editor.layout, frame, text_color);
}

fn paint_row_backgrounds<M>(
    spec: &CodeEditorSpec<M>,
    frame: &mut PaintFrame<'_>,
    cursor_line: usize,
    foreground: Color,
) {
    let metrics = frame.metrics;
    let row_x = metrics.gutter_width;
    let row_w = (metrics.width - row_x).max(0.0);
    if row_w <= 0.0 {
        return;
    }
    let alt_color = alpha(foreground, ALT_LINE_ALPHA);
    let cur_color = alpha(foreground, CURRENT_LINE_ALPHA);
    for &(line_idx, top, height) in frame.line_tops {
        let y = top - frame.scroll.1;
        if y + height < 0.0 || y > metrics.height {
            continue;
        }
        if spec.shade_alternate_lines && line_idx % 2 == 1 {
            frame.nodes.push(solid_rect(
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
            frame.nodes.push(solid_rect(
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

fn paint_match_highlights(
    matches: &[CodeMatch],
    index: MatchIndex,
    active: Option<usize>,
    (passive_color, active_color, active_border): (Color, Color, Border),
    layout: &LineLayoutCache,
    buffer: &CodeBuffer,
    frame: &mut PaintFrame<'_>,
) {
    let (scroll_x, scroll_y) = frame.scroll;
    let metrics = frame.metrics;
    let mut by_line = VisibleMatches::default();
    by_line.collect(matches, index, active, frame.line_tops, buffer);
    let origin_x = metrics.text_x - scroll_x;
    for &(line_idx, line_top, _) in frame.line_tops {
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
                frame.nodes,
            );
        }
    }
}

fn paint_selection(
    selection: (CodePos, CodePos),
    color: Color,
    layout: &LineLayoutCache,
    buffer: &CodeBuffer,
    frame: &mut PaintFrame<'_>,
) {
    let (scroll_x, scroll_y) = frame.scroll;
    let metrics = frame.metrics;
    let origin_x = metrics.text_x - scroll_x;
    for &(line_idx, line_top, line_h) in frame.line_tops {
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
                frame.nodes.push(solid_rect(rect, 2.0, color));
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
                frame.nodes,
            );
        }
    }
}

fn paint_visible_text(
    drawing: &mut Drawing<'_>,
    layout: &LineLayoutCache,
    frame: &mut PaintFrame<'_>,
    text_color: Color,
) {
    let (scroll_x, scroll_y) = frame.scroll;
    let metrics = frame.metrics;
    let origin_x = metrics.text_x - scroll_x;
    let clip_right = metrics.width + 24.0;
    for &(line_idx, line_top, line_h) in frame.line_tops {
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
            frame.nodes,
        );
        emit_painted_underlines(
            &shaped.painted_underlines,
            origin,
            clip_x,
            text_color,
            frame.nodes,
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
                    frame.nodes.push(solid_rect(rect, 0.0, text_color));
                }
            }
        }
    }
}

fn paint_gutter(
    drawing: &mut Drawing<'_>,
    layout: &mut LineLayoutCache,
    frame: &mut PaintFrame<'_>,
    cursor_line: usize,
    (foreground, text_color): (Color, Color),
) {
    let scroll_y = frame.scroll.1;
    let metrics = frame.metrics;
    let (gutter_top, gutter_height) = gutter_vertical_span(metrics, scroll_y);
    frame.nodes.push(solid_rect(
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
    frame.nodes.push(solid_rect(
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
            frame,
            cursor_line,
            rule_x,
            (text_color, dim_color),
        );
        return;
    }
    let num_font = layout.font().clone().tabular();
    for &(line_idx, top, _) in frame.line_tops {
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
        frame
            .nodes
            .extend(drawing.glyphs(&num_set, Point { x: num_x, y: num_y }, color));
    }
}

fn paint_gutter_fast(
    drawing: &mut Drawing<'_>,
    digits: &GutterDigits,
    frame: &mut PaintFrame<'_>,
    cursor_line: usize,
    rule_x: f32,
    (text_color, dim_color): (Color, Color),
) {
    let Some(font) = drawing
        .fonts
        .font(drawing.typesetter, &digits.font, &digits.coords)
    else {
        return;
    };
    let scroll_y = frame.scroll.1;
    let metrics = frame.metrics;
    let mut dim_glyphs = Vec::with_capacity(frame.line_tops.len() * 5);
    let mut active_glyphs = Vec::with_capacity(8);
    let gutter_top = gutter_vertical_span(metrics, scroll_y).0;
    let y_pad = ((metrics.line_height - digits.height) * 0.5).floor();
    let mut buf = [0_u8; 20];
    for &(line_idx, top, _) in frame.line_tops {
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
            frame.nodes.push(NodeData::Text(Text {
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
