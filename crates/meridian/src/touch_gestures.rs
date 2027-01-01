//! Touchscreen gestures. A finger landing on the edge a hidden dock is along
//! is held back from what is under it until it is known whether it swipes
//! away from it: away, it brings the dock out a few moments, the dock coming
//! with it. One down from the top edge opens the Connectivity Shelf, or over a
//! fullscreen window, which hides the bar, brings the bar in first, coming
//! down with it. Three fingers or more are the touchpad's three-finger swipe
//! and pinch: the overview up and down, the workspaces across, the window in
//! use into fullscreen spread apart and out of it pinched. With the bottom
//! edge's gestures on, one finger from the bottom edge swipes as three do:
//! flick up to go home, pull up and pause for the overview (or swipe up in the
//! overview to close it), or swipe along the edge between workspaces. Anything
//! else reaches what is under the fingers as it would without them.

mod edge;
mod gesture;

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use calloop::{
    RegistrationToken,
    timer::{TimeoutAction, Timer},
};
use tracing::warn;

pub(crate) use self::edge::bottom_revealed;
#[cfg(test)]
use self::gesture::{BEZEL_BAND, away_from, on_edge, on_edge_within};
use self::gesture::{
    BufferedEvent, FingersStep, PendingEdge, RESTING, classify_fingers, hold_deadline, middle,
    spread,
};
pub(crate) use self::gesture::{DECIDING, Doing, Edge, PendingTouch, TouchGesture};
use crate::{
    geometry::{Logical, Point},
    outputs::Output,
    seat::events::InputTime,
    shell::output_area,
    state::State,
    stream_workspaces::STREAM_FINGERS,
};

impl State {
    pub(crate) fn touch_gesture_pending(&self) -> bool {
        matches!(self.touch.touch_gesture, Some(TouchGesture::Pending(_)))
    }

    pub(super) fn disarm_pending(&mut self, timer: Option<RegistrationToken>) {
        if let Some(token) = timer {
            self.loop_handle.remove(token);
        }
    }

    fn arm_pending_timer(&mut self, duration: Duration) -> Option<(RegistrationToken, u64)> {
        self.touch.touch_pending_gen = self.touch.touch_pending_gen.wrapping_add(1);
        let generation = self.touch.touch_pending_gen;
        let timer = self.loop_handle.insert_source(
            Timer::from_duration(duration),
            move |_, (), state: &mut State| {
                if matches!(
                    &state.touch.touch_gesture,
                    Some(TouchGesture::Pending(pending)) if pending.generation == generation
                ) {
                    state.release_pending();
                }
                TimeoutAction::Drop
            },
        );
        match timer {
            Ok(token) => Some((token, generation)),
            Err(error) => {
                warn!("buffered touch grace timer failed to register: {error}");
                None
            }
        }
    }

    fn edge_gesture_at(&self, at: Point<f64, Logical>) -> Option<PendingEdge> {
        if let Some(edge) = self.dock_edge_swipes_at(at) {
            Some(PendingEdge { edge, keys: false })
        } else if self.bottom_stands_in_at(at) {
            Some(PendingEdge {
                edge: Edge::Bottom,
                keys: false,
            })
        } else if self.top_swipes_at(at) {
            Some(PendingEdge {
                edge: Edge::Top,
                keys: false,
            })
        } else {
            self.keys_pull_at(at)
                .map(|edge| PendingEdge { edge, keys: true })
        }
    }

    fn over_on_screen_keyboard(&self, at: Point<f64, Logical>) -> bool {
        self.output_at(at)
            .is_some_and(|output| self.keys_at(&output, at))
    }

    fn any_over_on_screen_keyboard(&self, downs: &[(u32, Point<f64, Logical>, InputTime)]) -> bool {
        downs
            .iter()
            .any(|&(_, at, _)| self.over_on_screen_keyboard(at))
            || self
                .touch
                .finger_places
                .values()
                .any(|&at| self.over_on_screen_keyboard(at))
    }

    fn start_pending(
        &mut self,
        downs: &[(u32, Point<f64, Logical>, InputTime)],
        edge: Option<PendingEdge>,
        target_fingers: usize,
        whole: bool,
        output: Option<Output>,
    ) -> bool {
        let now = Instant::now();
        let wait = if edge.is_some() {
            RESTING
        } else {
            hold_deadline(now, now, self.touch.finger_places.len(), whole)
                .saturating_duration_since(now)
        };
        let Some((timer, generation)) = self.arm_pending_timer(wait) else {
            return false;
        };
        let mut events = Vec::with_capacity(downs.len());
        let mut starts = HashMap::with_capacity(downs.len());
        for &(id, at, time) in downs {
            events.push(BufferedEvent::Down { id, at, time });
            starts.insert(id, at);
        }
        self.touch.touch_gesture = Some(TouchGesture::Pending(PendingTouch {
            events,
            starts,
            first_down: now,
            timer: Some(timer),
            generation,
            edge,
            target_fingers,
            whole,
            output,
        }));
        true
    }

