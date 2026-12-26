//! Line-number gutter layer and scrollbar thumb emission for
//! [`super::SentCodeEditor`].

use std::ops::Range;

use meridian_canvas::{Color, Glyph, NodeData, NodeId, Point, Rect, Text};
use meridian_style::alpha;

use super::{
    SentCodeEditor, VisibleLines, clip_group, color_bits, retain_visible_lines, scroll_group,
    solid_rect, sync_keyed_line,
};
use crate::{
    code_editor::{
        CodeEditorBars, CodeEditorNode,
        layout::{GUTTER_PAD_RIGHT, LineLayoutCache, ScrollbarTrack, ViewportMetrics},
    },
    draw::Drawing,
    tree::{BAR_ROOM, BAR_SLIM, BAR_WIDE},
};

pub(super) const GUTTER_FILL_ALPHA: f32 = 0.02;
pub(super) const GUTTER_DIVIDER_ALPHA: f32 = 0.10;
pub(super) const GUTTER_DIM_ALPHA: f32 = 0.45;
const SCROLLBAR_ALPHA: f32 = 0.32;

#[derive(Clone, PartialEq, Eq)]
pub(super) struct GutterLineKey {
    layout_generation: u64,
    top: u32,
    line_height: u32,
    rule_x: u32,
    color: [u32; 4],
    font_sig: GutterFontSig,
}

#[derive(Clone, PartialEq, Eq)]
enum GutterFontSig {
    Digits {
        blob_id: u64,
        face_index: u32,
        coords: Vec<i16>,
        size: u32,
        skew: u32,
        embolden: bool,
        digit_advance: u32,
        height: u32,
        zero_glyph: u32,
    },
    Fallback {
        font_family: Option<String>,
        font_size: u32,
        line_height: u32,
    },
}

fn gutter_font_sig<M>(
    editor: &mut CodeEditorNode<M>,
    metrics: ViewportMetrics,
    typesetter: &mut meridian_text::Typesetter,
) -> GutterFontSig {
    if let Some(digits) = editor.layout.gutter_digits(typesetter) {
        return GutterFontSig::Digits {
            blob_id: digits.font.data.id(),
            face_index: digits.font.index,
            coords: digits.coords.clone(),
            size: digits.size.to_bits(),
            skew: digits.skew.to_bits(),
            embolden: digits.embolden,
            digit_advance: digits.digit_advance.to_bits(),
            height: digits.height.to_bits(),
            zero_glyph: digits.glyph_ids[0],
        };
    }
    GutterFontSig::Fallback {
        font_family: editor.spec.font_family.clone(),
        font_size: editor.spec.font_size.to_bits(),
        line_height: metrics.line_height.to_bits(),
    }
}

pub(super) fn gutter_vertical_span(metrics: ViewportMetrics, scroll_y: f32) -> (f32, f32) {
    let top = (metrics.top_inset - scroll_y).max(0.0);
    let height = (metrics.height - top).max(0.0);
    (top, height)
}

fn send_gutter_chrome(
    drawing: &mut Drawing<'_>,
    sent: &mut SentCodeEditor,
    rule_x: f32,
    (gutter_top, gutter_height): (f32, f32),
    metrics: ViewportMetrics,
    ids: &mut Vec<NodeId>,
) {
    ids.push(drawing.send_slot(
        &mut sent.gutter_fill,
        solid_rect(
            Rect {
                x: 0.0,
                y: gutter_top,
                width: metrics.gutter_width,
                height: gutter_height,
            },
            0.0,
            alpha(drawing.foreground, GUTTER_FILL_ALPHA),
        ),
    ));
    ids.push(drawing.send_slot(
        &mut sent.gutter_rule,
        solid_rect(
            Rect {
                x: rule_x,
                y: gutter_top,
                width: 1.0,
                height: gutter_height,
            },
            0.0,
            alpha(drawing.foreground, GUTTER_DIVIDER_ALPHA),
        ),
    ));
}

pub(super) fn sync_gutter_layer<M>(
    drawing: &mut Drawing<'_>,
    sent: &mut SentCodeEditor,
    editor: &mut CodeEditorNode<M>,
    prepared: &VisibleLines,
    (visible, scroll_y): (Range<usize>, f32),
    (metrics, text_color): (ViewportMetrics, Color),
    ids: &mut Vec<NodeId>,
) {
    if !editor.spec.show_line_numbers || metrics.gutter_width <= 0.0 {
        clear_gutter_slots(drawing, sent);
        return;
    }
    let rule_x = (metrics.gutter_width - 1.0).floor();
    let (gutter_top, gutter_height) = gutter_vertical_span(metrics, scroll_y);
    send_gutter_chrome(
        drawing,
        sent,
        rule_x,
        (gutter_top, gutter_height),
        metrics,
        ids,
    );
    retain_visible_lines(drawing, &mut sent.gutter_lines, &visible);
    let dim_color = alpha(text_color, GUTTER_DIM_ALPHA);
    let font_sig = gutter_font_sig(editor, metrics, drawing.typesetter);
    let layout_generation = editor.layout.generation();
    let mut gutter_children = Vec::with_capacity(prepared.tops.len());
    for &(line_idx, top, _) in &prepared.tops {
        let color = if line_idx == prepared.cursor.line {
            text_color
        } else {
            dim_color
        };
        let key = GutterLineKey {
            layout_generation,
            top: top.to_bits(),
            line_height: metrics.line_height.to_bits(),
            rule_x: rule_x.to_bits(),
            color: color_bits(color),
            font_sig: font_sig.clone(),
        };
        sync_keyed_line(
            drawing,
            &mut sent.gutter_lines,
            line_idx,
            key,
            |drawing| {
                build_gutter_line_nodes(
                    drawing,
                    &mut editor.layout,
                    line_idx,
                    top,
                    rule_x,
                    metrics,
                    color,
                )
            },
            &mut gutter_children,
        );
    }
    let scroll_id = drawing.send_slot(&mut sent.gutter_scroll, scroll_group(0.0, -scroll_y));
    drawing.set_children(scroll_id, &mut sent.gutter_scroll_children, gutter_children);
    let clip_id = drawing.send_slot(
        &mut sent.gutter_clip,
        clip_group(Rect {
            x: 0.0,
            y: gutter_top,
            width: metrics.gutter_width,
            height: gutter_height,
        }),
    );
    drawing.set_children(clip_id, &mut sent.gutter_clip_children, vec![scroll_id]);
    ids.push(clip_id);
}

