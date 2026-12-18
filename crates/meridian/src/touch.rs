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
        if self.touchscreens == 0 {
            self.seat.set_touch(true);
        }
        self.touchscreens += 1;
    }

    pub(crate) fn remove_touchscreen(&mut self) {
        self.touchscreens = self.touchscreens.saturating_sub(1);
        if self.touchscreens == 0 {
            self.cancel_touches();
            self.seat.set_touch(false);
        }
    }

    pub(crate) fn touch_down(&mut self, id: u32, at: Point<f64, Logical>, time: InputTime) {
        if self.lid.is_closed() || self.dark_touch_down(id, at, time) {
            return;
        }
        self.pending_touch_frame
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
                self.touches.insert(id, Finger::Pointer);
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
            Finger::Nothing => {}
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
        self.touches.insert(id, finger);
    }

    pub(crate) fn touch_moved(&mut self, id: u32, at: Point<f64, Logical>, time: InputTime) {
        if self.lid.is_closed() || self.dark_touch_moved(id, at) {
            return;
        }
        self.pending_touch_frame
            .push(PendingTouchEvent::Motion { id, at, time });
    }

    pub(crate) fn deliver_moved(&mut self, id: u32, at: Point<f64, Logical>, time: InputTime) {
        match self.touches.get_mut(&id) {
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
        if self.lid.is_closed() || self.dark_touch_up(id, time) {
            return;
        }
        self.pending_touch_frame
            .push(PendingTouchEvent::Up { id, time });
    }

    pub(crate) fn deliver_up(&mut self, id: u32, time: InputTime) {
        match self.touches.remove(&id) {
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
            Some(Finger::Nothing) | None => {}
        }
        if self.touches.is_empty() && !self.seat.touch.has_fingers() {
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
        if self.lid.is_closed() || ids.is_empty() {
            return;
        }
        let mut active = Vec::new();
        for &id in ids {
            if self.dark_touch_cancelled(id) {
                continue;
            }
            let only_unframed = !self.finger_places.contains_key(&id)
                && self
                    .pending_touch_frame
                    .iter()
                    .any(|event| event.id() == id);
            self.pending_touch_frame.retain(|event| event.id() != id);
            if !only_unframed {
                active.push(id);
            }
        }
        if active.is_empty() {
            return;
        }
        for id in active {
            self.finger_places.remove(&id);
            if !self.touch_gesture_cancelled(id) {
                self.withdraw_touch(id);
            }
        }
        if !self.pending_touch_frame.is_empty() {
            self.flush_touch_frame();
            self.touch_frame_end();
        }
    }

    fn withdraw_touch(&mut self, id: u32) {
        match self.touches.get(&id) {
            Some(Finger::Pointer) => {
                self.touches.remove(&id);
                let now = InputTime::now();
                self.withdraw_pointer_press(now);
                self.put_pointer_away(now);
            }
            Some(Finger::Untouched(_)) => {
                if let Some(Finger::Untouched(mut untouched)) = self.touches.remove(&id) {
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
            Some(Finger::Nothing) => {
                self.touches.remove(&id);
            }
            None => {}
        }
    }

    fn withdraw_surface_touch(&mut self, id: u32, surface: &WlSurface) {
        let window_slot = self.seat.touch.window_slot();
        let mut cancelled_slots = vec![id];
        let mut cancelled_surfaces = vec![surface.clone()];
        self.touches.retain(|&slot, finger| {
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
        if self.pending_touch_frame.is_empty() {
            return;
        }
        let batch = std::mem::take(&mut self.pending_touch_frame);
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
            if self.touches.contains_key(&id) || self.finger_places.contains_key(&id) {
                continue;
            }
            self.finger_places.insert(id, at);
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
            if let Some(place) = self.finger_places.get_mut(&id) {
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
        self.finger_places.remove(&id);
        if !self.touch_gesture_up(id, time) {
            self.deliver_up(id, time);
        }
    }

    pub(crate) fn inject_touch(&mut self, action: TouchAction, ago: Duration) -> Response {
        if self.touchscreens == 0 {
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
        let Some(Finger::Untouched(untouched)) = self.touches.get_mut(&id) else {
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
        self.pending_touch_frame.clear();
        self.cancel_touch_gesture();
        self.finger_places.clear();
        self.withdraw_touches();
        self.touch_cancel_all();
    }

    pub(crate) fn withdraw_touches(&mut self) {
        let ids: Vec<u32> = self.touches.keys().copied().collect();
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
        if self.press_rotate_button(at) {
            return Finger::Nothing;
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
        if self
            .resize_target_at(at, crate::pointer::FINGER_BORDER)
            .is_some()
        {
            return self.pointer_finger();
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
            || self.pressed_button.is_some()
            || self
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
mod tests {
    use calloop::EventLoop;

    use super::*;
    use crate::{
        config::{BackendKind, Config, SettingsSource},
        geometry::Size,
        grabs::{FingerGrab, MoveGrab},
        window::WindowId,
    };

    #[test]
    fn pointer_finger_is_blocked_while_touch_holds_window() {
        let mut event_loop = EventLoop::try_new().expect("event loop");
        let config = Config {
            backend: BackendKind::Headless { outputs: 1 },
            output_size: Some(Size::from((800, 600))),
            settings: SettingsSource::Fixed,
            ..Config::default()
        };
        let mut state = State::new(&config, &mut event_loop, false).expect("headless state");

        assert!(matches!(state.pointer_finger(), Finger::Pointer));

        state.hold_window_by_finger(
            1,
            FingerGrab::Move(MoveGrab {
                start: (200.0, 100.0).into(),
                window: WindowId(1),
                origin: (150, 80).into(),
                unfill: false,
                by_touch: true,
            }),
        );
        assert!(matches!(state.pointer_finger(), Finger::Nothing));

        state.touch_up_of(1, InputTime::from_millis(10));
        assert!(matches!(state.pointer_finger(), Finger::Pointer));
    }

    #[test]
    fn single_slot_cancel_preserves_other_slots_in_finger_places() {
        let mut event_loop = EventLoop::try_new().expect("event loop");
        let config = Config {
            backend: BackendKind::Headless { outputs: 1 },
            output_size: Some(Size::from((800, 600))),
            settings: SettingsSource::Fixed,
            ..Config::default()
        };
        let mut state = State::new(&config, &mut event_loop, false).expect("headless state");
        let now = InputTime::now();

        state.touch_down(1, (100.0, 100.0).into(), now);
        state.touch_down(2, (200.0, 100.0).into(), now);
        state.touch_frame();
        assert!(state.touch_gesture_pending());

        state.touch_cancelled(1);
        assert!(!state.finger_places.contains_key(&1));
        assert!(state.finger_places.contains_key(&2));
        assert!(state.touch_gesture_pending());

        state.touch_down(3, (300.0, 100.0).into(), now);
        state.touch_down(4, (400.0, 100.0).into(), now);
        state.touch_frame();
        assert!(matches!(
            state.touch_gesture,
            Some(crate::touch_gestures::TouchGesture::Fingers(_))
        ));

        state.touch_cancelled(2);
        assert!(!state.finger_places.contains_key(&2));
        assert!(state.finger_places.contains_key(&3));
        assert!(state.finger_places.contains_key(&4));
        assert!(matches!(
            state.touch_gesture,
            Some(crate::touch_gestures::TouchGesture::Spent)
        ));

        state.touch_up(3, now);
        state.touch_up(4, now);
        state.touch_frame();
        assert!(state.finger_places.is_empty());
        assert!(state.touch_gesture.is_none());
    }

    fn headless_state() -> (EventLoop<'static, State>, State) {
        let mut event_loop = EventLoop::try_new().expect("event loop");
        let config = Config {
            backend: BackendKind::Headless { outputs: 1 },
            output_size: Some(Size::from((800, 600))),
            settings: SettingsSource::Fixed,
            ..Config::default()
        };
        let state = State::new(&config, &mut event_loop, false).expect("headless state");
        (event_loop, state)
    }

    #[test]
    fn flush_touch_frame_preserves_motion_before_up_and_handles_slot_reuse() {
        let (_event_loop, mut state) = headless_state();
        let now = InputTime::now();

        // Final motion on a lifting slot must apply before the lift ends the gesture.
        state.touch_down(1, (200.0, 200.0).into(), now);
        state.touch_down(2, (260.0, 200.0).into(), now);
        state.touch_down(3, (320.0, 200.0).into(), now);
        state.touch_frame();
        let later = InputTime::from_micros(now.micros() + 20_000);
        state.touch_moved(1, (200.0, 20.0).into(), later);
        state.touch_moved(2, (260.0, 20.0).into(), later);
        state.touch_moved(3, (320.0, 20.0).into(), later);
        state.touch_up(3, later);
        state.touch_frame();
        assert!(
            state.overview_active(),
            "same-frame motion before up was dropped"
        );
        state.touch_up(1, later);
        state.touch_up(2, later);
        state.touch_frame();

        // Up -> Down -> Up on the same slot in one frame must not leave the slot stuck.
        state.touch_down(1, (100.0, 100.0).into(), later);
        state.touch_frame();
        state.touch_up(1, later);
        state.touch_down(1, (120.0, 120.0).into(), later);
        state.touch_up(1, later);
        state.touch_frame();
        assert!(state.finger_places.is_empty());
        assert!(state.touch_gesture.is_none());
    }

    #[test]
    fn mid_frame_cancel_keeps_new_fingers_out_of_spent_and_unframed_cancel_retains_peers() {
        let (_event_loop, mut state) = headless_state();
        let now = InputTime::now();

        // Unframed cancel removes only its own slot while leaving sibling slots queued.
        state.touch_down(1, (100.0, 100.0).into(), now);
        state.touch_down(2, (200.0, 100.0).into(), now);
        state.touch_cancelled(1);
        assert_eq!(state.pending_touch_frame.len(), 1);
        assert_eq!(state.pending_touch_frame[0].id(), 2);
        state.touch_frame();
        assert!(!state.finger_places.contains_key(&1));
        assert!(state.finger_places.contains_key(&2));

        // Cancelling an already-down slot mid-frame must not combine with new Downs into Spent.
        state.touch_down(3, (300.0, 100.0).into(), now);
        state.touch_down(4, (400.0, 100.0).into(), now);
        state.touch_cancelled(2);
        assert!(!state.finger_places.contains_key(&2));
        assert!(state.finger_places.contains_key(&3));
        assert!(state.finger_places.contains_key(&4));
        assert!(
            state.touch_gesture_pending(),
            "new fingers swallowed into {:?}",
            state.touch_gesture
        );
        assert!(state.pending_touch_frame.is_empty());
    }

    #[test]
    fn single_finger_edge_gesture_transitions_to_spent_when_extra_fingers_remain() {
        let (_event_loop, mut state) = headless_state();
        state.shell.desktop.behaviour.bottom_edge_gestures = true;
        let now = InputTime::now();

        // End via lift while an extra swallowed finger stays down.
        state.touch_down(1, (400.0, 595.0).into(), now);
        state.touch_frame();
        state.touch_moved(1, (400.0, 560.0).into(), now);
        state.touch_frame();
        state.touch_down(2, (200.0, 300.0).into(), now);
        state.touch_frame();
        state.touch_up(1, now);
        state.touch_frame();
        assert!(matches!(
            state.touch_gesture,
            Some(crate::touch_gestures::TouchGesture::Spent)
        ));
        state.touch_up(2, now);
        state.touch_frame();
        assert!(state.touch_gesture.is_none());

        // End via cancel while an extra swallowed finger stays down.
        state.touch_down(1, (400.0, 595.0).into(), now);
        state.touch_frame();
        state.touch_moved(1, (400.0, 560.0).into(), now);
        state.touch_frame();
        state.touch_down(2, (200.0, 300.0).into(), now);
        state.touch_frame();
        state.touch_cancelled(1);
        assert!(matches!(
            state.touch_gesture,
            Some(crate::touch_gestures::TouchGesture::Spent)
        ));
        state.touch_up(2, now);
        state.touch_frame();
        assert!(state.touch_gesture.is_none());
    }

    #[test]
    fn batch_cancel_drops_queued_sibling_slots_before_flushing() {
        let (_event_loop, mut state) = headless_state();
        let now = InputTime::now();

        state.touch_down(1, (100.0, 100.0).into(), now);
        state.touch_frame();
        assert!(state.finger_places.contains_key(&1));

        state.touch_down(2, (200.0, 100.0).into(), now);
        state.touch_down(3, (300.0, 100.0).into(), now);
        state.touch_down(4, (400.0, 100.0).into(), now);
        state.touch_cancelled_many(&[1, 2, 3]);

        assert!(!state.finger_places.contains_key(&1));
        assert!(!state.finger_places.contains_key(&2));
        assert!(!state.finger_places.contains_key(&3));
        assert!(state.finger_places.contains_key(&4));
        assert!(state.touch_gesture_pending());
        assert!(state.pending_touch_frame.is_empty());
    }
}