    fn extend_pending(&mut self, downs: &[(u32, Point<f64, Logical>, InputTime)]) -> bool {
        let Some(TouchGesture::Pending(mut pending)) = self.touch.touch_gesture.take() else {
            return false;
        };
        let over_osk = self.any_over_on_screen_keyboard(downs);
        let can_multi = !self.locked() && !self.desktop_out_of_reach() && !over_osk;
        if self.touch.finger_places.len() >= pending.target_fingers && can_multi {
            self.disarm_pending(pending.timer);
            let output = pending
                .output
                .or_else(|| self.output_at(middle(&self.touch.finger_places)));
            self.touch.touch_gesture = Some(TouchGesture::fingers(
                &self.touch.finger_places,
                pending.target_fingers,
                !pending.whole,
                output,
            ));
            return true;
        }
        if !can_multi {
            self.touch.touch_gesture = Some(TouchGesture::Pending(pending));
            self.release_pending();
            return false;
        }
        pending.edge = None;
        for &(id, at, time) in downs {
            pending.events.push(BufferedEvent::Down { id, at, time });
            pending.starts.insert(id, at);
        }
        self.disarm_pending(pending.timer.take());
        let now = Instant::now();
        let deadline = hold_deadline(
            pending.first_down,
            now,
            self.touch.finger_places.len(),
            pending.whole,
        );
        let wait = deadline.saturating_duration_since(now);
        let Some((timer, generation)) = (!wait.is_zero())
            .then(|| self.arm_pending_timer(wait))
            .flatten()
        else {
            self.touch.touch_gesture = Some(TouchGesture::Pending(pending));
            self.release_pending();
            return true;
        };
        pending.timer = Some(timer);
        pending.generation = generation;
        self.touch.touch_gesture = Some(TouchGesture::Pending(pending));
        true
    }

    pub(crate) fn touch_gesture_downs(
        &mut self,
        downs: &[(u32, Point<f64, Logical>, InputTime)],
    ) -> bool {
        match &mut self.touch.touch_gesture {
            Some(TouchGesture::Fingers(fingers)) => {
                fingers.recount(&self.touch.finger_places);
                return true;
            }
            Some(
                TouchGesture::Rising { .. }
                | TouchGesture::Lowering { .. }
                | TouchGesture::Keys { .. }
                | TouchGesture::Spent
                | TouchGesture::Standing { .. },
            ) => return true,
            Some(TouchGesture::Pending(_)) => return self.extend_pending(downs),
            None => {}
        }
        let output = self.output_at(middle(&self.touch.finger_places));
        // Over a stream with every finger, five take the gestures of three
        // back from the other machine.
        let whole = output
            .as_ref()
            .is_some_and(|output| self.stream_has_input_on(output));
        let target_fingers = if whole { STREAM_FINGERS } else { 3 };
        let over_osk = self.any_over_on_screen_keyboard(downs);
        let can_multi = !self.locked() && !self.desktop_out_of_reach() && !over_osk;
        if self.touch.finger_places.len() >= target_fingers && can_multi {
            self.withdraw_touches();
            self.touch.touch_gesture = Some(TouchGesture::fingers(
                &self.touch.finger_places,
                target_fingers,
                !whole,
                output,
            ));
            return true;
        }
        if !self.touch.touches.is_empty() {
            return false;
        }
        let edge = (self.touch.finger_places.len() == 1 && !whole)
            .then(|| self.edge_gesture_at(downs[0].1))
            .flatten();
        if edge.is_none() && !can_multi {
            return false;
        }
        self.start_pending(downs, edge, target_fingers, whole, output)
    }

    pub(super) fn release_pending(&mut self) {
        let Some(TouchGesture::Pending(pending)) = self.touch.touch_gesture.take() else {
            return;
        };
        self.disarm_pending(pending.timer);
        for event in pending.events {
            match event {
                BufferedEvent::Down { id, at, time } => self.deliver_down(id, at, time),
                BufferedEvent::Motion { id, at, time } => self.deliver_moved(id, at, time),
            }
        }
        self.touch_frame_end();
    }

