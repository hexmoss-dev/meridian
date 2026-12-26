//! What plays shows bars rising and falling as sound does: each the sum of
//! a few sines, going on for as long as it plays.

use std::time::Instant;

/// How fast a wave takes over from where the value was, per second.
const TAKE_OVER: f64 = 10.0;

/// One sine of a wave: its frequency in radians a second, how far it goes
/// either way, and where it starts, in radians.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sine {
    pub frequency: f64,
    pub amplitude: f64,
    pub phase: f64,
}

/// A value going about where it rests as the sum of its sines.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wave {
    to: f64,
    swing: f64,
    sines: [Sine; 3],
    gap: f64,
    start: Instant,
    speed: f64,
}

impl Wave {
    /// Going about `to` from `now`, out to `to + swing` times the sum of
    /// `sines`, at `speed` times their pace: at rest on `to` at an infinite
    /// one. It takes over from `value` within its first few tenths of a
    /// second.
    pub fn new(
        value: f64,
        to: f64,
        swing: f64,
        sines: [Sine; 3],
        now: Instant,
        speed: f64,
    ) -> Self {
        let valid_sines = sines.iter().all(|sine| {
            sine.frequency.is_finite() && sine.amplitude.is_finite() && sine.phase.is_finite()
        });
        if !value.is_finite()
            || !to.is_finite()
            || !swing.is_finite()
            || !valid_sines
            || !speed.is_finite()
        {
            return Self {
                to: if to.is_finite() { to } else { 0.0 },
                swing: 0.0,
                sines,
                gap: 0.0,
                start: now,
                speed: f64::INFINITY,
            };
        }
        let mut wave = Self {
            to,
            swing,
            sines,
            gap: 0.0,
            start: now,
            speed: speed.max(0.01),
        };
        wave.gap = value - wave.moving(now).0;
        wave
    }

    pub fn value(&self, now: Instant) -> f64 {
        self.moving(now).0
    }

    /// In what it is measured in a second.
    pub fn velocity(&self, now: Instant) -> f64 {
        self.moving(now).1
    }

    /// When it comes to rest: at once at an infinite pace, else never.
    pub fn ends(&self) -> Option<Instant> {
        (!self.speed.is_finite()).then_some(self.start)
    }

    fn moving(&self, now: Instant) -> (f64, f64) {
        if !self.speed.is_finite() {
            return (self.to, 0.0);
        }
        let time = now.saturating_duration_since(self.start).as_secs_f64() * self.speed;
        let (sum, slope) = self.sines.iter().fold((0.0, 0.0), |(sum, slope), sine| {
            let angle = sine.frequency * time + sine.phase;
            (
                sum + sine.amplitude * angle.sin(),
                slope + sine.amplitude * sine.frequency * angle.cos(),
            )
        });
        let left = (-TAKE_OVER * time).exp();
        (
            self.to + self.swing * sum + self.gap * left,
            (self.swing * slope - TAKE_OVER * self.gap * left) * self.speed,
        )
    }
}

#[cfg(test)]
mod tests;
