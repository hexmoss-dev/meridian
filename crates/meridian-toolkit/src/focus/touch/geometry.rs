use meridian_canvas::{NodeId, Rect};
use meridian_text::Typesetter;

use super::super::{
    Framed, code_editor, entry, selectable_label, selectable_rich_text, text::TextAnchor,
};
use crate::{
    input::{Frame, id_of},
    tree::{Node, Shown},
};

pub(crate) const HANDLE_RADIUS: f32 = 8.0;
pub(crate) const CARET_DROP_Y: f32 = 11.0;
const HANDLE_HIT_HALF: f32 = 18.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HandleKind {
    Caret,
    Start,
    End,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TextAnchorPoint {
    pub(crate) x: f32,
    pub(crate) top: f32,
    pub(crate) height: f32,
}

impl TextAnchorPoint {
    pub(crate) fn loupe_coords(self) -> (f64, f64, f64) {
        (
            f64::from(self.x),
            f64::from(self.top),
            f64::from(self.height),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct VisibleHandle {
    pub(crate) kind: HandleKind,
    pub(crate) anchor: TextAnchorPoint,
    pub(crate) center: (f32, f32),
    pub(crate) hit: Rect,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SelectionGeometry {
    pub(crate) clip: Rect,
    pub(crate) caret: Option<TextAnchorPoint>,
    pub(crate) endpoints: Option<(TextAnchorPoint, TextAnchorPoint)>,
    pub(crate) bounds: Rect,
}

pub(super) fn build_handle(kind: HandleKind, anchor: TextAnchorPoint) -> VisibleHandle {
    let bottom = anchor.top + anchor.height;
    let center = match kind {
        HandleKind::Caret => (anchor.x, bottom + CARET_DROP_Y),
        HandleKind::Start => (anchor.x - HANDLE_RADIUS, bottom + HANDLE_RADIUS),
        HandleKind::End => (anchor.x + HANDLE_RADIUS, bottom + HANDLE_RADIUS),
    };
    let hit = Rect {
        x: center.0 - HANDLE_HIT_HALF,
        y: center.1 - HANDLE_HIT_HALF,
        width: HANDLE_HIT_HALF * 2.0,
        height: HANDLE_HIT_HALF * 2.0,
    };
    VisibleHandle {
        kind,
        anchor,
        center,
        hit,
    }
}

pub(super) fn rect_contains(rect: Rect, (x, y): (f32, f32)) -> bool {
    x >= rect.x && x <= rect.x + rect.width && y >= rect.y && y <= rect.y + rect.height
}

pub(super) fn anchor_visible(anchor: TextAnchorPoint, clip: Rect) -> bool {
    clip.width > 0.0
        && clip.height > 0.0
        && anchor.x >= clip.x - 1.0
        && anchor.x <= clip.x + clip.width + 1.0
        && anchor.top + anchor.height >= clip.y + 1.0
        && anchor.top <= clip.y + clip.height - 1.0
}

fn intersect_rect(a: Rect, b: Rect) -> Rect {
    let left = a.x.max(b.x);
    let top = a.y.max(b.y);
    let right = (a.x + a.width).min(b.x + b.width);
    let bottom = (a.y + a.height).min(b.y + b.height);
    Rect {
        x: left,
        y: top,
        width: (right - left).max(0.0),
        height: (bottom - top).max(0.0),
    }
}

fn widget_visible_clip<M>(root: &Node<M>, target: NodeId, viewport: Option<Rect>) -> Option<Rect> {
    fn walk<M>(node: &Node<M>, parent: Frame, target: NodeId, clip: Option<Rect>) -> Option<Rect> {
        let frame = parent.of(node);
        let own = Rect {
            x: frame.x,
            y: frame.y,
            width: node.place.width * frame.scale,
            height: node.place.height * frame.scale,
        };
        if id_of(node) == Some(target) {
            return Some(clip.map_or(own, |c| intersect_rect(c, own)));
        }
        let next_clip = match &node.shown {
            Shown::Scroll(scrolled) => {
                let visible = Rect {
                    x: frame.x,
                    y: frame.y + scrolled.covered * frame.scale,
                    width: node.place.width * frame.scale,
                    height: (node.place.height - scrolled.covered - scrolled.covered_bottom)
                        .max(0.0)
                        * frame.scale,
                };
                Some(clip.map_or(visible, |c| intersect_rect(c, visible)))
            }
            _ => clip,
        };
        for (idx, child) in node
            .children
            .iter()
            .enumerate()
            .filter(|(_, child)| node.shown.shows(child))
        {
            if let Some(found) = walk(child, frame.within_child(node, idx), target, next_clip) {
                return Some(found);
            }
        }
        None
    }
    walk(root, Frame::SURFACE, target, viewport)
}

pub(super) fn settle_caret_scroll<M>(root: &mut Node<M>, id: NodeId, typesetter: &mut Typesetter) {
    let Some((node, _)) = crate::input::find_mut(root, id, Frame::SURFACE) else {
        return;
    };
    let (width, height) = (node.place.width, node.place.height);
    if width <= 0.0 || height <= 0.0 {
        return;
    }
    let changed = match &mut node.shown {
        Shown::Entry(field) => {
            let was = (field.scroll.to_bits(), field.scroll_down.to_bits());
            field.fit_scroll(width, height, true, typesetter);
            was != (field.scroll.to_bits(), field.scroll_down.to_bits())
        }
        Shown::CodeEditor(editor) => {
            let was = editor.scroll_offset();
            let was_bits = (was.0.to_bits(), was.1.to_bits());
            let _ = editor.sync_viewport(width, height, true, typesetter);
            let now = editor.scroll_offset();
            was_bits != (now.0.to_bits(), now.1.to_bits())
        }
        _ => false,
    };
    if changed {
        node.sent.subtree_clean = false;
    }
}

fn prepare_byte_handle(
    range: std::ops::Range<usize>,
    kind: HandleKind,
    allow_caret: bool,
    set: impl FnOnce(usize, usize),
) -> Option<TextAnchor> {
    let anchor = match kind {
        HandleKind::Caret if allow_caret => range.start,
        HandleKind::Caret => return None,
        HandleKind::Start => {
            set(range.end, range.start);
            range.end
        }
        HandleKind::End => {
            set(range.start, range.end);
            range.start
        }
    };
    Some(TextAnchor::Bytes(anchor, anchor))
}

fn prepare_code_handle<M>(
    editor: &mut crate::code_editor::CodeEditorNode<M>,
    kind: HandleKind,
) -> Option<TextAnchor> {
    let mut state = editor.spec.handle.borrow_mut();
    let pos = match kind {
        HandleKind::Caret => state.buffer.cursor(),
        HandleKind::Start => {
            let (start, end) = state.buffer.selection()?;
            state.buffer.set_selection(end, start);
            end
        }
        HandleKind::End => {
            let (start, end) = state.buffer.selection()?;
            state.buffer.set_selection(start, end);
            start
        }
    };
    Some(TextAnchor::Code(pos, pos))
}

pub(super) fn prepare_handle_drag<M>(
    root: &mut Node<M>,
    id: NodeId,
    kind: HandleKind,
) -> Option<TextAnchor> {
    if let Some((field, _)) = entry(root, id) {
        let range = field.selection();
        return prepare_byte_handle(range, kind, true, |a, b| field.set_selection(a, b));
    }
    if let Some((editor, _)) = code_editor(root, id) {
        return prepare_code_handle(editor, kind);
    }
    if let Some((text, _, _)) = selectable_label(root, id) {
        let range = text.selected_range()?;
        return prepare_byte_handle(range, kind, false, |a, b| text.set_selection(a, b));
    }
    let (rich, _, _) = selectable_rich_text(root, id)?;
    let range = rich.selected_range()?;
    prepare_byte_handle(range, kind, false, |a, b| rich.set_selection(a, b))
}

pub(super) fn active_loupe<M>(
    root: &mut Node<M>,
    id: NodeId,
    typesetter: &mut Typesetter,
) -> Option<(f64, f64, f64)> {
    active_caret_point(root, id, typesetter).map(TextAnchorPoint::loupe_coords)
}

fn map_anchor(place: Framed, (lx, ly, lh): (f32, f32, f32)) -> TextAnchorPoint {
    TextAnchorPoint {
        x: place.frame.x + lx * place.frame.scale,
        top: place.frame.y + ly * place.frame.scale,
        height: (lh * place.frame.scale).max(1.0),
    }
}

fn active_caret_point<M>(
    root: &mut Node<M>,
    id: NodeId,
    typesetter: &mut Typesetter,
) -> Option<TextAnchorPoint> {
    if let Some((field, place)) = entry(root, id) {
        let top = field.top(place.height, typesetter);
        let gutter = field.gutter_width(typesetter);
        let (x, y, h) = field.caret(typesetter);
        return Some(map_anchor(place, (gutter + x - field.scroll, top + y, h)));
    }
    if let Some((editor, place)) = code_editor(root, id) {
        let cursor = editor.spec.handle.borrow().buffer.cursor();
        let (local, _) = editor.pos_local_geometry(cursor, place.width, place.height, typesetter);
        return Some(map_anchor(place, local));
    }
    if let Some((text, place, aligned)) = selectable_label(root, id) {
        let (ox, oy) = text.origin(place.width, place.height, aligned)?;
        let caret = text.selection.map_or(0, |(_, c)| c);
        let (x, y, h) = text.caret_point_at(caret)?;
        return Some(map_anchor(place, (ox + x, oy + y, h)));
    }
    let (rich, place, aligned) = selectable_rich_text(root, id)?;
    let (ox, oy) = rich.origin(place.width, place.height, aligned)?;
    let caret = rich.selection.map_or(0, |(_, c)| c);
    let (x, y, h) = rich.caret_point_at(caret)?;
    Some(map_anchor(place, (ox + x, oy + y, h)))
}

fn bounds_from_anchors(a: TextAnchorPoint, b: TextAnchorPoint) -> Rect {
    let left = a.x.min(b.x);
    let right = a.x.max(b.x);
    let top = a.top.min(b.top);
    let bottom = (a.top + a.height).max(b.top + b.height);
    Rect {
        x: left,
        y: top,
        width: (right - left).max(1.0),
        height: (bottom - top).max(1.0),
    }
}

fn union_boxes(boxes: &[[f32; 4]], place: Framed, origin: (f32, f32)) -> Option<Rect> {
    let first = *boxes.first()?;
    let (mut l, mut t, mut r, mut b) = (first[0], first[1], first[2], first[3]);
    for &[x0, y0, x1, y1] in &boxes[1..] {
        l = l.min(x0);
        t = t.min(y0);
        r = r.max(x1);
        b = b.max(y1);
    }
    Some(Rect {
        x: place.frame.x + (origin.0 + l) * place.frame.scale,
        y: place.frame.y + (origin.1 + t) * place.frame.scale,
        width: ((r - l) * place.frame.scale).max(1.0),
        height: ((b - t) * place.frame.scale).max(1.0),
    })
}

fn inset_clip_left(clip: Rect, inset_x: f32) -> Rect {
    if inset_x <= 0.0 {
        return clip;
    }
    let right = clip.x + clip.width;
    let next_x = clip.x.max(inset_x);
    Rect {
        x: next_x,
        y: clip.y,
        width: (right - next_x).max(0.0),
        height: clip.height,
    }
}

pub(crate) fn selection_geometry<M>(
    root: &mut Node<M>,
    id: NodeId,
    viewport: Option<Rect>,
    typesetter: &mut Typesetter,
) -> Option<SelectionGeometry> {
    let clip = widget_visible_clip(root, id, viewport)?;
    if let Some((field, place)) = entry(root, id) {
        return Some(entry_geometry(field, place, clip, typesetter));
    }
    if let Some((editor, place)) = code_editor(root, id) {
        return Some(code_editor_geometry(editor, place, clip, typesetter));
    }
    if let Some((text, place, aligned)) = selectable_label(root, id) {
        let (ox, oy) = text.origin(place.width, place.height, aligned)?;
        let boxes = text.selection_boxes();
        return boxes_geometry(&boxes, place, (ox, oy), clip);
    }
    let (rich, place, aligned) = selectable_rich_text(root, id)?;
    let (ox, oy) = rich.origin(place.width, place.height, aligned)?;
    let boxes = rich.selection_boxes();
    boxes_geometry(&boxes, place, (ox, oy), clip)
}

fn entry_geometry(
    field: &mut crate::entry::Field,
    place: Framed,
    clip: Rect,
    typesetter: &mut Typesetter,
) -> SelectionGeometry {
    let top = field.top(place.height, typesetter);
    let gutter = field.gutter_width(typesetter);
    let clip = inset_clip_left(clip, place.frame.x + gutter * place.frame.scale);
    let range = field.selection();
    if range.is_empty() {
        let (x, y, h) = field.caret(typesetter);
        let pt = map_anchor(place, (gutter + x - field.scroll, top + y, h));
        return SelectionGeometry {
            clip,
            caret: (!field.read_only).then_some(pt),
            endpoints: None,
            bounds: bounds_from_anchors(pt, pt),
        };
    }
    let (sx, sy, sh) = field.caret_at(range.start, typesetter);
    let (ex, ey, eh) = field.caret_at(range.end, typesetter);
    let start = map_anchor(place, (gutter + sx - field.scroll, top + sy, sh));
    let end = map_anchor(place, (gutter + ex - field.scroll, top + ey, eh));
    let selected = field.marks(typesetter).selected;
    let bounds = union_boxes(&selected, place, (gutter - field.scroll, top))
        .unwrap_or_else(|| bounds_from_anchors(start, end));
    SelectionGeometry {
        clip,
        caret: None,
        endpoints: Some((start, end)),
        bounds,
    }
}

fn code_editor_geometry<M>(
    editor: &mut crate::code_editor::CodeEditorNode<M>,
    place: Framed,
    clip: Rect,
    typesetter: &mut Typesetter,
) -> SelectionGeometry {
    let (selection, cursor) = {
        let state = editor.spec.handle.borrow();
        (state.buffer.selection(), state.buffer.cursor())
    };
    if let Some((start_pos, end_pos)) = selection {
        let (s_local, text_x) =
            editor.pos_local_geometry(start_pos, place.width, place.height, typesetter);
        let (e_local, _) =
            editor.pos_local_geometry(end_pos, place.width, place.height, typesetter);
        let clip = inset_clip_left(clip, place.frame.x + text_x * place.frame.scale);
        let start = map_anchor(place, s_local);
        let end = map_anchor(place, e_local);
        let bounds = bounds_from_anchors(start, end);
        return SelectionGeometry {
            clip,
            caret: None,
            endpoints: Some((start, end)),
            bounds,
        };
    }
    let (local, text_x) = editor.pos_local_geometry(cursor, place.width, place.height, typesetter);
    let clip = inset_clip_left(clip, place.frame.x + text_x * place.frame.scale);
    let pt = map_anchor(place, local);
    SelectionGeometry {
        clip,
        caret: (!editor.spec.read_only).then_some(pt),
        endpoints: None,
        bounds: bounds_from_anchors(pt, pt),
    }
}

fn boxes_geometry(
    boxes: &[[f32; 4]],
    place: Framed,
    origin: (f32, f32),
    clip: Rect,
) -> Option<SelectionGeometry> {
    let first = *boxes.first()?;
    let last = *boxes.last()?;
    let start = map_anchor(
        place,
        (
            origin.0 + first[0],
            origin.1 + first[1],
            first[3] - first[1],
        ),
    );
    let end = map_anchor(
        place,
        (origin.0 + last[2], origin.1 + last[1], last[3] - last[1]),
    );
    let bounds = union_boxes(boxes, place, origin)?;
    Some(SelectionGeometry {
        clip,
        caret: None,
        endpoints: Some((start, end)),
        bounds,
    })
}
