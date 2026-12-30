//! Scratchpad enter/exit transition state and preset pose helpers.

use std::{f64::consts::PI, time::Instant};

use crate::animation::{
    Animated, MotionStyle, Pose, ROTATION_SNAP_RAD, Spring, scale_rect_around_center,
    underdamped_zero_crossing,
};

use super::row::Going;

/// Snapshot of an in-flight scratchpad enter or exit transition.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScratchpadPose {
    pub progress: f64,
    pub bank_dir: f64,
    pub style: MotionStyle,
    pub reduced: bool,
}

#[derive(Debug, Clone)]
pub(super) struct ScratchpadTransition {
    pub(super) output: String,
    pub(super) entering: bool,
    progress: Animated,
    bank_dir: Animated,
    style: MotionStyle,
    pub(super) reduced: bool,
    spring: Spring,
    start: Instant,
    start_value: f64,
    start_velocity: f64,
}

impl ScratchpadTransition {
    pub(super) fn enter(output: String, going: Going, previous: Option<Self>) -> Self {
        let (progress, bank_dir, start_value, start_velocity) =
            match previous.filter(|prev| prev.output == output && !prev.done(going.now)) {
                Some(prev) => {
                    let value = prev.progress_at(going.now);
                    let velocity = prev.progress.velocity(going.now);
                    (
                        Animated::let_go(value, velocity, 1.0, going.spring, going.now),
                        prev.bank_dir
                            .toward(1.0, going.spring.critically_damped(), going.now),
                        value,
                        velocity,
                    )
                }
                None => (
                    Animated::let_go(0.0, 0.0, 1.0, going.spring, going.now),
                    Animated::at(1.0),
                    0.0,
                    0.0,
                ),
            };
        Self {
            output,
            entering: true,
            progress,
            bank_dir,
            style: going.style,
            reduced: going.reduced,
            spring: going.spring,
            start: going.now,
            start_value,
            start_velocity,
        }
    }

    pub(super) fn leave(output: String, going: Going, previous: Option<Self>) -> Self {
        let (progress, bank_dir, start_value, start_velocity) =
            match previous.filter(|prev| prev.output == output && !prev.done(going.now)) {
                Some(prev) => {
                    let value = prev.progress_at(going.now);
                    let velocity = prev.progress.velocity(going.now);
                    (
                        Animated::let_go(value, velocity, 0.0, going.spring, going.now),
                        prev.bank_dir
                            .toward(-1.0, going.spring.critically_damped(), going.now),
                        value,
                        velocity,
                    )
                }
                None => (
                    Animated::let_go(1.0, 0.0, 0.0, going.spring, going.now),
                    Animated::at(-1.0),
                    1.0,
                    0.0,
                ),
            };
        Self {
            output,
            entering: false,
            progress,
            bank_dir,
            style: going.style,
            reduced: going.reduced,
            spring: going.spring,
            start: going.now,
            start_value,
            start_velocity,
        }
    }

    pub(super) fn crossed_hidden(&self, now: Instant) -> bool {
        if self.entering {
            return false;
        }
        if self.progress.value(now) <= 0.0 {
            return true;
        }
        let Some(cross) =
            underdamped_zero_crossing(self.start_value, self.start_velocity, self.spring)
                .and_then(|dt| self.start.checked_add(dt))
        else {
            return false;
        };
        now >= cross
    }

    pub(super) fn done(&self, now: Instant) -> bool {
        if self.crossed_hidden(now) {
            return true;
        }
        self.progress.done(now) && self.bank_dir.done(now)
    }

    pub(super) fn progress_at(&self, now: Instant) -> f64 {
        if self.crossed_hidden(now) {
            0.0
        } else {
            self.progress.value(now)
        }
    }

    pub(super) fn sample(&self, now: Instant) -> ScratchpadPose {
        ScratchpadPose {
            progress: self.progress_at(now),
            bank_dir: self.bank_dir.value(now),
            style: self.style,
            reduced: self.reduced,
        }
    }
}

/// Extra vertical margin (logical px) above the output top edge so a hidden
/// opaque scratchpad window and its drop shadow clear the screen completely.
const TOP_CLEARANCE: f64 = 48.0;

/// Applies the spatial scratchpad enter/exit choreography to a scratchpad
/// window pose; under reduced motion the window stays in place and crossfades
/// via `window_opacity`.
pub fn apply_scratchpad_pose(pose: &mut Pose, scratchpad: ScratchpadPose, output_top: f64) {
    if scratchpad.reduced {
        return;
    }
    let away = 1.0 - scratchpad.progress;
    let clearance = (pose.frame.loc.y - output_top + pose.frame.size.h + TOP_CLEARANCE).max(0.0);
    match scratchpad.style {
        MotionStyle::DepthPeel => {
            if away.abs() > 1e-4 {
                pose.frame = scale_rect_around_center(pose.frame, 1.0 - 0.06 * away);
                pose.frame.loc.y -= (clearance + 10.0) * away;
            }
        }
        MotionStyle::MagneticFan => {
            if away.abs() > 1e-4 {
                pose.frame = scale_rect_around_center(pose.frame, 1.0 - 0.09 * away);
                pose.frame.loc.y -= (clearance + 26.0) * away;
            }
            let bell = (PI * scratchpad.progress.clamp(0.0, 1.0)).sin();
            let bank = (1.8 * bell * scratchpad.bank_dir).to_radians();
            if bank.abs() >= ROTATION_SNAP_RAD {
                pose.rotation += bank;
            }
        }
        MotionStyle::StackLift => {
            if away.abs() > 1e-4 {
                pose.frame = scale_rect_around_center(pose.frame, 1.0 - 0.04 * away);
                pose.frame.loc.y -= (clearance + 20.0) * away;
            }
        }
    }
}
