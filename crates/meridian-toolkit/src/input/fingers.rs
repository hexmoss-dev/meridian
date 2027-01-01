//! The fingers and the pointer on a surface, followed from press to release.

mod carry;
mod scroll;

use std::{rc::Rc, time::Instant};

pub(crate) use self::carry::Taken;
use super::{
    Away, ContextMenuOpen, DOUBLE_CLICK, DOUBLE_TAP_REACH, Fingers, Frame, Held, LONG_PRESS, Lift,
    POINTER_NEAR, Press, TOOLTIP_BROWSING, TOOLTIP_WAIT, TOUCH_NEAR, WindowAsk,
    band::{band_at_edge, drag_at_edge},
    gestures::{cancel_press, ended, felt_touch, moved, set_share, touched},
    hit::{
        band_under, carries_target, cursor, deepest, find, finger_menu, gesture, holder,
        reading_fingers, scroll_end_taker, scrollable_vertical_ancestor, take_thumb,
        takes_text_pointer,
    },
    hover::{Resting, left_tooltips, mark, pointed, pointed_with, rested, rested_long, resting_in},
    near_for,
    scroll::{step_code_glides, stop_glides},
};
use crate::{
    haptics::Haptic,
    seat::Input,
    tree::Node,
    view::{Cursor, Finger, Modifiers, Phase, PointerButton, WindowControl},
};

impl Fingers {
    pub(crate) fn set_pace(&mut self, pace: crate::draw::Pace) {
        self.pace = pace;
        for press in &mut self.presses {
            press.motion.set_pace(pace);
        }
    }

    pub(crate) fn motion_pace(&self) -> crate::draw::Pace {
        self.pace
    }

    pub(crate) fn touch_active(&self) -> bool {
        self.touch_active
    }

    pub(crate) fn has_pointer(&self) -> bool {
        self.pointer.is_some()
    }

    pub(crate) fn set_defer_hover_on_leave(&mut self, defer: bool) {
        self.defer_hover_on_leave = defer;
    }

    pub(crate) fn sync_popup_hover<M>(
        &mut self,
        root: &mut Node<M>,
        anchor: Option<meridian_canvas::NodeId>,
        told: &mut Vec<M>,
    ) -> bool {
        let changed = self.popup_hover_anchor != anchor;
        let deferred = std::mem::take(&mut self.deferred_hover_sync);
        self.popup_hover_anchor = anchor;
        if changed || deferred {
            let pointer = self.pointer.filter(|_| self.direct_hover.is_none());
            pointed(root, Frame::SURFACE, pointer, self.popup_hover_anchor, told);
        }
        changed
    }

    fn update_input_modality(&mut self, input: &Input) {
        match *input {
            Input::Down {
                by: Finger::Touch(_),
                ..
            }
            | Input::Moved {
                by: Finger::Touch(_),
                ..
            } => self.touch_active = true,
            Input::Down {
                by: Finger::Pointer,
                ..
            }
            | Input::Moved {
                by: Finger::Pointer,
                ..
            }
            | Input::Secondary { .. }
            | Input::Middle { .. }
            | Input::ExtraButton { .. }
            | Input::Scroll { .. } => self.touch_active = false,
            _ => {}
        }
    }

    pub(crate) fn cursor<M>(&self, root: &Node<M>) -> Option<Cursor> {
        let active = self
            .presses
            .iter()
            .find(|press| press.by == Finger::Pointer);
        if let Some(press) = active
            && matches!(press.held, Held::Gesture { dragging: true, .. })
            && find(root, press.target, Frame::SURFACE)
                .is_some_and(|(node, _)| node.handlers.get().is_some_and(|h| h.dragged_by_handle))
        {
            return Some(Cursor::Grabbing);
        }
        let pressed = active.map(|press| press.from);
        Some(cursor(root, pressed.or(self.pointer)?))
    }

