//! Touch: a finger on a client's surface reaches it as touch; on a window's
//! frame or titlebar, one finger at a time works it as the pointer would, so
//! it moves, resizes, maximizes and closes windows the same way. On the
//! surface of a client that takes no touch, a finger works the pointer as
//! on a phone: a tap clicks, a drag scrolls, and held still first, a drag
//! holds the button, to select or carry.

use std::time::Duration;

use calloop::{
    RegistrationToken,
    timer::{TimeoutAction, Timer},
};

use wayland_server::{Resource, protocol::wl_surface::WlSurface};

use crate::{
    control::{Response, TouchAction},
    geometry::{Logical, Point},
    pointer::BTN_LEFT,
    render::SurfaceHit,
    seat::events::{Axis, AxisFrame, AxisRelativeDirection, AxisSource, ButtonState, InputTime},
    state::State,
};

/// How long a finger stays still to hold the button, and how far it goes
/// before it scrolls instead.
const LONG_PRESS: Duration = Duration::from_millis(500);
pub(crate) const NEAR: f64 = 8.0;

/// What a finger down works.
#[derive(Debug, Clone)]
pub enum Finger {
    /// A frame or titlebar, through the pointer's left button.
    Pointer,
    /// A client's surface that takes no touch, through the pointer.
    Untouched(Untouched),
    /// A client's surface, whose origin in the layout stays where it was
    /// when the finger came down, and where the finger is.
    Surface(SurfaceHit, Point<f64, Logical>),
    /// Dim glass behind an open scratchpad; a tap dismisses the scratchpad on lift.
    ScratchpadGlass {
        from: Point<f64, Logical>,
        moved: bool,
    },
    Nothing,
}

