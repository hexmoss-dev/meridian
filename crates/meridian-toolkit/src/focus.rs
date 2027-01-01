//! The keyboard's focus on a surface's views: the view keys go to first,
//! then the views it is in, moved by Tab and by presses; Enter and Space
//! press it, and a text field with it is typed in.

mod keys;
mod query;
mod text;
#[cfg(test)]
mod text_tests;
mod touch;
#[cfg(test)]
pub(crate) mod touch_tests;

use std::time::Instant;

use meridian_canvas::NodeId;
use meridian_text::Typesetter;

#[cfg(test)]
use self::keys::step_to;
use self::keys::{edited, entry_paste};
pub(crate) use self::query::{
    Framed, activate_step_read, awaits_drawing, code_editor, custom_ime_of, entry, framed_field,
    mark_entry_awaits, read_step_target, sibling_entry_of,
};
use self::query::{
    autofocused, collect_modals, field_point, holding, is_inline_field_control, mark, modal,
    pressable_control_at, reveal, scope, selectable_label, selectable_rich_text, take_asked,
    take_focused,
};
pub(crate) use self::text::{
    SelectionGranularity, TextAction, build_text_context_menu, edge_scroll_delta,
    outside_edge_depth, text_capabilities,
};
#[cfg(test)]
pub(crate) use self::touch::build_touch_bar_view;
pub(crate) use self::touch::{
    CARET_DROP_Y, HANDLE_RADIUS, HandleKind, TouchBarAction, TouchBarLayout, TouchConsume,
    VisibleHandle,
};
use crate::{
    entry::{Composed, Field, Secret},
    input::{DOUBLE_CLICK, Frame, POINTER_NEAR, Pressed, deepest, find, find_mut, id_of},
    tree::{Node, Place, Shown},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Clip {
    Paste(NodeId),
    PastePrimary(NodeId),
    Copy(String),
    Primary(String),
}

#[derive(Debug, Default)]
pub(crate) struct Focus {
    node: Option<NodeId>,
    visible: bool,
    keyboard: bool,
    spaced: Option<NodeId>,
    selecting: Option<text::ActiveSelection>,
    clicked: Option<(NodeId, Instant, (f32, f32), u8)>,
    last_primary: Option<String>,
    pending_primary: Option<String>,
    within: Vec<NodeId>,
    visible_within: Vec<NodeId>,
    revealing: bool,
    modals: Vec<(NodeId, Option<NodeId>)>,
    fallback_field: Option<NodeId>,
    touch: touch::TouchSelection,
    pub(crate) pressed: Pressed,
}

impl Focus {
    pub(crate) fn keyboard(&mut self, on: bool) {
        self.keyboard = on;
        self.spaced = None;
        if !on {
            self.selecting = None;
            self.touch.clear();
        }
    }

    pub(crate) fn focused(&self) -> Option<NodeId> {
        self.node.filter(|_| self.keyboard)
    }

    pub(crate) fn has_keyboard(&self) -> bool {
        self.keyboard
    }

    pub(crate) fn show(&mut self) {
        self.visible = true;
    }

    pub(crate) fn focus_on(&mut self, id: NodeId) {
        self.node = Some(id);
        self.fallback_field = None;
        self.visible = true;
        self.revealing = true;
    }

    pub(crate) fn focus_silent(&mut self, id: NodeId) {
        self.node = Some(id);
        self.visible = false;
    }

    pub(crate) fn select_at<M>(
        &mut self,
        root: &mut Node<M>,
        id: NodeId,
        at: (f32, f32),
        granularity: SelectionGranularity,
        (extend, selects): (bool, bool),
        typesetter: &mut Typesetter,
    ) -> bool {
        let Some(anchor) = text::press_text_widget(root, id, at, granularity, extend, typesetter)
        else {
            self.selecting = None;
            return false;
        };
        self.selecting = selects.then_some(text::ActiveSelection {
            node: id,
            granularity,
            anchor,
            pointer: at,
            edged: None,
        });
        self.sync_primary(root, id);
        true
    }

    pub(crate) fn pressed<M>(
        &mut self,
        root: &mut Node<M>,
        at: (f32, f32),
        selects: bool,
        extend: bool,
        time: Instant,
        typesetter: &mut Typesetter,
    ) -> bool {
        if selects {
            self.touch.dismiss_on_non_touch();
            if crate::input::code_editor_bar_at(root, at) {
                self.selecting = None;
                return false;
            }
        }
        let focusable = deepest(root, Frame::SURFACE, at, &|node| node.focusable());
        let accessory_field = focusable
            .filter(|&id| {
                find(root, id, Frame::SURFACE)
                    .is_some_and(|(node, _)| is_inline_field_control(node))
            })
            .and_then(|id| sibling_entry_of(root, id));
        let id = match (
            accessory_field.or_else(|| framed_field(root, at, focusable)),
            focusable,
        ) {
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
                    text::clear_read_only_selections(root, None);
                    self.selecting = None;
                    return false;
                }
                id
            }
            (None, None) => {
                text::clear_read_only_selections(root, None);
                self.selecting = None;
                return false;
            }
        };
        text::clear_read_only_selections(root, Some(id));
        let extend = extend && self.node == Some(id);
        self.node = Some(id);
        self.fallback_field = None;
        self.visible = false;
        if text::text_capabilities(root, id).is_some() {
            if pressable_control_at(root, at, id) {
                self.selecting = None;
                return false;
            }
            let clicks = next_click_count(&mut self.clicked, id, extend, selects, time, at);
            let granularity = text::granularity_for_clicks(clicks, extend);
            return self.select_at(root, id, at, granularity, (extend, selects), typesetter);
        }
        self.selecting = None;
        custom_ime_of(root, id).is_some()
    }

    pub(crate) fn pointed<M>(
        &mut self,
        root: &mut Node<M>,
        at: (f32, f32),
        typesetter: &mut Typesetter,
    ) {
        let Some(active) = &mut self.selecting else {
            return;
        };
        active.pointer = at;
        let snapshot = *active;
        text::drag_text_widget(root, snapshot, at, typesetter);
        self.sync_primary(root, snapshot.node);
    }

    pub(crate) fn tick<M>(
        &mut self,
        root: &mut Node<M>,
        now: Instant,
        typesetter: &mut Typesetter,
        told: &mut Vec<M>,
    ) -> Option<Instant> {
        let touch_wake = self.tick_touch(root, now, typesetter);
        let edge_wake = if let Some(active) = self.selecting.as_mut() {
            let wake = text::tick_edge_scroll(root, active, now, typesetter, told);
            let node = active.node;
            self.sync_primary(root, node);
            self.refresh_touch_loupe(root, typesetter);
            wake
        } else {
            None
        };
        touch_wake.into_iter().chain(edge_wake).min()
    }

    pub(crate) fn middle_pressed<M>(
        &mut self,
        root: &mut Node<M>,
        at: (f32, f32),
        typesetter: &mut Typesetter,
    ) -> Option<NodeId> {
        self.touch.dismiss_on_non_touch();
        if crate::input::code_editor_bar_at(root, at) {
            return None;
        }
        let id = text::middle_press_editable(root, at, typesetter)?;
        text::clear_read_only_selections(root, Some(id));
        self.node = Some(id);
        self.visible = false;
        self.selecting = None;
        Some(id)
    }

    pub(crate) fn perform_text_action<M>(
        &mut self,
        root: &mut Node<M>,
        id: NodeId,
        action: TextAction,
        told: &mut Vec<M>,
    ) -> Option<Clip> {
        text::perform_text_action(self, root, id, action, told)
    }

    pub(crate) fn sync_primary<M>(&mut self, root: &Node<M>, id: NodeId) {
        let Some(selected) = text::non_secret_selected_text(root, id) else {
            self.last_primary = None;
            return;
        };
        if selected.is_empty() {
            self.last_primary = None;
            return;
        }
        if self.last_primary.as_deref() == Some(selected.as_str()) {
            return;
        }
        self.last_primary = Some(selected.clone());
        self.pending_primary = Some(selected);
    }

    pub(crate) fn take_primary(&mut self) -> Option<String> {
        self.pending_primary.take()
    }

    pub(crate) fn let_go(&mut self) {
        self.selecting = None;
    }

    pub(crate) fn paste<M>(
        &mut self,
        root: &mut Node<M>,
        id: NodeId,
        pasted: &Secret,
        told: &mut Vec<M>,
    ) {
        self.touch.on_typing();
        self.settle(root);
        if self.node != Some(id) {
            return;
        }
        if let Some((node, _)) = find_mut(root, id, Frame::SURFACE) {
            match &mut node.shown {
                Shown::Entry(field) => {
                    if field.paste(pasted) {
                        edited(&node.handlers, &field.text, told);
                    }
                }
                Shown::CodeEditor(editor) => editor.handle_paste(pasted, told),
                _ => {}
            }
        }
    }

    pub(crate) fn compose<M>(&mut self, root: &mut Node<M>, composed: Composed, told: &mut Vec<M>) {
        if composed.commit.is_some() || composed.preedit.is_some() || composed.delete != (0, 0) {
            self.touch.on_typing();
        }
        self.settle(root);
        let Some((node, _)) = self.node.and_then(|id| find_mut(root, id, Frame::SURFACE)) else {
            return;
        };
        match &mut node.shown {
            Shown::Entry(field) => {
                if field.compose(composed) {
                    edited(&node.handlers, &field.text, told);
                }
            }
            Shown::CodeEditor(editor) => editor.handle_compose(composed, told),
            _ => {}
        }
    }

    pub(crate) fn field<'a, M>(
        &self,
        root: &'a mut Node<M>,
    ) -> Option<(NodeId, &'a mut Field, Framed)> {
        let id = self.node.filter(|_| self.keyboard)?;
        entry(root, id).map(|(field, place)| (id, field, place))
    }

    pub(crate) fn code_editor<'a, M>(
        &self,
        root: &'a mut Node<M>,
    ) -> Option<(
        NodeId,
        &'a mut crate::code_editor::CodeEditorNode<M>,
        Framed,
    )> {
        let id = self.node.filter(|_| self.keyboard)?;
        code_editor(root, id).map(|(editor, place)| (id, editor, place))
    }

    pub(crate) fn custom_ime<M>(
        &self,
        root: &mut Node<M>,
    ) -> Option<(NodeId, crate::view::DirectIme, Framed)> {
        let id = self.node.filter(|_| self.keyboard)?;
        custom_ime_of(root, id).map(|(ime, place)| (id, ime, place))
    }

    fn settle<M>(&mut self, root: &mut Node<M>) {
        let before = self.node;
        let mut asked = None;
        take_asked(root, &mut asked);
        let mut typing = false;
        if let Some((id, at_end)) = asked {
            self.node = Some(id);
            self.spaced = None;
            typing = at_end;
        }
        self.sync_modals(root, asked.is_some());
        let scope = scope(root);
        if let Some(id) = self.node {
            let mut path = Vec::new();
            let held = holding(scope, id, &mut path);
            let blocked = !held || path.iter().any(|node| node.handlers.insensitive());
            if blocked {
                let fallback = held
                    .then(|| sibling_entry_of(scope, id))
                    .flatten()
                    .or_else(|| self.fallback_field.take())
                    .filter(|&field| {
                        let mut field_path = Vec::new();
                        holding(scope, field, &mut field_path)
                            && !field_path.iter().any(|node| node.handlers.insensitive())
                    });
                self.node = fallback;
                self.spaced = None;
            } else {
                self.fallback_field = None;
            }
        }
        if self.node.is_none() {
            self.node = autofocused(scope).or_else(|| take_focused(scope));
            // A surface's first focus shows when the keyboard brought it.
            if before.is_some() {
                self.visible = false;
            }
        }
        if !typing {
            self.select_taken(root, before);
        }
    }

    fn sync_modals<M>(&mut self, root: &Node<M>, asked: bool) {
        let mut live = Vec::new();
        collect_modals(root, &mut live);

        let mut restored = None;
        while self.modals.last().is_some_and(|(id, _)| !live.contains(id)) {
            if let Some((_, saved)) = self.modals.pop() {
                restored = saved.or(restored);
            }
        }

        let mut index = 0;
        while index < self.modals.len() {
            if live.contains(&self.modals[index].0) {
                index += 1;
                continue;
            }
            let (_, saved) = self.modals.remove(index);
            if let Some(above) = self.modals.get_mut(index) {
                above.1 = saved.or(above.1);
            }
        }

        if let Some(active_id) = modal(root).and_then(id_of) {
            if let Some(pos) = self.modals.iter().position(|(id, _)| *id == active_id) {
                while self.modals.len() > pos + 1 {
                    if let Some((_, saved)) = self.modals.pop() {
                        restored = saved.or(restored);
                    }
                }
            } else {
                self.modals.push((active_id, restored.take().or(self.node)));
            }
        }

        if !asked && let Some(saved) = restored {
            self.node = Some(saved);
        }
    }

    fn select_taken<M>(&self, root: &mut Node<M>, before: Option<NodeId>) {
        if let Some(id) = self.node.filter(|&id| Some(id) != before)
            && let Some((field, _)) = entry(root, id)
        {
            field.select_focused();
        }
    }

    pub(crate) fn allocate<M>(
        &mut self,
        root: &mut Node<M>,
        place: Place,
        typesetter: &mut Typesetter,
    ) {
        let revealed = self.node.filter(|_| std::mem::take(&mut self.revealing));
        if let Some(id) = revealed {
            reveal(root, id, true);
        }
        root.allocate_root(place, typesetter);
        // One in no scroll view would go on asking.
        if let Some(id) = revealed {
            reveal(root, id, false);
        }
    }

    pub(crate) fn mark<M>(&mut self, root: &mut Node<M>) {
        self.settle(root);
        let focused = self.node.filter(|_| self.keyboard);
        mark(root, focused, self.visible, false);
    }

    pub(crate) fn tell<M>(&mut self, root: &mut Node<M>, told: &mut Vec<M>) -> bool {
        let was = self.node;
        self.settle(root);
        let mut came = Vec::new();
        let mut within = Vec::new();
        let mut visible_within = Vec::new();
        let mut path = Vec::new();
        if let Some(id) = self.node.filter(|_| self.keyboard) {
            holding(root, id, &mut path);
        }
        for node in path {
            let handlers = node.handlers.get();
            let reads = handlers.is_some_and(|h| {
                h.focus.is_some() || (h.read.is_some() && matches!(node.shown, Shown::Entry(_)))
            });
            if let Some(id) = id_of(node).filter(|_| reads) {
                within.push(id);
                if !self.within.contains(&id) {
                    came.extend(
                        handlers
                            .and_then(|h| h.focus.as_ref())
                            .map(|focused| focused(true)),
                    );
                }
            }
            let tracks_visible = self.visible
                && handlers.is_some_and(|h| h.run.as_deref().is_some_and(|r| r.focus.is_some()));
            if let Some(id) = id_of(node).filter(|_| tracks_visible) {
                visible_within.push(id);
                if !self.visible_within.contains(&id)
                    && let Some(run_focus) = handlers
                        .and_then(|h| h.run.as_deref())
                        .and_then(|r| r.focus.as_ref())
                {
                    run_focus(true);
                }
            }
        }
        for &id in self.within.iter().filter(|id| !within.contains(id)) {
            if let Some((node, _)) = find_mut(root, id, Frame::SURFACE) {
                told.extend(
                    node.handlers
                        .get()
                        .and_then(|h| h.focus.as_ref())
                        .map(|focused| focused(false)),
                );
                told.extend(node.read_field());
            }
        }
        for &id in self
            .visible_within
            .iter()
            .filter(|id| !visible_within.contains(id))
        {
            if let Some((node, _)) = find_mut(root, id, Frame::SURFACE)
                && let Some(run_focus) = node
                    .handlers
                    .get()
                    .and_then(|h| h.run.as_deref())
                    .and_then(|r| r.focus.as_ref())
            {
                run_focus(false);
            }
        }
        told.append(&mut came);
        self.within = within;
        self.visible_within = visible_within;
        if let Some(id) = self.node
            && let Some((editor, _)) = code_editor(root, id)
        {
            editor.emit_callbacks(told);
        }
        self.node != was
    }
}