    pub(crate) fn take<M: Clone + 'static>(
        &mut self,
        root: &mut Node<M>,
        input: &Input,
        at: Instant,
        now: Instant,
        told: &mut Vec<M>,
        lifts: &mut Vec<Lift<M>>,
    ) -> Option<Instant> {
        let mut path = None;
        let long = self.respond(root, input, at, now, told, lifts, &mut path);
        long.into_iter()
            .chain(self.rest_with(root, input, now, path.as_deref()))
            .min()
    }

    pub(crate) fn rest<M>(
        &mut self,
        root: &mut Node<M>,
        input: &Input,
        now: Instant,
    ) -> Option<Instant> {
        self.rest_with(root, input, now, None)
    }

    fn rest_with<M>(
        &mut self,
        root: &mut Node<M>,
        input: &Input,
        now: Instant,
        path: Option<&[usize]>,
    ) -> Option<Instant> {
        let pressed = match *input {
            // Moved while held, as what is dragged goes over others.
            Input::Moved {
                by: Finger::Pointer,
                ..
            } => self.presses.iter().any(|press| press.by == Finger::Pointer),
            // What it rests on can have moved out from under it.
            Input::Left
            | Input::Scroll { .. }
            | Input::ScrollEnded
            | Input::Up {
                by: Finger::Pointer,
            } => false,
            Input::Down {
                by: Finger::Pointer,
                ..
            } => true,
            _ => return None,
        };
        let scrolled = matches!(input, Input::Scroll { .. } | Input::ScrollEnded);
        if self.rests {
            let (showed, rests) = left_tooltips(root, Frame::SURFACE, self.pointer, path);
            self.rests = rests;
            if showed && !scrolled {
                self.browsing = Some(now + TOOLTIP_BROWSING);
            }
        } else {
            debug_assert!(!resting_in(root), "a view rests unknown to its surface");
        }
        let browsing = self.browsing.is_some_and(|until| now < until);
        let resting = Resting {
            at: self.pointer?,
            pressed,
            now,
            since: if browsing {
                now.checked_sub(TOOLTIP_WAIT).unwrap_or(now)
            } else {
                now
            },
        };
        rested(root, Frame::SURFACE, &resting, path, &mut self.rests)
    }

    pub(crate) fn rests(&self) -> bool {
        self.rests
    }

    pub(crate) fn prune_tooltips<M>(&mut self, root: &mut Node<M>) {
        if !self.rests {
            return;
        }
        let (_, rests) = left_tooltips(root, Frame::SURFACE, self.pointer, None);
        self.rests = rests;
    }

    #[cfg(test)]
    pub(crate) fn has_active_presses(&self) -> bool {
        self.presses
            .iter()
            .any(|press| !matches!(press.held, Held::Lifted(_, _)))
            || self.pinching.is_some()
    }

    pub(crate) fn long_press_touch(&self) -> Option<Finger> {
        self.long_press_touch
            .filter(|&finger| self.is_pressed(finger) && !self.moved_away(finger))
    }

    pub(crate) fn clear_long_press_touch(&mut self) {
        self.long_press_touch = None;
    }

    pub(crate) fn cancel_finger(&mut self, finger: Finger) {
        self.presses.retain(|press| press.by != finger);
        if self.long_press_touch == Some(finger) {
            self.long_press_touch = None;
        }
    }

    pub(crate) fn is_pressed(&self, finger: Finger) -> bool {
        self.presses.iter().any(|press| press.by == finger)
    }

    pub(crate) fn moved_away(&self, finger: Finger) -> bool {
        self.presses.iter().any(|press| {
            press.by == finger
                && matches!(
                    press.held,
                    Held::Lifted(_, _)
                        | Held::Scroll { .. }
                        | Held::CodeScroll { .. }
                        | Held::InBarDrag { .. }
                        | Held::Scrub { dragging: true, .. }
                        | Held::Gesture { dragging: true, .. }
                )
        })
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "input dispatch state plus shared hit path"
    )]
    fn respond<M: Clone + 'static>(
        &mut self,
        root: &mut Node<M>,
        input: &Input,
        at: Instant,
        now: Instant,
        told: &mut Vec<M>,
        lifts: &mut Vec<Lift<M>>,
        path: &mut Option<Vec<usize>>,
    ) -> Option<Instant> {
        self.direct_consumed = false;
        self.update_input_modality(input);
        match *input {
            Input::Modifiers(keys) => self.modifiers = keys,
            Input::Moved { by, x, y } => {
                self.respond_moved(root, by, (x, y), (at, now), told, lifts, path);
            }
            Input::Left => self.respond_left(root, (at, now), told),
            Input::RelativePointer(event) => {
                self.respond_relative_pointer(root, event, told);
            }
            Input::PointerLock(locked) => {
                Self::respond_pointer_lock(root, locked, told);
            }
            Input::ScrollEnded => {
                self.notched = (0.0, 0.0);
                if let Some(pointer) = self.pointer {
                    self.direct_scroll_end(root, pointer);
                    if let Some(ended) = scroll_end_taker(root, pointer) {
                        told.push(ended);
                    }
                }
                self.let_go_of_pages(root, at, now);
            }
            Input::Down { by, x, y, keys } => {
                self.modifiers = keys;
                if by == Finger::Pointer
                    && self.respond_direct_button(root, (x, y), PointerButton::Primary, true, at)
                {
                    if self.direct_hover.is_none() {
                        pointed(root, Frame::SURFACE, None, self.popup_hover_anchor, told);
                    }
                    return None;
                }
                if by != Finger::Pointer {
                    Self::notify_touch_activity(root, (x, y));
                }
                return self.put_down(root, by, (x, y), keys, (at, now), told);
            }
            Input::Up { by } => {
                let at_pos = self.pointer.unwrap_or((0.0, 0.0));
                if by == Finger::Pointer
                    && self.respond_direct_button(root, at_pos, PointerButton::Primary, false, at)
                {
                    return None;
                }
                self.let_go(root, by, at, now, told);
            }
            Input::Secondary { x, y } => {
                self.respond_direct_button(root, (x, y), PointerButton::Secondary, true, at);
            }
            Input::SecondaryUp { x, y } => {
                self.respond_direct_button(root, (x, y), PointerButton::Secondary, false, at);
            }
            Input::Middle { x, y } => {
                self.respond_direct_button(root, (x, y), PointerButton::Middle, true, at);
            }
            Input::MiddleUp { x, y } => {
                self.respond_direct_button(root, (x, y), PointerButton::Middle, false, at);
            }
            Input::ExtraButton {
                button,
                pressed,
                x,
                y,
            } => {
                self.respond_direct_button(root, (x, y), button, pressed, at);
            }
            Input::Cancelled => self.respond_cancelled(root, (at, now), told),
            Input::Pinched { scale } => {
                if let Some(pointer) = self.pointer {
                    self.pinched(root, scale, pointer, told);
                }
            }
            Input::PinchEnded => self.end_pinch(root, Phase::Up, told),
            Input::Scroll {
                dx,
                dy,
                notches,
                keys,
                source,
            } => {
                self.modifiers = keys;
                self.scroll(root, (dx, dy), notches, keys, source, (at, now), told);
            }
            Input::Key(ref keystroke) => {
                let _ = self.cancel_drag_on_key(root, keystroke, (at, now), told);
            }
            // The focus takes the keyboard, what input methods compose and
            // what is pasted; the views taking it, what is carried.
            Input::DragData(_)
            | Input::Focused(_)
            | Input::Typing(_)
            | Input::Composed { .. }
            | Input::Pasted(_) => {}
        }
        None
    }

    pub(crate) fn cancel_drag_on_key<M: 'static>(
        &mut self,
        root: &mut Node<M>,
        keystroke: &crate::view::Keystroke,
        times: (Instant, Instant),
        told: &mut Vec<M>,
    ) -> bool {
        self.modifiers = keystroke.modifiers;
        if !keystroke.pressed
            || (keystroke.plain != xkbcommon::xkb::Keysym::Escape
                && keystroke.keysym != xkbcommon::xkb::Keysym::Escape)
        {
            return false;
        }
        self.cancel_active_drags(root, times, told)
    }

    fn cancel_active_drags<M: 'static>(
        &mut self,
        root: &mut Node<M>,
        times: (Instant, Instant),
        told: &mut Vec<M>,
    ) -> bool {
        let (cancelled, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.presses)
            .into_iter()
            .partition(|press| {
                matches!(
                    press.held,
                    Held::InBarDrag { .. } | Held::Gesture { dragging: true, .. }
                )
            });
        self.presses = kept;
        if cancelled.is_empty() {
            return false;
        }
        let pace = self.motion_pace();
        for mut press in cancelled {
            cancel_press(root, &mut press, times, pace, told, &mut self.felt);
        }
        true
    }

    pub(crate) fn cancel_all<M: 'static>(
        &mut self,
        root: &mut Node<M>,
        now: Instant,
        told: &mut Vec<M>,
    ) {
        self.direct_pointer_leave(root);
        self.pinching = None;
        self.taking = None;
        self.carried_at = None;
        self.edging = None;
        self.springing = None;
        self.long_press_touch = None;
        self.torn_off.clear();
        self.end_pinch(root, Phase::Canceled, told);
        let pace = self.motion_pace();
        for mut press in std::mem::take(&mut self.presses) {
            if let Held::Lifted(turned_down, _) = &press.held {
                turned_down.set(true);
            }
            cancel_press(root, &mut press, (now, now), pace, told, &mut self.felt);
        }
        self.notched = (0.0, 0.0);
        self.popup_hover_anchor = None;
        self.deferred_hover_sync = false;
        if self.pointer.take().is_some() {
            pointed(root, Frame::SURFACE, None, None, told);
        }
        self.let_go_of_pages(root, now, now);
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "pointer/touch movement dispatch plus shared hit path"
    )]
    fn respond_moved<M: Clone + 'static>(
        &mut self,
        root: &mut Node<M>,
        by: Finger,
        (x, y): (f32, f32),
        (at, now): (Instant, Instant),
        told: &mut Vec<M>,
        lifts: &mut Vec<Lift<M>>,
        path: &mut Option<Vec<usize>>,
    ) {
        if self.pinch_moved(root, by, (x, y), told) {
            return;
        }
        if by == Finger::Pointer {
            self.pointer = Some((x, y));
            let keys = self.modifiers;
            let pointer_pressed = self.presses.iter().any(|press| press.by == Finger::Pointer);
            if !pointer_pressed {
                let prev_hover = self.direct_hover;
                if self.direct_pointer_move(root, (x, y), keys) {
                    self.direct_consumed = true;
                    if prev_hover != self.direct_hover || self.deferred_hover_sync {
                        self.deferred_hover_sync = false;
                        pointed(root, Frame::SURFACE, None, self.popup_hover_anchor, told);
                    }
                    return;
                }
            }
            self.deferred_hover_sync = false;
            pointed_with(
                root,
                Frame::SURFACE,
                self.pointer,
                self.popup_hover_anchor,
                path,
                told,
            );
        }
        for press in self.presses.iter_mut().filter(|press| press.by == by) {
            press.at = (x, y);
            if matches!(
                press.held,
                Held::Touch { .. } | Held::Gesture { .. } | Held::Scrub { .. }
            ) {
                press.motion.moved(x, at);
            }
            match moved(root, press, at, now, told, &mut self.felt) {
                Some(Away::Lift(lift)) => lifts.push(lift),
                Some(Away::Window) => self.asks.push(WindowAsk::Move),
                None => {}
            }
        }
    }

    fn respond_left<M: Clone + 'static>(
        &mut self,
        root: &mut Node<M>,
        (at, now): (Instant, Instant),
        told: &mut Vec<M>,
    ) {
        self.direct_pointer_leave(root);
        self.torn_off.retain(|(_, carry)| carry.upgrade().is_some());
        // Held, the pointer leaves only as something else takes it,
        // as the compositor does for its drag, and the button will not
        // be heard letting go.
        let (lost, kept) = std::mem::take(&mut self.presses)
            .into_iter()
            .partition(|press| press.by == Finger::Pointer);
        self.presses = kept;
        let pace = self.motion_pace();
        for mut press in lost {
            if let Held::Lifted(turned_down, Some(tab_slot)) = &press.held {
                self.torn_off.push((*tab_slot, Rc::downgrade(turned_down)));
            }
            ended(
                root,
                &mut press,
                true,
                (at, now),
                pace,
                told,
                &mut self.felt,
            );
        }
        self.pointer = None;
        self.notched = (0.0, 0.0);
        if self.defer_hover_on_leave {
            self.deferred_hover_sync = true;
        } else {
            pointed(root, Frame::SURFACE, None, self.popup_hover_anchor, told);
        }
        self.let_go_of_pages(root, at, now);
    }

    fn respond_cancelled<M: Clone + 'static>(
        &mut self,
        root: &mut Node<M>,
        (at, now): (Instant, Instant),
        told: &mut Vec<M>,
    ) {
        self.pinching = None;
        self.taking = None;
        self.carried_at = None;
        self.torn_off.retain(|(_, carry)| carry.upgrade().is_some());
        self.end_pinch(root, Phase::Canceled, told);
        let (cancelled, kept) = std::mem::take(&mut self.presses)
            .into_iter()
            .partition(|press| press.by != Finger::Pointer);
        self.presses = kept;
        let pace = self.motion_pace();
        for mut press in cancelled {
            if let Held::Lifted(turned_down, Some(tab_slot)) = &press.held {
                self.torn_off.push((*tab_slot, Rc::downgrade(turned_down)));
            }
            ended(
                root,
                &mut press,
                true,
                (at, now),
                pace,
                told,
                &mut self.felt,
            );
        }
    }

    fn put_down<M: Clone + 'static>(
        &mut self,
        root: &mut Node<M>,
        by: Finger,
        (x, y): (f32, f32),
        keys: Modifiers,
        (at, now): (Instant, Instant),
        told: &mut Vec<M>,
    ) -> Option<Instant> {
        if by == Finger::Pointer {
            self.pointer = Some((x, y));
        }
        self.torn_off.retain(|(_, carry)| carry.upgrade().is_some());
        self.presses.retain(|press| press.by != by);
        if by != Finger::Pointer && self.pinch_with(root, by, (x, y), (at, now), told) {
            return None;
        }
        stop_glides(root, Frame::SURFACE, (x, y), now, told);
        let touch = matches!(by, Finger::Touch(_));
        let (target, held) = (by == Finger::Pointer)
            .then(|| take_thumb(root, (x, y), told).or_else(|| band_under(root, (x, y))))
            .flatten()
            .or_else(|| {
                reading_fingers(root, (x, y), touch).map(|target| {
                    let defer_touch = touch && scrollable_vertical_ancestor(root, target);
                    (
                        target,
                        Held::Touch {
                            started: !defer_touch,
                            dragging: false,
                        },
                    )
                })
            })
            .or_else(|| super::lens::scrub_down(root, (x, y), touch))
            .or_else(|| gesture(root, by, (x, y), (at, now)))?;
        let clicks = if matches!(held, Held::Touch { .. }) {
            let reach = if by == Finger::Pointer {
                POINTER_NEAR
            } else {
                DOUBLE_TAP_REACH
            };
            let count = self
                .touch_clicks
                .filter(|&(prev_target, when, (px, py), _)| {
                    prev_target == target
                        && at.saturating_duration_since(when) <= DOUBLE_CLICK
                        && f32::hypot(x - px, y - py) <= reach
                })
                .map_or(1, |(_, _, _, prev)| (prev % 3) + 1);
            self.touch_clicks = Some((target, at, (x, y), count));
            count
        } else {
            self.touch_clicks = None;
            1
        };
        let mut press = Press {
            by,
            target,
            from: (x, y),
            at: (x, y),
            set_from: set_share(root, target),
            held,
            since: at,
            motion: crate::lens::LensMotion::with_pace(x, at, self.pace),
            felt: None,
            keys,
            clicks,
            drag_fallback: None,
        };
        if matches!(press.held, Held::Touch { started: true, .. }) {
            touched(root, &press, Phase::Down, told);
            felt_touch(root, &mut press, Phase::Down, &mut self.felt);
        }
        let long = match press.held {
            Held::Gesture { long, .. } => long,
            _ => None,
        };
        self.presses.push(press);
        long
    }

    fn let_go<M: Clone + 'static>(
        &mut self,
        root: &mut Node<M>,
        by: Finger,
        at: Instant,
        now: Instant,
        told: &mut Vec<M>,
    ) {
        if self
            .pinching
            .as_ref()
            .is_some_and(|pinching| pinching.has(by))
        {
            self.pinching = None;
            self.end_pinch(root, Phase::Up, told);
            return;
        }
        let Some(index) = self.presses.iter().position(|press| press.by == by) else {
            return;
        };
        let mut press = self.presses.remove(index);
        if let Held::Lifted(turned_down, _) = &press.held {
            turned_down.set(true);
        }
        if matches!(press.held, Held::Touch { dragging: true, .. }) {
            self.touch_clicks = None;
        }
        self.ask_of_window(root, &press, now);
        if self.double_tap(root, &press, at, told)
            && let Held::Gesture { done, .. } = &mut press.held
        {
            *done = true;
        }
        self.double_click(root, &press, at, told);
        let pace = self.motion_pace();
        let pressed = ended(
            root,
            &mut press,
            false,
            (at, now),
            pace,
            told,
            &mut self.felt,
        );
        self.pressed.add(pressed);
    }

    fn ask_of_window<M>(&mut self, root: &Node<M>, press: &Press, now: Instant) {
        let Held::Gesture {
            dragging: false,
            done: false,
            ..
        } = press.held
        else {
            return;
        };
        let Some((node, frame)) = find(root, press.target, Frame::SURFACE) else {
            return;
        };
        if !frame.covers_for(node, press.at, matches!(press.by, Finger::Touch(_))) {
            return;
        }
        let Some(handlers) = node.handlers.get() else {
            return;
        };
        if let Some(control) = handlers.window {
            self.asks.push(WindowAsk::Control(control));
        } else if handlers.moves_window && !handlers.pressable() {
            if handlers.no_maximize {
                self.clicked = None;
                return;
            }
            let again = self.clicked.take().is_some_and(|(when, (x, y))| {
                now.saturating_duration_since(when) <= DOUBLE_CLICK
                    && f32::hypot(press.at.0 - x, press.at.1 - y) <= near_for(press.by)
            });
            if again {
                self.asks.push(WindowAsk::Control(WindowControl::Maximize));
            } else {
                self.clicked = Some((now, press.at));
            }
        }
    }

    fn double_tap<M: Clone>(
        &mut self,
        root: &Node<M>,
        press: &Press,
        at: Instant,
        told: &mut Vec<M>,
    ) -> bool {
        let last = self.tapped.take();
        let alone = self.presses.iter().all(|other| other.by == Finger::Pointer);
        let tap = matches!(press.by, Finger::Touch(_))
            && alone
            && matches!(
                press.held,
                Held::Gesture {
                    dragging: false,
                    done: false,
                    ..
                }
            )
            && f32::hypot(press.at.0 - press.from.0, press.at.1 - press.from.1) <= TOUCH_NEAR
            && at.saturating_duration_since(press.since) < LONG_PRESS;
        let Some((node, frame)) =
            find(root, press.target, Frame::SURFACE).filter(|(node, frame)| {
                tap && frame.covers_for(node, press.at, true)
                    && node
                        .handlers
                        .get()
                        .is_some_and(|h| h.double_tap.is_some() || h.double_tap_at.is_some())
            })
        else {
            return false;
        };
        let again = last.is_some_and(|(target, lifted, (x, y))| {
            target == press.target
                && press
                    .since
                    .checked_duration_since(lifted)
                    .is_some_and(|between| between <= DOUBLE_CLICK)
                && f32::hypot(press.at.0 - x, press.at.1 - y) <= DOUBLE_TAP_REACH
        });
        if again {
            if let Some(handlers) = node.handlers.get() {
                if let Some(tapped) = &handlers.double_tap {
                    told.push(tapped.clone());
                }
                if let Some(tapped_at) = &handlers.double_tap_at {
                    let (lx, ly) = frame.local(press.at).unwrap_or((0.0, 0.0));
                    told.push(tapped_at(lx, ly));
                }
            }
            true
        } else {
            self.tapped = Some((press.target, at, press.at));
            false
        }
    }

    fn double_click<M: Clone>(
        &mut self,
        root: &Node<M>,
        press: &Press,
        at: Instant,
        told: &mut Vec<M>,
    ) {
        if press.by != Finger::Pointer {
            return;
        }
        let last = self.double_clicked.take();
        let click = matches!(
            press.held,
            Held::Gesture {
                dragging: false,
                done: false,
                ..
            }
        ) && f32::hypot(press.at.0 - press.from.0, press.at.1 - press.from.1)
            <= POINTER_NEAR;
        let Some(clicked) = find(root, press.target, Frame::SURFACE)
            .filter(|(node, frame)| click && frame.covers(node, press.at))
            .and_then(|(node, _)| node.handlers.get()?.double_click.as_ref())
        else {
            return;
        };
        let again = last.is_some_and(|(target, lifted, (x, y))| {
            target == press.target
                && press
                    .since
                    .checked_duration_since(lifted)
                    .is_some_and(|between| between <= DOUBLE_CLICK)
                && f32::hypot(press.at.0 - x, press.at.1 - y) <= POINTER_NEAR
        });
        if again {
            told.push(clicked.clone());
        } else {
            self.double_clicked = Some((press.target, at, press.at));
        }
    }

    pub(crate) fn secondary_on_window<M>(&mut self, root: &Node<M>, at: (f32, f32)) {
        let handle = deepest(root, Frame::SURFACE, at, &|node| {
            takes_text_pointer(node)
                || node.handlers.get().is_some_and(|h| {
                    h.moves_window || h.secondary.is_some() || h.context_menu.is_some()
                })
        })
        .and_then(|id| find(root, id, Frame::SURFACE));
        if handle.is_some_and(|(node, _)| {
            !takes_text_pointer(node)
                && node
                    .handlers
                    .get()
                    .is_none_or(|h| h.secondary.is_none() && h.context_menu.is_none())
        }) {
            self.asks.push(WindowAsk::Menu(at.0, at.1));
        }
    }

    pub(crate) fn tick<M: Clone + 'static>(
        &mut self,
        root: &mut Node<M>,
        now: Instant,
        told: &mut Vec<M>,
    ) -> Option<Instant> {
        self.tick_long_presses(root, now, told);
        let mut lens_active = false;
        if root.holds.held_scaled {
            for press in &mut self.presses {
                if matches!(
                    press.held,
                    Held::Touch { .. } | Held::Gesture { .. } | Held::Scrub { .. }
                ) && press.motion.tick(now)
                {
                    lens_active = true;
                }
            }
        }
        let lens_due = lens_active.then(|| now + std::time::Duration::from_millis(16));
        let banding: Vec<Instant> = self
            .presses
            .iter_mut()
            .filter_map(|press| {
                band_at_edge(root, press, now, told)
                    .or_else(|| drag_at_edge(root, press, now, told))
                    .or_else(|| super::lens::in_bar_drag_at_edge(root, press, now, told))
            })
            .collect();
        let edging = self.carried_at_edge(root, now, told);
        if let Some(springing) = &mut self.springing
            && springing.opens.is_some_and(|opens| opens <= now)
        {
            springing.opens = None;
            if let Some((node, _)) = find(root, springing.view, Frame::SURFACE)
                && let Some(rested) = node.handlers.get().and_then(|h| h.spring_loaded.as_ref())
            {
                told.extend(rested(&springing.carried));
            }
        }
        self.presses
            .iter()
            .filter_map(|press| match press.held {
                Held::Gesture { long, .. } => long,
                _ => None,
            })
            .chain(self.rests.then(|| rested_long(root, now)).flatten())
            .chain(
                self.springing
                    .as_ref()
                    .and_then(|springing| springing.opens),
            )
            .chain(self.bars(root, now))
            .chain(step_code_glides(root, now, told))
            .chain(lens_due)
            .chain(banding)
            .chain(edging)
            .min()
    }

    fn tick_long_presses<M: Clone>(&mut self, root: &Node<M>, now: Instant, told: &mut Vec<M>) {
        for press in &mut self.presses {
            let Held::Gesture {
                done,
                deferred_menu,
                long,
                held_long,
                ..
            } = &mut press.held
            else {
                continue;
            };
            if long.is_some_and(|long| long <= now) {
                *long = None;
                *held_long = true;
                let held = holder(root, press.target)
                    .and_then(|holder| find(root, holder, Frame::SURFACE))
                    .and_then(|(node, _)| {
                        let pointer = press.by == Finger::Pointer;
                        let handlers = node.handlers.get()?;
                        let long_press = handlers.long_press.as_ref()?;
                        (!pointer || !handlers.held_by_fingers).then(|| {
                            (
                                super::Secondary::Tell(long_press.clone()),
                                handlers.held_by_fingers,
                            )
                        })
                    })
                    .or_else(|| {
                        let (x, y) = press.at;
                        (press.by != Finger::Pointer)
                            .then(|| finger_menu(root, x, y))
                            .flatten()
                            .map(|held| (held, true))
                    });
                if let Some((held, touch_deferred)) = held {
                    *done = true;
                    *deferred_menu = touch_deferred
                        || matches!(
                            held,
                            super::Secondary::Menu(..) | super::Secondary::TextMenu(..)
                        );
                    if matches!(press.by, Finger::Touch(_)) {
                        self.long_press_touch = Some(press.by);
                    }
                    match held {
                        super::Secondary::Tell(message) => told.push(message),
                        super::Secondary::Menu(id, local) => {
                            self.pressed.context_menus.push(ContextMenuOpen {
                                id,
                                local,
                                keyed: false,
                                touch: matches!(press.by, Finger::Touch(_)).then_some(press.by),
                                builtin_text: false,
                            });
                        }
                        super::Secondary::TextMenu(id, local) => {
                            self.pressed.context_menus.push(ContextMenuOpen {
                                id,
                                local,
                                keyed: false,
                                touch: matches!(press.by, Finger::Touch(_)).then_some(press.by),
                                builtin_text: true,
                            });
                        }
                    }
                    self.felt.push(Haptic::Press);
                } else if matches!(press.by, Finger::Touch(_)) && carries_target(root, press.target)
                {
                    self.felt.push(Haptic::Press);
                }
            }
        }
    }

    pub(crate) fn mark<M>(&self, root: &mut Node<M>) {
        let taking = self.taking.zip(self.carried_at);
        mark(
            root,
            Frame::SURFACE,
            self.pointer,
            self.popup_hover_anchor,
            &self.presses,
            &self.torn_off,
            false,
            taking,
        );
    }
}
