//! How things in Meridian move: on springs, which carry the speed a thing
//! has into where it is sent next, so that turning it back half way, or
//! letting go of it with the fingers, leaves no jolt. The compositor and the
//! shell take their springs from here, to move alike.

mod leap;
mod shake;
mod sweep;
mod wave;

pub use leap::Leap;
pub use shake::{SHAKE, SWING, SWINGS, Shake};
pub use sweep::Sweep;
pub use wave::{Sine, Wave};

use std::{
    f64::consts::TAU,
    time::{Duration, Instant},
};

const NEAR: f64 = 0.001;

/// A type a drag offers beside what it carries when what nothing takes is
/// thrown away, as an app dragged off a dock is: its icon then fades where
/// it is let go, and does not go back where it was taken from.
pub const THROWN_AWAY: &str = "application/x-meridian-thrown-away";

/// How long what a drag carries rests over a place before the place opens
/// to take it, as a folder springs open: an app's icon, a workspace, the
/// next page.
pub const SPRING_LOADING: Duration = Duration::from_millis(600);

/// A spring pulling a value to where it goes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spring {
    /// How long it seems to take, in seconds: one swing of it undamped. It
    /// settles in about one and a half of this, and from rest never goes
    /// past its end.
    pub response: f64,
}

impl Spring {
    /// What answers the pointer: hovering, pressing, a small thing changing.
    pub const QUICK: Self = Self::new(0.2);
    /// Menus, popups and what leaves.
    pub const SWIFT: Self = Self::new(0.3);
    /// Windows, cards and the desktop itself.
    pub const SMOOTH: Self = Self::new(0.4);
    /// What takes the whole screen.
    pub const SLOW: Self = Self::new(0.6);

    pub const fn new(response: f64) -> Self {
        Self { response }
    }

    /// How long it takes from rest to be 99% of the way there, in
    /// milliseconds.
    pub const fn settled_millis(self) -> u64 {
        (self.response * 1060.0 + 0.5) as u64
    }

    /// As it is at `speed` times the usual pace; there at once at an
    /// infinite one.
    #[must_use]
    pub fn at_speed(self, speed: f64) -> Self {
        Self {
            response: self.response / speed.max(0.01),
        }
    }

    /// How far from its end a value is, and how fast it goes, `after`
    /// seconds of starting `away` from it at `velocity` a second.
    pub fn after(self, away: f64, velocity: f64, after: f64) -> (f64, f64) {
        if !self.response.is_finite()
            || self.response <= 0.0
            || !away.is_finite()
            || !velocity.is_finite()
            || !after.is_finite()
        {
            return (0.0, 0.0);
        }
        let pull = TAU / self.response;
        let decay = (-pull * after).exp();
        let drift = velocity + pull * away;
        let pos = (away + drift * after) * decay;
        let vel = (velocity - pull * drift * after) * decay;
        if pos.is_finite() && vel.is_finite() {
            (pos, vel)
        } else {
            (0.0, 0.0)
        }
    }

    fn within(self, away: f64, velocity: f64, after: f64) -> f64 {
        let pull = TAU / self.response;
        (away.abs() + (velocity + pull * away).abs() * after) * (-pull * after).exp()
    }

    fn reach(self, away: f64, velocity: f64) -> f64 {
        away.abs() + velocity.abs() * self.response / TAU
    }

    fn settling(self, away: f64, velocity: f64) -> Duration {
        let reach = self.reach(away, velocity);
        let step = self.response / 16.0;
        let limit = self.response * 20.0;
        if !self.response.is_finite()
            || self.response <= 0.0
            || !step.is_finite()
            || step <= 0.0
            || !limit.is_finite()
            || !reach.is_finite()
            || reach == 0.0
        {
            return Duration::ZERO;
        }
        let mut after = step;
        while self.within(away, velocity, after) > NEAR * reach && after < limit {
            let next = after + step;
            if next <= after {
                break;
            }
            after = next;
        }
        Duration::try_from_secs_f64(after).unwrap_or(Duration::ZERO)
    }
}

/// A value on its way to where it was last sent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Animated {
    spring: Spring,
    to: f64,
    away: f64,
    velocity: f64,
    start: Instant,
    length: Duration,
}

impl Default for Animated {
    fn default() -> Self {
        Self::at(0.0)
    }
}

impl Animated {
    /// Resting at `value`.
    pub fn at(value: f64) -> Self {
        Self {
            spring: Spring::SMOOTH,
            to: value,
            away: 0.0,
            velocity: 0.0,
            start: Instant::now(),
            length: Duration::ZERO,
        }
    }

    /// Sent to `to` on `spring` from wherever it is at `now`, keeping the
    /// speed it has.
    #[must_use]
    pub fn toward(self, to: f64, spring: Spring, now: Instant) -> Self {
        Self::let_go(self.value(now), self.velocity(now), to, spring, now)
    }

    /// Let go at `value` going `velocity` a second, and pulled to `to`.
    pub fn let_go(value: f64, velocity: f64, to: f64, spring: Spring, now: Instant) -> Self {
        let away = value - to;
        let settled = spring.settling(away, velocity);
        let length = if now.checked_add(settled).is_some() {
            settled
        } else {
            Duration::ZERO
        };
        Self {
            spring,
            to,
            away,
            velocity,
            start: now,
            length,
        }
    }

    /// Let go as [`Self::let_go`], and slowed at once to the most that
    /// brings it to `to` without going past: what goes past and comes back
    /// looks late.
    pub fn landing(value: f64, velocity: f64, to: f64, spring: Spring, now: Instant) -> Self {
        if !spring.response.is_finite() || spring.response <= 0.0 {
            return Self::let_go(value, 0.0, to, spring, now);
        }
        let away = value - to;
        let most = || TAU / spring.response * away.abs();
        let velocity = if away < 0.0 {
            velocity.min(most())
        } else if away > 0.0 {
            velocity.max(-most())
        } else {
            0.0
        };
        Self::let_go(value, velocity, to, spring, now)
    }

    pub fn target(&self) -> f64 {
        self.to
    }

    /// As it is, moved by `by` along with where it goes.
    #[must_use]
    pub fn shifted(self, by: f64) -> Self {
        Self {
            to: self.to + by,
            ..self
        }
    }

    pub fn value(&self, now: Instant) -> f64 {
        self.to + self.moving(now).0
    }

    /// In what it is measured in a second.
    pub fn velocity(&self, now: Instant) -> f64 {
        self.moving(now).1
    }

    /// When it starts moving.
    pub fn start(&self) -> Instant {
        self.start
    }

    /// When it comes to rest.
    pub fn ends(&self) -> Instant {
        self.start.checked_add(self.length).unwrap_or(self.start)
    }

    /// Whether it has come to rest where it goes.
    pub fn done(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.start) >= self.length
    }

    /// Whether from `now` on it stays within `share` of how far it had to
    /// go: sooner than it is done, for what need not be as near.
    pub fn near(&self, now: Instant, share: f64) -> bool {
        if self.done(now) {
            return true;
        }
        let after = now.saturating_duration_since(self.start).as_secs_f64();
        after >= self.spring.response / TAU
            && self.spring.within(self.away, self.velocity, after)
                <= share * self.spring.reach(self.away, self.velocity)
    }

    fn moving(&self, now: Instant) -> (f64, f64) {
        if self.done(now) {
            return (0.0, 0.0);
        }
        self.spring.after(
            self.away,
            self.velocity,
            now.saturating_duration_since(self.start).as_secs_f64(),
        )
    }
}

#[cfg(test)]
mod tests;
