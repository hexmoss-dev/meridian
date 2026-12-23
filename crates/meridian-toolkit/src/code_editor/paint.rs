//! Visible-band canvas node emission for [`CodeEditor`](super::CodeEditor):
//! translated text and gutter scroll groups with per-line keyed node caches,
//! alternating line shading, current-line highlight, search matches,
//! selection, syntax-colored glyph runs, line-number gutter, scrollbar thumbs,
//! and blinking caret.

use std::{
    collections::HashMap,
    hash::{Hash, Hasher},
    ops::Range,
};

use meridian_canvas::{
    Border, Clip, Color, Glyph, Group, NodeData, NodeId, Point, Rect, Rectangle, Text,
};
use meridian_style::alpha;

#[cfg(test)]
use super::layout::GutterDigits;
use super::{
    CodeEditorBars, CodeEditorNode, MatchIndex,
    buffer::{CodeBuffer, CodeMatch, CodePos},
    layout::{GUTTER_PAD_RIGHT, ScrollbarTrack, ShapedLine, ViewportMetrics},
};
#[cfg(test)]
use crate::tree::Place;
use crate::{
    draw::{Drawing, PaintedRun, PaintedUnderline, Slot},
    tree::{BAR_ROOM, BAR_SLIM, BAR_WIDE, Node, Shown},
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
const HORIZONTAL_CLIP_BUCKET: f32 = 256.0;

type CachedLineMap<K> = HashMap<usize, (K, Vec<(NodeId, NodeData)>)>;
type LineSelection = (usize, usize, bool);

#[derive(Default)]
pub(crate) struct SentCodeEditor {
    text_clip: Slot,
    text_scroll: Slot,
    text_clip_children: Vec<NodeId>,
    text_scroll_children: Vec<NodeId>,
    text_lines: CachedLineMap<LinePaintKey>,
    gutter_fill: Slot,
    gutter_rule: Slot,
    gutter_clip: Slot,
    gutter_scroll: Slot,
    gutter_clip_children: Vec<NodeId>,
    gutter_scroll_children: Vec<NodeId>,
    gutter_lines: CachedLineMap<GutterLineKey>,
    vbar: Slot,
    hbar: Slot,
}

impl SentCodeEditor {
    pub(crate) fn into_ids(self) -> Vec<NodeId> {
        let mut ids = Vec::new();
        for slot in [
            self.text_clip,
            self.text_scroll,
            self.gutter_fill,
            self.gutter_rule,
            self.gutter_clip,
            self.gutter_scroll,
            self.vbar,
            self.hbar,
        ]
        .into_iter()
        .flatten()
        {
            ids.push(slot.0);
        }
        for (_, nodes) in self.text_lines.into_values() {
            ids.extend(nodes.into_iter().map(|(id, _)| id));
        }
        for (_, nodes) in self.gutter_lines.into_values() {
            ids.extend(nodes.into_iter().map(|(id, _)| id));
        }
        ids
    }
}

#[derive(Clone, PartialEq, Eq)]
struct LinePaintKey {
    handle_id: usize,
    layout_generation: u64,
    line_version: u64,
    highlight_scope: (usize, u64, u64, bool),
    tab_width: usize,
    wrap_width: Option<u32>,
    top: u32,
    height: u32,
    text_x: u32,
    gutter_w: u32,
    row_w: u32,
    is_cursor: bool,
    shade_alt: bool,
    selection: Option<(usize, usize, bool)>,
    selection_color: [u32; 4],
    preedit_hash: u64,
    matches_hash: u64,
    text_color: [u32; 4],
    fg_color: [u32; 4],
    clip_x: Option<(u32, u32)>,
}

#[derive(Clone, PartialEq, Eq)]
struct GutterLineKey {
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

struct LineMatch {
    start_col: usize,
    end_col: usize,
    active: bool,
}

fn color_bits(color: Color) -> [u32; 4] {
    color.map(f32::to_bits)
}

fn clip_group(rect: Rect) -> NodeData {
    NodeData::Group(Group {
        clip: Some(Clip {
            rect,
            radii: [0.0; 4],
            fade: Point::default(),
        }),
        ..Group::default()
    })
}

fn scroll_group(x: f32, y: f32) -> NodeData {
    NodeData::Group(Group {
        translation: Point { x, y },
        ..Group::default()
    })
}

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

/// Emits structured canvas layers for a `CodeEditor` node: clipped scroll
/// groups translated by `(-scroll_x, -scroll_y)` with per-line keyed node
/// caches so smooth scrolling updates only group translations and scrollbar
/// thumbs while visible lines remain unchanged.
pub(crate) fn send_code_editor<M>(
    drawing: &mut Drawing<'_>,
    node: &mut Node<M>,
    ids: &mut Vec<NodeId>,
) {
    for (id, _) in std::mem::take(&mut node.sent.content) {
        drawing.destroy_id(id);
    }
    let place = node.place;
    let typing = node.touched.typing;
    let Shown::CodeEditor(editor) = &mut node.shown else {
        return;
    };
    if place.width <= 0.0 || place.height <= 0.0 {
        clear_sent_code_editor(drawing, &mut node.sent);
        return;
    }
    let metrics = editor.sync_viewport(place.width, place.height, typing, drawing.typesetter);
    let visible = editor.visible_lines();
    if visible.is_empty() {
        clear_sent_code_editor(drawing, &mut node.sent);
        return;
    }
    let scroll = editor.scroll_offset();
    let text_color = editor
        .spec
        .color
        .map_or(drawing.foreground, |paint| paint.over(drawing.foreground));
    let prepared = collect_visible_lines(editor, visible.clone(), metrics.text_width);
    let caret_node = (typing && !editor.spec.read_only)
        .then(|| doc_caret_node(editor, metrics, text_color, drawing.typesetter));
    let caret_rev = editor.caret_revision();
    let caret_id = drawing.update_caret(&mut node.sent, caret_node, caret_rev);

    let sent = node.sent.code_editor.get_or_insert_with(Default::default);
    sync_text_layer(
        drawing,
        sent,
        editor,
        &prepared,
        (visible.clone(), typing, scroll),
        (metrics, text_color, caret_id),
        ids,
    );
    sync_gutter_layer(
        drawing,
        sent,
        editor,
        &prepared,
        (visible, scroll.1),
        (metrics, text_color),
        ids,
    );
    sync_scrollbars(
        drawing,
        sent,
        scroll,
        metrics,
        editor.spec.word_wrap,
        editor.bars,
        ids,
    );
}

fn clear_sent_code_editor(drawing: &mut Drawing<'_>, sent: &mut crate::tree::Sent) {
    if let Some(editor) = sent.code_editor.take() {
        for id in editor.into_ids() {
            drawing.destroy_id(id);
        }
    }
    let _ = drawing.update_caret(sent, None, 0);
}

fn doc_caret_node<M>(
    editor: &mut CodeEditorNode<M>,
    metrics: ViewportMetrics,
    color: Color,
    typesetter: &mut meridian_text::Typesetter,
) -> NodeData {
    let (caret_x, caret_y, caret_h) = {
        let state = editor.spec.handle.borrow();
        editor.layout.caret_geometry(
            &state.buffer,
            editor.spec.word_wrap,
            metrics.text_width,
            editor.spec.highlighter.as_ref(),
            &mut editor.highlights,
            state.preedit.as_ref(),
            typesetter,
        )
    };
    solid_rect(
        Rect {
            x: (metrics.text_x + caret_x).round(),
            y: caret_y,
            width: CARET_WIDTH,
            height: caret_h,
        },
        0.0,
        color,
    )
}

fn sync_cached_nodes(
    drawing: &mut Drawing<'_>,
    slots: &mut Vec<(NodeId, NodeData)>,
    next: Vec<NodeData>,
) {
    let mut old = std::mem::take(slots).into_iter();
    for data in next {
        let mut slot = old.next();
        drawing.send_slot(&mut slot, data);
        slots.extend(slot);
    }
    for (id, _) in old {
        drawing.destroy_id(id);
    }
}

fn retain_visible_lines<T>(
    drawing: &mut Drawing<'_>,
    lines: &mut CachedLineMap<T>,
    visible: &Range<usize>,
) {
    lines.retain(|&line_idx, (_, nodes)| {
        let keep = visible.contains(&line_idx);
        if !keep {
            for (id, _) in nodes.iter() {
                drawing.destroy_id(*id);
            }
        }
        keep
    });
}

fn sync_keyed_line<K: PartialEq>(
    drawing: &mut Drawing<'_>,
    lines: &mut CachedLineMap<K>,
    line_idx: usize,
    key: K,
    build: impl FnOnce(&mut Drawing<'_>) -> Vec<NodeData>,
    out_children: &mut Vec<NodeId>,
) {
    let (_, nodes) = match lines.entry(line_idx) {
        std::collections::hash_map::Entry::Occupied(occ)
            if !drawing.afresh && occ.get().0 == key =>
        {
            occ.into_mut()
        }
        std::collections::hash_map::Entry::Occupied(occ) => {
            let entry = occ.into_mut();
            let next = build(drawing);
            sync_cached_nodes(drawing, &mut entry.1, next);
            entry.0 = key;
            entry
        }
        std::collections::hash_map::Entry::Vacant(vac) => {
            let next = build(drawing);
            let mut slots = Vec::with_capacity(next.len());
            sync_cached_nodes(drawing, &mut slots, next);
            vac.insert((key, slots))
        }
    };
    out_children.extend(nodes.iter().map(|(id, _)| *id));
}

fn sync_text_layer<M>(
    drawing: &mut Drawing<'_>,
    sent: &mut SentCodeEditor,
    editor: &CodeEditorNode<M>,
    prepared: &VisibleLines,
    (visible, typing, scroll): (Range<usize>, bool, (f32, f32)),
    (metrics, text_color, caret_id): (ViewportMetrics, Color, Option<NodeId>),
    ids: &mut Vec<NodeId>,
) {
    retain_visible_lines(drawing, &mut sent.text_lines, &visible);
    let state = editor.spec.handle.borrow();
    let matches_by_line = collect_visible_matches(
        &editor.spec.highlights,
        editor.match_index,
        editor.spec.active_match,
        &prepared.tops,
        &state.buffer,
    );
    let selection = prepared.selection.filter(|_| typing);
    let row_w = (metrics.width - metrics.gutter_width).max(0.0) + metrics.max_scroll_x;
    let mut scroll_children = Vec::with_capacity(prepared.tops.len() * 2 + 1);
    for &(line_idx, top, line_h) in &prepared.tops {
        let Some(shaped) = editor.layout.shaped_line(line_idx) else {
            continue;
        };
        let line_sel = line_selection_slice(selection, line_idx, &state.buffer);
        let line_matches = matches_by_line
            .get(&line_idx)
            .map_or(&[][..], Vec::as_slice);
        let clip_x = long_line_doc_clip(editor.spec.word_wrap, shaped, scroll.0, metrics);
        let key = build_line_paint_key(
            editor,
            &state.buffer,
            shaped,
            (line_idx, top, line_h),
            (prepared.cursor.line, line_sel, line_matches),
            (metrics, row_w, clip_x),
            (text_color, drawing.foreground, drawing.selection),
        );
        sync_keyed_line(
            drawing,
            &mut sent.text_lines,
            line_idx,
            key,
            |drawing| {
                build_doc_line_nodes(
                    drawing,
                    editor,
                    shaped,
                    (line_idx, top, line_h),
                    (prepared.cursor.line, line_sel, line_matches),
                    (metrics, row_w, clip_x),
                    text_color,
                )
            },
            &mut scroll_children,
        );
    }
    scroll_children.extend(caret_id);
    send_text_viewport(drawing, sent, scroll, metrics, scroll_children, ids);
}

fn send_text_viewport(
    drawing: &mut Drawing<'_>,
    sent: &mut SentCodeEditor,
    scroll: (f32, f32),
    metrics: ViewportMetrics,
    scroll_children: Vec<NodeId>,
    ids: &mut Vec<NodeId>,
) {
    let text_scroll_id =
        drawing.send_slot(&mut sent.text_scroll, scroll_group(-scroll.0, -scroll.1));
    drawing.set_children(
        text_scroll_id,
        &mut sent.text_scroll_children,
        scroll_children,
    );
    let clip_rect = Rect {
        x: metrics.gutter_width,
        y: 0.0,
        width: (metrics.width - metrics.gutter_width).max(0.0),
        height: metrics.height,
    };
    let text_clip_id = drawing.send_slot(&mut sent.text_clip, clip_group(clip_rect));
    drawing.set_children(
        text_clip_id,
        &mut sent.text_clip_children,
        vec![text_scroll_id],
    );
    ids.push(text_clip_id);
}

fn line_selection_slice(
    selection: Option<(CodePos, CodePos)>,
    line_idx: usize,
    buffer: &CodeBuffer,
) -> Option<(usize, usize, bool)> {
    let (sel_start, sel_end) = selection?;
    if line_idx < sel_start.line || line_idx > sel_end.line {
        return None;
    }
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
    Some((col_start, col_end, line_idx < sel_end.line))
}

fn long_line_doc_clip(
    word_wrap: bool,
    shaped: &ShapedLine,
    scroll_x: f32,
    metrics: ViewportMetrics,
) -> Option<(f32, f32)> {
    if word_wrap || shaped.editable.width() <= metrics.width * 4.0 {
        return None;
    }
    let min_x = ((scroll_x + metrics.gutter_width - HORIZONTAL_CLIP_BUCKET)
        / HORIZONTAL_CLIP_BUCKET)
        .floor()
        * HORIZONTAL_CLIP_BUCKET;
    let max_x =
        ((scroll_x + metrics.width + HORIZONTAL_CLIP_BUCKET * 2.0) / HORIZONTAL_CLIP_BUCKET).ceil()
            * HORIZONTAL_CLIP_BUCKET;
    Some((min_x, max_x))
}

fn collect_visible_matches(
    matches: &[CodeMatch],
    index: MatchIndex,
    active: Option<usize>,
    line_tops: &[(usize, f32, f32)],
    buffer: &CodeBuffer,
) -> HashMap<usize, Vec<LineMatch>> {
    let mut by_line: HashMap<usize, Vec<LineMatch>> = HashMap::new();
    if matches.is_empty() || line_tops.is_empty() {
        return by_line;
    }
    let first_vis = line_tops[0].0;
    let last_vis = line_tops[line_tops.len() - 1].0;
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
        let seg_first = start.line.max(first_vis);
        let seg_last = end.line.min(last_vis);
        for line_idx in seg_first..=seg_last {
            let line_len = buffer.line(line_idx).map_or(0, str::len);
            let seg_start = if line_idx == start.line { start.col } else { 0 };
            let seg_end = if line_idx == end.line {
                end.col
            } else {
                line_len
            };
            by_line.entry(line_idx).or_default().push(LineMatch {
                start_col: seg_start,
                end_col: seg_end,
                active: active == Some(idx),
            });
        }
    }
    by_line
}

fn hash_line_matches(matches: &[LineMatch], warning_color: Color, accent_color: Color) -> u64 {
    if matches.is_empty() {
        return 0;
    }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    color_bits(warning_color).hash(&mut hasher);
    color_bits(accent_color).hash(&mut hasher);
    for seg in matches {
        seg.start_col.hash(&mut hasher);
        seg.end_col.hash(&mut hasher);
        seg.active.hash(&mut hasher);
    }
    hasher.finish().max(1)
}

fn build_line_paint_key<M>(
    editor: &CodeEditorNode<M>,
    buffer: &CodeBuffer,
    shaped: &ShapedLine,
    (line_idx, top, height): (usize, f32, f32),
    (cursor_line, selection, line_matches): (usize, Option<LineSelection>, &[LineMatch]),
    (metrics, row_w, clip_x): (ViewportMetrics, f32, Option<(f32, f32)>),
    (text_color, fg_color, selection_color): (Color, Color, Color),
) -> LinePaintKey {
    LinePaintKey {
        handle_id: editor.spec.handle.identity(),
        layout_generation: editor.layout.generation(),
        line_version: buffer.line_version(line_idx).unwrap_or(0),
        highlight_scope: editor.highlights.scope_generation(),
        tab_width: buffer.tab_width(),
        wrap_width: editor.spec.word_wrap.then(|| metrics.text_width.to_bits()),
        top: top.to_bits(),
        height: height.to_bits(),
        text_x: metrics.text_x.to_bits(),
        gutter_w: metrics.gutter_width.to_bits(),
        row_w: row_w.to_bits(),
        is_cursor: editor.spec.highlight_current_line && line_idx == cursor_line,
        shade_alt: editor.spec.shade_alternate_lines && line_idx % 2 == 1,
        selection,
        selection_color: if selection.is_some() {
            color_bits(selection_color)
        } else {
            [0; 4]
        },
        preedit_hash: shaped.preedit_hash(),
        matches_hash: hash_line_matches(
            line_matches,
            editor.spec.warning_color,
            editor.spec.accent_color,
        ),
        text_color: color_bits(text_color),
        fg_color: color_bits(fg_color),
        clip_x: clip_x.map(|(min_x, max_x)| (min_x.to_bits(), max_x.to_bits())),
    }
}

fn build_doc_line_nodes<M>(
    drawing: &mut Drawing<'_>,
    editor: &CodeEditorNode<M>,
    shaped: &ShapedLine,
    (line_idx, top, line_h): (usize, f32, f32),
    (cursor_line, selection, line_matches): (usize, Option<LineSelection>, &[LineMatch]),
    (metrics, row_w, clip_x): (ViewportMetrics, f32, Option<(f32, f32)>),
    text_color: Color,
) -> Vec<NodeData> {
    let mut nodes = Vec::new();
    paint_doc_row_background(
        &editor.spec,
        (line_idx, cursor_line),
        (metrics.gutter_width, top, row_w, line_h),
        drawing.foreground,
        &mut nodes,
    );
    let bounds_x = clip_x.unwrap_or((f32::NEG_INFINITY, f32::INFINITY));
    paint_doc_matches_and_selection(
        &editor.spec,
        shaped,
        (metrics.text_x, top, line_h),
        bounds_x,
        (line_matches, selection, drawing.selection),
        &mut nodes,
    );
    paint_doc_text_and_preedit(
        drawing,
        shaped,
        (metrics.text_x, top),
        clip_x,
        bounds_x,
        text_color,
        &mut nodes,
    );
    nodes
}

fn paint_doc_row_background<M>(
    spec: &super::CodeEditorSpec<M>,
    (line_idx, cursor_line): (usize, usize),
    (x, y, width, height): (f32, f32, f32, f32),
    foreground: Color,
    nodes: &mut Vec<NodeData>,
) {
    if width <= 0.0 {
        return;
    }
    let rect = Rect {
        x,
        y,
        width,
        height,
    };
    if spec.shade_alternate_lines && line_idx % 2 == 1 {
        nodes.push(solid_rect(rect, 0.0, alpha(foreground, ALT_LINE_ALPHA)));
    }
    if spec.highlight_current_line && line_idx == cursor_line {
        nodes.push(solid_rect(rect, 0.0, alpha(foreground, CURRENT_LINE_ALPHA)));
    }
}

fn paint_doc_matches_and_selection<M>(
    spec: &super::CodeEditorSpec<M>,
    shaped: &ShapedLine,
    (text_x, top, line_h): (f32, f32, f32),
    bounds_x: (f32, f32),
    (line_matches, selection, selection_color): (&[LineMatch], Option<LineSelection>, Color),
    nodes: &mut Vec<NodeData>,
) {
    let passive_color = alpha(spec.warning_color, MATCH_PASSIVE_ALPHA);
    let active_color = alpha(spec.accent_color, MATCH_ACTIVE_ALPHA);
    let active_border = Border {
        width: MATCH_ACTIVE_BORDER_WIDTH,
        color: alpha(spec.accent_color, MATCH_ACTIVE_BORDER_ALPHA),
    };
    for seg in line_matches {
        let (color, border) = if seg.active {
            (active_color, Some(active_border))
        } else {
            (passive_color, None)
        };
        emit_line_boxes(
            shaped,
            seg.start_col,
            seg.end_col,
            (text_x, top),
            bounds_x,
            color,
            border,
            nodes,
        );
    }
    let Some((col_start, col_end, trailing_newline)) = selection else {
        return;
    };
    if col_start == col_end && trailing_newline {
        if let Some(rect) = clipped_rect(
            text_x,
            top,
            text_x + 6.0,
            top + line_h,
            bounds_x.0,
            bounds_x.1,
        ) {
            nodes.push(solid_rect(rect, 2.0, selection_color));
        }
    } else {
        emit_line_boxes(
            shaped,
            col_start,
            col_end,
            (text_x, top),
            bounds_x,
            selection_color,
            None,
            nodes,
        );
    }
}

fn paint_doc_text_and_preedit(
    drawing: &mut Drawing<'_>,
    shaped: &ShapedLine,
    (text_x, top): (f32, f32),
    clip_x: Option<(f32, f32)>,
    bounds_x: (f32, f32),
    text_color: Color,
    nodes: &mut Vec<NodeData>,
) {
    let origin = Point { x: text_x, y: top };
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
    let Some(range) = shaped.preedit_display.clone() else {
        return;
    };
    for [x0, _, x1, y1] in shaped.editable.boxes(range) {
        if let Some(rect) = clipped_rect(
            text_x + x0,
            top + y1 - 1.0,
            text_x + x1,
            top + y1,
            bounds_x.0,
            bounds_x.1,
        ) {
            nodes.push(solid_rect(rect, 0.0, text_color));
        }
    }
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

fn send_gutter_chrome(
    drawing: &mut Drawing<'_>,
    sent: &mut SentCodeEditor,
    rule_x: f32,
    metrics: ViewportMetrics,
    ids: &mut Vec<NodeId>,
) {
    ids.push(drawing.send_slot(
        &mut sent.gutter_fill,
        solid_rect(
            Rect {
                x: 0.0,
                y: 0.0,
                width: metrics.gutter_width,
                height: metrics.height,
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
                y: 0.0,
                width: 1.0,
                height: metrics.height,
            },
            0.0,
            alpha(drawing.foreground, GUTTER_DIVIDER_ALPHA),
        ),
    ));
}

fn sync_gutter_layer<M>(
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
    send_gutter_chrome(drawing, sent, rule_x, metrics, ids);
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
            y: 0.0,
            width: metrics.gutter_width,
            height: metrics.height,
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
    layout: &mut super::layout::LineLayoutCache,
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

fn sync_scrollbars(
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

#[cfg(test)]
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

#[cfg(test)]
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

#[cfg(test)]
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

#[cfg(test)]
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

#[cfg(test)]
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
    let by_line = collect_visible_matches(matches, index, active, line_tops, buffer);
    let origin_x = metrics.text_x - scroll_x;
    for &(line_idx, line_top, _) in line_tops {
        let Some(segs) = by_line.get(&line_idx) else {
            continue;
        };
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

#[cfg(test)]
#[expect(
    clippy::too_many_arguments,
    reason = "selection rendering needs range, color, visible geometry, and layout cache"
)]
fn paint_selection(
    selection: (CodePos, CodePos),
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

#[cfg(test)]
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

#[cfg(test)]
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

#[cfg(test)]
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

fn scrollbar_nodes(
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

#[cfg(test)]
mod tests {
    use std::{cell::Cell, time::Instant};

    use meridian_canvas::{Edit, FontId, NodeData};
    use meridian_style::{Choices, Style};
    use meridian_text::{FontData, Typesetter};

    use crate::{
        code_editor::{CodeEditorHandle, code_editor},
        draw::{DrawMode, Drawing, Fonts, Ids, Leaving, Pictures},
        tree::{Node, Place},
        view::View,
    };

    struct GenerationalFonts {
        next_id: Cell<u32>,
        calls: Cell<usize>,
    }

    impl Fonts for GenerationalFonts {
        fn font(&mut self, _: &mut Typesetter, _: &FontData, _: &[i16]) -> Option<FontId> {
            self.calls.set(self.calls.get() + 1);
            Some(FontId(self.next_id.get()))
        }
    }

    struct EmptyPictures;

    impl Pictures for EmptyPictures {
        fn picture(
            &mut self,
            _: &std::path::Path,
            _: (f32, f32),
            _: bool,
        ) -> Option<(meridian_canvas::ImageId, (u32, u32))> {
            None
        }
    }

    fn draw_code_editor(
        root: &mut Node<()>,
        style: &Style,
        ids: &mut Ids,
        typesetter: &mut Typesetter,
        fonts: &mut GenerationalFonts,
        afresh: bool,
    ) -> Vec<Edit> {
        let mut edits = Vec::new();
        let mut pictures = EmptyPictures;
        let mut drawing = Drawing {
            typesetter,
            fonts,
            pictures: &mut pictures,
            ids,
            edits: &mut edits,
            signals: [style.success.color, style.warning.color, style.error.color],
            foreground: style.dialog.foreground,
            focus_ring: style.focus_ring(),
            selection: style.selection(),
            link: style.accent.color,
            default_link: style.accent.color,
            transition: None,
            recolor: None,
            parent_fade: None,
            held: false,
            hover_revealed: false,
            afresh,
            leaving: Leaving::Allowed,
            mode: DrawMode::default(),
            scale: 1.0,
            now: Instant::now(),
            blinks_until: None,
            surface: None,
        };
        let _ = drawing.node(root, None);
        edits
    }

    fn text_edits(edits: &[Edit]) -> Vec<&meridian_canvas::Text> {
        edits
            .iter()
            .filter_map(|edit| match edit {
                Edit::Node {
                    node: NodeData::Text(text),
                    ..
                } => Some(text),
                _ => None,
            })
            .collect()
    }

    fn editor_view(
        handle: &CodeEditorHandle,
        line_numbers: bool,
        family: Option<&str>,
        style: &Style,
    ) -> View<()> {
        let mut view: View<()> = code_editor(handle)
            .show_line_numbers(line_numbers)
            .font_family(family.map(ToOwned::to_owned))
            .into();
        view.in_style(style);
        view
    }

    #[test]
    fn swapping_handle_on_reused_node_invalidates_cached_line_paint_key() {
        let handle_a = CodeEditorHandle::from_str("alpha line zero\nalpha line one");
        let handle_b = CodeEditorHandle::from_str("beta! line zero\nbeta! line one");
        let style = Style::new(Choices::default());
        let (mut typesetter, mut ids) = (Typesetter::default(), Ids::default());
        let mut fonts = GenerationalFonts {
            next_id: Cell::new(1),
            calls: Cell::new(0),
        };
        let place = Place {
            x: 0.0,
            y: 0.0,
            width: 400.0,
            height: 200.0,
        };

        let mut root = Node::new(editor_view(&handle_a, false, None, &style));
        root.allocate(place, &mut typesetter);
        let initial = draw_code_editor(
            &mut root,
            &style,
            &mut ids,
            &mut typesetter,
            &mut fonts,
            false,
        );
        assert_ne!(text_edits(&initial).len(), 0);

        let mut gone = Vec::new();
        root.update(editor_view(&handle_b, false, None, &style), &mut gone);
        root.allocate(place, &mut typesetter);
        let swapped = draw_code_editor(
            &mut root,
            &style,
            &mut ids,
            &mut typesetter,
            &mut fonts,
            false,
        );
        assert!(
            text_edits(&swapped).len() >= 2,
            "swapping handle must re-emit visible lines, got {} text edits",
            text_edits(&swapped).len()
        );
    }

    #[test]
    fn font_change_retypeset_and_afresh_invalidate_cached_lines_and_gutter() {
        let handle = CodeEditorHandle::from_str("fn demo() {}\nlet value = 42;");
        let style = Style::new(Choices::default());
        let (mut typesetter, mut ids) = (Typesetter::default(), Ids::default());
        let mut fonts = GenerationalFonts {
            next_id: Cell::new(1),
            calls: Cell::new(0),
        };
        let place = Place {
            x: 0.0,
            y: 0.0,
            width: 400.0,
            height: 200.0,
        };

        let mut root = Node::new(editor_view(&handle, true, None, &style));
        root.allocate(place, &mut typesetter);
        let _ = draw_code_editor(
            &mut root,
            &style,
            &mut ids,
            &mut typesetter,
            &mut fonts,
            false,
        );

        fonts.next_id.set(2);
        let mut gone = Vec::new();
        root.update(
            editor_view(&handle, true, Some("monospace"), &style),
            &mut gone,
        );
        root.allocate(place, &mut typesetter);
        let after_font = draw_code_editor(
            &mut root,
            &style,
            &mut ids,
            &mut typesetter,
            &mut fonts,
            false,
        );
        let font_texts = text_edits(&after_font);
        assert!(
            font_texts.len() >= 4 && font_texts.iter().all(|t| t.font == FontId(2)),
            "font_family change must re-emit text and gutter lines (got {})",
            font_texts.len()
        );

        fonts.next_id.set(3);
        root.retypeset();
        root.allocate(place, &mut typesetter);
        let after_retypeset = draw_code_editor(
            &mut root,
            &style,
            &mut ids,
            &mut typesetter,
            &mut fonts,
            false,
        );
        let retypeset_texts = text_edits(&after_retypeset);
        assert!(
            retypeset_texts.len() >= 4 && retypeset_texts.iter().all(|t| t.font == FontId(3)),
            "retypeset() must re-emit text and gutter lines (got {})",
            retypeset_texts.len()
        );

        let calls_before = fonts.calls.get();
        let _ = draw_code_editor(
            &mut root,
            &style,
            &mut ids,
            &mut typesetter,
            &mut fonts,
            true,
        );
        assert!(
            fonts.calls.get() > calls_before,
            "drawing.afresh must re-evaluate cached editor line builders"
        );
    }
}