fn clear_gutter_slots(drawing: &mut Drawing<'_>, sent: &mut SentCodeEditor) {
    let _ = drawing.send_optional(&mut sent.gutter_fill, None);
    let _ = drawing.send_optional(&mut sent.gutter_rule, None);
    let _ = drawing.send_optional(&mut sent.gutter_clip, None);
    let _ = drawing.send_optional(&mut sent.gutter_scroll, None);
    sent.gutter_clip_children.clear();
    sent.gutter_scroll_children.clear();
    for (_, nodes) in sent.gutter_lines.drain().map(|(_, cached)| cached) {
        for (id, _) in nodes {
            drawing.destroy_id(id);
        }
    }
}

fn build_gutter_line_nodes(
    drawing: &mut Drawing<'_>,
    layout: &mut LineLayoutCache,
    line_idx: usize,
    top: f32,
    rule_x: f32,
    metrics: ViewportMetrics,
    color: Color,
) -> Vec<NodeData> {
    if let Some(digits) = layout.gutter_digits(drawing.typesetter) {
        let Some(font) = drawing
            .fonts
            .font(drawing.typesetter, &digits.font, &digits.coords)
        else {
            return Vec::new();
        };
        let mut buf = [0_u8; 20];
        let slice = format_line_number(line_idx + 1, &mut buf);
        let num_x = (rule_x - GUTTER_PAD_RIGHT - slice.len() as f32 * digits.digit_advance)
            .max(2.0)
            .floor();
        let num_y = top + ((metrics.line_height - digits.height) * 0.5).floor();
        let glyphs = slice
            .iter()
            .enumerate()
            .map(|(col, &digit)| {
                let d = usize::from(digit);
                Glyph {
                    id: digits.glyph_ids[d],
                    offset: Point {
                        x: col as f32 * digits.digit_advance,
                        y: digits.glyph_y[d],
                    },
                }
            })
            .collect();
        return vec![NodeData::Text(Text {
            origin: Point { x: num_x, y: num_y },
            font,
            size: digits.size,
            color,
            skew: digits.skew,
            embolden: digits.embolden,
            glyphs,
        })];
    }
    let num_font = layout.font().clone().tabular();
    let label = (line_idx + 1).to_string();
    let num_set = drawing.typesetter.set(&label, &num_font, None);
    let num_x = (rule_x - GUTTER_PAD_RIGHT - num_set.width).max(2.0).floor();
    let num_y = top + ((metrics.line_height - num_set.height) * 0.5).floor();
    drawing.glyphs(&num_set, Point { x: num_x, y: num_y }, color)
}

pub(super) fn sync_scrollbars(
    drawing: &mut Drawing<'_>,
    sent: &mut SentCodeEditor,
    scroll: (f32, f32),
    metrics: ViewportMetrics,
    word_wrap: bool,
    bars: CodeEditorBars,
    ids: &mut Vec<NodeId>,
) {
    let (vbar, hbar) = scrollbar_nodes(scroll, metrics, word_wrap, bars, drawing.foreground);
    ids.extend(drawing.send_optional(&mut sent.vbar, vbar));
    ids.extend(drawing.send_optional(&mut sent.hbar, hbar));
}

pub(super) fn format_line_number(mut value: usize, buf: &mut [u8; 20]) -> &[u8] {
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

pub(super) fn scrollbar_nodes(
    (scroll_x, scroll_y): (f32, f32),
    metrics: ViewportMetrics,
    word_wrap: bool,
    bars: CodeEditorBars,
    foreground: Color,
) -> (Option<NodeData>, Option<NodeData>) {
    let thumb_color = alpha(foreground, SCROLLBAR_ALPHA);
    let vbar = ScrollbarTrack::vertical(metrics, scroll_y).map(|track| {
        let thick = if bars.v_wide() { BAR_WIDE } else { BAR_SLIM };
        solid_rect(
            Rect {
                x: (metrics.width - BAR_ROOM - thick).max(0.0),
                y: track.thumb_start,
                width: thick,
                height: track.thumb_len,
            },
            thick * 0.5,
            thumb_color,
        )
    });
    let hbar = ScrollbarTrack::horizontal(metrics, scroll_x, word_wrap).map(|track| {
        let thick = if bars.h_wide() { BAR_WIDE } else { BAR_SLIM };
        solid_rect(
            Rect {
                x: track.thumb_start,
                y: (metrics.height - metrics.bottom_inset - BAR_ROOM - thick).max(0.0),
                width: track.thumb_len,
                height: thick,
            },
            thick * 0.5,
            thumb_color,
        )
    });
    (vbar, hbar)
}
