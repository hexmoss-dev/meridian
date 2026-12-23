//! Compositor screen magnification triggered by Super+Ctrl+Scroll: smoothly
//! zooms around the pointer and pans to follow it, returning `None` at 1.0x
//! so unmagnified outputs pay no rendering or plane cost.

use std::time::Instant;

use crate::{
    animation::{Animated, Spring},
    geometry::{Logical, Physical, Point},
    outputs::Output,
    scene::View,
    seat::events::AxisFrame,
    settings::Animations,
    shell::output_area,
    state::{Shell, State},
};

const MIN_ZOOM: f64 = 1.0;
const MAX_ZOOM: f64 = 8.0;
const ZOOM_PER_DETENT: f64 = 1.25;
const TRACKPAD_STEP: f64 = 40.0;
const SNAP_TO_ONE: f64 = 1.04;
const ACTIVE_EPSILON: f64 = 1e-4;

#[derive(Debug, Clone, Copy)]
pub struct ScreenLoupe {
    zoom: Animated,
}

impl Default for ScreenLoupe {
    fn default() -> Self {
        Self {
            zoom: Animated::at(MIN_ZOOM),
        }
    }
}

impl ScreenLoupe {
    /// Whether magnification is currently above 1.0x or still animating.
    pub fn active(&self) -> bool {
        if self.zoom.target() > MIN_ZOOM {
            return true;
        }
        if self.zoom.ends() == self.zoom.start() {
            return false;
        }
        self.active_at(Instant::now())
    }

    pub fn active_at(&self, now: Instant) -> bool {
        self.zoom.target() > MIN_ZOOM
            || (!self.zoom.done(now) && self.zoom.value(now) > MIN_ZOOM + ACTIVE_EPSILON)
    }

    pub fn animating(&self, now: Instant) -> bool {
        !self.zoom.done(now) && self.active_at(now)
    }

    pub fn factor(&self, now: Instant) -> f64 {
        if self.zoom.target() <= MIN_ZOOM && self.zoom.done(now) {
            return MIN_ZOOM;
        }
        let value = self.zoom.value(now);
        if self.zoom.target() <= MIN_ZOOM && value <= MIN_ZOOM + ACTIVE_EPSILON {
            MIN_ZOOM
        } else {
            value.clamp(MIN_ZOOM, MAX_ZOOM)
        }
    }

    /// Magnified viewport on `output` around `pointer`, or `None` at 1.0x or
    /// when `pointer` lies on another output.
    pub fn view(
        &self,
        output: &Output,
        pointer: Point<f64, Logical>,
        now: Instant,
    ) -> Option<View> {
        let zoom = self.factor(now);
        if zoom <= MIN_ZOOM {
            return None;
        }
        let area = output_area(output).to_f64();
        if !area.contains(pointer) {
            return None;
        }
        let size = output
            .current_transform()
            .transform_size(output.current_mode()?.size);
        let local = (pointer - area.loc).to_physical(output.current_scale());
        let cursor = Point::<f64, Physical>::from((
            local.x.clamp(0.0, f64::from(size.w)),
            local.y.clamp(0.0, f64::from(size.h)),
        ));
        let factor = 1.0 - 1.0 / zoom;
        let origin = Point::from((cursor.x * factor, cursor.y * factor));
        View::normalized(origin, zoom, size)
    }

    /// Adjusts zoom from a scroll frame; returns `true` when target changed.
    pub fn scroll(&mut self, frame: &AxisFrame, animations: Animations, now: Instant) -> bool {
        let steps = scroll_steps(frame);
        if steps == 0.0 || !steps.is_finite() {
            return false;
        }
        let raw = self.zoom.target() * ZOOM_PER_DETENT.powf(steps);
        let target = if steps < 0.0 && raw <= SNAP_TO_ONE {
            MIN_ZOOM
        } else {
            raw.clamp(MIN_ZOOM, MAX_ZOOM)
        };
        if (target - self.zoom.target()).abs() < 1e-6 {
            return false;
        }
        self.zoom = self
            .zoom
            .toward(target, animations.travel(Spring::QUICK), now);
        true
    }

    pub fn reset(&mut self, animations: Animations, now: Instant) -> bool {
        if !self.active_at(now) {
            return false;
        }
        self.zoom = self
            .zoom
            .toward(MIN_ZOOM, animations.travel(Spring::QUICK), now);
        true
    }

    pub fn reset_immediate(&mut self) {
        self.zoom = Animated::at(MIN_ZOOM);
    }
}

fn scroll_steps(frame: &AxisFrame) -> f64 {
    if let Some((_, down)) = frame.v120
        && down != 0
    {
        return -f64::from(down) / 120.0;
    }
    if frame.axis.1 != 0.0 {
        return -frame.axis.1 / TRACKPAD_STEP;
    }
    0.0
}

impl Shell {
    /// Magnified viewport active on `output` at `now`, or `None` at 1.0x.
    pub fn loupe_view(&self, output: &Output, now: Instant) -> Option<View> {
        self.screen_loupe.view(output, self.pointer, now)
    }
}

impl State {
    pub(crate) fn loupe_scroll(&mut self, frame: &AxisFrame) {
        let now = Instant::now();
        let animations = self.shell.desktop.animations;
        if self.shell.screen_loupe.scroll(frame, animations, now) {
            self.queue_frame();
        }
    }

    pub(crate) fn reset_loupe(&mut self) {
        let now = Instant::now();
        let animations = self.shell.desktop.animations;
        if self.shell.screen_loupe.reset(animations, now) {
            self.queue_frame();
        }
    }
}

#[cfg(test)]
mod tests;
