//! Touchscreen gestures. A finger landing on the edge the dock is along is
//! held back from what is under it until it is known whether it swipes
//! away from it: away, it brings the dock out a few moments, the dock
//! coming with it. One down
//! from the top edge opens the Control Center, or over a fullscreen window,
//! which hides the bar, brings the bar in first, coming down with it. Three
//! fingers or more are the touchpad's three-finger swipe and pinch: the
//! overview up and down, the workspaces across, the window in use into
//! fullscreen spread apart and out of it pinched. With the bottom edge's
//! gestures on, one finger from the bottom edge swipes as three do, up past
//! the dock or along the edge, for a hand that holds the device. Anything
//! else reaches what is under the fingers as it would without them.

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
use wayland_protocols_wlr::layer_shell::v1::server::zwlr_layer_surface_v1::Anchor;

use self::gesture::{
    BufferedEvent, DOCK_ZONE, FingersStep, PendingEdge, RESTING, away_from, classify_fingers,
    hold_deadline, middle, on_edge, spread,
};
pub(crate) use self::gesture::{DECIDING, Doing, Edge, PendingTouch, TouchGesture};
use crate::{
    bar_reveal::bar_height,
    control::Event,
    geometry::{Logical, Point, Rectangle},
    layers::{DOCK, Layer, layer_geometry, map_of, stacked},
    on_screen_keyboard,
    outputs::Output,
    seat::events::InputTime,
    shell::output_area,
    state::State,
    stream_workspaces::STREAM_FINGERS,
};

impl State {
    pub(crate) fn touch_gesture_pending(&self) -> bool {
        matches!(self.touch_gesture, Some(TouchGesture::Pending(_)))
    }

    fn disarm_pending(&mut self, timer: Option<RegistrationToken>) {
        if let Some(token) = timer {
            self.loop_handle.remove(token);
        }
    }

