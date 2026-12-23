//! The media clock a player follows when no audio sink keeps time: wall
//! time scaled by the playback rate.

use std::{
    ops::RangeInclusive,
    time::{Duration, Instant},
};

/// Playback rates players offer; audio is resampled to match.
pub const PLAYBACK_RATES: RangeInclusive<f32> = 0.5..=2.0;

/// `rate` limited to [`PLAYBACK_RATES`], with NaN read as normal speed.
pub fn clamp_rate(rate: f32) -> f32 {
    if rate.is_nan() {
        1.0
    } else {
        rate.clamp(*PLAYBACK_RATES.start(), *PLAYBACK_RATES.end())
    }
}

/// A media position that advances with the wall clock while playing,
/// `rate` times as fast.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlaybackClock {
    origin: Duration,
    started: Option<Instant>,
    rate: f32,
}

impl PlaybackClock {
    /// A paused clock at `position`, at normal speed.
    pub fn new(position: Duration) -> Self {
        Self {
            origin: position,
            started: None,
            rate: 1.0,
        }
    }

    /// The media position at `now`.
    pub fn position(&self, now: Instant) -> Duration {
        self.started.map_or(self.origin, |started| {
            let elapsed = now.saturating_duration_since(started);
            self.origin
                .saturating_add(elapsed.mul_f64(f64::from(self.rate)))
        })
    }

    pub fn is_playing(&self) -> bool {
        self.started.is_some()
    }

    pub fn rate(&self) -> f32 {
        self.rate
    }

    /// Starts advancing from the current position at `now`.
    pub fn play(&mut self, now: Instant) {
        if self.started.is_none() {
            self.started = Some(now);
        }
    }

    /// Holds the position reached at `now`.
    pub fn pause(&mut self, now: Instant) {
        self.origin = self.position(now);
        self.started = None;
    }

    /// Jumps to `position` at `now`, playing on if it was playing.
    pub fn seek(&mut self, position: Duration, now: Instant) {
        self.origin = position;
        if self.started.is_some() {
            self.started = Some(now);
        }
    }

    /// Changes the rate from `now` on, clamped to [`PLAYBACK_RATES`]; the
    /// position reached so far is kept.
    pub fn set_rate(&mut self, rate: f32, now: Instant) {
        self.origin = self.position(now);
        if self.started.is_some() {
            self.started = Some(now);
        }
        self.rate = clamp_rate(rate);
    }
}

#[cfg(test)]
mod tests;
