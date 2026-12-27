//! Touch text selection, draggable caret and selection handles, floating touch
//! action pill bar layout, and compositor glass loupe coordinates.

mod bar;
mod geometry;

use std::time::Instant;

use meridian_canvas::{NodeId, Rect};
use meridian_style::Style;
use meridian_text::Typesetter;

#[cfg(test)]
pub(crate) use self::bar::build_touch_bar_view;
pub(crate) use self::bar::{TouchBarAction, TouchBarLayout};
use self::bar::{layout_touch_bar, touch_bar_actions};
pub(crate) use self::geometry::{CARET_DROP_Y, HANDLE_RADIUS, HandleKind, VisibleHandle};
use self::geometry::{
    SelectionGeometry, active_loupe, anchor_visible, build_handle, prepare_handle_drag,
    rect_contains, selection_geometry, settle_caret_scroll,
};
use super::{
    Clip, Focus,
    text::{
        self, ActiveSelection, SelectionGranularity, TextAction, TextCapabilities,
        text_capabilities, text_widget_at, widget_scroll_signature,
    },
};
use crate::{
    haptics::Haptic,
    input::{DOUBLE_CLICK, LONG_PRESS, TOUCH_NEAR, has_custom_touch_long_press},
    navigation::CAPSULE_ROOM,
    tree::Node,
    view::Finger,
};