    pub(crate) fn touch_gesture_moved_batch(
        &mut self,
        motions: &[(u32, Point<f64, Logical>, InputTime)],
    ) -> bool {
        match self.touch.touch_gesture {
            None => false,
            Some(TouchGesture::Pending(_)) => {
                self.pending_moved(motions);
                true
            }
            Some(TouchGesture::Fingers(_)) => {
                if let Some(&(_, _, time)) = motions.last() {
                    self.fingers_moved_batch(time);
                }
                true
            }
            Some(TouchGesture::Spent) => true,
            Some(_) => {
                for &(id, at, time) in motions {
                    let held = self
                        .touch
                        .touch_gesture
                        .as_ref()
                        .is_some_and(|gesture| gesture.holds(id, &self.touch.finger_places));
                    if held {
                        self.single_gesture_moved(at, time);
                    } else {
                        self.deliver_moved(id, at, time);
                    }
                }
                true
            }
        }
    }

    fn pending_moved(&mut self, motions: &[(u32, Point<f64, Logical>, InputTime)]) {
        let Some(TouchGesture::Pending(pending)) = self.touch.touch_gesture.as_mut() else {
            return;
        };
        let mut last_time = None;
        for &(id, at, time) in motions {
            if pending.starts.contains_key(&id) {
                pending.push_motion(id, at, time);
                last_time = Some(time);
            }
        }
        if let Some(edge) = pending.edge {
            let Some((&finger, &start)) = pending.starts.iter().next() else {
                return;
            };
            let Some(&at) = self.touch.finger_places.get(&finger) else {
                return;
            };
            let Some(time) = last_time else {
                return;
            };
            self.pending_edge_moved(finger, edge, start, at, time);
            return;
        }
        if pending.should_early_flush(&self.touch.finger_places) {
            self.release_pending();
        }
    }

    fn fingers_moved_batch(&mut self, time: InputTime) {
        let Some(TouchGesture::Fingers(fingers)) = self.touch.touch_gesture.as_mut() else {
            return;
        };
        let now = middle(&self.touch.finger_places);
        let delta = now - fingers.middle;
        fingers.middle = now;
        fingers.moved += delta;
        fingers.scale = spread(&self.touch.finger_places) / fingers.spread;
        let (moved, scale, was) = (fingers.moved, fingers.scale, fingers.doing);
        if was.is_none() {
            let went = moved.x.hypot(moved.y);
            let pinched = (fingers.spread * (scale - 1.0)).abs();
            let coherence = fingers.coherence(&self.touch.finger_places);
            fingers.doing = classify_fingers(went, pinched, scale, coherence, fingers.allow_pinch);
        }
        let step = FingersStep {
            was,
            doing: fingers.doing,
            output: fingers.output.clone(),
            delta,
            moved,
            scale,
            time,
        };
        self.fingers_moved(step);
    }

    fn single_gesture_moved(&mut self, at: Point<f64, Logical>, time: InputTime) {
        match self.touch.touch_gesture.as_mut() {
            Some(TouchGesture::Rising { start, .. } | TouchGesture::Lowering { start, .. }) => {
                let start = *start;
                self.edge_followed(start, at, time);
            }
            Some(TouchGesture::Keys { output, .. }) => {
                let origin = output_area(output).loc.to_f64();
                self.keys_pull_follow(Point::from((at.x - origin.x, at.y - origin.y)));
            }
            Some(TouchGesture::Standing { at: last, .. }) => {
                let delta = at - *last;
                *last = at;
                self.swipe_update_on_screen(delta, time);
            }
            _ => {}
        }
    }

    fn fingers_moved(&mut self, step: FingersStep) {
        match (step.was, step.doing) {
            (_, None) => {}
            (None, Some(Doing::Swipe)) => {
                if self.swipe_begin_on_screen(step.output) {
                    self.swipe_update_on_screen(step.moved, step.time);
                }
            }
            (Some(_), Some(Doing::Swipe)) => {
                self.swipe_update_on_screen(step.delta, step.time);
            }
            (was, Some(Doing::Pinch)) => {
                if was.is_none() {
                    self.pinch_begin_on_screen(step.output);
                }
                self.pinch_update_on_screen(step.scale);
            }
        }
    }

    fn fingers_ended(&mut self, doing: Option<Doing>, cancelled: bool, time: InputTime) {
        match doing {
            Some(Doing::Swipe) => self.swipe_end_on_screen(cancelled, time),
            Some(Doing::Pinch) => self.pinch_end_on_screen(),
            None => {}
        }
    }

