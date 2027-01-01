//! Workspace squares: compact rounded squares for each workspace of the bar's
//! display, smoothly expanding the active workspace 3:1 into a bright bar.

use std::{collections::HashMap, time::Instant};

use meridian_motion::Spring;
use meridian_toolkit::{
    Align, Paint, View, Widget, WidgetAccess, WidgetInput, WidgetLayout, WidgetLook, WidgetMotion,
    empty,
};

use super::{
    Bars, Message, Spot, dots,
    workspace_bars::{
        Callbacks, IndicatorOutputs, RingGeometry, WorkspaceIndicator, hit_row_view,
        motion::{MotionPolicy, SpringState, WorkspaceSlot, first_stream_index},
        slots_for_output, stream_ring_view, track_container, workspace_callbacks,
    },
};

pub(crate) const SQUARE_SIZE: f32 = 6.0;
pub(crate) const ACTIVE_WIDTH: f32 = 18.0;
pub(crate) const EMPTY_SCALE: f32 = 0.84;
pub(crate) const CORNER_RADIUS: f32 = 2.0;
pub(crate) const GAP: f32 = 5.5;
pub(crate) const TRACK_PAD: f32 = 3.5;
pub(crate) const OCCUPIED_OPACITY: f32 = 0.44;
pub(crate) const EMPTY_OPACITY: f32 = 0.20;
pub(crate) const ACTIVE_OPACITY: f32 = 1.0;
pub(crate) const HOVER_OPACITY_BOOST: f32 = 0.16;
pub(crate) const SPRING_RESPONSE: f64 = 0.34;
pub(crate) const SPRING_DAMPING: f64 = 0.86;
pub(crate) const ACTIVE_SPRING: Spring = Spring::damped(SPRING_RESPONSE, SPRING_DAMPING);

const HOVER_SPRING: Spring = Spring::new(0.16);
const ACTIVE_EPS_VAL: f64 = 5e-4;
const ACTIVE_EPS_VEL: f64 = 1e-3;
const UNIT_EPS_VAL: f64 = 1e-3;
const UNIT_EPS_VEL: f64 = 2e-3;