/// A finger working the pointer on a client that takes no touch: where it
/// came down and was last, and what it does so far.
#[derive(Debug, Clone)]
pub struct Untouched {
    from: Point<f64, Logical>,
    last: Point<f64, Logical>,
    doing: Doing,
    long_press: Option<RegistrationToken>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Doing {
    Resting,
    Scrolling,
    Holding,
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum PendingTouchEvent {
    Down {
        id: u32,
        at: Point<f64, Logical>,
        time: InputTime,
    },
    Motion {
        id: u32,
        at: Point<f64, Logical>,
        time: InputTime,
    },
    Up {
        id: u32,
        time: InputTime,
    },
}

impl PendingTouchEvent {
    fn id(self) -> u32 {
        match self {
            Self::Down { id, .. } | Self::Motion { id, .. } | Self::Up { id, .. } => id,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pressing {
    Finger,
    Pen,
}

impl State {
    pub(crate) fn add_touchscreen(&mut self) {
        if self.touch.touchscreens == 0 {
            self.seat.set_touch(true);
        }
        self.touch.touchscreens += 1;
    }

    pub(crate) fn remove_touchscreen(&mut self) {
        self.touch.touchscreens = self.touch.touchscreens.saturating_sub(1);
        if self.touch.touchscreens == 0 {
            self.cancel_touches();
            self.seat.set_touch(false);
        }
    }

    pub(crate) fn touch_down(&mut self, id: u32, at: Point<f64, Logical>, time: InputTime) {
        if self.keys.lid.is_closed() || self.dark_touch_down(id, at, time) {
            return;
        }
        self.touch
            .pending_touch_frame
            .push(PendingTouchEvent::Down { id, at, time });
    }

    pub(crate) fn deliver_down(&mut self, id: u32, at: Point<f64, Logical>, time: InputTime) {
        let mut finger = if self.close_menus_elsewhere(at, time) {
            Finger::Nothing
        } else {
            self.finger_at(at)
        };
        match &finger {
            Finger::Pointer => {
                // Its press is known as a finger's, which reaches further.
                self.touch.touches.insert(id, Finger::Pointer);
                self.take_pointer_for_finger();
                self.pointer_moved(at, time);
                self.pointer_button(BTN_LEFT, ButtonState::Pressed, time);
            }
            Finger::Untouched(_) => {
                self.take_pointer_for_finger();
                self.pointer_moved(at, time);
            }
            Finger::Surface(hit, _) => {
                self.touch_down_on(id, hit.clone(), at, time);
            }
            Finger::ScratchpadGlass { .. } | Finger::Nothing => {}
        }
        if let Finger::Untouched(untouched) = &mut finger {
            untouched.long_press = self
                .loop_handle
                .insert_source(Timer::from_duration(LONG_PRESS), move |_, (), state| {
                    state.held_long(id);
                    TimeoutAction::Drop
                })
                .ok();
        }
        self.touch.touches.insert(id, finger);
    }

    pub(crate) fn touch_moved(&mut self, id: u32, at: Point<f64, Logical>, time: InputTime) {
        if self.keys.lid.is_closed() || self.dark_touch_moved(id, at) {
            return;
        }
        self.touch
            .pending_touch_frame
            .push(PendingTouchEvent::Motion { id, at, time });
    }

    pub(crate) fn deliver_moved(&mut self, id: u32, at: Point<f64, Logical>, time: InputTime) {
        match self.touch.touches.get_mut(&id) {
            Some(Finger::Pointer) => self.pointer_moved(at, time),
            Some(Finger::Untouched(untouched)) => {
                let (from, last) = (untouched.from, untouched.last);
                untouched.last = at;
                match untouched.doing {
                    Doing::Resting if (at.x - from.x).hypot(at.y - from.y) > NEAR => {
                        untouched.doing = Doing::Scrolling;
                        if let Some(token) = untouched.long_press.take() {
                            self.loop_handle.remove(token);
                        }
                        self.finger_scrolled(last - at, false, time);
                    }
                    Doing::Resting => {}
                    Doing::Scrolling => self.finger_scrolled(last - at, false, time),
                    Doing::Holding => self.pointer_moved(at, time),
                }
            }
            Some(Finger::Surface(_, last)) => {
                *last = at;
                self.touch_motion(id, at, time);
            }
            Some(Finger::ScratchpadGlass { from, moved }) => {
                if (at.x - from.x).hypot(at.y - from.y) > NEAR {
                    *moved = true;
                }
            }
            Some(Finger::Nothing) | None => {}
        }
    }

    fn touch_motion(&mut self, id: u32, at: Point<f64, Logical>, time: InputTime) {
        // The icon of a drag a finger carries follows it.
        if let Some((_, finger)) = self
            .shell
            .drag_finger
            .as_mut()
            .filter(|(slot, _)| *slot == id)
        {
            *finger = at;
            self.queue_frame();
        }
        self.touch_motion_of(id, at, time);
    }

    pub(crate) fn touch_up(&mut self, id: u32, time: InputTime) {
        if self.keys.lid.is_closed() || self.dark_touch_up(id, time) {
            return;
        }
        self.touch
            .pending_touch_frame
            .push(PendingTouchEvent::Up { id, time });
    }

    pub(crate) fn deliver_up(&mut self, id: u32, time: InputTime) {
        match self.touch.touches.remove(&id) {
            Some(Finger::Pointer) => {
                self.pointer_button(BTN_LEFT, ButtonState::Released, time);
                self.put_pointer_away(time);
            }
            Some(Finger::Untouched(untouched)) => {
                self.untouched_lifted(untouched, time);
                self.put_pointer_away(time);
            }
            Some(Finger::Surface(..)) => {
                self.touch_up_of(id, time);
            }
            Some(Finger::ScratchpadGlass { moved: false, .. }) => {
                self.hide_scratchpad(true);
            }
            Some(Finger::ScratchpadGlass { moved: true, .. } | Finger::Nothing) | None => {}
        }
        if self.touch.touches.is_empty() && !self.seat.touch.has_fingers() {
            self.hide_text_loupe();
        }
    }

    /// Takes a finger back from what it worked. Clients can only be told
    /// that all their touches were canceled, so every finger on a surface
    /// goes.
    pub(crate) fn touch_cancelled(&mut self, id: u32) {
        self.touch_cancelled_many(&[id]);
    }

    pub(crate) fn touch_cancelled_many(&mut self, ids: &[u32]) {
        if self.keys.lid.is_closed() || ids.is_empty() {
            return;
        }
        let mut active = Vec::new();
        for &id in ids {
            if self.dark_touch_cancelled(id) {
                continue;
            }
            let only_unframed = !self.touch.finger_places.contains_key(&id)
                && self
                    .touch
                    .pending_touch_frame
                    .iter()
                    .any(|event| event.id() == id);
            self.touch
                .pending_touch_frame
                .retain(|event| event.id() != id);
            if !only_unframed {
                active.push(id);
            }
        }
        if active.is_empty() {
            return;
        }
        for id in active {
            self.touch.finger_places.remove(&id);
            if !self.touch_gesture_cancelled(id) {
                self.withdraw_touch(id);
            }
        }
        if !self.touch.pending_touch_frame.is_empty() {
            self.flush_touch_frame();
            self.touch_frame_end();
        }
    }

    fn withdraw_touch(&mut self, id: u32) {
        match self.touch.touches.get(&id) {
            Some(Finger::Pointer) => {
                self.touch.touches.remove(&id);
                let now = InputTime::now();
                self.withdraw_pointer_press(now);
                self.put_pointer_away(now);
            }
            Some(Finger::Untouched(_)) => {
                if let Some(Finger::Untouched(mut untouched)) = self.touch.touches.remove(&id) {
                    if let Some(token) = untouched.long_press.take() {
                        self.loop_handle.remove(token);
                    }
                    let now = InputTime::now();
                    match untouched.doing {
                        Doing::Resting => {}
                        Doing::Scrolling => {
                            self.finger_scrolled(Point::from((0.0, 0.0)), true, now);
                        }
                        Doing::Holding => self.withdraw_pointer_press(now),
                    }
                    self.put_pointer_away(now);
                }
            }
            Some(Finger::Surface((surface, _), _)) => {
                let surface = surface.clone();
                self.withdraw_surface_touch(id, &surface);
            }
            Some(Finger::ScratchpadGlass { .. } | Finger::Nothing) => {
                self.touch.touches.remove(&id);
            }
            None => {}
        }
    }

    fn withdraw_surface_touch(&mut self, id: u32, surface: &WlSurface) {
        let window_slot = self.seat.touch.window_slot();
        let mut cancelled_slots = vec![id];
        let mut cancelled_surfaces = vec![surface.clone()];
        self.touch.touches.retain(|&slot, finger| {
            let sibling_surface = (slot != id && window_slot != Some(slot))
                .then_some(finger)
                .and_then(|finger| match finger {
                    Finger::Surface((other, _), _) if other.id().same_client_as(&surface.id()) => {
                        Some(other)
                    }
                    _ => None,
                });
            if let Some(other) = sibling_surface {
                cancelled_slots.push(slot);
                if !cancelled_surfaces.contains(other) {
                    cancelled_surfaces.push(other.clone());
                }
                return false;
            }
            slot != id
        });
        self.cancel_touch_client(surface, &cancelled_slots);
        for cancelled in &cancelled_surfaces {
            if !self.seat.touch.has_finger_on(cancelled) {
                self.clear_text_loupe_for(cancelled);
            }
        }
    }

    pub(crate) fn touch_frame(&mut self) {
        self.flush_touch_frame();
        self.touch_frame_end();
    }

    fn flush_touch_frame(&mut self) {
        if self.touch.pending_touch_frame.is_empty() {
            return;
        }
        let batch = std::mem::take(&mut self.touch.pending_touch_frame);
        self.seat_used();
        let mut downs: Vec<(u32, Point<f64, Logical>, InputTime)> = Vec::new();
        let mut motions: Vec<(u32, Point<f64, Logical>, InputTime)> = Vec::new();
        let mut ups: Vec<(u32, InputTime)> = Vec::new();
        for event in batch {
            match event {
                PendingTouchEvent::Down { id, at, time } => {
                    let reusing = !ups.is_empty()
                        || downs.iter().any(|&(seen, ..)| seen == id)
                        || motions.iter().any(|&(seen, ..)| seen == id);
                    if reusing {
                        self.flush_touch_segment(&mut downs, &mut motions, &mut ups);
                    }
                    downs.push((id, at, time));
                }
                PendingTouchEvent::Motion { id, at, time } => {
                    if ups.iter().any(|&(seen, _)| seen == id) {
                        self.flush_touch_segment(&mut downs, &mut motions, &mut ups);
                    }
                    motions.push((id, at, time));
                }
                PendingTouchEvent::Up { id, time } => {
                    if ups.iter().any(|&(seen, _)| seen == id) {
                        self.flush_touch_segment(&mut downs, &mut motions, &mut ups);
                    }
                    ups.push((id, time));
                }
            }
        }
        self.flush_touch_segment(&mut downs, &mut motions, &mut ups);
    }

    fn flush_touch_segment(
        &mut self,
        downs: &mut Vec<(u32, Point<f64, Logical>, InputTime)>,
        motions: &mut Vec<(u32, Point<f64, Logical>, InputTime)>,
        ups: &mut Vec<(u32, InputTime)>,
    ) {
        if !downs.is_empty() {
            let batch = std::mem::take(downs);
            self.apply_touch_downs(&batch);
        }
        if !motions.is_empty() {
            let batch = std::mem::take(motions);
            self.apply_touch_motions(&batch);
        }
        for (id, time) in ups.drain(..) {
            self.apply_touch_up(id, time);
        }
        self.touch_frame_end();
    }

    fn apply_touch_downs(&mut self, downs: &[(u32, Point<f64, Logical>, InputTime)]) {
        let mut fresh = Vec::new();
        for &(id, at, time) in downs {
            self.backend.log_event(
                "input",
                format_args!("touch down id={id} x={:.1} y={:.1}", at.x, at.y),
            );
            if self.touch.touches.contains_key(&id) || self.touch.finger_places.contains_key(&id) {
                continue;
            }
            self.touch.finger_places.insert(id, at);
            fresh.push((id, at, time));
        }
        let Some(&(_, _, first_time)) = fresh.first() else {
            return;
        };
        self.rest_pointer();
        self.put_pointer_away(first_time);
        if !self.touch_gesture_downs(&fresh) {
            for (id, at, time) in fresh {
                self.deliver_down(id, at, time);
            }
        }
    }

    fn apply_touch_motions(&mut self, motions: &[(u32, Point<f64, Logical>, InputTime)]) {
        if motions.is_empty() {
            return;
        }
        for &(id, at, _) in motions {
            if let Some(place) = self.touch.finger_places.get_mut(&id) {
                *place = at;
            }
        }
        if !self.touch_gesture_moved_batch(motions) {
            for &(id, at, time) in motions {
                self.deliver_moved(id, at, time);
            }
        }
    }

    fn apply_touch_up(&mut self, id: u32, time: InputTime) {
        self.backend
            .log_event("input", format_args!("touch up id={id}"));
        self.touch.finger_places.remove(&id);
        if !self.touch_gesture_up(id, time) {
            self.deliver_up(id, time);
        }
    }

    pub(crate) fn inject_touch(&mut self, action: TouchAction, ago: Duration) -> Response {
        if self.touch.touchscreens == 0 {
            return Response::error("there is no touchscreen");
        }
        let micros = u64::try_from(ago.as_micros()).unwrap_or(u64::MAX);
        let time = InputTime::from_micros(InputTime::now().micros().saturating_sub(micros));
        match action {
            TouchAction::Down { finger, x, y } => self.touch_down(finger, (x, y).into(), time),
            TouchAction::Move { finger, x, y } => self.touch_moved(finger, (x, y).into(), time),
            TouchAction::Up { finger } => self.touch_up(finger, time),
            TouchAction::Cancel { finger } => self.touch_cancelled(finger),
        }
        self.touch_frame();
        Response::Done
    }

    fn held_long(&mut self, id: u32) {
        let Some(Finger::Untouched(untouched)) = self.touch.touches.get_mut(&id) else {
            return;
        };
        untouched.long_press = None;
        if untouched.doing == Doing::Resting {
            untouched.doing = Doing::Holding;
            self.pointer_button(BTN_LEFT, ButtonState::Pressed, InputTime::now());
        }
    }

    fn untouched_lifted(&mut self, mut untouched: Untouched, time: InputTime) {
        if let Some(token) = untouched.long_press.take() {
            self.loop_handle.remove(token);
        }
        match untouched.doing {
            Doing::Resting => {
                self.pointer_button(BTN_LEFT, ButtonState::Pressed, time);
                self.pointer_button(BTN_LEFT, ButtonState::Released, time);
            }
            Doing::Scrolling => self.finger_scrolled(Point::from((0.0, 0.0)), true, time),
            Doing::Holding => self.pointer_button(BTN_LEFT, ButtonState::Released, time),
        }
    }

    fn finger_scrolled(&mut self, by: Point<f64, Logical>, lifted: bool, time: InputTime) {
        let mut frame = AxisFrame::new(time).source(AxisSource::Finger);
        for (axis, value) in [(Axis::Horizontal, by.x), (Axis::Vertical, by.y)] {
            frame = frame
                .value(axis, value)
                .relative_direction(axis, AxisRelativeDirection::Inverted);
            if lifted {
                frame = frame.stop(axis);
            }
        }
        self.pointer_axis(frame);
        self.pointer_frame();
    }

    pub(crate) fn cancel_touches(&mut self) {
        self.touch.pending_touch_frame.clear();
        self.cancel_touch_gesture();
        self.touch.finger_places.clear();
        self.withdraw_touches();
        self.touch_cancel_all();
    }

    pub(crate) fn withdraw_touches(&mut self) {
        let ids: Vec<u32> = self.touch.touches.keys().copied().collect();
        for id in ids {
            self.withdraw_touch(id);
        }
    }

    pub(crate) fn finger_at(&mut self, at: Point<f64, Logical>) -> Finger {
        self.pressed_at(at, Pressing::Finger)
    }

    pub(crate) fn pressed_at(&mut self, at: Point<f64, Logical>, by: Pressing) -> Finger {
        if self.locked() {
            if let Some((_, hit)) = self.keyboard_over_lock_under(at) {
                return Finger::Surface(hit, at);
            }
            let hit = self.lock_surface_under(at);
            if hit.is_some() {
                self.press_lock(at);
            }
            return hit.map_or(Finger::Nothing, |hit| Finger::Surface(hit, at));
        }
        if let Some(hit) = self.shell.method_popup_under(at) {
            return Finger::Surface(hit, at);
        }
        if !self.overview_active()
            && let Some(hit) = self.shell.x11_menu_under(at)
        {
            return self.surface_finger(hit, at, by);
        }
        if self.press_rotate_button(at) {
            return Finger::Nothing;
        }
        if self.switcher_shown() || self.snap_layouts_under(at) {
            return self.pointer_finger();
        }
        if let Some((layer, hit)) = self.layer_above_over_popups(at) {
            self.press_layer(&layer);
            return self.surface_finger(hit, at, by);
        }
        if let Some((id, hit)) = self.window_popup_under(at) {
            self.focus(Some(id));
            return self.surface_finger(hit, at, by);
        }
        if let Some((layer, hit)) = self.layer_above(at) {
            self.press_layer(&layer);
            return self.surface_finger(hit, at, by);
        }
        if self.overview_active() {
            return self.pointer_finger();
        }
        if self.press_lost_stream(at) {
            return Finger::Nothing;
        }
        match self.window_under(at) {
            Some((_, None)) => self.pointer_finger(),
            Some((id, Some(hit))) => {
                self.focus(Some(id));
                if self.shell.modal_child(id).is_some() {
                    Finger::Nothing
                } else {
                    self.surface_finger(hit, at, by)
                }
            }
            None if self
                .resize_target_at(at, crate::pointer::FINGER_BORDER)
                .is_some() =>
            {
                self.pointer_finger()
            }
            None if self.scratchpad_glass_at(at) => Finger::ScratchpadGlass {
                from: at,
                moved: false,
            },
            None => match self.layer_below(at) {
                Some((layer, hit)) => {
                    self.press_layer(&layer);
                    self.surface_finger(hit, at, by)
                }
                None => Finger::Nothing,
            },
        }
    }

    fn surface_finger(&self, hit: SurfaceHit, at: Point<f64, Logical>, by: Pressing) -> Finger {
        if by == Pressing::Pen || self.seat.touch.heard_by(&hit.0) {
            Finger::Surface(hit, at)
        } else {
            match self.pointer_finger() {
                Finger::Pointer => Finger::Untouched(Untouched {
                    from: at,
                    last: at,
                    doing: Doing::Resting,
                    long_press: None,
                }),
                other => other,
            }
        }
    }

    fn pointer_finger(&self) -> Finger {
        let held = self.seat.pointer.is_grabbed()
            || self.seat.touch.grab().is_some()
            || self.seat.touch.holds_window()
            || self.pointer.pressed_button.is_some()
            || self
                .touch
                .touches
                .values()
                .any(|finger| matches!(finger, Finger::Pointer | Finger::Untouched(_)));
        if held {
            Finger::Nothing
        } else {
            Finger::Pointer
        }
    }
}

#[cfg(test)]
mod tests;
