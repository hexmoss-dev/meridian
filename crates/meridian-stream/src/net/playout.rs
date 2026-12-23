//! Sound between the network and the speakers: as little kept as gets through
//! what the network does, and the two machines' clocks evened out a sample at a
//! time.

use std::collections::VecDeque;

pub const RATE: usize = 48_000;
pub const CHANNELS: usize = 2;
const MS: usize = RATE / 1000;
/// What is kept at the start, the frames of samples.
const START: usize = 15 * MS;
const LEAST: usize = 10 * MS;
const MOST: usize = 100 * MS;
const STEP: usize = 5 * MS;
const NEAR: usize = 5 * MS;
/// A frame dropped or said twice this often can not be heard.
const EVENING_EVERY: usize = 100;
const TOO_FAR: usize = 150 * MS;
const STARVED_FOR_LESS_THAN: usize = 100 * MS;
const STEADY_FOR: usize = 30 * RATE;
const REST_AFTER: usize = RATE;

#[derive(Debug)]
pub struct Playout {
    samples: VecDeque<f32>,
    wanted: usize,
    playing: bool,
    /// Frames played out since the last evening, and since it last ran out.
    since_evened: usize,
    since_short: usize,
    starved: Option<usize>,
    quiet: usize,
}

impl Default for Playout {
    fn default() -> Self {
        Self {
            samples: VecDeque::new(),
            wanted: START,
            playing: false,
            since_evened: 0,
            since_short: 0,
            starved: None,
            quiet: 0,
        }
    }
}

impl Playout {
    fn frames(&self) -> usize {
        self.samples.len() / CHANNELS
    }

    /// Whether nothing has come to play for long enough that the speakers need
    /// not be fed silence any more.
    pub const fn rests(&self) -> bool {
        self.quiet >= REST_AFTER
    }

    /// Takes in samples as they arrive.
    pub fn push(&mut self, samples: &[f32]) {
        if !samples.is_empty() {
            self.quiet = 0;
        }
        if let Some(starved) = self.starved.take()
            && starved < STARVED_FOR_LESS_THAN
        {
            self.wanted = (self.wanted + STEP).min(MOST);
            self.since_short = 0;
            tracing::debug!(
                starved,
                wanted = self.wanted,
                "the speakers ran out of sound"
            );
        }
        self.samples.extend(samples);
        if self.frames() > self.wanted + TOO_FAR {
            let extra = (self.frames() - self.wanted) * CHANNELS;
            self.samples.drain(..extra);
        }
    }

    /// Fills `out` with what is next.
    pub fn pull(&mut self, out: &mut [f32]) {
        if !self.playing && self.frames() >= self.wanted {
            self.playing = true;
            self.starved = None;
        }
        for frame in out.as_chunks_mut::<CHANNELS>().0 {
            if self.samples.is_empty() {
                self.quiet = self.quiet.saturating_add(1);
            }
            if !self.playing {
                frame.fill(0.0);
                if let Some(starved) = &mut self.starved {
                    *starved += 1;
                }
                continue;
            }
            if self.frames() == 0 {
                self.playing = false;
                self.starved = Some(1);
                frame.fill(0.0);
                continue;
            }
            self.even_out();
            for sample in frame.iter_mut() {
                *sample = self.samples.pop_front().unwrap_or(0.0);
            }
            self.since_short += 1;
            if self.since_short >= STEADY_FOR {
                self.since_short = 0;
                self.wanted = self.wanted.saturating_sub(STEP).max(LEAST);
            }
        }
    }

    fn even_out(&mut self) {
        self.since_evened += 1;
        if self.since_evened < EVENING_EVERY {
            return;
        }
        self.since_evened = 0;
        let frames = self.frames();
        if frames > self.wanted + NEAR && frames > 1 {
            self.samples.drain(..CHANNELS);
        } else if frames + NEAR < self.wanted {
            for at in (0..CHANNELS).rev() {
                let sample = self.samples.get(at).copied().unwrap_or(0.0);
                self.samples.push_front(sample);
            }
        }
    }
}

#[cfg(test)]
mod tests;
