//! Touchpad gestures: apps zoom with a pinch and go back and forth with a
//! four finger swipe, handed to the window under the pointer. Three fingers
//! belong to the desktop: across, they take the workspaces with them, up or
//! down, the overview, and spread apart or pinched, the window in use into
//! fullscreen and out.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use crate::{
    animation::Spring,
    geometry::{Logical, Point},
    outputs::Output,
    seat::events::InputTime,
    shell::output_area,
    state::State,
    stream_workspaces::STREAM_FINGERS,
};

/// How far three fingers go before it is known whether they go across or
/// up and down.
const DECIDING: f64 = 16.0;
const OVERVIEW_TRAVEL: f64 = 300.0;

/// How far three fingers spread apart, or pinch together, before the window
/// in use goes fullscreen, or leaves it.
const SPREAD: f64 = 1.25;
const PINCHED: f64 = 0.8;

/// How far the offset is taken past the ends of the row at most, in
/// workspaces, however far the fingers go.
const RUBBER: f64 = 0.3;
pub(crate) const COAST: Duration = Duration::from_millis(150);
const LATELY: Duration = Duration::from_millis(100);
/// Stillness past this before lifting zeroes flick velocity so pausing to
/// open the overview never trips Home.
const STILL: Duration = Duration::from_millis(50);
/// Minimum upward release speed (logical px/s) treated as a deliberate flick
/// to go Home instead of opening the overview.
const HOME_FLICK_SPEED: f64 = 800.0;
/// How much of what the fingers did last their speed is taken over: a
/// 24th of a second, five reports of a touchscreen at 120 Hz.
const LATEST: Duration = Duration::from_micros(41_667);

#[derive(Debug, Default)]
pub(crate) struct Tracker {
    samples: VecDeque<(Instant, f64)>,
}

impl Tracker {
    pub fn seen(&mut self, at: f64, now: Instant) {
        self.samples.push_back((now, at));
        while self
            .samples
            .front()
            .is_some_and(|&(when, _)| now.duration_since(when) > LATELY)
        {
            self.samples.pop_front();
        }
    }

    /// In what it is measured in a second, as fast as it went across the
    /// last [`LATEST`] of samples: a finger speeding up or slowing down just
    /// before it lifts is taken as it went then, not at the mean of the
    /// whole while kept.
    pub fn speed(&self, now: Instant) -> f64 {
        let Some(&(last, to)) = self.samples.back() else {
            return 0.0;
        };
        if now.saturating_duration_since(last) > STILL {
            return 0.0;
        }
        let cutoff = now.checked_sub(LATEST).unwrap_or(last);
        let within = self
            .samples
            .iter()
            .find(|&&(when, _)| when >= cutoff)
            .filter(|&&(when, _)| when < last)
            .or_else(|| self.samples.iter().rev().nth(1));
        let Some(&(first, from)) = within else {
            return 0.0;
        };
        let span = now.saturating_duration_since(first).as_secs_f64();
        if span < 0.005 {
            return 0.0;
        }
        (to - from) / span
    }
}

#[derive(Debug)]
pub(crate) struct Hold {
    pub output: Output,
    /// Where the row would be, in workspaces, with nothing to stop it at
    /// the ends.
    pub raw: f64,
    /// The workspace shown when they took hold.
    pub start: usize,
    tracker: Tracker,
}

impl Hold {
    pub fn new(output: Output, raw: f64, start: usize) -> Self {
        Self {
            output,
            raw,
            start,
            tracker: Tracker::default(),
        }
    }

    pub fn moved(&mut self, by: f64, now: Instant) {
        self.raw += by;
        self.tracker.seen(self.raw, now);
    }

    /// How fast the row was going as they let go, in workspaces a second.
    pub fn speed(&self, now: Instant) -> f64 {
        self.tracker.speed(now)
    }
}

pub(crate) fn rubber(raw: f64, last: usize) -> f64 {
    let last = last as f64;
    let give = |past: f64| RUBBER * (1.0 - 1.0 / (past / RUBBER + 1.0));
    if raw < 0.0 {
        -give(-raw)
    } else if raw > last {
        last + give(raw - last)
    } else {
        raw
    }
}

