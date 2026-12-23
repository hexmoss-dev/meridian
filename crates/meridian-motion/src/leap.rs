//! An icon leaps while its app starts, as a thrown thing goes: up and back
//! down along a parabola, over and over, until it lands after as many
//! leaps as it is told.

use std::time::{Duration, Instant};

/// A value leaping out from where it rests and back.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Leap {
    from: f64,
    to: f64,
    height: f64,
    start: Instant,
    length: Duration,
    leaps: Option<u32>,
}

impl Leap {
    /// Leaping from `value` to rest on `to`, `height` out at the top of
    /// each leap, `seconds` a leap at the usual pace, from `now` at `speed`
    /// times that pace: at rest at once at an infinite one. It lands after
    /// `leaps` leaps, or goes on.
    pub fn new(
        value: f64,
        to: f64,
        height: f64,
        seconds: f64,
        leaps: Option<u32>,
        now: Instant,
        speed: f64,
    ) -> Self {
        Self {
            from: value,
            to,
            height,
            start: now,
            length: Duration::try_from_secs_f64(seconds.max(0.0) / speed.max(0.01))
                .unwrap_or(Duration::ZERO),
            leaps,
        }
    }

    /// Lands after `leaps` leaps from its start, or goes on: never before
    /// the leap it is in comes down.
    pub fn land_after(&mut self, leaps: Option<u32>, now: Instant) {
        let begun = self.leaps_begun(now);
        self.leaps = leaps.map(|leaps| leaps.max(begun));
    }

    pub fn value(&self, now: Instant) -> f64 {
        self.moving(now).0
    }

    /// In what it is measured in a second.
    pub fn velocity(&self, now: Instant) -> f64 {
        self.moving(now).1
    }

    /// When it comes to rest; none while it goes on.
    pub fn ends(&self) -> Option<Instant> {
        if self.length.is_zero() {
            return Some(self.start);
        }
        let leaps = self.leaps?;
        self.start.checked_add(self.length.saturating_mul(leaps))
    }

    pub fn done(&self, now: Instant) -> bool {
        self.ends().is_some_and(|ends| now >= ends)
    }

    fn leaps_begun(&self, now: Instant) -> u32 {
        let length = self.length.as_secs_f64();
        if length <= 0.0 {
            return 0;
        }
        let along = now.saturating_duration_since(self.start).as_secs_f64() / length;
        let begun = along.floor() as u32;
        begun.saturating_add(1)
    }

    fn moving(&self, now: Instant) -> (f64, f64) {
        if self.done(now) || self.length.is_zero() {
            return (self.to, 0.0);
        }
        let length = self.length.as_secs_f64();
        let along = now.saturating_duration_since(self.start).as_secs_f64() / length;
        let leap = along.fract();
        // The first leap also goes from where it was to where it rests.
        let (base, slope) = if along < 1.0 {
            (
                self.from + (self.to - self.from) * leap,
                self.to - self.from,
            )
        } else {
            (self.to, 0.0)
        };
        (
            base + self.height * 4.0 * leap * (1.0 - leap),
            (slope + self.height * 4.0 * (1.0 - 2.0 * leap)) / length,
        )
    }
}

#[cfg(test)]
mod tests;
