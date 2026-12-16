//! Touch text selection, draggable caret and selection handles, floating touch
//! action pill bar layout, and compositor glass loupe coordinates.

use std::time::Instant;

use meridian_canvas::{NodeId, Rect};
use meridian_style::Style;
use meridian_text::Typesetter;

use super::{
    Clip, Focus, Framed, code_editor, entry, selectable_label, selectable_rich_text,
    text::{
        self, ActiveSelection, SelectionGranularity, TextAction, TextAnchor, TextCapabilities,
        text_capabilities, text_widget_at, widget_scroll_signature,
    },
};
use crate::{
    button::button,
    haptics::Haptic,
    i18n::tr,
    input::{DOUBLE_CLICK, Frame, LONG_PRESS, NEAR, has_custom_touch_long_press, id_of},
    navigation::{CAPSULE_ROOM, floating_surface},
    tree::{Node, Place, Shown},
    view::{Axis, Finger, Insets, View},
};

const DOUBLE_TAP_REACH: f32 = 48.0;
pub(crate) const HANDLE_RADIUS: f32 = 8.0;
pub(crate) const CARET_DROP_Y: f32 = 11.0;
const HANDLE_HIT_HALF: f32 = 18.0;
const BAR_GAP: f32 = 10.0;
const BAR_BELOW_GAP: f32 = 24.0;
const BAR_MARGIN: f32 = 8.0;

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

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TouchBarAction {
    pub(crate) action: TextAction,
    pub(crate) label: String,
    pub(crate) rect: Rect,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TouchBarLayout {
    pub(crate) node: NodeId,
    pub(crate) rect: Rect,
    pub(crate) actions: Vec<TouchBarAction>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SelectionGeometry {
    pub(crate) clip: Rect,
    pub(crate) caret: Option<TextAnchorPoint>,
    pub(crate) endpoints: Option<(TextAnchorPoint, TextAnchorPoint)>,
    pub(crate) bounds: Rect,
}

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
        if !rect_contains(bar.rect, at) {
            return None;
        }
        let (idx, button) = bar
            .actions
            .iter()
            .enumerate()
            .find(|(_, item)| rect_contains(item.rect, at))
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
            y: bar.rect.y,
            width: (right - left).max(0.0),
            height: bar.rect.height,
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
                if f32::hypot(at.0 - from.0, at.1 - from.1) > NEAR {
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
                if f32::hypot(at.0 - from.0, at.1 - from.1) > NEAR {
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

pub(crate) fn touch_bar_actions(caps: TextCapabilities) -> Vec<TextAction> {
    let mut actions = Vec::with_capacity(4);
    if caps.editable && !caps.secret && caps.has_selection {
        actions.push(TextAction::Cut);
    }
    if !caps.secret && caps.has_selection {
        actions.push(TextAction::Copy);
    }
    if caps.editable {
        actions.push(TextAction::Paste);
    }
    if !caps.is_empty {
        actions.push(TextAction::SelectAll);
    }
    actions
}

fn action_label(action: TextAction) -> String {
    match action {
        TextAction::Cut => tr!("cut"),
        TextAction::Copy => tr!("copy"),
        TextAction::Paste => tr!("paste"),
        TextAction::SelectAll => tr!("select-all"),
    }
}

pub(crate) fn build_touch_bar_view<M: 'static>(actions: &[TextAction]) -> View<M> {
    use crate::WidgetMotion;

    let buttons = actions.iter().map(|&action| {
        button(action_label(action))
            .on_toolbar()
            .on_glass()
            .press_scale()
    });
    floating_surface(
        crate::row(buttons).spacing(CAPSULE_ROOM),
        Insets::all(CAPSULE_ROOM),
    )
}

fn place_bar_rect(anchor: Rect, (width, height): (f32, f32), viewport: Rect) -> Rect {
    let min_x = viewport.x + BAR_MARGIN;
    let max_x = (viewport.x + viewport.width - width - BAR_MARGIN).max(min_x);
    let x = (anchor.x + anchor.width * 0.5 - width * 0.5).clamp(min_x, max_x);
    let min_y = viewport.y + BAR_MARGIN;
    let max_y = (viewport.y + viewport.height - height - BAR_MARGIN).max(min_y);
    let above_y = anchor.y - BAR_GAP - height;
    let y = if above_y >= min_y {
        above_y
    } else {
        (anchor.y + anchor.height + BAR_BELOW_GAP).clamp(min_y, max_y)
    };
    Rect {
        x,
        y,
        width,
        height,
    }
}

fn layout_touch_bar(
    target: NodeId,
    actions: &[TextAction],
    anchor: Rect,
    viewport: Rect,
    typesetter: &mut Typesetter,
    style: Option<&Style>,
) -> (Node<()>, TouchBarLayout) {
    let view = match style {
        Some(style) => crate::density::with_style(style, || {
            let mut view = build_touch_bar_view(actions);
            view.in_style(style);
            view
        }),
        None => build_touch_bar_view(actions),
    };
    let mut node = Node::new(view);
    let width = node
        .measure(Axis::Across, None, typesetter)
        .1
        .ceil()
        .max(1.0);
    let height = node
        .measure(Axis::Down, Some(width), typesetter)
        .1
        .ceil()
        .max(1.0);
    let rect = place_bar_rect(anchor, (width, height), viewport);
    node.allocate_root(
        Place {
            x: rect.x,
            y: rect.y,
            width: rect.width,
            height: rect.height,
        },
        typesetter,
    );
    let mut rects = Vec::with_capacity(actions.len());
    collect_bar_button_rects(&node, Frame::SURFACE, actions.len(), &mut rects);
    let items = actions
        .iter()
        .enumerate()
        .map(|(idx, &action)| TouchBarAction {
            action,
            label: action_label(action),
            rect: rects.get(idx).copied().unwrap_or(rect),
        })
        .collect();
    (
        node,
        TouchBarLayout {
            node: target,
            rect,
            actions: items,
        },
    )
}

fn collect_bar_button_rects<M>(node: &Node<M>, parent: Frame, count: usize, out: &mut Vec<Rect>) {
    let frame = parent.of(node);
    if matches!(
        node.shown,
        Shown::Boxed {
            axis: Axis::Across,
            ..
        }
    ) && node.children.len() == count
    {
        for child in &node.children {
            let child_frame = frame.within(node).of(child);
            out.push(Rect {
                x: child_frame.x,
                y: child_frame.y,
                width: child.place.width * child_frame.scale,
                height: child.place.height * child_frame.scale,
            });
        }
        return;
    }
    for (idx, child) in node.children.iter().enumerate() {
        collect_bar_button_rects(child, frame.within_child(node, idx), count, out);
        if !out.is_empty() {
            return;
        }
    }
}

fn build_handle(kind: HandleKind, anchor: TextAnchorPoint) -> VisibleHandle {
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

fn rect_contains(rect: Rect, (x, y): (f32, f32)) -> bool {
    x >= rect.x && x <= rect.x + rect.width && y >= rect.y && y <= rect.y + rect.height
}

fn anchor_visible(anchor: TextAnchorPoint, clip: Rect) -> bool {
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

fn settle_caret_scroll<M>(root: &mut Node<M>, id: NodeId, typesetter: &mut Typesetter) {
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

fn prepare_handle_drag<M>(root: &mut Node<M>, id: NodeId, kind: HandleKind) -> Option<TextAnchor> {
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

fn active_loupe<M>(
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
