//! The pointer's last places, for a frame to draw what follows it where the
//! pointer was at a like time before each refresh. Drawn where the newest
//! report put it, a 125 Hz mouse moves a window dragged on a 90 Hz display
//! one or two reports a frame, unevenly at an even hand. Drawn where it was
//! a like time before each refresh, the steps follow the hand evenly:
//! between the reports around that time, or on from the last two, no
//! further than half the time between them. That time is counted from the
//! refresh, as a frame's start moves with the lead, and is the longest any
//! frame of the last second needed to stay within that, as long as the
//! newest report is old on average while the lead holds still.

use std::{collections::VecDeque, time::Duration, time::Instant};

use crate::{
    geometry::{Logical, Point},
    seat::pointer::PointerGrab,
    state::State,
    window::WindowId,
};

/// How long places are kept: longer than a frame's lead and the time
/// between two reports together.
const KEPT: Duration = Duration::from_millis(50);
/// How far back the frames looked at for the time to draw it at go, as
/// far as the lead looks back for the frames it covers.
const LATELY: Duration = Duration::from_secs(1);
/// Reports nearer than this come many a frame, the newest young enough as
/// it is; further apart, the pointer moves too seldom to tell its path.
const NEAREST: Duration = Duration::from_millis(2);
const FURTHEST: Duration = Duration::from_millis(20);
const FORESEEN: Duration = Duration::from_millis(8);

#[derive(Debug, Default)]
pub struct Trail {
    places: VecDeque<(Instant, Point<f64, Logical>)>,
    delays: VecDeque<(Instant, Duration)>,
}

impl Trail {
    /// The pointer reported at `place` at `at`.
    pub fn push(&mut self, at: Instant, place: Point<f64, Logical>) {
        if let Some((last_at, last_place)) = self.places.back_mut() {
            if *last_at > at {
                self.places.clear();
            } else if *last_at == at {
                *last_place = place;
                return;
            }
        }
        while self
            .places
            .front()
            .is_some_and(|&(first, _)| at.saturating_duration_since(first) > KEPT)
        {
            self.places.pop_front();
        }
        self.places.push_back((at, place));
    }

    /// Where a frame starting `now`, to be shown at `shown`, draws the
    /// pointer, which is at `real`; none where that is where it is: while it
    /// rests, reports too seldom or too often, or went where no report took
    /// it.
    pub fn at(
        &mut self,
        now: Instant,
        shown: Instant,
        real: Point<f64, Logical>,
    ) -> Option<Point<f64, Logical>> {
        let count = self.places.len();
        let (newest_at, newest) = *self.places.back()?;
        let (before_at, before) = *self.places.get(count.checked_sub(2)?)?;
        let apart = newest_at.saturating_duration_since(before_at);
        let resting = now.saturating_duration_since(newest_at) > apart * 2;
        if newest != real || !(NEAREST..=FURTHEST).contains(&apart) || resting {
            self.delays.clear();
            return None;
        }
        while self
            .delays
            .front()
            .is_some_and(|&(at, _)| shown.saturating_duration_since(at) > LATELY)
        {
            self.delays.pop_front();
        }
        let delay = shown
            .saturating_duration_since(newest_at)
            .saturating_sub(apart / 2);
        self.delays.push_back((shown, delay));
        let delay = self.delays.iter().map(|&(_, delay)| delay).max()?;
        let sample = shown.checked_sub(delay)?;
        if sample >= newest_at {
            let ahead = (sample - newest_at).min(apart / 2).min(FORESEEN);
            return Some(newest + (newest - before).upscale(ahead.div_duration_f64(apart)));
        }
        let pairs = self.places.iter().zip(self.places.iter().skip(1));
        for (&(from_at, from), &(to_at, to)) in pairs.rev() {
            if from_at <= sample {
                let span = to_at.saturating_duration_since(from_at);
                if span.is_zero() {
                    return Some(to);
                }
                let share = (sample - from_at).div_duration_f64(span);
                return Some(from + (to - from).upscale(share));
            }
        }
        self.places.front().map(|&(_, oldest)| oldest)
    }

    /// When a frame is to settle the pointer where it is, after one drew it
    /// elsewhere: once its reports would have stopped.
    pub fn settles_at(&self) -> Option<Instant> {
        let count = self.places.len();
        let (newest_at, _) = *self.places.back()?;
        let (before_at, _) = *self.places.get(count.checked_sub(2)?)?;
        Some(newest_at + newest_at.saturating_duration_since(before_at) * 2 + NEAREST)
    }
}

pub(crate) struct Resampled {
    window: WindowId,
    location: Point<i32, Logical>,
    pointer: Point<f64, Logical>,
}

impl State {
    pub(crate) fn resample_drag(&mut self, now: Instant) -> Option<Resampled> {
        let Some(PointerGrab::Move(grab)) = self.seat.pointer.grab() else {
            return None;
        };
        let (id, origin, start, unfill) = (grab.window, grab.origin, grab.start, grab.unfill);
        let real = self.shell.pointer;
        let shown = self
            .shell
            .window(id)
            .and_then(|window| self.home_of(window))
            .or_else(|| self.shell.outputs.first().cloned())
            .and_then(|output| self.backend.next_refresh(&output, now))
            .map_or(now, |(at, _, _)| at);
        let at = (!unfill)
            .then(|| self.pacing.trail.at(now, shown, real))
            .flatten()
            .filter(|&at| at != real);
        // A window on its way somewhere, or held where the drag does not
        // take it, is drawn where it is.
        let moved = at.and_then(|at| {
            let window = self.shell.window_mut(id).filter(|window| {
                window.motion.is_none()
                    && window.reshape_from.is_none()
                    && window.lamp.is_none()
                    && window.location == origin + (real - start).to_i32_round()
            })?;
            let location = window.location;
            window.location = origin + (at - start).to_i32_round();
            Some((at, location))
        });
        let drawn = moved.map_or(real, |(at, _)| at);
        self.backend
            .log_event("drag", format_args!("x={:.1} y={:.1}", drawn.x, drawn.y));
        let (at, location) = moved?;
        self.shell.pointer = at;
        if let Some(settles) = self.pacing.trail.settles_at() {
            self.frame_at(settles);
        }
        Some(Resampled {
            window: id,
            location,
            pointer: real,
        })
    }

    pub(crate) fn put_back_drag(&mut self, resampled: Option<Resampled>) {
        let Some(resampled) = resampled else {
            return;
        };
        if let Some(window) = self.shell.window_mut(resampled.window) {
            window.location = resampled.location;
        }
        self.shell.pointer = resampled.pointer;
    }
}

#[cfg(test)]
mod tests;