    fn arm_pending_timer(&mut self, duration: Duration) -> Option<(RegistrationToken, u64)> {
        self.touch_pending_gen = self.touch_pending_gen.wrapping_add(1);
        let generation = self.touch_pending_gen;
        let timer = self.loop_handle.insert_source(
            Timer::from_duration(duration),
            move |_, (), state: &mut State| {
                if matches!(
                    &state.touch_gesture,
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
            hold_deadline(now, now, self.finger_places.len(), whole).saturating_duration_since(now)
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
        self.touch_gesture = Some(TouchGesture::Pending(PendingTouch {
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
        let Some(TouchGesture::Pending(mut pending)) = self.touch_gesture.take() else {
            return false;
        };
        let over_osk = self.any_over_on_screen_keyboard(downs);
        let can_multi = !self.locked() && !self.desktop_out_of_reach() && !over_osk;
        if self.finger_places.len() >= pending.target_fingers && can_multi {
            self.disarm_pending(pending.timer);
            let output = pending
                .output
                .or_else(|| self.output_at(middle(&self.finger_places)));
            self.touch_gesture = Some(TouchGesture::fingers(
                &self.finger_places,
                pending.target_fingers,
                !pending.whole,
                output,
            ));
            return true;
        }
        if !can_multi {
            self.touch_gesture = Some(TouchGesture::Pending(pending));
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
            self.finger_places.len(),
            pending.whole,
        );
        let wait = deadline.saturating_duration_since(now);
        let Some((timer, generation)) = (!wait.is_zero())
            .then(|| self.arm_pending_timer(wait))
            .flatten()
        else {
            self.touch_gesture = Some(TouchGesture::Pending(pending));
            self.release_pending();
            return true;
        };
        pending.timer = Some(timer);
        pending.generation = generation;
        self.touch_gesture = Some(TouchGesture::Pending(pending));
        true
    }

    pub(crate) fn touch_gesture_downs(
        &mut self,
        downs: &[(u32, Point<f64, Logical>, InputTime)],
    ) -> bool {
        match &mut self.touch_gesture {
            Some(TouchGesture::Fingers(fingers)) => {
                fingers.recount(&self.finger_places);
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
        let output = self.output_at(middle(&self.finger_places));
        // Over a stream with every finger, five take the gestures of three
        // back from the other machine.
        let whole = output
            .as_ref()
            .is_some_and(|output| self.stream_has_input_on(output));
        let target_fingers = if whole { STREAM_FINGERS } else { 3 };
        let over_osk = self.any_over_on_screen_keyboard(downs);
        let can_multi = !self.locked() && !self.desktop_out_of_reach() && !over_osk;
        if self.finger_places.len() >= target_fingers && can_multi {
            self.withdraw_touches();
            self.touch_gesture = Some(TouchGesture::fingers(
                &self.finger_places,
                target_fingers,
                !whole,
                output,
            ));
            return true;
        }
        if !self.touches.is_empty() {
            return false;
        }
        let edge = (self.finger_places.len() == 1 && !whole)
            .then(|| self.edge_gesture_at(downs[0].1))
            .flatten();
        if edge.is_none() && !can_multi {
            return false;
        }
        self.start_pending(downs, edge, target_fingers, whole, output)
    }

    fn dock_edge_swipes_at(&self, at: Point<f64, Logical>) -> Option<Edge> {
        if self.locked() || self.overview_active() {
            return None;
        }
        let output = self.output_at(at)?;
        let edge = dock_edge(&output);
        (!self.covers(&output)
            && !self.keys_at(&output, at)
            && on_edge(output_area(&output).to_f64(), edge, at))
        .then_some(edge)
    }

    fn bottom_stands_in_at(&self, at: Point<f64, Logical>) -> bool {
        let over = self.overview_active();
        let out_of_reach =
            self.exclusive_layer().is_some() || self.shell.workspaces.scratchpad().is_some();
        if !self.shell.desktop.behaviour.bottom_edge_gestures
            || self.locked()
            || (out_of_reach && !over)
        {
            return false;
        }
        self.output_at(at).is_some_and(|output| {
            (over || !self.covers(&output))
                && !self.keys_at(&output, at)
                && on_edge(output_area(&output).to_f64(), Edge::Bottom, at)
        })
    }

    fn keys_pullable(&self) -> bool {
        !self.shell.on_screen_keyboard.up() && self.keyboard_layer().is_some()
    }

    fn keys_pull_at(&self, at: Point<f64, Logical>) -> Option<Edge> {
        if !self.keys_pullable() {
            return None;
        }
        let output = self.output_at(at)?;
        let area = output_area(&output).to_f64();
        let edge = [Edge::Left, Edge::Right]
            .into_iter()
            .find(|&edge| on_edge(area, edge, at))?;
        (self.locked() || self.overview_active() || !self.covers(&output)).then_some(edge)
    }

    fn covers(&self, output: &Output) -> bool {
        self.front_on(&output.name())
            .and_then(|id| self.shell.window(id))
            .is_some_and(|window| window.covers(output))
    }

    fn keys_at(&self, output: &Output, at: Point<f64, Logical>) -> bool {
        let within = at - output.current_location().to_f64();
        let now = Instant::now();
        self.shell.on_screen_keyboard.up()
            && stacked(&map_of(output), Layer::Overlay)
                .iter()
                .filter(|layer| layer.namespace() == on_screen_keyboard::NAMESPACE)
                .filter_map(|layer| {
                    let area = layer_geometry(layer)?.to_f64();
                    let slid = self.shell.on_screen_keyboard.slid(layer, output, now)?;
                    Some(Rectangle::new(area.loc + slid, area.size))
                })
                .any(|area| area.contains(within))
    }

    fn dock_rises_at(&self, start: Point<f64, Logical>) -> bool {
        !self.overview_active()
            && self
                .output_at(start)
                .is_some_and(|output| dock_edge(&output) == Edge::Bottom)
    }

    fn stands_in(&self) -> bool {
        self.shell.desktop.behaviour.bottom_edge_gestures
    }

    fn stand_in(
        &mut self,
        finger: u32,
        from: Point<f64, Logical>,
        at: Point<f64, Logical>,
        time: InputTime,
    ) {
        self.release_menus(time);
        let output = self.output_at(from);
        self.touch_gesture = Some(TouchGesture::Standing { finger, at });
        self.swipe_begin_on_screen(output);
        self.swipe_update_on_screen(at - from, time);
    }

    fn top_swipes_at(&self, at: Point<f64, Logical>) -> bool {
        if self.locked() || self.overview_active() {
            return false;
        }
        self.output_at(at)
            .is_some_and(|output| on_edge(output_area(&output).to_f64(), Edge::Top, at))
    }

    fn release_pending(&mut self) {
        let Some(TouchGesture::Pending(pending)) = self.touch_gesture.take() else {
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
        match self.touch_gesture {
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
                        .touch_gesture
                        .as_ref()
                        .is_some_and(|gesture| gesture.holds(id, &self.finger_places));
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
        let Some(TouchGesture::Pending(pending)) = self.touch_gesture.as_mut() else {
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
            let Some(&at) = self.finger_places.get(&finger) else {
                return;
            };
            let Some(time) = last_time else {
                return;
            };
            self.pending_edge_moved(finger, edge, start, at, time);
            return;
        }
        if pending.should_early_flush(&self.finger_places) {
            self.release_pending();
        }
    }

    fn pending_edge_moved(
        &mut self,
        finger: u32,
        pending_edge: PendingEdge,
        start: Point<f64, Logical>,
        at: Point<f64, Logical>,
        time: InputTime,
    ) {
        let PendingEdge { edge, keys } = pending_edge;
        let (went, along) = away_from(edge, start, at);
        let stands_in = edge == Edge::Bottom && self.stands_in();
        if went >= DECIDING && went > along.abs() {
            if let Some(TouchGesture::Pending(pending)) = self.touch_gesture.take() {
                self.disarm_pending(pending.timer);
            }
            if keys {
                self.pull_keys(finger, edge, at, time);
                return;
            }
            if stands_in && !self.dock_rises_at(start) {
                self.stand_in(finger, start, at, time);
                return;
            }
            self.release_menus(time);
            self.touch_gesture = Some(match edge {
                Edge::Top => self.swiped_down(finger, start),
                Edge::Bottom | Edge::Left | Edge::Right => TouchGesture::Rising {
                    finger,
                    edge,
                    start,
                    dock: false,
                },
            });
            self.edge_followed(start, at, time);
        } else if stands_in && along.abs() >= DECIDING && went > -DECIDING {
            if let Some(TouchGesture::Pending(pending)) = self.touch_gesture.take() {
                self.disarm_pending(pending.timer);
            }
            self.stand_in(finger, start, at, time);
        } else if along.abs() >= DECIDING || went <= -DECIDING {
            self.release_pending();
        }
    }

    fn fingers_moved_batch(&mut self, time: InputTime) {
        let Some(TouchGesture::Fingers(fingers)) = self.touch_gesture.as_mut() else {
            return;
        };
        let now = middle(&self.finger_places);
        let delta = now - fingers.middle;
        fingers.middle = now;
        fingers.moved += delta;
        fingers.scale = spread(&self.finger_places) / fingers.spread;
        let (moved, scale, was) = (fingers.moved, fingers.scale, fingers.doing);
        if was.is_none() {
            let went = moved.x.hypot(moved.y);
            let pinched = (fingers.spread * (scale - 1.0)).abs();
            let coherence = fingers.coherence(&self.finger_places);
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
        match self.touch_gesture.as_mut() {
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

    fn pull_keys(&mut self, finger: u32, edge: Edge, at: Point<f64, Logical>, time: InputTime) {
        let Some(output) = self.output_at(at) else {
            self.touch_gesture = Some(TouchGesture::Spent);
            return;
        };
        self.release_menus(time);
        let origin = output_area(&output).loc.to_f64();
        let within = Point::from((at.x - origin.x, at.y - origin.y));
        self.keys_pull_begin(output.clone(), edge == Edge::Left, within);
        self.touch_gesture = Some(TouchGesture::Keys { finger, output });
    }

    fn swiped_down(&mut self, finger: u32, start: Point<f64, Logical>) -> TouchGesture {
        if let Some(output) = self
            .output_at(start)
            .filter(|output| self.bar_covered(output))
        {
            let height = f64::from(bar_height(&output));
            TouchGesture::Lowering {
                finger,
                start,
                output,
                height,
            }
        } else {
            self.shell_actions.activate("control-center");
            TouchGesture::Spent
        }
    }

    fn edge_followed(
        &mut self,
        start: Point<f64, Logical>,
        at: Point<f64, Logical>,
        time: InputTime,
    ) {
        if let Some(TouchGesture::Lowering { output, height, .. }) = &self.touch_gesture {
            let (output, down) = (output.clone(), (at.y - start.y) / height.max(1.0));
            self.lower_bar(&output, down);
        } else {
            self.dock_rises(start, at, time);
        }
    }

    fn dock_rises(&mut self, start: Point<f64, Logical>, at: Point<f64, Logical>, time: InputTime) {
        let stands_in = self.stands_in();
        let Some(TouchGesture::Rising {
            finger, dock, edge, ..
        }) = self.touch_gesture.as_mut()
        else {
            return;
        };
        if *dock {
            return;
        }
        let (rise, _) = away_from(*edge, start, at);
        if rise > DOCK_ZONE {
            *dock = true;
            let (finger, edge) = (*finger, *edge);
            self.shell_actions.activate("reveal-dock");
            // Counted from past the dock: from the edge, the overview would
            // jump part of the way open as the dock went out.
            if stands_in && edge == Edge::Bottom {
                let past_dock = Point::from((start.x, start.y - DOCK_ZONE));
                self.stand_in(finger, past_dock, at, time);
            }
        } else {
            self.shell_actions
                .activate_with("dock-risen", Some(meridian_loop::bus::owned(rise.max(0.0))));
        }
    }

    fn fingers_moved(&mut self, step: FingersStep) {
        match (step.was, step.doing) {
            (_, None) => {}
            (None, Some(Doing::Swipe)) => {
                self.swipe_begin_on_screen(step.output);
                self.swipe_update_on_screen(step.moved, step.time);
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
        let Some(gesture) = &self.touch_gesture else {
            return false;
        };
        let held = gesture.holds(id, &self.finger_places)
            || matches!(gesture, TouchGesture::Fingers(_) | TouchGesture::Spent);
        if !held {
            return false;
        }
        match self.touch_gesture.take() {
            Some(TouchGesture::Fingers(mut fingers))
                if self.finger_places.len() >= fingers.min_fingers =>
            {
                fingers.recount(&self.finger_places);
                self.touch_gesture = Some(TouchGesture::Fingers(fingers));
            }
            Some(TouchGesture::Fingers(fingers)) => {
                self.fingers_ended(fingers.doing, false, time);
                if !self.finger_places.is_empty() {
                    self.touch_gesture = Some(TouchGesture::Spent);
                }
            }
            Some(TouchGesture::Pending(pending)) => {
                self.touch_gesture = Some(TouchGesture::Pending(pending));
                self.release_pending();
                return false;
            }
            Some(TouchGesture::Rising { dock: false, .. }) => {
                self.shell_actions.activate("reveal-dock");
            }
            Some(TouchGesture::Lowering { .. }) => self.let_go_of_bar(false),
            Some(TouchGesture::Keys { .. }) => self.keys_pull_let_go(false),
            Some(TouchGesture::Standing { .. }) => {
                if !self.swipe_home(time.instant()) {
                    self.swipe_end_on_screen(false, time);
                }
            }
            Some(TouchGesture::Spent) => {
                if !self.finger_places.is_empty() {
                    self.touch_gesture = Some(TouchGesture::Spent);
                }
            }
            Some(TouchGesture::Rising { dock: true, .. }) | None => {}
        }
        if self.touch_gesture.is_none() && !self.finger_places.is_empty() {
            self.touch_gesture = Some(TouchGesture::Spent);
        }
        true
    }

    pub(crate) fn touch_gesture_cancelled(&mut self, id: u32) -> bool {
        match self.touch_gesture.take() {
            None => false,
            Some(TouchGesture::Pending(mut pending)) => {
                if pending.starts.remove(&id).is_none() {
                    self.touch_gesture = Some(TouchGesture::Pending(pending));
                    return false;
                }
                pending.events.retain(|event| event.id() != id);
                if pending.starts.is_empty() {
                    self.disarm_pending(pending.timer);
                } else {
                    pending.edge = None;
                    self.touch_gesture = Some(TouchGesture::Pending(pending));
                }
                true
            }
            Some(TouchGesture::Fingers(mut fingers)) => {
                if self.finger_places.len() >= fingers.min_fingers {
                    fingers.recount(&self.finger_places);
                    self.touch_gesture = Some(TouchGesture::Fingers(fingers));
                } else {
                    self.fingers_ended(fingers.doing, true, InputTime::now());
                    if !self.finger_places.is_empty() {
                        self.touch_gesture = Some(TouchGesture::Spent);
                    }
                }
                true
            }
            Some(TouchGesture::Spent) => {
                if !self.finger_places.is_empty() {
                    self.touch_gesture = Some(TouchGesture::Spent);
                }
                true
            }
            Some(
                gesture @ (TouchGesture::Rising { finger, .. }
                | TouchGesture::Lowering { finger, .. }
                | TouchGesture::Keys { finger, .. }
                | TouchGesture::Standing { finger, .. }),
            ) => {
                self.touch_gesture = Some(gesture);
                if finger != id {
                    return false;
                }
                self.cancel_touch_gesture();
                if !self.finger_places.is_empty() {
                    self.touch_gesture = Some(TouchGesture::Spent);
                }
                true
            }
        }
    }

    pub(crate) fn cancel_touch_gesture(&mut self) {
        match self.touch_gesture.take() {
            Some(TouchGesture::Pending(pending)) => self.disarm_pending(pending.timer),
            Some(TouchGesture::Fingers(fingers)) => {
                self.fingers_ended(fingers.doing, true, InputTime::now());
            }
            Some(TouchGesture::Rising { dock: false, .. }) => {
                self.shell_actions.activate("reveal-dock");
            }
            Some(TouchGesture::Lowering { .. }) => self.let_go_of_bar(true),
            Some(TouchGesture::Keys { .. }) => self.keys_pull_let_go(true),
            Some(TouchGesture::Standing { .. }) => {
                self.swipe_end_on_screen(true, InputTime::now());
            }
            Some(TouchGesture::Rising { dock: true, .. } | TouchGesture::Spent) | None => {}
        }
    }

    pub(crate) fn go_home(&mut self) {
        if !self.shell.windows.iter().any(|window| window.aside) {
            self.toggle_show_desktop();
        }
        self.subscribers
            .retain_mut(|subscriber| subscriber.tell(&Event::Home));
    }
}

fn dock_edge(output: &Output) -> Edge {
    let map = map_of(output);
    let Some(dock) = map.layers().find(|layer| layer.namespace() == DOCK) else {
        return Edge::Bottom;
    };
    let anchor = dock.asked().anchor;
    match (
        anchor.contains(Anchor::Left),
        anchor.contains(Anchor::Right),
    ) {
        (true, false) => Edge::Left,
        (false, true) => Edge::Right,
        _ => Edge::Bottom,
    }
}

#[cfg(test)]
mod tests;