const OCCLUSION_CLEARANCE: f32 = 16.0;

pub(crate) fn scroll_focused_clear_of_occlusion<M>(
    root: &mut Node<M>,
    focused: NodeId,
    occluded: meridian_canvas::Rect,
    typesetter: &mut Typesetter,
) -> (bool, bool) {
    let Some((field_rect, is_text)) = find(root, focused, Frame::SURFACE).map(|(node, frame)| {
        let is_text = matches!(node.shown, Shown::Entry(_) | Shown::CodeEditor(_))
            || node
                .handlers
                .get()
                .and_then(|h| h.direct.as_deref())
                .and_then(|d| d.ime.as_ref())
                .is_some();
        let rect = meridian_canvas::Rect {
            x: frame.x,
            y: frame.y,
            width: node.place.width * frame.scale,
            height: node.place.height * frame.scale,
        };
        (rect, is_text)
    }) else {
        return (true, false);
    };
    if !is_text {
        return (true, false);
    }
    let overlaps = |rect: meridian_canvas::Rect| {
        rect.x < occluded.x + occluded.width
            && rect.x + rect.width > occluded.x
            && rect.y < occluded.y + occluded.height
            && rect.y + rect.height + OCCLUSION_CLEARANCE > occluded.y
    };
    if !overlaps(field_rect) {
        return (true, false);
    }
    let mut ancestors = Vec::new();
    if !holding(root, focused, &mut ancestors) {
        return (false, false);
    }
    let scroller_ids: Vec<NodeId> = ancestors
        .iter()
        .rev()
        .filter_map(|node| {
            matches!(&node.shown, Shown::Scroll(s) if s.axis == crate::view::Axis::Down)
                .then(|| id_of(node))
                .flatten()
        })
        .collect();
    let mut current = field_rect;
    let mut any_scrolled = false;
    for scroller_id in scroller_ids {
        let needed = (current.y + current.height + OCCLUSION_CLEARANCE) - occluded.y;
        if needed <= 0.0 {
            break;
        }
        let Some((container, frame)) = find_mut(root, scroller_id, Frame::SURFACE) else {
            continue;
        };
        let Shown::Scroll(scrolled) = &mut container.shown else {
            continue;
        };
        let available = (scrolled.most - scrolled.offset).max(0.0);
        let top_room = (current.y - (frame.y + scrolled.covered)).max(0.0);
        let step = needed.min(available).min(top_room);
        if step > 0.5 {
            scrolled.cancel_glide();
            scrolled.offset = (scrolled.offset + step).clamp(0.0, scrolled.most);
            any_scrolled = true;
            current.y -= step;
        }
    }
    if any_scrolled {
        let root_place = root.place;
        root.allocate_root(root_place, typesetter);
        if let Some((node, frame)) = find(root, focused, Frame::SURFACE) {
            current = meridian_canvas::Rect {
                x: frame.x,
                y: frame.y,
                width: node.place.width * frame.scale,
                height: node.place.height * frame.scale,
            };
        }
    }
    (!overlaps(current), any_scrolled)
}

fn next_click_count(
    slot: &mut Option<(NodeId, Instant, (f32, f32), u8)>,
    id: NodeId,
    extend: bool,
    selects: bool,
    time: Instant,
    at: (f32, f32),
) -> u8 {
    let prev = slot.take();
    if extend || !selects {
        return 1;
    }
    let count = prev
        .filter(|&(clicked, when, (from_x, from_y), _)| {
            clicked == id
                && time.saturating_duration_since(when) <= DOUBLE_CLICK
                && f32::hypot(at.0 - from_x, at.1 - from_y) <= POINTER_NEAR
        })
        .map_or(1, |(_, _, _, prev_count)| (prev_count % 3) + 1);
    *slot = Some((id, time, at, count));
    count
}

#[cfg(test)]
mod tests;
