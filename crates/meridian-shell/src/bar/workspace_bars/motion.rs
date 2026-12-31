//! Analytical 2nd-order spring state, multi-output tracking, and horizontal
//! slab geometry with velocity-driven stretch.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use meridian_motion::Spring;

use super::super::dots;
use crate::wayland::{Window, Workspace};

pub(crate) const SLAB_WIDTH: f32 = 12.0;
pub(crate) const SLAB_HEIGHT: f32 = 4.5;
pub(crate) const CORNER_RADIUS: f32 = 1.8;
pub(crate) const GAP: f32 = 5.0;
pub(crate) const EMPTY_SCALE: f32 = 1.0;
pub(crate) const OCCUPIED_OPACITY: f32 = 0.40;
pub(crate) const EMPTY_OPACITY: f32 = 0.16;
pub(crate) const ACTIVE_OPACITY: f32 = 1.0;
pub(crate) const ACTIVE_SCALE: f32 = 1.18;
pub(crate) const SPRING_RESPONSE: f64 = 0.41;
pub(crate) const SPRING_DAMPING: f64 = 0.86;
pub(crate) const STRETCH_MULT: f32 = 0.90;
pub(crate) const ACTIVE_SPRING: Spring = Spring::damped(SPRING_RESPONSE, SPRING_DAMPING);

pub(super) const HOVER_OPACITY_BOOST: f32 = 0.18;
pub(super) const HOVER_SCALE_BOOST: f32 = 0.04;
// 120 Hz pacing while gliding; stopped completely once every spring settles.
pub(in crate::bar) const TICK_INTERVAL: Duration = Duration::from_micros(8_333);

pub(super) const PITCH: f32 = SLAB_WIDTH + GAP;
const TRACK_PAD: f32 = 3.5;
const GLIDE_REF_PITCH: f32 = 16.0;
const GLIDE_VEL_SCALE: f32 = 175.0;
const MAX_STRETCH_RATIO: f32 = 0.7727;
const MAX_STRETCH_FLOOR: f32 = 5.0;
const PINCH_RATIO: f32 = 0.17;
const MAX_PINCH_HEIGHT_RATIO: f32 = 0.28;
const MAX_PINCH_CAP: f32 = 1.5;
const TRAIL_BIAS: f32 = 1.1;
const MIN_ACTIVE_HEIGHT: f32 = 2.0;
const COVER_SPAN_FLOOR: f32 = 4.5;
const COVER_SPAN_RATIO: f32 = 0.58;
const COVER_CORE_RATIO: f32 = 0.20;
const COVER_FADE: f32 = 0.94;
const OCCUPIED_SPRING: Spring = Spring::new(0.22);
const HOVER_SPRING: Spring = Spring::new(0.16);
const SLOT_EPS_VAL: f64 = 6e-5;
const SLOT_EPS_VEL: f64 = 1.2e-4;
const UNIT_EPS_VAL: f64 = 1e-3;
const UNIT_EPS_VEL: f64 = 2e-3;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct MotionPolicy {
    pub(crate) animate: bool,
    pub(crate) speed: f64,
}

impl MotionPolicy {
    pub(crate) fn from_motion(motion: &meridian_config::groups::Motion) -> Self {
        Self {
            animate: motion.animations && !motion.reduced_motion,
            speed: motion.speed.max(0.01),
        }
    }

    #[cfg(test)]
    pub(crate) const fn standard() -> Self {
        Self {
            animate: true,
            speed: 1.0,
        }
    }

    #[cfg(test)]
    pub(crate) const fn instant() -> Self {
        Self {
            animate: false,
            speed: 1.0,
        }
    }