    pub(crate) fn touch_gesture_up(&mut self, id: u32, time: InputTime) -> bool {
        let Some(gesture) = &self.touch.touch_gesture else {
            return false;
        };
        let held = gesture.holds(id, &self.touch.finger_places)
            || matches!(gesture, TouchGesture::Fingers(_) | TouchGesture::Spent);
        if !held {
            return false;
        }
        match self.touch.touch_gesture.take() {
            Some(TouchGesture::Fingers(mut fingers))
                if self.touch.finger_places.len() >= fingers.min_fingers =>
            {
                fingers.recount(&self.touch.finger_places);
                self.touch.touch_gesture = Some(TouchGesture::Fingers(fingers));
            }
            Some(TouchGesture::Fingers(fingers)) => {
                self.fingers_ended(fingers.doing, false, time);
                if !self.touch.finger_places.is_empty() {
                    self.touch.touch_gesture = Some(TouchGesture::Spent);
                }
            }
            Some(TouchGesture::Pending(pending)) => {
                self.touch.touch_gesture = Some(TouchGesture::Pending(pending));
                self.release_pending();
                return false;
            }
            Some(TouchGesture::Rising {
                dock: false,
                output,
                zone,
                rise,
                fullscreen_guard,
                ..
            }) => {
                self.finish_rising(&output, zone, rise, fullscreen_guard);
            }
            Some(TouchGesture::Lowering { .. }) => self.let_go_of_bar(false),
            Some(TouchGesture::Keys { .. }) => self.keys_pull_let_go(false),
            Some(TouchGesture::Standing { dock_risen, .. }) => {
                if self.swipe_home(time.instant()) {
                    if dock_risen {
                        self.dismiss_dock_rise();
                    }
                } else {
                    self.swipe_end_on_screen(false, time);
                    if dock_risen && !self.overview_active() {
                        self.dismiss_dock_rise();
                    }
                }
            }
            Some(TouchGesture::Spent) => {
                if !self.touch.finger_places.is_empty() {
                    self.touch.touch_gesture = Some(TouchGesture::Spent);
                }
            }
            Some(TouchGesture::Rising { dock: true, .. }) | None => {}
        }
        if self.touch.touch_gesture.is_none() && !self.touch.finger_places.is_empty() {
            self.touch.touch_gesture = Some(TouchGesture::Spent);
        }
        true
    }

    pub(crate) fn touch_gesture_cancelled(&mut self, id: u32) -> bool {
        match self.touch.touch_gesture.take() {
            None => false,
            Some(TouchGesture::Pending(mut pending)) => {
                if pending.starts.remove(&id).is_none() {
                    self.touch.touch_gesture = Some(TouchGesture::Pending(pending));
                    return false;
                }
                pending.events.retain(|event| event.id() != id);
                if pending.starts.is_empty() {
                    self.disarm_pending(pending.timer);
                } else {
                    pending.edge = None;
                    self.touch.touch_gesture = Some(TouchGesture::Pending(pending));
                }
                true
            }
            Some(TouchGesture::Fingers(mut fingers)) => {
                if self.touch.finger_places.len() >= fingers.min_fingers {
                    fingers.recount(&self.touch.finger_places);
                    self.touch.touch_gesture = Some(TouchGesture::Fingers(fingers));
                } else {
                    self.fingers_ended(fingers.doing, true, InputTime::now());
                    if !self.touch.finger_places.is_empty() {
                        self.touch.touch_gesture = Some(TouchGesture::Spent);
                    }
                }
                true
            }
            Some(TouchGesture::Spent) => {
                if !self.touch.finger_places.is_empty() {
                    self.touch.touch_gesture = Some(TouchGesture::Spent);
                }
                true
            }
            Some(
                gesture @ (TouchGesture::Rising { finger, .. }
                | TouchGesture::Lowering { finger, .. }
                | TouchGesture::Keys { finger, .. }
                | TouchGesture::Standing { finger, .. }),
            ) => {
                self.touch.touch_gesture = Some(gesture);
                if finger != id {
                    return false;
                }
                self.cancel_touch_gesture();
                if !self.touch.finger_places.is_empty() {
                    self.touch.touch_gesture = Some(TouchGesture::Spent);
                }
                true
            }
        }
    }

    pub(crate) fn cancel_touch_gesture(&mut self) {
        match self.touch.touch_gesture.take() {
            Some(TouchGesture::Pending(pending)) => self.disarm_pending(pending.timer),
            Some(TouchGesture::Fingers(fingers)) => {
                self.fingers_ended(fingers.doing, true, InputTime::now());
            }
            Some(TouchGesture::Rising {
                dock: false,
                output,
                ..
            }) => {
                self.dismiss_dock_rise_on(&output);
            }
            Some(TouchGesture::Lowering { .. }) => self.let_go_of_bar(true),
            Some(TouchGesture::Keys { .. }) => self.keys_pull_let_go(true),
            Some(TouchGesture::Standing { dock_risen, .. }) => {
                self.swipe_end_on_screen(true, InputTime::now());
                if dock_risen {
                    self.dismiss_dock_rise();
                }
            }
            Some(TouchGesture::Rising { dock: true, .. } | TouchGesture::Spent) | None => {}
        }
    }
}

#[cfg(test)]
mod tests;
