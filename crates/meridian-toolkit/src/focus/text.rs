//! Granular text selection, built-in text context menu actions, primary
//! selection synchronization, edge auto-scrolling, and read-only dismissal.

use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

use meridian_canvas::NodeId;
use meridian_text::Typesetter;

use super::{
    Clip, Focus, Framed, code_editor, edited, entry, entry_paste, field_point, framed_field,
    selectable_label, selectable_rich_text,
};
use crate::{
    code_editor::CodePos,
    i18n::tr,
    input::{Frame, deepest, find, find_mut, id_of},
    layout::text::extend_span,
    menu::MenuItem,
    tree::{Node, Place, Shown},
    view::{Axis, Sink, View},
};

const EDGE_TICK: Duration = Duration::from_millis(16);
const MIN_EDGE_SPEED: f32 = 120.0;
const EDGE_ACCEL: f32 = 8.0;
const MAX_EDGE_DIST: f32 = 120.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SelectionGranularity {
    Caret,
    Char,
    Word,
    Line,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TextAnchor {
    Bytes(usize, usize),
    Code(CodePos, CodePos),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ActiveSelection {
    pub(crate) node: NodeId,
    pub(crate) granularity: SelectionGranularity,
    pub(crate) anchor: TextAnchor,
    pub(crate) pointer: (f32, f32),
    pub(crate) edged: Option<Instant>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TextAction {
    Cut,
    Copy,
    Paste,
    SelectAll,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TextCapabilities {
    pub(crate) editable: bool,
    pub(crate) secret: bool,
    pub(crate) has_selection: bool,
    pub(crate) is_empty: bool,
}

pub(crate) fn outside_edge_depth(along: f32, start: f32, end: f32) -> f32 {
    if along < start {
        along - start
    } else if along > end {
        along - end
    } else {
        0.0
    }
}

pub(crate) fn edge_scroll_delta(depth: f32, dt: f32) -> f32 {
    if depth == 0.0 || dt <= 0.0 {
        return 0.0;
    }
    let speed = depth.signum() * (MIN_EDGE_SPEED + depth.abs().min(MAX_EDGE_DIST) * EDGE_ACCEL);
    speed * dt
}

pub(crate) fn granularity_for_clicks(clicks: u8, extend: bool) -> SelectionGranularity {
    if extend {
        return SelectionGranularity::Char;
    }
    match clicks {
        2 => SelectionGranularity::Word,
        3 => SelectionGranularity::Line,
        _ => SelectionGranularity::Char,
    }
}

fn select_bytes<T>(
    target: &mut T,
    granularity: SelectionGranularity,
    current: (usize, usize),
    word: impl FnOnce(&mut T) -> (usize, usize),
    line: impl FnOnce(&mut T) -> (usize, usize),
) -> TextAnchor {
    let (a, b) = match granularity {
        SelectionGranularity::Caret | SelectionGranularity::Char => current,
        SelectionGranularity::Word => word(target),
        SelectionGranularity::Line => line(target),
    };
    TextAnchor::Bytes(a, b)
}

fn drag_bytes<T>(
    target: &mut T,
    granularity: SelectionGranularity,
    anchor: TextAnchor,
    word: impl FnOnce(&mut T) -> (usize, usize),
    line: impl FnOnce(&mut T) -> (usize, usize),
    set: impl FnOnce(&mut T, usize, usize),
    point: impl FnOnce(&mut T),
) {
    match (granularity, anchor) {
        (SelectionGranularity::Word, TextAnchor::Bytes(a0, a1)) => {
            let (start, end) = extend_span((a0, a1), word(target));
            set(target, start, end);
        }
        (SelectionGranularity::Line, TextAnchor::Bytes(a0, a1)) => {
            let (start, end) = extend_span((a0, a1), line(target));
            set(target, start, end);
        }
        _ => point(target),
    }
}

trait StaticSelectableText {
    type Align;
    fn origin(&self, width: f32, height: f32, aligned: Self::Align) -> Option<(f32, f32)>;
    fn point(&mut self, at: (f32, f32), extend: bool);
    fn selection_pair(&self) -> (usize, usize);
    fn select_word(&mut self) -> (usize, usize);
    fn select_line(&mut self) -> (usize, usize);
    fn word_span_at(&self, at: (f32, f32)) -> (usize, usize);
    fn line_span_at(&self, at: (f32, f32)) -> (usize, usize);
    fn set_selection(&mut self, anchor: usize, caret: usize);
}

impl StaticSelectableText for crate::tree::Text {
    type Align = crate::view::Align;
    fn origin(&self, width: f32, height: f32, aligned: Self::Align) -> Option<(f32, f32)> {
        Self::origin(self, width, height, aligned)
    }
    fn point(&mut self, at: (f32, f32), extend: bool) {
        Self::point(self, at, extend);
    }
    fn selection_pair(&self) -> (usize, usize) {
        self.selection.unwrap_or((0, 0))
    }
    fn select_word(&mut self) -> (usize, usize) {
        Self::select_word(self)
    }
    fn select_line(&mut self) -> (usize, usize) {
        Self::select_line(self)
    }
    fn word_span_at(&self, at: (f32, f32)) -> (usize, usize) {
        Self::word_span_at(self, at)
    }
    fn line_span_at(&self, at: (f32, f32)) -> (usize, usize) {
        Self::line_span_at(self, at)
    }
    fn set_selection(&mut self, anchor: usize, caret: usize) {
        Self::set_selection(self, anchor, caret);
    }
}

impl<M> StaticSelectableText for crate::rich_text::RichTextNode<M> {
    type Align = [crate::view::Align; 2];
    fn origin(&self, width: f32, height: f32, aligned: Self::Align) -> Option<(f32, f32)> {
        Self::origin(self, width, height, aligned)
    }
    fn point(&mut self, at: (f32, f32), extend: bool) {
        Self::point(self, at, extend);
    }
    fn selection_pair(&self) -> (usize, usize) {
        self.selection.unwrap_or((0, 0))
    }
    fn select_word(&mut self) -> (usize, usize) {
        Self::select_word(self)
    }
    fn select_line(&mut self) -> (usize, usize) {
        Self::select_line(self)
    }
    fn word_span_at(&self, at: (f32, f32)) -> (usize, usize) {
        Self::word_span_at(self, at)
    }
    fn line_span_at(&self, at: (f32, f32)) -> (usize, usize) {
        Self::line_span_at(self, at)
    }
    fn set_selection(&mut self, anchor: usize, caret: usize) {
        Self::set_selection(self, anchor, caret);
    }
}

fn editor_local_place(place: Framed, at: (f32, f32)) -> ((f32, f32), Place) {
    (
        (place.across(at.0), place.down(at.1)),
        Place {
            x: 0.0,
            y: 0.0,
            width: place.width,
            height: place.height,
        },
    )
}

fn press_static_text<T: StaticSelectableText>(
    target: &mut T,
    place: Framed,
    aligned: T::Align,
    at: (f32, f32),
    granularity: SelectionGranularity,
    extend: bool,
) -> TextAnchor {
    let (ox, oy) = target
        .origin(place.width, place.height, aligned)
        .unwrap_or((0.0, 0.0));
    target.point((place.across(at.0) - ox, place.down(at.1) - oy), extend);
    let current = target.selection_pair();
    select_bytes(target, granularity, current, T::select_word, T::select_line)
}

fn drag_static_text<T: StaticSelectableText>(
    target: &mut T,
    place: Framed,
    aligned: T::Align,
    active: ActiveSelection,
    at: (f32, f32),
) {
    let (ox, oy) = target
        .origin(place.width, place.height, aligned)
        .unwrap_or((0.0, 0.0));
    let local = (place.across(at.0) - ox, place.down(at.1) - oy);
    drag_bytes(
        target,
        active.granularity,
        active.anchor,
        |t| t.word_span_at(local),
        |t| t.line_span_at(local),
        T::set_selection,
        |t| t.point(local, true),
    );
}

pub(crate) fn press_text_widget<M>(
    root: &mut Node<M>,
    id: NodeId,
    at: (f32, f32),
    granularity: SelectionGranularity,
    extend: bool,
    typesetter: &mut Typesetter,
) -> Option<TextAnchor> {
    if let Some((field, place)) = entry(root, id) {
        let (across, down) = field_point(field, place, at, typesetter);
        field.point(across, down, extend, typesetter);
        let caret = field.selection().start;
        return Some(select_bytes(
            field,
            granularity,
            (caret, caret),
            |f| f.select_word(typesetter),
            crate::entry::Field::select_line,
        ));
    }
    if let Some((editor, place)) = code_editor(root, id) {
        let (local, editor_place) = editor_local_place(place, at);
        let clicks = match granularity {
            SelectionGranularity::Caret | SelectionGranularity::Char => 1,
            SelectionGranularity::Word => 2,
            SelectionGranularity::Line => 3,
        };
        let (a, b) = editor.handle_pointer_press(local, editor_place, clicks, extend, typesetter);
        return Some(TextAnchor::Code(a, b));
    }
    if let Some((text, place, aligned)) = selectable_label(root, id) {
        return Some(press_static_text(
            text,
            place,
            aligned,
            at,
            granularity,
            extend,
        ));
    }
    let (rich, place, aligned) = selectable_rich_text(root, id)?;
    Some(press_static_text(
        rich,
        place,
        aligned,
        at,
        granularity,
        extend,
    ))
}

fn clamped_field_point(
    field: &mut crate::entry::Field,
    place: Framed,
    (x, y): (f32, f32),
    typesetter: &mut Typesetter,
) -> (f32, f32) {
    let gutter = field.gutter_width(typesetter);
    let raw_x = place.across(x);
    let raw_y = place.down(y);
    let local_x = if field.lines {
        (raw_x - gutter).max(0.0)
    } else {
        raw_x.clamp(0.0, place.width.max(0.0))
    };
    let local_y = if field.lines {
        raw_y.clamp(0.0, place.height.max(0.0))
    } else {
        raw_y
    };
    (local_x + field.scroll, local_y + field.scroll_down)
}

pub(crate) fn drag_text_widget<M>(
    root: &mut Node<M>,
    active: ActiveSelection,
    at: (f32, f32),
    typesetter: &mut Typesetter,
) {
    let id = active.node;
    if let Some((field, place)) = entry(root, id) {
        let (across, down) = clamped_field_point(field, place, at, typesetter);
        if active.granularity == SelectionGranularity::Caret {
            field.point(across, down, false, typesetter);
            return;
        }
        let mut target = (field, typesetter);
        drag_bytes(
            &mut target,
            active.granularity,
            active.anchor,
            |(f, ts)| f.word_span_at(across, down, ts),
            |(f, ts)| f.line_span_at(across, down, ts),
            |(f, _), a, b| f.set_selection(a, b),
            |(f, ts)| f.point(across, down, true, ts),
        );
        return;
    }
    if let Some((editor, place)) = code_editor(root, id) {
        let (local, editor_place) = editor_local_place(place, at);
        let anchor = match active.anchor {
            TextAnchor::Code(a, b) => (a, b),
            TextAnchor::Bytes(..) => (CodePos::default(), CodePos::default()),
        };
        editor.handle_pointer_drag(local, editor_place, active.granularity, anchor, typesetter);
        return;
    }
    if let Some((text, place, aligned)) = selectable_label(root, id) {
        drag_static_text(text, place, aligned, active, at);
        return;
    }
    if let Some((rich, place, aligned)) = selectable_rich_text(root, id) {
        drag_static_text(rich, place, aligned, active, at);
    }
}

pub(crate) fn tick_edge_scroll<M>(
    root: &mut Node<M>,
    active: &mut ActiveSelection,
    now: Instant,
    typesetter: &mut Typesetter,
    told: &mut Vec<M>,
) -> Option<Instant> {
    let dt = active.edged.map_or(0.0, |since| {
        now.saturating_duration_since(since).as_secs_f32()
    });
    let (has_room, moved) = scroll_field_edge(root, active, dt, typesetter)
        .or_else(|| scroll_editor_edge(root, active, dt, typesetter, told))
        .unwrap_or_else(|| scroll_ancestor_edge(root, active.node, active.pointer, dt));
    if !has_room {
        active.edged = None;
        return None;
    }
    active.edged = Some(now);
    if moved {
        drag_text_widget(root, *active, active.pointer, typesetter);
    }
    Some(now + EDGE_TICK)
}

fn scroll_field_edge<M>(
    root: &mut Node<M>,
    active: &ActiveSelection,
    dt: f32,
    typesetter: &mut Typesetter,
) -> Option<(bool, bool)> {
    let (field, place) = entry(root, active.node)?;
    if field.lines {
        let max_y = field.max_scroll_y(place.width, place.height, typesetter);
        if max_y <= 0.0 {
            return None;
        }
        let depth = outside_edge_depth(place.down(active.pointer.1), 0.0, place.height);
        let can_scroll =
            (depth < 0.0 && field.scroll_down > 0.0) || (depth > 0.0 && field.scroll_down < max_y);
        if !can_scroll {
            return Some((false, false));
        }
        let prev = field.scroll_down;
        field.scroll_down = (field.scroll_down + edge_scroll_delta(depth, dt)).clamp(0.0, max_y);
        return Some((true, field.scroll_down.to_bits() != prev.to_bits()));
    }
    let max_x = field.max_scroll_x(place.width, typesetter);
    let depth = outside_edge_depth(place.across(active.pointer.0), 0.0, place.width);
    let can_scroll = (depth < 0.0 && field.scroll > 0.0) || (depth > 0.0 && field.scroll < max_x);
    if !can_scroll {
        return Some((false, false));
    }
    let prev = field.scroll;
    field.scroll = (field.scroll + edge_scroll_delta(depth, dt)).clamp(0.0, max_x);
    Some((true, field.scroll.to_bits() != prev.to_bits()))
}

fn scroll_editor_edge<M>(
    root: &mut Node<M>,
    active: &ActiveSelection,
    dt: f32,
    typesetter: &mut Typesetter,
    told: &mut Vec<M>,
) -> Option<(bool, bool)> {
    let (editor, place) = code_editor(root, active.node)?;
    let local = (place.across(active.pointer.0), place.down(active.pointer.1));
    let editor_place = Place {
        x: 0.0,
        y: 0.0,
        width: place.width,
        height: place.height,
    };
    Some(editor.auto_scroll_edge(local, editor_place, dt, typesetter, told))
}

fn scroll_ancestor_edge<M>(
    root: &mut Node<M>,
    target: NodeId,
    pointer: (f32, f32),
    dt: f32,
) -> (bool, bool) {
    let mut ancestors = Vec::new();
    collect_ancestor_scrolls(root, target, &mut ancestors);
    for scroll_id in ancestors.into_iter().rev() {
        let Some((node, frame)) = find_mut(root, scroll_id, Frame::SURFACE) else {
            continue;
        };
        let Some(local) = frame.local(pointer) else {
            continue;
        };
        let Place { width, height, .. } = node.place;
        let Shown::Scroll(scrolled) = &mut node.shown else {
            continue;
        };
        if scrolled.paged.is_some() || scrolled.most <= 0.0 {
            continue;
        }
        let depth = match scrolled.axis {
            Axis::Down => {
                outside_edge_depth(local.1, scrolled.covered, height - scrolled.covered_bottom)
            }
            Axis::Across => outside_edge_depth(local.0, 0.0, width),
        };
        let can_scroll = (depth < 0.0 && scrolled.offset > 0.0)
            || (depth > 0.0 && scrolled.offset < scrolled.most);
        if !can_scroll {
            continue;
        }
        let prev = scrolled.offset;
        if dt > 0.0 {
            scrolled.glide = None;
            scrolled.offset =
                (scrolled.offset + edge_scroll_delta(depth, dt)).clamp(0.0, scrolled.most);
        }
        return (true, scrolled.offset.to_bits() != prev.to_bits());
    }
    (false, false)
}

fn collect_ancestor_scrolls<M>(node: &Node<M>, target: NodeId, out: &mut Vec<NodeId>) -> bool {
    if id_of(node) == Some(target) {
        return true;
    }
    let pushed = if matches!(node.shown, Shown::Scroll(_))
        && let Some(id) = id_of(node)
    {
        out.push(id);
        true
    } else {
        false
    };
    for child in &node.children {
        if node.shown.shows(child) && collect_ancestor_scrolls(child, target, out) {
            return true;
        }
    }
    if pushed {
        out.pop();
    }
    false
}

pub(crate) fn non_secret_selected_text<M>(root: &Node<M>, id: NodeId) -> Option<String> {
    let (node, _) = find(root, id, Frame::SURFACE)?;
    match &node.shown {
        Shown::Entry(field) => field.selected_text(),
        Shown::CodeEditor(editor) => editor.spec.handle.selected_text(),
        Shown::Label(text) if text.label.selectable => text.selected_text(),
        Shown::RichText(rich) if rich.spec.selectable => rich.selected_text(),
        _ => None,
    }
}

pub(crate) fn text_capabilities<M>(root: &Node<M>, id: NodeId) -> Option<TextCapabilities> {
    let (node, _) = find(root, id, Frame::SURFACE)?;
    match &node.shown {
        Shown::Entry(field) => Some(TextCapabilities {
            editable: !field.read_only,
            secret: field.secret,
            has_selection: !field.selection().is_empty(),
            is_empty: field.text.is_empty(),
        }),
        Shown::CodeEditor(editor) => {
            let state = editor.spec.handle.borrow();
            Some(TextCapabilities {
                editable: !editor.spec.read_only,
                secret: false,
                has_selection: state.buffer.selection().is_some(),
                is_empty: state.buffer.is_empty(),
            })
        }
        Shown::Label(text) if text.label.selectable => Some(TextCapabilities {
            editable: false,
            secret: false,
            has_selection: text.selected_range().is_some(),
            is_empty: text.label.text.is_empty(),
        }),
        Shown::RichText(rich) if rich.spec.selectable => Some(TextCapabilities {
            editable: false,
            secret: false,
            has_selection: rich.selected_range().is_some(),
            is_empty: rich.plain_text().is_empty(),
        }),
        _ => None,
    }
}

pub(crate) fn build_text_context_menu<M: Clone + 'static>(
    caps: TextCapabilities,
    id: NodeId,
    queue: &Rc<RefCell<Vec<(NodeId, TextAction)>>>,
) -> View<M> {
    let item = |label: String, action: TextAction, shortcut: &str, enabled: bool| {
        let queue = Rc::clone(queue);
        MenuItem::with_sink(
            label,
            Sink::Run(Rc::new(move || queue.borrow_mut().push((id, action)))),
        )
        .shortcut(shortcut)
        .enabled(enabled)
    };
    let mut edit = Vec::new();
    if caps.editable && !caps.secret && caps.has_selection {
        edit.push(item(tr!("cut"), TextAction::Cut, "<Control>x", true));
    }
    if !caps.secret && caps.has_selection {
        edit.push(item(tr!("copy"), TextAction::Copy, "<Control>c", true));
    }
    if caps.editable {
        edit.push(item(tr!("paste"), TextAction::Paste, "<Control>v", true));
    }
    let select = vec![item(
        tr!("select-all"),
        TextAction::SelectAll,
        "<Control>a",
        !caps.is_empty,
    )];
    crate::menu::menu([edit, select])
}

pub(crate) fn perform_text_action<M>(
    focus: &mut Focus,
    root: &mut Node<M>,
    id: NodeId,
    action: TextAction,
    told: &mut Vec<M>,
) -> Option<Clip> {
    focus.focus_silent(id);
    let (node, _) = find_mut(root, id, Frame::SURFACE)?;
    let clip = match (&mut node.shown, action) {
        (Shown::Entry(field), TextAction::Cut) => {
            let cut = field.cut_selection()?;
            edited(&node.handlers, &field.text, told);
            Some(Clip::Copy(cut))
        }
        (Shown::Entry(field), TextAction::Copy) => field.selected_text().map(Clip::Copy),
        (Shown::Entry(field), TextAction::Paste) => (!field.read_only)
            .then(|| entry_paste(&node.handlers, id, told))
            .flatten(),
        (Shown::Entry(field), TextAction::SelectAll) => {
            field.select_all();
            None
        }
        (Shown::CodeEditor(editor), TextAction::Cut) => editor.cut_selection(told).map(Clip::Copy),
        (Shown::CodeEditor(editor), TextAction::Copy) => {
            editor.spec.handle.selected_text().map(Clip::Copy)
        }
        (Shown::CodeEditor(editor), TextAction::Paste) => {
            (!editor.spec.read_only).then_some(Clip::Paste(id))
        }
        (Shown::CodeEditor(editor), TextAction::SelectAll) => {
            editor.select_all_text(told);
            None
        }
        (Shown::Label(text), TextAction::Copy) if text.label.selectable => {
            text.selected_text().map(Clip::Copy)
        }
        (Shown::Label(text), TextAction::SelectAll) if text.label.selectable => {
            text.select_all();
            None
        }
        (Shown::RichText(rich), TextAction::Copy) if rich.spec.selectable => {
            rich.selected_text().map(Clip::Copy)
        }
        (Shown::RichText(rich), TextAction::SelectAll) if rich.spec.selectable => {
            rich.select_all();
            None
        }
        _ => None,
    };
    node.sent.subtree_clean = false;
    focus.sync_primary(root, id);
    clip
}

pub(crate) fn middle_press_editable<M>(
    root: &mut Node<M>,
    at: (f32, f32),
    typesetter: &mut Typesetter,
) -> Option<NodeId> {
    let focusable = deepest(root, Frame::SURFACE, at, &|node| node.focusable());
    let id = framed_field(root, at, focusable).or(focusable)?;
    if let Some((field, place)) = entry(root, id) {
        if field.read_only {
            return None;
        }
        let (across, down) = field_point(field, place, at, typesetter);
        field.point(across, down, false, typesetter);
        return Some(id);
    }
    let (editor, place) = code_editor(root, id)?;
    if editor.spec.read_only {
        return None;
    }
    let local = (place.across(at.0), place.down(at.1));
    let editor_place = Place {
        x: 0.0,
        y: 0.0,
        width: place.width,
        height: place.height,
    };
    let _ = editor.handle_pointer_press(local, editor_place, 1, false, typesetter);
    Some(id)
}

pub(crate) fn clear_read_only_selections<M>(node: &mut Node<M>, except: Option<NodeId>) -> bool {
    if !node.holds.entry {
        return false;
    }
    let mut cleared = false;
    if id_of(node) != except {
        match &mut node.shown {
            Shown::Label(text) if text.label.selectable => {
                cleared |= text.clear_selection();
            }
            Shown::RichText(rich) if rich.spec.selectable => {
                cleared |= rich.clear_selection();
            }
            _ => {}
        }
    }
    for child in &mut node.children {
        cleared |= clear_read_only_selections(child, except);
    }
    if cleared {
        node.sent.subtree_clean = false;
    }
    cleared
}

pub(crate) fn text_widget_at<M>(root: &Node<M>, at: (f32, f32)) -> Option<NodeId> {
    let focusable = deepest(root, Frame::SURFACE, at, &|node| node.focusable());
    let id = match (framed_field(root, at, focusable), focusable) {
        (Some(field), _) => field,
        (None, Some(id)) => {
            let declined = deepest(root, Frame::SURFACE, at, &|node| {
                node.focusable()
                    || node
                        .handlers
                        .get()
                        .is_some_and(|h| h.focusable == Some(false))
            });
            if declined != Some(id) {
                return None;
            }
            id
        }
        (None, None) => return None,
    };
    text_capabilities(root, id).map(|_| id)
}

pub(crate) fn widget_scroll_signature<M>(root: &Node<M>, target: NodeId) -> Option<u64> {
    let (node, frame) = find(root, target, Frame::SURFACE)?;
    let (own_x, own_y) = match &node.shown {
        Shown::Entry(field) => (field.scroll, field.scroll_down),
        Shown::CodeEditor(editor) => editor.scroll_offset(),
        _ => (0.0, 0.0),
    };
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for bits in [
        frame.x.to_bits(),
        frame.y.to_bits(),
        own_x.to_bits(),
        own_y.to_bits(),
    ] {
        hash ^= u64::from(bits);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    Some(hash)
}