const DOUBLE_TAP_REACH: f32 = 48.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TouchConsume {
    Consumed,
    PassThrough,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum TouchMode {
    #[default]
    Idle,
    Caret {
        show_bar: bool,
    },
    Selection {
        show_bar: bool,
    },
}

#[derive(Debug, Clone, Copy)]
enum TouchGesture {
    PendingTap {
        finger: Finger,
        node: NodeId,
        from: (f32, f32),
        at: (f32, f32),
        since: Instant,
        long_press: Option<Instant>,
    },
    WordDrag {
        finger: Finger,
        node: NodeId,
    },
    HandleDrag {
        finger: Finger,
        node: NodeId,
        kind: HandleKind,
        grab_offset: (f32, f32),
        from: (f32, f32),
        moved: bool,
    },
    BarPress {
        finger: Finger,
        node: NodeId,
        action: TextAction,
        rect: Rect,
        at: (f32, f32),
    },
}

#[derive(Debug, Default)]
pub(crate) struct TouchSelection {
    target: Option<NodeId>,
    mode: TouchMode,
    gesture: Option<TouchGesture>,
    last_tap: Option<(NodeId, Instant, (f32, f32))>,
    loupe: Option<(f64, f64, f64)>,
    scroll_sig: Option<u64>,
    viewport: Option<Rect>,
    cached_handles: Vec<VisibleHandle>,
    cached_bar: Option<TouchBarLayout>,
    felt: Vec<Haptic>,
    cancelled_finger: Option<Finger>,
}

impl TouchSelection {
    pub(crate) fn clear(&mut self) {
        self.target = None;
        self.mode = TouchMode::Idle;
        self.gesture = None;
        self.loupe = None;
        self.scroll_sig = None;
        self.cached_handles.clear();
        self.cached_bar = None;
    }

    pub(crate) fn dismiss_on_non_touch(&mut self) {
        self.last_tap = None;
        self.clear();
    }

    pub(crate) fn on_scroll(&mut self) {
        if matches!(
            self.gesture,
            Some(TouchGesture::WordDrag { .. } | TouchGesture::HandleDrag { .. })
        ) {
            return;
        }
        match self.mode {
            TouchMode::Caret { .. } => {
                self.target = None;
                self.mode = TouchMode::Idle;
                self.scroll_sig = None;
                self.cached_handles.clear();
                self.cached_bar = None;
            }
            TouchMode::Selection { ref mut show_bar } => {
                *show_bar = false;
                self.cached_bar = None;
            }
            TouchMode::Idle => {}
        }
    }

    pub(crate) fn on_typing(&mut self) {
        self.clear();
    }

    pub(crate) fn set_viewport(&mut self, viewport: Rect) {
        if viewport.width > 0.0 && viewport.height > 0.0 {
            self.viewport = Some(viewport);
        }
    }

    pub(crate) fn loupe(&self) -> Option<(f64, f64, f64)> {
        self.loupe
    }

    pub(crate) fn visible_handles(&self) -> &[VisibleHandle] {
        &self.cached_handles
    }

    pub(crate) fn bar_layout(&self) -> Option<&TouchBarLayout> {
        self.cached_bar.as_ref()
    }

    pub(crate) fn pressed_bar_action(&self) -> Option<TextAction> {
        match self.gesture {
            Some(TouchGesture::BarPress {
                action, rect, at, ..
            }) if rect_contains(rect, at) => Some(action),
            _ => None,
        }
    }

    pub(crate) fn take_felt(&mut self) -> Vec<Haptic> {
        std::mem::take(&mut self.felt)
    }

    pub(crate) fn take_cancelled_finger(&mut self) -> Option<Finger> {
        self.cancelled_finger.take()
    }

    pub(crate) fn is_dragging(&self) -> bool {
        matches!(
            self.gesture,
            Some(TouchGesture::WordDrag { .. } | TouchGesture::HandleDrag { .. })
        )
    }

    pub(crate) fn sync_layout<M>(
        &mut self,
        root: &mut Node<M>,
        focused: Option<NodeId>,
        typesetter: &mut Typesetter,
        style: Option<&Style>,
    ) -> Option<Node<()>> {
        let Some(id) = self.target else {
            self.cached_handles.clear();
            self.cached_bar = None;
            return None;
        };
        if focused != Some(id) {
            self.clear();
            return None;
        }
        let Some(caps) = text_capabilities(root, id) else {
            self.clear();
            return None;
        };
        if !self.is_dragging() {
            let sig = widget_scroll_signature(root, id);
            if self.scroll_sig.is_some() && sig != self.scroll_sig {
                self.on_scroll();
                self.scroll_sig = sig;
                self.target?;
            } else {
                self.scroll_sig = sig;
            }
        }
        let Some(geom) = selection_geometry(root, id, self.viewport, typesetter) else {
            self.cached_handles.clear();
            self.cached_bar = None;
            return None;
        };
        self.update_cached_handles(geom, caps);
        self.update_cached_bar(id, geom, caps, typesetter, style)
    }

    fn update_cached_handles(&mut self, geom: SelectionGeometry, caps: TextCapabilities) {
        self.cached_handles.clear();
        if matches!(self.gesture, Some(TouchGesture::WordDrag { .. })) {
            return;
        }
        match self.mode {
            TouchMode::Caret { .. } if caps.editable && !caps.has_selection => {
                if let Some(caret) = geom.caret
                    && anchor_visible(caret, geom.clip)
                {
                    self.cached_handles
                        .push(build_handle(HandleKind::Caret, caret));
                }
            }
            TouchMode::Selection { .. } if caps.has_selection => {
                if let Some((start, end)) = geom.endpoints {
                    if anchor_visible(start, geom.clip) {
                        self.cached_handles
                            .push(build_handle(HandleKind::Start, start));
                    }
                    if anchor_visible(end, geom.clip) {
                        self.cached_handles.push(build_handle(HandleKind::End, end));
                    }
                }
            }
            _ => {}
        }
    }

    fn update_cached_bar(
        &mut self,
        id: NodeId,
        geom: SelectionGeometry,
        caps: TextCapabilities,
        typesetter: &mut Typesetter,
        style: Option<&Style>,
    ) -> Option<Node<()>> {
        let show_bar = match self.mode {
            TouchMode::Caret { show_bar } if caps.editable => show_bar,
            TouchMode::Selection { show_bar } if caps.has_selection => show_bar,
            _ => false,
        };
        if !show_bar || self.is_dragging() {
            self.cached_bar = None;
            return None;
        }
        let actions = touch_bar_actions(caps);
        if actions.is_empty() {
            self.cached_bar = None;
            return None;
        }
        let viewport = self.viewport.unwrap_or(geom.clip);
        let (bar_node, bar_layout) =
            layout_touch_bar(id, &actions, geom.bounds, viewport, typesetter, style);
        self.cached_bar = Some(bar_layout);
        Some(bar_node)
    }

    fn hit_bar(&self, at: (f32, f32)) -> Option<(NodeId, TextAction, Rect)> {
        let bar = self.cached_bar.as_ref()?;
        let pad_y = ((crate::input::TOUCH_MIN_TARGET - bar.rect.height) / 2.0).max(0.0);
        let bar_hit = Rect {
            x: bar.rect.x,
            y: bar.rect.y - pad_y,
            width: bar.rect.width,
            height: bar.rect.height + pad_y * 2.0,
        };
        if !rect_contains(bar_hit, at) {
            return None;
        }
        let (idx, button) = bar
            .actions
            .iter()
            .enumerate()
            .find(|(_, item)| {
                rect_contains(
                    Rect {
                        x: item.rect.x,
                        y: bar_hit.y,
                        width: item.rect.width,
                        height: bar_hit.height,
                    },
                    at,
                )
            })
            .or_else(|| {
                bar.actions.iter().enumerate().min_by(|(_, a), (_, b)| {
                    let da = (at.0 - (a.rect.x + a.rect.width * 0.5)).abs();
                    let db = (at.0 - (b.rect.x + b.rect.width * 0.5)).abs();
                    da.total_cmp(&db)
                })
            })?;
        // Cover the capsule padding and inter-button gap contiguously so minor
        // finger drift inside the bar does not miss or dismiss the action.
        let left = if idx == 0 {
            bar.rect.x
        } else {
            button.rect.x - CAPSULE_ROOM * 0.5
        };
        let right = if idx + 1 == bar.actions.len() {
            bar.rect.x + bar.rect.width
        } else {
            button.rect.x + button.rect.width + CAPSULE_ROOM * 0.5
        };
        let hit_rect = Rect {
            x: left,
            y: bar_hit.y,
            width: (right - left).max(0.0),
            height: bar_hit.height,
        };
        Some((bar.node, button.action, hit_rect))
    }

    fn hit_handle(&self, at: (f32, f32)) -> Option<VisibleHandle> {
        self.cached_handles
            .iter()
            .copied()
            .filter(|handle| rect_contains(handle.hit, at))
            .min_by(|a, b| {
                let da = f32::hypot(at.0 - a.center.0, at.1 - a.center.1);
                let db = f32::hypot(at.0 - b.center.0, at.1 - b.center.1);
                da.total_cmp(&db)
            })
    }

    fn is_double_tap(&self, node: NodeId, at: (f32, f32), time: Instant) -> bool {
        self.last_tap
            .is_some_and(|(prev_node, prev_time, prev_at)| {
                prev_node == node
                    && time.saturating_duration_since(prev_time) <= DOUBLE_CLICK
                    && f32::hypot(at.0 - prev_at.0, at.1 - prev_at.1) <= DOUBLE_TAP_REACH
            })
    }
}

impl Focus {
    pub(crate) fn set_touch_viewport(&mut self, viewport: Rect) {
        self.touch.set_viewport(viewport);
    }

    pub(crate) fn text_loupe(&self) -> Option<(f64, f64, f64)> {
        self.touch.loupe()
    }

    pub(crate) fn touch_handles(&self) -> &[VisibleHandle] {
        self.touch.visible_handles()
    }

    pub(crate) fn touch_bar(&self) -> Option<&TouchBarLayout> {
        self.touch.bar_layout()
    }

    pub(crate) fn touch_bar_pressed(&self) -> Option<TextAction> {
        self.touch.pressed_bar_action()
    }

    pub(crate) fn take_touch_felt(&mut self) -> Vec<Haptic> {
        self.touch.take_felt()
    }

    pub(crate) fn take_cancelled_finger(&mut self) -> Option<Finger> {
        self.touch.take_cancelled_finger()
    }

    pub(crate) fn on_scroll(&mut self) {
        self.touch.on_scroll();
    }

    pub(crate) fn dismiss_touch(&mut self) {
        self.let_go();
        self.touch.dismiss_on_non_touch();
    }

    pub(crate) fn touch_scroll_signature<M>(&self, root: &Node<M>) -> Option<u64> {
        let id = self.touch.target?;
        widget_scroll_signature(root, id)
    }

    pub(crate) fn refresh_touch_scroll_after_draw<M>(
        &mut self,
        root: &Node<M>,
        pre_draw: Option<u64>,
    ) {
        let Some(id) = self.touch.target else {
            return;
        };
        if self.touch.is_dragging() {
            return;
        }
        let post_draw = widget_scroll_signature(root, id);
        if self.touch.scroll_sig.is_some() && self.touch.scroll_sig != pre_draw {
            self.touch.on_scroll();
            self.touch.scroll_sig = post_draw;
        } else if post_draw != pre_draw {
            self.touch.scroll_sig = post_draw;
        }
    }

    pub(crate) fn sync_touch_layout<M>(
        &mut self,
        root: &mut Node<M>,
        typesetter: &mut Typesetter,
        style: Option<&Style>,
    ) -> Option<Node<()>> {
        self.touch.sync_layout(root, self.node, typesetter, style)
    }

    pub(crate) fn touch_down<M>(
        &mut self,
        root: &mut Node<M>,
        finger: Finger,
        at: (f32, f32),
        time: Instant,
        typesetter: &mut Typesetter,
        style: Option<&Style>,
    ) -> TouchConsume {
        let _ = self.sync_touch_layout(root, typesetter, style);
        if let Some((node, action, rect)) = self.touch.hit_bar(at) {
            self.touch.gesture = Some(TouchGesture::BarPress {
                finger,
                node,
                action,
                rect,
                at,
            });
            return TouchConsume::Consumed;
        }
        let tapped = text_widget_at(root, at);
        let hit_handle = self.touch.hit_handle(at);
        // Let a quick second tap on the text line trigger word selection instead
        // of grabbing the caret handle that appeared after the first tap.
        let caret_line_double_tap = tapped.is_some_and(|id| {
            self.touch.is_double_tap(id, at, time)
                && hit_handle.is_none_or(|handle| {
                    handle.kind == HandleKind::Caret
                        && at.1 <= handle.anchor.top + handle.anchor.height + 2.0
                })
        });
        if caret_line_double_tap && let Some(id) = tapped {
            self.touch.last_tap = None;
            self.begin_touch_word_drag(root, finger, id, at, typesetter);
            return TouchConsume::Consumed;
        }
        if let Some(handle) = hit_handle
            && let Some(node) = self.touch.target
        {
            self.begin_handle_drag(root, finger, node, handle, at, typesetter);
            return TouchConsume::Consumed;
        }
        self.touch.cached_bar = None;
        self.touch.loupe = None;
        self.touch.mode = TouchMode::Idle;
        self.touch.target = None;
        self.touch.cached_handles.clear();
        self.touch.gesture = tapped.map(|node| {
            let long_press = (!has_custom_touch_long_press(root, at)).then_some(time + LONG_PRESS);
            TouchGesture::PendingTap {
                finger,
                node,
                from: at,
                at,
                since: time,
                long_press,
            }
        });
        TouchConsume::PassThrough
    }

    pub(crate) fn touch_moved<M>(
        &mut self,
        root: &mut Node<M>,
        finger: Finger,
        at: (f32, f32),
        typesetter: &mut Typesetter,
    ) -> TouchConsume {
        match self.touch.gesture {
            Some(TouchGesture::BarPress {
                finger: f,
                at: ref mut cur,
                ..
            }) if f == finger => {
                *cur = at;
                TouchConsume::Consumed
            }
            Some(TouchGesture::WordDrag { finger: f, node }) if f == finger => {
                self.pointed(root, at, typesetter);
                self.touch.loupe = active_loupe(root, node, typesetter);
                TouchConsume::Consumed
            }
            Some(TouchGesture::HandleDrag {
                finger: f,
                node,
                grab_offset,
                from,
                ref mut moved,
                ..
            }) if f == finger => {
                if f32::hypot(at.0 - from.0, at.1 - from.1) > TOUCH_NEAR {
                    *moved = true;
                }
                let target_pt = (at.0 + grab_offset.0, at.1 + grab_offset.1);
                self.pointed(root, target_pt, typesetter);
                self.touch.loupe = active_loupe(root, node, typesetter);
                TouchConsume::Consumed
            }
            Some(TouchGesture::PendingTap {
                finger: f,
                from,
                at: ref mut cur,
                ..
            }) if f == finger => {
                *cur = at;
                if f32::hypot(at.0 - from.0, at.1 - from.1) > TOUCH_NEAR {
                    self.touch.gesture = None;
                    self.touch.on_scroll();
                }
                TouchConsume::PassThrough
            }
            _ => TouchConsume::PassThrough,
        }
    }

    fn gesture_matches_finger(&self, finger: Finger) -> bool {
        self.touch.gesture.is_some_and(|gesture| match gesture {
            TouchGesture::PendingTap { finger: f, .. }
            | TouchGesture::WordDrag { finger: f, .. }
            | TouchGesture::HandleDrag { finger: f, .. }
            | TouchGesture::BarPress { finger: f, .. } => f == finger,
        })
    }

    pub(crate) fn touch_up<M>(
        &mut self,
        root: &mut Node<M>,
        finger: Finger,
        time: Instant,
        typesetter: &mut Typesetter,
        style: Option<&Style>,
        told: &mut Vec<M>,
    ) -> (TouchConsume, Option<Clip>) {
        if !self.gesture_matches_finger(finger) {
            return (TouchConsume::PassThrough, None);
        }
        let Some(gesture) = self.touch.gesture.take() else {
            return (TouchConsume::PassThrough, None);
        };
        match gesture {
            TouchGesture::BarPress {
                node,
                action,
                rect,
                at,
                ..
            } => {
                if !rect_contains(rect, at) {
                    return (TouchConsume::Consumed, None);
                }
                self.touch.cached_bar = None;
                let clip = self.perform_text_action(root, node, action, told);
                self.finish_bar_action(root, node, action, typesetter);
                let _ = self.sync_touch_layout(root, typesetter, style);
                (TouchConsume::Consumed, clip)
            }
            TouchGesture::WordDrag { node, .. } => {
                self.finish_word_drag(root, node, typesetter, style);
                (TouchConsume::Consumed, None)
            }
            TouchGesture::HandleDrag {
                node, kind, moved, ..
            } => {
                self.finish_handle_drag(root, node, kind, moved, typesetter, style);
                (TouchConsume::Consumed, None)
            }
            TouchGesture::PendingTap {
                node, at, since, ..
            } => {
                self.finish_pending_tap(root, node, at, since, time, typesetter, style);
                (TouchConsume::PassThrough, None)
            }
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "tap completion needs timing, typesetter, and style for caret handle layout"
    )]
    fn finish_pending_tap<M>(
        &mut self,
        root: &mut Node<M>,
        node: NodeId,
        at: (f32, f32),
        since: Instant,
        time: Instant,
        typesetter: &mut Typesetter,
        style: Option<&Style>,
    ) {
        if time.saturating_duration_since(since) >= LONG_PRESS {
            return;
        }
        self.touch.last_tap = Some((node, time, at));
        if text_capabilities(root, node).is_some_and(|c| c.editable) {
            settle_caret_scroll(root, node, typesetter);
            self.touch.target = Some(node);
            self.touch.mode = TouchMode::Caret { show_bar: false };
            self.touch.scroll_sig = widget_scroll_signature(root, node);
            let _ = self.sync_touch_layout(root, typesetter, style);
        }
    }

    pub(crate) fn touch_cancelled(&mut self) {
        self.let_go();
        self.touch.gesture = None;
        self.touch.loupe = None;
    }

    pub(super) fn tick_touch<M>(
        &mut self,
        root: &mut Node<M>,
        now: Instant,
        typesetter: &mut Typesetter,
    ) -> Option<Instant> {
        let Some(TouchGesture::PendingTap {
            finger,
            node,
            at,
            long_press: Some(deadline),
            ..
        }) = self.touch.gesture
        else {
            return None;
        };
        if now < deadline {
            return Some(deadline);
        }
        self.touch.cancelled_finger = Some(finger);
        self.begin_touch_word_drag(root, finger, node, at, typesetter);
        None
    }

    pub(super) fn refresh_touch_loupe<M>(
        &mut self,
        root: &mut Node<M>,
        typesetter: &mut Typesetter,
    ) {
        if let Some(TouchGesture::WordDrag { node, .. } | TouchGesture::HandleDrag { node, .. }) =
            self.touch.gesture
        {
            self.touch.loupe = active_loupe(root, node, typesetter);
        }
    }

    fn begin_touch_word_drag<M>(
        &mut self,
        root: &mut Node<M>,
        finger: Finger,
        node: NodeId,
        at: (f32, f32),
        typesetter: &mut Typesetter,
    ) {
        text::clear_read_only_selections(root, Some(node));
        self.focus_silent(node);
        let _ = self.select_at(
            root,
            node,
            at,
            SelectionGranularity::Word,
            (false, true),
            typesetter,
        );
        self.touch.target = Some(node);
        self.touch.mode = TouchMode::Selection { show_bar: false };
        self.touch.gesture = Some(TouchGesture::WordDrag { finger, node });
        self.touch.cached_bar = None;
        self.touch.cached_handles.clear();
        self.touch.felt.push(Haptic::Press);
        self.touch.loupe = active_loupe(root, node, typesetter);
    }

    fn begin_handle_drag<M>(
        &mut self,
        root: &mut Node<M>,
        finger: Finger,
        node: NodeId,
        handle: VisibleHandle,
        at: (f32, f32),
        typesetter: &mut Typesetter,
    ) {
        let Some(anchor) = prepare_handle_drag(root, node, handle.kind) else {
            return;
        };
        let grab_offset = (
            handle.anchor.x - at.0,
            handle.anchor.top + handle.anchor.height * 0.5 - at.1,
        );
        let target_pt = (at.0 + grab_offset.0, at.1 + grab_offset.1);
        let granularity = if handle.kind == HandleKind::Caret {
            SelectionGranularity::Caret
        } else {
            SelectionGranularity::Char
        };
        self.focus_silent(node);
        self.selecting = Some(ActiveSelection {
            node,
            granularity,
            anchor,
            pointer: target_pt,
            edged: None,
        });
        match &mut self.touch.mode {
            TouchMode::Caret { show_bar } | TouchMode::Selection { show_bar } => *show_bar = false,
            TouchMode::Idle => {}
        }
        self.touch.cached_bar = None;
        self.touch.gesture = Some(TouchGesture::HandleDrag {
            finger,
            node,
            kind: handle.kind,
            grab_offset,
            from: at,
            moved: false,
        });
        self.touch.loupe = active_loupe(root, node, typesetter);
    }

    fn finish_word_drag<M>(
        &mut self,
        root: &mut Node<M>,
        node: NodeId,
        typesetter: &mut Typesetter,
        style: Option<&Style>,
    ) {
        self.let_go();
        self.touch.loupe = None;
        self.sync_primary(root, node);
        match text_capabilities(root, node) {
            Some(caps) if caps.has_selection => {
                self.touch.target = Some(node);
                self.touch.mode = TouchMode::Selection { show_bar: true };
            }
            Some(caps) if caps.editable => {
                self.touch.target = Some(node);
                self.touch.mode = TouchMode::Caret { show_bar: true };
            }
            _ => self.touch.clear(),
        }
        settle_caret_scroll(root, node, typesetter);
        self.touch.scroll_sig = widget_scroll_signature(root, node);
        let _ = self.sync_touch_layout(root, typesetter, style);
    }

    fn finish_handle_drag<M>(
        &mut self,
        root: &mut Node<M>,
        node: NodeId,
        kind: HandleKind,
        moved: bool,
        typesetter: &mut Typesetter,
        style: Option<&Style>,
    ) {
        self.let_go();
        self.touch.loupe = None;
        self.sync_primary(root, node);
        match (kind, text_capabilities(root, node)) {
            (HandleKind::Caret, Some(caps)) if caps.editable => {
                self.touch.target = Some(node);
                self.touch.mode = TouchMode::Caret { show_bar: !moved };
            }
            (HandleKind::Start | HandleKind::End, Some(caps)) if caps.has_selection => {
                self.touch.target = Some(node);
                self.touch.mode = TouchMode::Selection { show_bar: true };
            }
            (HandleKind::Start | HandleKind::End, Some(caps)) if caps.editable => {
                self.touch.target = Some(node);
                self.touch.mode = TouchMode::Caret { show_bar: false };
            }
            _ => self.touch.clear(),
        }
        settle_caret_scroll(root, node, typesetter);
        self.touch.scroll_sig = widget_scroll_signature(root, node);
        let _ = self.sync_touch_layout(root, typesetter, style);
    }

    fn finish_bar_action<M>(
        &mut self,
        root: &mut Node<M>,
        node: NodeId,
        action: TextAction,
        typesetter: &mut Typesetter,
    ) {
        match action {
            TextAction::Cut | TextAction::Paste => self.touch.clear(),
            TextAction::Copy | TextAction::SelectAll => {
                if text_capabilities(root, node).is_some_and(|caps| caps.has_selection) {
                    settle_caret_scroll(root, node, typesetter);
                    self.touch.target = Some(node);
                    self.touch.mode = TouchMode::Selection {
                        show_bar: action == TextAction::SelectAll,
                    };
                    self.touch.scroll_sig = widget_scroll_signature(root, node);
                } else {
                    self.touch.clear();
                }
            }
        }
    }
}
