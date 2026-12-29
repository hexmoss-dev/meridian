//! The bar brought in over a fullscreen window, which covers it: a finger
//! down from the top edge brings it down with it, as one up from the
//! bottom brings the dock; it stays a few moments, and while a menu of it
//! is open, then goes back up.

use std::time::{Duration, Instant};

use calloop::timer::{TimeoutAction, Timer};
use tracing::warn;

use crate::{
    animation::{Animated, Spring},
    layers::{Layer, layer_geometry, map_of, stacked, top_menu_open},
    outputs::Output,
    state::{Shell, State},
};

const REVEALED: Duration = Duration::from_secs(3);
const UPWARD_FLICK_VELOCITY: f64 = -1.5;
const OPEN_THRESHOLD: f64 = 0.35;
const DOWNWARD_FLICK_VELOCITY: f64 = 0.5;

#[derive(Debug)]
pub struct BarReveal {
    output: String,
    shown: Animated,
    until: Option<Instant>,
    last: Option<(f64, Instant)>,
    velocity: f64,
}

impl BarReveal {
    fn new(output: String, down: f64, now: Instant) -> Self {
        let clamped = down.clamp(0.0, 1.0);
        Self {
            output,
            shown: Animated::at(clamped),
            until: None,
            last: Some((clamped, now)),
            velocity: 0.0,
        }
    }

    fn follow(&mut self, down: f64, now: Instant) {
        let clamped = down.clamp(0.0, 1.0);
        if let Some((prev, prev_at)) = self.last {
            let dt = now.saturating_duration_since(prev_at).as_secs_f64();
            if dt > 0.001 {
                let rate = (clamped - prev) / dt;
                self.velocity = self.velocity * 0.4 + rate * 0.6;
            }
        }
        self.shown = Animated::at(clamped);
        self.until = None;
        self.last = Some((clamped, now));
    }

    fn release(&mut self, spring: Spring, cancelled: bool, now: Instant) -> bool {
        let current = self.shown.value(now).clamp(0.0, 1.0);
        let velocity = self.velocity;
        self.last = None;
        self.velocity = 0.0;
        let dismiss = cancelled
            || velocity < UPWARD_FLICK_VELOCITY
            || (current < OPEN_THRESHOLD && velocity <= DOWNWARD_FLICK_VELOCITY);
        let target = if dismiss { 0.0 } else { 1.0 };
        self.shown = Animated::landing(current, velocity, target, spring, now);
        self.until = (!dismiss).then_some(now + REVEALED);
        !dismiss
    }

    fn raise(&mut self, spring: Spring, now: Instant) {
        self.shown = self.shown.toward(0.0, spring, now);
        self.until = None;
        self.last = None;
        self.velocity = 0.0;
    }
}

impl Shell {
    /// How far down the bar brought in over the fullscreen window on
    /// `output` is at `now`, while it is.
    pub fn bar_lowered(&self, output: &Output, now: Instant) -> Option<f64> {
        self.bar_reveal
            .as_ref()
            .filter(|reveal| reveal.output == output.name())
            .filter(|reveal| reveal.shown.target() > 0.0 || !reveal.shown.done(now))
            .map(|reveal| reveal.shown.value(now).clamp(0.0, 1.0))
    }

    pub fn bar_moving(&self, now: Instant) -> bool {
        self.bar_reveal
            .as_ref()
            .is_some_and(|reveal| !reveal.shown.done(now))
    }
}

/// How tall the bar along the top of `output` is: the lowest edge of the
/// top layer's surfaces against it.
pub fn bar_height(output: &Output) -> i32 {
    stacked(&map_of(output), Layer::Top)
        .iter()
        .filter_map(layer_geometry)
        .filter(|geometry| geometry.loc.y == 0)
        .map(|geometry| geometry.size.h)
        .max()
        .unwrap_or(0)
}

impl State {
    pub(crate) fn clear_bar_reveal(&mut self, output: &Output) {
        self.shell
            .bar_reveal
            .take_if(|reveal| reveal.output == output.name());
    }

    pub(crate) fn bar_covered(&self, output: &Output) -> bool {
        !self.shell.layers_above(output).contains(&Layer::Top)
    }

    pub(crate) fn lower_bar(&mut self, output: &Output, down: f64) {
        let now = Instant::now();
        let name = output.name();
        match &mut self.shell.bar_reveal {
            Some(reveal) if reveal.output == name => reveal.follow(down, now),
            slot => *slot = Some(BarReveal::new(name, down, now)),
        }
        self.queue_frame();
    }

    pub(crate) fn let_go_of_bar(&mut self, cancelled: bool) {
        let spring = self
            .shell
            .desktop
            .animations
            .travel(Spring::SWIFT)
            .critically_damped();
        let Some(reveal) = &mut self.shell.bar_reveal else {
            return;
        };
        let opened = reveal.release(spring, cancelled, Instant::now());
        if opened {
            let timer = self.loop_handle.insert_source(
                Timer::from_duration(REVEALED),
                |_, (), state: &mut State| {
                    state.raise_bar();
                    TimeoutAction::Drop
                },
            );
            if let Err(error) = timer {
                warn!("the bar brought in is not timed: {error}");
            }
        }
        self.queue_frame();
    }

    pub(crate) fn raise_bar(&mut self) {
        let Some(reveal) = &self.shell.bar_reveal else {
            return;
        };
        if reveal.until.is_none_or(|until| Instant::now() < until) {
            return;
        }
        let output = self
            .shell
            .outputs
            .iter()
            .find(|output| output.name() == reveal.output)
            .cloned();
        if output.as_ref().is_some_and(top_menu_open) {
            return;
        }
        let spring = self
            .shell
            .desktop
            .animations
            .travel(Spring::SWIFT)
            .critically_damped();
        if let Some(reveal) = &mut self.shell.bar_reveal {
            reveal.raise(spring, Instant::now());
        }
        self.queue_frame();
    }
}

#[cfg(test)]
mod tests;