const fn unit_target(flag: bool) -> f64 {
    if flag { 1.0 } else { 0.0 }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[derive(Debug, Clone)]
pub(crate) struct SquareAnim {
    pub(crate) key: String,
    pub(crate) act: SpringState,
    pub(crate) occ: SpringState,
    pub(crate) hov: SpringState,
}

impl SquareAnim {
    fn settled(slot: &WorkspaceSlot, active: bool) -> Self {
        Self {
            key: slot.key.clone(),
            act: SpringState::new(unit_target(active), ACTIVE_EPS_VAL, ACTIVE_EPS_VEL),
            occ: SpringState::new(unit_target(slot.occupied), UNIT_EPS_VAL, UNIT_EPS_VEL),
            hov: SpringState::new(0.0, UNIT_EPS_VAL, UNIT_EPS_VEL),
        }
    }

    fn is_moving(&self) -> bool {
        !self.act.is_settled() || !self.occ.is_settled() || !self.hov.is_settled()
    }

    fn snap_all(&mut self) -> bool {
        let mut changed = false;
        for spring in [&mut self.act, &mut self.occ, &mut self.hov] {
            if !spring.is_settled() {
                spring.snap(spring.target);
                changed = true;
            }
        }
        changed
    }

    fn step(&mut self, active_spring: Spring, hover_spring: Spring, dt: f64) -> bool {
        let act_moving = self.act.step(active_spring, dt);
        let occ_moving = self.occ.step(active_spring, dt);
        let hov_moving = self.hov.step(hover_spring, dt);
        act_moving || occ_moving || hov_moving
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct OutputSquares {
    pub(crate) slots: Vec<SquareAnim>,
    pub(crate) active_key: Option<String>,
    pub(crate) hovered_key: Option<String>,
    pub(crate) initialized: bool,
    last_step: Option<Instant>,
}

impl OutputSquares {
    pub(crate) fn is_moving(&self) -> bool {
        self.slots.iter().any(SquareAnim::is_moving)
    }

    pub(crate) fn sync(
        &mut self,
        incoming: &[WorkspaceSlot],
        motion: MotionPolicy,
        now: Instant,
    ) -> bool {
        if incoming.is_empty() {
            *self = Self::default();
            return false;
        }
        let active_key = incoming
            .iter()
            .find(|slot| slot.active)
            .unwrap_or(&incoming[0])
            .key
            .clone();
        if !self.initialized {
            self.slots = incoming
                .iter()
                .map(|slot| SquareAnim::settled(slot, slot.key == active_key))
                .collect();
            self.active_key = Some(active_key);
            self.initialized = true;
            self.last_step = None;
            return false;
        }
        if self.is_moving() {
            let _ = self.advance(motion, now);
        }
        self.prune_hover(incoming);
        self.active_key = Some(active_key);
        self.reconcile_slots(incoming, motion);
        self.last_step = self.is_moving().then_some(now);
        self.is_moving()
    }

    fn prune_hover(&mut self, incoming: &[WorkspaceSlot]) {
        if let Some(hovered) = self.hovered_key.as_deref()
            && !incoming.iter().any(|slot| slot.key == hovered)
        {
            self.hovered_key = None;
        }
    }

    fn reconcile_slots(&mut self, incoming: &[WorkspaceSlot], motion: MotionPolicy) {
        let mut previous = std::mem::take(&mut self.slots);
        let active = self.active_key.as_deref();
        let hovered = self.hovered_key.as_deref();
        for slot in incoming {
            let is_active = active == Some(slot.key.as_str());
            let mut anim = previous
                .iter()
                .position(|kept| kept.key == slot.key)
                .map_or_else(
                    || SquareAnim::settled(slot, is_active),
                    |pos| previous.swap_remove(pos),
                );
            anim.act.set_target(unit_target(is_active), motion.animate);
            anim.occ
                .set_target(unit_target(slot.occupied), motion.animate);
            anim.hov.set_target(
                unit_target(!is_active && hovered == Some(slot.key.as_str())),
                motion.animate,
            );
            self.slots.push(anim);
        }
    }

    fn update_hover(&mut self, next: Option<String>, motion: MotionPolicy, now: Instant) -> bool {
        if !self.initialized || self.hovered_key == next {
            return false;
        }
        if self.is_moving() {
            let _ = self.advance(motion, now);
        }
        self.hovered_key = next;
        let hovered = self.hovered_key.as_deref();
        let active = self.active_key.as_deref();
        let changed = self.slots.iter_mut().fold(false, |any, slot| {
            let is_hovered =
                active != Some(slot.key.as_str()) && hovered == Some(slot.key.as_str());
            any | slot.hov.set_target(unit_target(is_hovered), motion.animate)
        });
        self.last_step = self.is_moving().then_some(now);
        changed
    }

    pub(crate) fn set_hover(
        &mut self,
        key: &str,
        inside: bool,
        motion: MotionPolicy,
        now: Instant,
    ) -> bool {
        if !inside && self.hovered_key.as_deref() != Some(key) {
            return false;
        }
        self.update_hover(inside.then(|| key.to_owned()), motion, now)
    }

    pub(crate) fn clear_hover(&mut self, motion: MotionPolicy, now: Instant) -> bool {
        self.update_hover(None, motion, now)
    }

    pub(crate) fn snap_all(&mut self) -> bool {
        let changed = self
            .slots
            .iter_mut()
            .fold(false, |any, slot| any | slot.snap_all());
        self.last_step = None;
        changed
    }

    pub(crate) fn advance(&mut self, motion: MotionPolicy, now: Instant) -> (bool, bool) {
        if !self.is_moving() {
            self.last_step = None;
            return (false, false);
        }
        if !motion.animate {
            return (self.snap_all(), false);
        }
        let dt = self.last_step.map_or(0.0, |prev| {
            now.saturating_duration_since(prev).as_secs_f64()
        });
        self.last_step = Some(now);
        if dt <= 0.0 {
            return (false, true);
        }
        let active_spring = ACTIVE_SPRING.at_speed(motion.speed);
        let hover_spring = HOVER_SPRING.at_speed(motion.speed);
        let moving = self.slots.iter_mut().fold(false, |any, slot| {
            any | slot.step(active_spring, hover_spring, dt)
        });
        if !moving {
            self.last_step = None;
        }
        (true, moving)
    }

    fn slot_weights(&self, key: &str, active: bool, occupied: bool) -> Weights {
        self.slots.iter().find(|slot| slot.key == key).map_or(
            Weights {
                act: unit_target(active) as f32,
                occ: unit_target(occupied) as f32,
                hov: 0.0,
            },
            |slot| Weights {
                act: slot.act.value as f32,
                occ: slot.occ.value as f32,
                hov: slot.hov.value as f32,
            },
        )
    }
}

#[derive(Debug, Default)]
pub(in crate::bar) struct WorkspaceSquares {
    outputs: HashMap<String, OutputSquares>,
}

impl WorkspaceSquares {
    pub(in crate::bar) fn get(&self, output: &str) -> Option<&OutputSquares> {
        self.outputs.get(output)
    }
}

impl IndicatorOutputs for WorkspaceSquares {
    fn any_moving(&self) -> bool {
        self.outputs.values().any(OutputSquares::is_moving)
    }

    fn sync_output(
        &mut self,
        output: &str,
        slots: &[WorkspaceSlot],
        motion: MotionPolicy,
        now: Instant,
    ) -> bool {
        self.outputs
            .entry(output.to_owned())
            .or_default()
            .sync(slots, motion, now)
    }

    fn set_hover(
        &mut self,
        output: &str,
        key: &str,
        inside: bool,
        motion: MotionPolicy,
        now: Instant,
    ) -> bool {
        self.outputs
            .get_mut(output)
            .is_some_and(|squares| squares.set_hover(key, inside, motion, now))
    }

    fn clear_hover(&mut self, output: &str, motion: MotionPolicy, now: Instant) -> bool {
        self.outputs
            .get_mut(output)
            .is_some_and(|squares| squares.clear_hover(motion, now))
    }

    fn sync_motion(&mut self, motion: MotionPolicy) -> bool {
        !motion.animate
            && self
                .outputs
                .values_mut()
                .fold(false, |changed, squares| changed | squares.snap_all())
    }

    fn advance_all(&mut self, motion: MotionPolicy, now: Instant) -> (bool, bool) {
        self.outputs
            .values_mut()
            .fold((false, false), |(changed, moving), squares| {
                let (out_changed, out_moving) = squares.advance(motion, now);
                (changed | out_changed, moving | out_moving)
            })
    }

    fn retain_outputs(&mut self, live: &[&str]) {
        self.outputs.retain(|name, _| live.contains(&name.as_str()));
    }
}

#[derive(Debug, Clone, Copy)]
struct Weights {
    act: f32,
    occ: f32,
    hov: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SquareFrame {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) width: f32,
    pub(crate) height: f32,
    pub(crate) radius: f32,
    pub(crate) center_x: f32,
    pub(crate) alpha: f32,
    pub(crate) active: bool,
    pub(crate) urgent: bool,
    pub(crate) stream: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FrameGeometry {
    pub(crate) total_width: f32,
    pub(crate) squares: Vec<SquareFrame>,
    pub(crate) hit_widths: Vec<f32>,
}

pub(crate) fn compute_frame(
    slots: &[WorkspaceSlot],
    state: Option<&OutputSquares>,
    tall: f32,
) -> FrameGeometry {
    let first_stream = first_stream_index(slots);
    let cy = tall / 2.0;
    let active_key = slots
        .iter()
        .find(|slot| slot.active)
        .or_else(|| slots.first())
        .map(|slot| slot.key.as_str());
    let mut x = TRACK_PAD;
    let mut squares = Vec::with_capacity(slots.len());
    for (index, slot) in slots.iter().enumerate() {
        if index > 0 {
            x += GAP;
            if first_stream == Some(index) {
                x += dots::STREAM_GAP;
            }
        }
        let is_active = active_key == Some(slot.key.as_str());
        let weights = state.filter(|squares| squares.initialized).map_or(
            Weights {
                act: unit_target(is_active) as f32,
                occ: unit_target(slot.occupied) as f32,
                hov: 0.0,
            },
            |squares| squares.slot_weights(&slot.key, is_active, slot.occupied),
        );
        let square = compute_square(slot, is_active, x, cy, weights);
        x += square.width;
        squares.push(square);
    }
    let total_width = if slots.is_empty() { 0.0 } else { x + TRACK_PAD };
    let hit_widths = compute_hit_widths(&squares, total_width);
    FrameGeometry {
        total_width,
        squares,
        hit_widths,
    }
}

fn compute_square(
    slot: &WorkspaceSlot,
    is_active: bool,
    x: f32,
    cy: f32,
    weights: Weights,
) -> SquareFrame {
    let occ_clamped = weights.occ.clamp(0.0, 1.0);
    let act_clamped = weights.act.clamp(0.0, 1.0);
    let hov_clamped = weights.hov.clamp(0.0, 1.0);

    let inactive_size = lerp(SQUARE_SIZE * EMPTY_SCALE, SQUARE_SIZE, occ_clamped);
    let width = lerp(inactive_size, ACTIVE_WIDTH, weights.act).max(1.0);
    // Clamp height to SQUARE_SIZE so underdamped active overshoot stays aligned vertically.
    let height = lerp(inactive_size, SQUARE_SIZE, act_clamped).clamp(1.0, SQUARE_SIZE);
    let radius = CORNER_RADIUS.min(height / 2.0).min(width / 2.0);

    let urgent = slot.urgent && !is_active;
    let alpha = if urgent {
        (0.94 + hov_clamped * 0.06).clamp(0.0, 1.0)
    } else {
        let inactive_alpha = lerp(EMPTY_OPACITY, OCCUPIED_OPACITY, occ_clamped);
        let base_alpha = lerp(inactive_alpha, ACTIVE_OPACITY, act_clamped);
        (base_alpha + hov_clamped * HOVER_OPACITY_BOOST).clamp(0.0, 1.0)
    };

    SquareFrame {
        x,
        y: cy - height / 2.0,
        width,
        height,
        radius,
        center_x: x + width / 2.0,
        alpha,
        active: is_active,
        urgent,
        stream: slot.stream,
    }
}

fn compute_hit_widths(squares: &[SquareFrame], total_width: f32) -> Vec<f32> {
    let count = squares.len();
    (0..count)
        .map(|index| {
            let left = if index == 0 {
                0.0
            } else {
                let prev = squares[index - 1];
                f32::midpoint(prev.x + prev.width, squares[index].x)
            };
            let right = if index + 1 >= count {
                total_width
            } else {
                let cur = squares[index];
                f32::midpoint(cur.x + cur.width, squares[index + 1].x)
            };
            (right - left).max(0.0)
        })
        .collect()
}

pub(crate) fn view<M: Clone + 'static>(
    slots: &[WorkspaceSlot],
    state: Option<&OutputSquares>,
    tall: f32,
    accent: Paint,
    callbacks: Callbacks<M>,
) -> View<M> {
    let frame = compute_frame(slots, state, tall);
    let cy = tall / 2.0;
    let mut layers = Vec::with_capacity(slots.len() * 2 + 1);
    for (slot, square) in slots.iter().zip(&frame.squares) {
        if square.stream {
            layers.push(stream_ring_view(
                "square-ring",
                &slot.key,
                RingGeometry {
                    center_x: square.center_x,
                    cy,
                    width: square.width,
                    height: square.height,
                    radius: square.radius,
                },
                accent,
            ));
        }
        layers.push(square_view(&slot.key, *square, accent));
    }
    layers.push(hit_row_view(
        "square-hit",
        slots,
        |index| frame.hit_widths[index],
        tall,
        &callbacks,
    ));

    track_container(layers, frame.total_width, tall, callbacks)
}

fn square_view<M: 'static>(key: &str, square: SquareFrame, accent: Paint) -> View<M> {
    let fill = if square.urgent || (square.stream && square.active) {
        accent.opacity(square.alpha)
    } else {
        Paint::Foreground(square.alpha)
    };
    empty()
        .min_size(square.width, square.height)
        .exact_radius(square.radius)
        .background(fill)
        .pulses(square.urgent)
        .align(Align::Start, Align::Start)
        .position(square.x, square.y)
        .inert()
        .hidden_from_access()
        .key(("square", key.to_owned()))
}

impl Bars {
    pub(super) fn workspace_squares_view(
        &self,
        accent: Paint,
        spot: &Spot,
    ) -> Option<View<Message>> {
        let slots = slots_for_output(&self.shell.wayland, &spot.output)?;
        Some(view(
            &slots,
            self.workspace_squares.get(&spot.output),
            Self::button_height(),
            accent,
            workspace_callbacks(&spot.output, WorkspaceIndicator::Squares),
        ))
    }
}

#[cfg(test)]
mod tests;