    fn spring(self, base: Spring) -> Spring {
        base.at_speed(self.speed)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SpringState {
    pub(crate) value: f64,
    pub(crate) target: f64,
    pub(crate) velocity: f64,
    value_eps: f64,
    velocity_eps: f64,
}

impl SpringState {
    pub(crate) const fn new(initial: f64, value_eps: f64, velocity_eps: f64) -> Self {
        Self {
            value: initial,
            target: initial,
            velocity: 0.0,
            value_eps,
            velocity_eps,
        }
    }

    pub(crate) fn is_settled(self) -> bool {
        (self.value - self.target).abs() < self.value_eps && self.velocity.abs() < self.velocity_eps
    }

    pub(crate) fn snap(&mut self, value: f64) {
        self.value = value;
        self.target = value;
        self.velocity = 0.0;
    }

    pub(crate) fn set_target(&mut self, target: f64, animate: bool) -> bool {
        if !animate {
            let changed = (self.value - target).abs() >= self.value_eps
                || (self.target - target).abs() >= self.value_eps
                || self.velocity != 0.0;
            self.snap(target);
            return changed;
        }
        let changed = (self.target - target).abs() >= self.value_eps;
        self.target = target;
        if self.is_settled() {
            self.snap(target);
        }
        changed
    }

    pub(crate) fn shift(&mut self, delta: f64) {
        self.value += delta;
        self.target += delta;
    }

    pub(crate) fn clamp_to(&mut self, min: f64, max: f64) {
        if self.value < min {
            self.value = min;
            if self.velocity < 0.0 {
                self.velocity = 0.0;
            }
        } else if self.value > max {
            self.value = max;
            if self.velocity > 0.0 {
                self.velocity = 0.0;
            }
        }
        self.target = self.target.clamp(min, max);
    }

    pub(crate) fn step(&mut self, spring: Spring, dt: f64) -> bool {
        if self.is_settled() {
            self.value = self.target;
            self.velocity = 0.0;
            return false;
        }
        if dt <= 0.0 || !dt.is_finite() {
            return true;
        }
        let (away, velocity) = spring.after(self.value - self.target, self.velocity, dt);
        self.value = self.target + away;
        self.velocity = velocity;
        if self.is_settled() {
            self.value = self.target;
            self.velocity = 0.0;
            return false;
        }
        true
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WorkspaceSlot {
    pub(crate) key: String,
    pub(crate) name: String,
    pub(crate) active: bool,
    pub(crate) occupied: bool,
    pub(crate) urgent: bool,
    pub(crate) stream: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct SlotAnim {
    pub(crate) key: String,
    pub(crate) occ: SpringState,
    pub(crate) hov: SpringState,
}

impl SlotAnim {
    fn settled(key: String, occupied: bool) -> Self {
        Self {
            key,
            occ: SpringState::new(if occupied { 1.0 } else { 0.0 }, UNIT_EPS_VAL, UNIT_EPS_VEL),
            hov: SpringState::new(0.0, UNIT_EPS_VAL, UNIT_EPS_VEL),
        }
    }

    fn is_moving(&self) -> bool {
        !self.occ.is_settled() || !self.hov.is_settled()
    }
}

#[derive(Debug, Clone)]
pub(crate) struct OutputBars {
    pub(crate) slot_spring: SpringState,
    pub(crate) slots: Vec<SlotAnim>,
    pub(crate) active_key: Option<String>,
    pub(crate) hovered_key: Option<String>,
    pub(crate) initialized: bool,
    last_step: Option<Instant>,
}

impl Default for OutputBars {
    fn default() -> Self {
        Self {
            slot_spring: SpringState::new(0.0, SLOT_EPS_VAL, SLOT_EPS_VEL),
            slots: Vec::new(),
            active_key: None,
            hovered_key: None,
            initialized: false,
            last_step: None,
        }
    }
}

impl OutputBars {
    pub(crate) fn is_moving(&self) -> bool {
        !self.slot_spring.is_settled() || self.slots.iter().any(SlotAnim::is_moving)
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
        let active_index = incoming.iter().position(|slot| slot.active).unwrap_or(0);
        let active_key = incoming[active_index].key.clone();
        if !self.initialized {
            self.slot_spring = SpringState::new(active_index as f64, SLOT_EPS_VAL, SLOT_EPS_VEL);
            self.slots = incoming
                .iter()
                .map(|slot| SlotAnim::settled(slot.key.clone(), slot.occupied))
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
        self.reconcile_slot_spring(incoming.len(), active_index, &active_key, motion);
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

    fn reconcile_slot_spring(
        &mut self,
        count: usize,
        active_index: usize,
        active_key: &str,
        motion: MotionPolicy,
    ) {
        let same_active = self.active_key.as_deref() == Some(active_key);
        if same_active
            && let Some(old_index) = self
                .slots
                .iter()
                .position(|slot| slot.key == active_key)
                .filter(|&index| index != active_index)
        {
            self.slot_spring
                .shift(active_index as f64 - old_index as f64);
        }
        let max_slot = count.saturating_sub(1) as f64;
        self.slot_spring.clamp_to(0.0, max_slot);
        self.slot_spring
            .set_target(active_index as f64, motion.animate);
        self.active_key = Some(active_key.to_owned());
    }

    fn reconcile_slots(&mut self, incoming: &[WorkspaceSlot], motion: MotionPolicy) {
        let mut previous = std::mem::take(&mut self.slots);
        let hovered = self.hovered_key.as_deref();
        for slot in incoming {
            let mut anim = previous
                .iter()
                .position(|kept| kept.key == slot.key)
                .map_or_else(
                    || SlotAnim::settled(slot.key.clone(), slot.occupied),
                    |pos| previous.swap_remove(pos),
                );
            let occ_target = if slot.occupied { 1.0 } else { 0.0 };
            let hov_target = if !slot.active && hovered == Some(slot.key.as_str()) {
                1.0
            } else {
                0.0
            };
            anim.occ.set_target(occ_target, motion.animate);
            anim.hov.set_target(hov_target, motion.animate);
            self.slots.push(anim);
        }
    }

    pub(crate) fn set_hover(
        &mut self,
        key: &str,
        inside: bool,
        motion: MotionPolicy,
        now: Instant,
    ) -> bool {
        if !self.initialized {
            return false;
        }
        if self.is_moving() {
            let _ = self.advance(motion, now);
        }
        if inside {
            self.hovered_key = Some(key.to_owned());
        } else if self.hovered_key.as_deref() == Some(key) {
            self.hovered_key = None;
        } else {
            return false;
        }
        self.apply_hover_targets(motion, now)
    }

    pub(crate) fn clear_hover(&mut self, motion: MotionPolicy, now: Instant) -> bool {
        if !self.initialized || self.hovered_key.is_none() {
            return false;
        }
        if self.is_moving() {
            let _ = self.advance(motion, now);
        }
        self.hovered_key = None;
        self.apply_hover_targets(motion, now)
    }

    fn apply_hover_targets(&mut self, motion: MotionPolicy, now: Instant) -> bool {
        let hovered = self.hovered_key.as_deref();
        let active = self.active_key.as_deref();
        let mut changed = false;
        for slot in &mut self.slots {
            let target = if active != Some(slot.key.as_str()) && hovered == Some(slot.key.as_str())
            {
                1.0
            } else {
                0.0
            };
            changed |= slot.hov.set_target(target, motion.animate);
        }
        self.last_step = self.is_moving().then_some(now);
        changed
    }

    pub(crate) fn snap_all(&mut self) -> bool {
        let mut changed = !self.slot_spring.is_settled();
        self.slot_spring.snap(self.slot_spring.target);
        for slot in &mut self.slots {
            if !slot.occ.is_settled() {
                slot.occ.snap(slot.occ.target);
                changed = true;
            }
            if !slot.hov.is_settled() {
                slot.hov.snap(slot.hov.target);
                changed = true;
            }
        }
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
        let active_spring = motion.spring(ACTIVE_SPRING);
        let occ_spring = motion.spring(OCCUPIED_SPRING);
        let hov_spring = motion.spring(HOVER_SPRING);
        let mut moving = self.slot_spring.step(active_spring, dt);
        for slot in &mut self.slots {
            moving = slot.occ.step(occ_spring, dt) || moving;
            moving = slot.hov.step(hov_spring, dt) || moving;
        }
        if !moving {
            self.last_step = None;
        }
        (true, moving)
    }

    fn slot_values(&self, key: &str, occupied: bool) -> (f32, f32) {
        self.slots
            .iter()
            .find(|slot| slot.key == key)
            .map_or((if occupied { 1.0 } else { 0.0 }, 0.0), |slot| {
                (slot.occ.value as f32, slot.hov.value as f32)
            })
    }
}

#[derive(Debug, Default)]
pub(in crate::bar) struct WorkspaceBars {
    outputs: HashMap<String, OutputBars>,
}

impl WorkspaceBars {
    pub(in crate::bar) fn get(&self, output: &str) -> Option<&OutputBars> {
        self.outputs.get(output)
    }

    pub(in crate::bar) fn any_moving(&self) -> bool {
        self.outputs.values().any(OutputBars::is_moving)
    }

    pub(in crate::bar) fn sync_output(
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

    pub(in crate::bar) fn set_hover(
        &mut self,
        output: &str,
        key: &str,
        inside: bool,
        motion: MotionPolicy,
        now: Instant,
    ) -> bool {
        self.outputs
            .get_mut(output)
            .is_some_and(|bars| bars.set_hover(key, inside, motion, now))
    }

    pub(in crate::bar) fn clear_hover(
        &mut self,
        output: &str,
        motion: MotionPolicy,
        now: Instant,
    ) -> bool {
        self.outputs
            .get_mut(output)
            .is_some_and(|bars| bars.clear_hover(motion, now))
    }

    pub(in crate::bar) fn sync_motion(&mut self, motion: MotionPolicy) -> bool {
        if motion.animate {
            return false;
        }
        let mut changed = false;
        for bars in self.outputs.values_mut() {
            changed |= bars.snap_all();
        }
        changed
    }

    pub(in crate::bar) fn advance_all(
        &mut self,
        motion: MotionPolicy,
        now: Instant,
    ) -> (bool, bool) {
        let mut any_changed = false;
        let mut any_moving = false;
        for bars in self.outputs.values_mut() {
            let (changed, moving) = bars.advance(motion, now);
            any_changed |= changed;
            any_moving |= moving;
        }
        (any_changed, any_moving)
    }

    pub(in crate::bar) fn retain_outputs(&mut self, live: &[&str]) {
        self.outputs
            .retain(|name, _| live.iter().any(|shown| *shown == name));
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ActiveFrame {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) width: f32,
    pub(crate) height: f32,
    pub(crate) radius: f32,
    pub(crate) center_x: f32,
    pub(crate) stream: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SlabFrame {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) width: f32,
    pub(crate) height: f32,
    pub(crate) radius: f32,
    pub(crate) center_x: f32,
    pub(crate) alpha: f32,
    pub(crate) urgent: bool,
    pub(crate) stream: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FrameGeometry {
    pub(crate) total_width: f32,
    pub(crate) active: ActiveFrame,
    pub(crate) slabs: Vec<SlabFrame>,
    pub(crate) first_stream: Option<usize>,
}

pub(super) fn is_occupied(windows: &[Window], output: &str, workspace: &Workspace) -> bool {
    if workspace.stream {
        return true;
    }
    windows.iter().any(|window| {
        window.parent.is_none()
            && window.workspace.as_ref().is_some_and(|(on, named)| {
                on == output && (named == &workspace.name || (named == "*" && workspace.active))
            })
    })
}

pub(super) fn slots_from(
    workspaces: &[Workspace],
    windows: &[Window],
    output: &str,
) -> Vec<WorkspaceSlot> {
    workspaces
        .iter()
        .map(|workspace| WorkspaceSlot {
            key: workspace.key().to_owned(),
            name: workspace.name.clone(),
            active: workspace.active,
            occupied: is_occupied(windows, output, workspace),
            urgent: workspace.urgent,
            stream: workspace.stream,
        })
        .collect()
}

pub(crate) fn first_stream_index(slots: &[WorkspaceSlot]) -> Option<usize> {
    slots
        .iter()
        .position(|slot| slot.stream)
        .filter(|&index| index > 0)
}

pub(crate) fn slot_center_x(index: usize, first_stream: Option<usize>) -> f32 {
    let stream_extra = if first_stream.is_some_and(|fs| index >= fs) {
        dots::STREAM_GAP
    } else {
        0.0
    };
    TRACK_PAD + SLAB_WIDTH / 2.0 + index as f32 * PITCH + stream_extra
}

pub(crate) fn total_width(count: usize, first_stream: Option<usize>) -> f32 {
    if count == 0 {
        return 0.0;
    }
    let stream_extra = if first_stream.is_some() {
        dots::STREAM_GAP
    } else {
        0.0
    };
    TRACK_PAD * 2.0 + count as f32 * SLAB_WIDTH + (count - 1) as f32 * GAP + stream_extra
}

pub(crate) fn center_x_at(slot_pos: f32, count: usize, first_stream: Option<usize>) -> f32 {
    if count <= 1 {
        return slot_center_x(0, first_stream);
    }
    let max_idx = count - 1;
    if slot_pos <= 0.0 {
        return slot_center_x(0, first_stream) + slot_pos * PITCH;
    }
    if slot_pos >= max_idx as f32 {
        return slot_center_x(max_idx, first_stream) + (slot_pos - max_idx as f32) * PITCH;
    }
    let lo = (slot_pos.floor() as usize).min(max_idx - 1);
    let frac = slot_pos - lo as f32;
    let c0 = slot_center_x(lo, first_stream);
    let c1 = slot_center_x(lo + 1, first_stream);
    lerp(c0, c1, frac)
}

pub(crate) fn hit_span(index: usize, count: usize, first_stream: Option<usize>) -> (f32, f32) {
    let total = total_width(count, first_stream);
    let cx = slot_center_x(index, first_stream);
    let left = if index == 0 {
        0.0
    } else {
        f32::midpoint(slot_center_x(index - 1, first_stream), cx)
    };
    let right = if index + 1 >= count {
        total
    } else {
        f32::midpoint(cx, slot_center_x(index + 1, first_stream))
    };
    (left, (right - left).max(0.0))
}

pub(crate) fn compute_frame(
    slots: &[WorkspaceSlot],
    state: Option<&OutputBars>,
    tall: f32,
) -> FrameGeometry {
    let count = slots.len();
    let first_stream = first_stream_index(slots);
    let total = total_width(count, first_stream);
    let cy = tall / 2.0;
    let active_idx = slots.iter().position(|slot| slot.active).unwrap_or(0);
    let (slot_position, slot_velocity) =
        state
            .filter(|bars| bars.initialized)
            .map_or((active_idx as f32, 0.0), |bars| {
                (
                    bars.slot_spring.value as f32,
                    bars.slot_spring.velocity as f32,
                )
            });
    let active_is_stream = slots.get(active_idx).is_some_and(|slot| slot.stream);
    let active = compute_active(
        slot_position,
        slot_velocity,
        count,
        first_stream,
        cy,
        active_is_stream,
    );
    let slabs = slots
        .iter()
        .enumerate()
        .map(|(index, slot)| {
            let (occ, hov) = state
                .filter(|bars| bars.initialized)
                .map_or((if slot.occupied { 1.0 } else { 0.0 }, 0.0), |bars| {
                    bars.slot_values(&slot.key, slot.occupied)
                });
            compute_base_slab(index, slot, occ, hov, &active, first_stream, cy)
        })
        .collect();
    FrameGeometry {
        total_width: total,
        active,
        slabs,
        first_stream,
    }
}

fn compute_active(
    slot_position: f32,
    slot_velocity: f32,
    count: usize,
    first_stream: Option<usize>,
    cy: f32,
    stream: bool,
) -> ActiveFrame {
    let pos = center_x_at(slot_position, count, first_stream);
    let norm_vel = slot_velocity * GLIDE_REF_PITCH;
    let flow = (norm_vel / GLIDE_VEL_SCALE).tanh();
    let mag = flow.abs();

    let base_w = SLAB_WIDTH * ACTIVE_SCALE;
    // Keep resting height equal to SLAB_HEIGHT so active and inactive slabs
    // snap to identical vertical pixel rows at every display scale.
    let base_h = SLAB_HEIGHT;
    let max_stretch = (SLAB_WIDTH * MAX_STRETCH_RATIO).max(MAX_STRETCH_FLOOR) * STRETCH_MULT;
    let stretch = max_stretch * mag;
    let max_pinch = (base_h * MAX_PINCH_HEIGHT_RATIO).min(MAX_PINCH_CAP * STRETCH_MULT);
    let pinch = (stretch * PINCH_RATIO).min(max_pinch);

    let width = base_w + stretch;
    let height = (base_h - pinch).max(MIN_ACTIVE_HEIGHT);
    let center_x = pos - flow * (TRAIL_BIAS * STRETCH_MULT);
    let base_r = CORNER_RADIUS.min(base_h / 2.0).min(base_w / 2.0);
    let radius = lerp(base_r, height / 2.0, mag * 0.45 * STRETCH_MULT.min(1.0))
        .min(height / 2.0)
        .min(width / 2.0);

    ActiveFrame {
        x: center_x - width / 2.0,
        y: cy - height / 2.0,
        width,
        height,
        radius,
        center_x,
        stream,
    }
}

fn compute_base_slab(
    index: usize,
    slot: &WorkspaceSlot,
    occ: f32,
    hov: f32,
    active: &ActiveFrame,
    first_stream: Option<usize>,
    cy: f32,
) -> SlabFrame {
    let center_x = slot_center_x(index, first_stream);
    let resting_scale = lerp(EMPTY_SCALE, 1.0, occ);
    let hover_scale = hov * (HOVER_SCALE_BOOST + (1.0 - EMPTY_SCALE) * 0.22);
    let scale = resting_scale + hover_scale;
    let width = SLAB_WIDTH * scale;
    let height = SLAB_HEIGHT;
    let radius = CORNER_RADIUS.min(height / 2.0).min(width / 2.0);

    let dist = (center_x - active.center_x).abs();
    let cover_span = (SLAB_WIDTH * COVER_SPAN_RATIO).max(COVER_SPAN_FLOOR);
    let cover =
        (1.0 - (dist - SLAB_WIDTH * COVER_CORE_RATIO).max(0.0) / cover_span).clamp(0.0, 1.0);
    let visibility = 1.0 - cover * COVER_FADE;

    let urgent = slot.urgent && !slot.active;
    let base_alpha = if urgent {
        (0.94 + hov * 0.06).min(1.0)
    } else {
        (lerp(EMPTY_OPACITY, OCCUPIED_OPACITY, occ) + hov * HOVER_OPACITY_BOOST).clamp(0.0, 1.0)
    };
    SlabFrame {
        x: center_x - width / 2.0,
        y: cy - height / 2.0,
        width,
        height,
        radius,
        center_x,
        alpha: base_alpha * visibility,
        urgent,
        stream: slot.stream,
    }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}