pub(crate) fn snap(raw: f64, speed: f64, start: usize, last: usize) -> usize {
    let coasted = raw + speed * COAST.as_secs_f64();
    let nearest = coasted.round().max(0.0) as usize;
    nearest.clamp(start.saturating_sub(1), start + 1).min(last)
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Gesture {
    SwipeBegin {
        fingers: u32,
    },
    SwipeUpdate {
        delta: Point<f64, Logical>,
    },
    SwipeEnd {
        cancelled: bool,
    },
    PinchBegin {
        fingers: u32,
    },
    /// `scale` since the pinch began, `rotation` in degrees clockwise since
    /// the last update.
    PinchUpdate {
        delta: Point<f64, Logical>,
        scale: f64,
        rotation: f64,
    },
    PinchEnd {
        cancelled: bool,
    },
    HoldBegin {
        fingers: u32,
    },
    HoldEnd {
        cancelled: bool,
    },
}

#[derive(Debug, Default)]
pub(crate) struct Swipe {
    total: Point<f64, Logical>,
    decided: Point<f64, Logical>,
    along: Option<Along>,
    travel: f64,
    base: Option<f64>,
    progress: Tracker,
    hold: Option<Hold>,
    on_screen: bool,
    felt: bool,
    output: Option<Output>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Along {
    Workspaces,
    Opening,
    Closing,
    ClosingUp,
    Nothing,
}

#[derive(Debug, Default)]
pub(crate) struct Pinch {
    done: bool,
    on_screen: bool,
    output: Option<Output>,
}

impl State {
    pub(crate) fn cancel_desktop_gestures(&mut self, time: InputTime) {
        self.pointer.pinch = None;
        if self.pointer.swipe.is_some() {
            self.swipe_ended(true, time.instant());
        }
    }

    pub(crate) fn clear_swipe_hold_on(&mut self, output: &str) {
        if let Some(swipe) = self.pointer.swipe.as_mut() {
            swipe.hold.take_if(|hold| hold.output.name() == output);
        }
    }

    fn swiped(&mut self, gesture: Gesture, time: InputTime) -> bool {
        let output = self.current_output();
        let stream = output
            .as_ref()
            .is_some_and(|output| self.stream_has_input_on(output));
        let stream_lost = output
            .as_ref()
            .is_some_and(|output| self.stream_is_lost_on(output));
        let matches_swipe = |fingers: u32| {
            if stream {
                fingers == STREAM_FINGERS as u32
            } else if stream_lost {
                fingers == 3 || fingers == STREAM_FINGERS as u32
            } else {
                fingers == 3
            }
        };
        if self.locked() && (self.pointer.pinch.is_some() || self.pointer.swipe.is_some()) {
            self.cancel_desktop_gestures(time);
            return true;
        }
        match gesture {
            Gesture::PinchBegin { fingers: 3 }
                if !stream && !self.locked() && !self.desktop_out_of_reach() =>
            {
                self.pointer.pinch = Some(Pinch::default());
            }
            Gesture::PinchUpdate { scale, .. } if self.pointer.pinch.is_some() => {
                self.pinched(scale);
            }
            Gesture::PinchEnd { .. } if self.pointer.pinch.is_some() => self.pointer.pinch = None,
            Gesture::SwipeBegin { fingers }
                if matches_swipe(fingers) && !self.locked() && !self.desktop_out_of_reach() =>
            {
                self.pointer.swipe = Some(Swipe::default());
            }
            Gesture::SwipeUpdate { delta } if self.pointer.swipe.is_some() => {
                self.swipe_moved(delta, time.instant());
            }
            Gesture::SwipeEnd { cancelled } if self.pointer.swipe.is_some() => {
                self.swipe_ended(cancelled, time.instant());
            }
            _ => return false,
        }
        true
    }

    fn pinched(&mut self, scale: f64) {
        let fullscreen = if scale >= SPREAD {
            true
        } else if scale <= PINCHED {
            false
        } else {
            return;
        };
        let (output, on_screen) =
            if let Some(pinch) = self.pointer.pinch.as_mut().filter(|pinch| !pinch.done) {
                pinch.done = true;
                (pinch.output.clone(), pinch.on_screen)
            } else {
                return;
            };
        let target = match output.as_ref() {
            Some(output) => self.front_on(&output.name()),
            None => self.focused(),
        };
        if let Some(id) = target
            && self.stream_of_window(id).is_none()
            && self
                .shell
                .window(id)
                .is_some_and(|window| window.fullscreen() != fullscreen)
        {
            self.set_fullscreen(id, fullscreen);
            if on_screen {
                self.feel(crate::haptics::Feel::Edge);
            }
        }
    }

    fn swipe_moved(&mut self, delta: Point<f64, Logical>, seen: Instant) {
        let overview = self.overview_active();
        let Some(swipe) = self.pointer.swipe.as_mut() else {
            return;
        };
        swipe.total += delta;
        let (total, on_screen) = (swipe.total, swipe.on_screen);
        let (along, by) = match swipe.along {
            Some(along) => (along, delta.x),
            // A finger on the display has been told apart from a tap and
            // given its way already.
            None if !on_screen && total.x.hypot(total.y) < DECIDING => return,
            None if total.x.hypot(total.y) <= 0.0 => return,
            None => {
                // Taken from where it was told apart, along the way it went.
                let slop = if on_screen {
                    crate::touch_gestures::DECIDING
                } else {
                    DECIDING
                };
                let share = (slop / total.x.hypot(total.y)).min(1.0);
                let decided = Point::from((total.x * share, total.y * share));
                swipe.decided = decided;
                swipe.travel = OVERVIEW_TRAVEL;
                let along = if total.x.abs() > total.y.abs() {
                    Along::Workspaces
                } else if overview && total.y > 0.0 {
                    Along::Closing
                } else if !overview && total.y < 0.0 {
                    Along::Opening
                } else {
                    Along::Nothing
                };
                swipe.along = Some(along);
                (along, total.x - decided.x)
            }
        };
        let (decided, swipe_output) = match self.pointer.swipe.as_ref() {
            Some(swipe) => (swipe.decided, swipe.output.clone()),
            None => return,
        };
        let total = total - decided;
        match along {
            Along::Workspaces if overview => self.overview_row_move(swipe_output, -by),
            Along::Workspaces => self.swipe_desktop_row(-by, seen),
            Along::Opening | Along::Closing | Along::ClosingUp => {
                self.swipe_overview(along, total, seen);
            }
            Along::Nothing => {}
        }
    }

    fn swipe_overview(&mut self, along: Along, total: Point<f64, Logical>, seen: Instant) {
        let base = if let Some(base) = self.pointer.swipe.as_ref().and_then(|swipe| swipe.base) {
            base
        } else {
            let at = if along == Along::Opening && !self.overview_active() {
                self.open_overview_held()
            } else {
                let fallback = if along == Along::Opening { 0.0 } else { 1.0 };
                self.shell
                    .overview
                    .as_ref()
                    .map_or(fallback, |overview| overview.progress(Instant::now()))
            };
            if let Some(swipe) = self.pointer.swipe.as_mut() {
                swipe.base = Some(at);
            }
            at
        };
        let Some(swipe) = self.pointer.swipe.as_mut() else {
            return;
        };
        let travel = swipe.travel;
        let progress = match along {
            Along::Opening | Along::Closing => base - total.y / travel,
            Along::ClosingUp => base + total.y / travel,
            _ => return,
        };
        // Followed past the ends too, so that fingers still moving
        // there are seen to be.
        swipe.progress.seen(progress, seen);
        let crossed = swipe.on_screen
            && !swipe.felt
            && match along {
                Along::Opening => progress >= 0.5,
                Along::Closing | Along::ClosingUp => progress <= 0.5,
                _ => false,
            };
        if crossed {
            swipe.felt = true;
        }
        self.overview_hold(progress.clamp(0.0, 1.0));
        if crossed {
            self.feel(crate::haptics::Feel::Edge);
        }
    }

    fn swipe_desktop_row(&mut self, by: f64, seen: Instant) {
        let now = Instant::now();
        let reduced = self.shell.desktop.animations.reduced;
        let output = self
            .pointer
            .swipe
            .as_ref()
            .and_then(|swipe| swipe.output.clone())
            .or_else(|| self.current_output());
        let Some(output) = output else {
            return;
        };
        let width = f64::from(output_area(&output).size.w.max(1));
        let crossed = {
            let Some(row) = self.shell.workspaces.row_mut(&output.name()) else {
                return;
            };
            let (last, active) = (row.count().saturating_sub(1), row.active_index());
            let Some(swipe) = self.pointer.swipe.as_mut() else {
                return;
            };
            let hold = swipe.hold.get_or_insert_with(|| {
                Hold::new(output, row.position(now).unwrap_or(active as f64), active)
            });
            hold.moved(by / width, seen);
            let raw = hold.raw;
            let crossed = swipe.on_screen && !swipe.felt && (raw - hold.start as f64).abs() >= 0.5;
            if crossed {
                swipe.felt = true;
            }
            row.hold(rubber(raw, last), reduced);
            crossed
        };
        if crossed {
            self.feel(crate::haptics::Feel::Edge);
        }
    }

    pub(crate) fn swipe_home(&mut self, seen: Instant) -> bool {
        let Some((output, felt)) = self.pointer.swipe.as_ref().and_then(|swipe| {
            let speed = swipe.progress.speed(seen) * swipe.travel;
            (swipe.along == Some(Along::Opening) && speed >= HOME_FLICK_SPEED)
                .then(|| (swipe.output.clone(), swipe.felt))
        }) else {
            return false;
        };
        self.pointer.swipe = None;
        self.overview_let_go(false, 0.0);
        if !felt {
            self.feel(crate::haptics::Feel::Edge);
        }
        self.go_home_on(output.as_ref());
        true
    }

    fn swipe_ended(&mut self, cancelled: bool, seen: Instant) {
        let now = Instant::now();
        let Some(swipe) = self.pointer.swipe.take() else {
            return;
        };
        match swipe.along {
            Some(Along::Workspaces) if self.overview_active() => {
                self.overview_row_release(cancelled);
            }
            Some(Along::Workspaces) => {
                if let Some(hold) = swipe.hold {
                    self.swipe_desktop_let_go(&hold, cancelled, seen);
                }
            }
            Some(along @ (Along::Opening | Along::Closing | Along::ClosingUp)) => {
                let speed = if cancelled {
                    0.0
                } else {
                    swipe.progress.speed(seen)
                };
                let open = if cancelled {
                    !matches!(along, Along::Opening)
                } else {
                    let at = self
                        .shell
                        .overview
                        .as_ref()
                        .map_or(0.0, |overview| overview.progress(now));
                    at + speed * COAST.as_secs_f64() > 0.5
                };
                self.overview_let_go(open, speed);
            }
            _ => {}
        }
    }

    fn swipe_desktop_let_go(&mut self, hold: &Hold, cancelled: bool, seen: Instant) {
        let now = Instant::now();
        let spring = self.shell.desktop.animations.spring_calm(Spring::SMOOTH);
        let name = hold.output.name();
        let Some(row) = self.shell.workspaces.row_mut(&name) else {
            return;
        };
        let velocity = if cancelled { 0.0 } else { hold.speed(seen) };
        let target = if cancelled {
            hold.start
        } else {
            snap(
                hold.raw,
                velocity,
                hold.start,
                row.count().saturating_sub(1),
            )
        };
        let moved = target != hold.start;
        row.let_go(target, velocity, spring, now);
        self.tidy_workspaces();
        if moved {
            self.focus(self.front_on(&name));
        }
        self.repoint(InputTime::now());
    }

    pub(crate) fn swipe_begin_on_screen(&mut self, output: Option<Output>) -> bool {
        self.seat_used();
        if self.locked() || self.desktop_out_of_reach() {
            return false;
        }
        self.pointer.swipe = Some(Swipe {
            on_screen: true,
            output,
            ..Swipe::default()
        });
        true
    }

    pub(crate) fn swipe_begin_on_screen_along(
        &mut self,
        output: Option<Output>,
        along: Along,
    ) -> bool {
        self.seat_used();
        if self.locked() || self.desktop_out_of_reach() {
            return false;
        }
        self.pointer.swipe = Some(Swipe {
            along: Some(along),
            travel: OVERVIEW_TRAVEL,
            on_screen: true,
            output,
            ..Swipe::default()
        });
        true
    }

    pub(crate) fn swipe_update_on_screen(&mut self, delta: Point<f64, Logical>, time: InputTime) {
        self.seat_used();
        if self.pointer.swipe.is_some() {
            self.swipe_moved(delta, time.instant());
        }
    }

    pub(crate) fn swipe_end_on_screen(&mut self, cancelled: bool, time: InputTime) {
        self.seat_used();
        if self.pointer.swipe.is_some() {
            self.swipe_ended(cancelled, time.instant());
        }
    }

    pub(crate) fn pinch_begin_on_screen(&mut self, output: Option<Output>) {
        self.seat_used();
        if self.locked() || self.desktop_out_of_reach() {
            return;
        }
        if output
            .as_ref()
            .is_some_and(|output| self.stream_has_input_on(output))
        {
            return;
        }
        self.pointer.pinch = Some(Pinch {
            done: false,
            on_screen: true,
            output,
        });
    }

    pub(crate) fn pinch_update_on_screen(&mut self, scale: f64) {
        self.seat_used();
        if self.pointer.pinch.is_some() {
            self.pinched(scale);
        }
    }

    pub(crate) fn pinch_end_on_screen(&mut self) {
        self.seat_used();
        self.pointer.pinch = None;
    }

    pub(crate) fn gesture(&mut self, gesture: Gesture, time: InputTime) {
        self.seat_used();
        self.pointer_device_used();
        if self.swiped(gesture, time) {
            return;
        }
        self.send_gesture(gesture, time);
    }
}

#[cfg(test)]
mod tests;
