//! Automatic brightness: while the display settings have it on and the
//! display is lit, the light sensor iio-sensor-proxy tells of on the system
//! bus sets the built-in display's brightness through meridian-daemon. The
//! light is put on a curve even to the eye, freed of short pulses, smoothed,
//! and only followed once it moves the lightness far enough, which the
//! backlight then eases to. A brightness set by hand, as the daemon tells of
//! it, shifts the curve by a saved offset while keeping automatic
//! brightness active.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use calloop::{
    RegistrationToken,
    timer::{TimeoutAction, Timer},
};
use tracing::{debug, warn};

use super::Asked;
use crate::state::State;

/// How long the light stays brighter before it is followed, so that a flash
/// or a reflection is not.
const BRIGHTER_AFTER: Duration = Duration::from_millis(1500);
/// How long the light stays darker before it is followed, so that a hand or
/// a shadow over the sensor is not. Longer than for brighter light: a display
/// too dim to read is worse than one too bright for a moment.
const DARKER_AFTER: Duration = Duration::from_secs(3);
/// The time constant the light taken is smoothed with, so that the backlight
/// slows as it nears the level.
const SMOOTHING: Duration = Duration::from_millis(600);
/// How far the lightness the light calls for moves before it is followed,
/// so that light about a step of the curve does not pump the backlight.
const HYSTERESIS: f64 = 0.05;
const SETTLED: f64 = 0.002;
/// How fast the lightness eases toward where it is going, a second.
const EASE_RATE: f64 = 0.5;
const EASE_STEP: Duration = Duration::from_millis(50);
const WATCH_STEP: Duration = Duration::from_millis(250);
/// How long the offset set by hand stays the same before it is kept, so
/// that a slider dragged writes the settings once.
const KEEP_AFTER: Duration = Duration::from_secs(1);
/// How long a first reading of no light waits for a real one, as the sensors
/// can tell 0 just after the claim and the light a moment later.
const FIRST_DARK_WAIT: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum LightEvent {
    Light(Option<f64>),
    SetByHand { times: u32, level: f64 },
    TimesSetByHand(u32),
}

pub(super) fn light(has: Option<bool>, level: Option<f64>) -> Option<f64> {
    has.filter(|has| *has).and(level)
}

fn lightness(level: f64) -> f64 {
    let level = level.clamp(0.0, 1.0);
    if level > 0.008_856 {
        1.16 * level.cbrt() - 0.16
    } else {
        9.033 * level
    }
}

fn level(lightness: f64) -> f64 {
    let lightness = lightness.clamp(0.0, 1.0);
    if lightness > 0.08 {
        ((lightness + 0.16) / 1.16).powi(3)
    } else {
        lightness / 9.033
    }
}

fn called_for(light: f64) -> f64 {
    (0.2 + 0.2 * light).clamp(0.0, 1.0)
}

#[derive(Debug, Default)]
struct Easing {
    light: Option<(f64, Instant)>,
    read: f64,
    /// Each reading since the longer of the two waits before now began and
    /// when it came. The sensor tells only changes, so each holds until the
    /// next.
    readings: VecDeque<(Instant, f64)>,
    first_dark: Option<Instant>,
    aim: Option<f64>,
    shown: Option<f64>,
    stepped: Option<Instant>,
    following: bool,
    hand: Option<f64>,
    offset: f64,
    moved_offset: Option<f64>,
    lowest: f64,
}

impl Easing {
    fn smooth(&mut self, now: Instant) {
        if let Some((light, since)) = &mut self.light {
            let elapsed = now.saturating_duration_since(*since).as_secs_f64();
            *light += (self.read - *light) * (1.0 - (-elapsed / SMOOTHING.as_secs_f64()).exp());
            *since = now;
        }
    }

    fn filtered(&mut self, now: Instant) -> f64 {
        let ago = |at: Instant| now.saturating_duration_since(at);
        let kept = BRIGHTER_AFTER.max(DARKER_AFTER);
        while self.readings.get(1).is_some_and(|&(at, _)| ago(at) >= kept) {
            self.readings.pop_front();
        }
        let readings = &self.readings;
        let held_within = |within: Duration| {
            readings
                .iter()
                .enumerate()
                .filter(move |&(at, _)| {
                    readings
                        .get(at + 1)
                        .is_none_or(|&(next, _)| ago(next) < within)
                })
                .map(|(_, &(_, read))| read)
        };
        if let Some(brighter) = held_within(BRIGHTER_AFTER).reduce(f64::min)
            && brighter > self.read
        {
            return brighter;
        }
        if let Some(darker) = held_within(DARKER_AFTER).reduce(f64::max)
            && darker < self.read
        {
            return darker;
        }
        self.read
    }

    /// Starts from the first light read since the sensor was claimed, which
    /// a level set by hand since the sensor was last read sets the offset by.
    fn first_light(&mut self, read: f64, now: Instant) {
        self.readings.clear();
        self.readings.push_back((now, read));
        self.read = read;
        self.light = Some((read, now));
        self.aim = None;
        self.stepped = None;
        self.following = false;
        if let Some(level) = self.hand.take() {
            self.set_by_hand(level, now);
        }
    }

    /// Takes the light read in lux; the first since the sensor was claimed
    /// is shown at once, though one of no light only after
    /// [`FIRST_DARK_WAIT`] with nothing else read.
    fn read(&mut self, lux: f64, now: Instant) {
        if self.light.is_none() && lux <= 0.0 {
            self.first_dark.get_or_insert(now);
            return;
        }
        self.first_dark = None;
        let read = (1.0 + lux.max(0.0)).log10();
        if self.light.is_none() {
            self.first_light(read, now);
            return;
        }
        self.smooth(now);
        self.readings.push_back((now, read));
        self.read = self.filtered(now);
    }

    fn lost(&mut self) {
        self.light = None;
        self.readings.clear();
        self.first_dark = None;
        self.aim = None;
        self.stepped = None;
        self.following = false;
    }

    fn target(&self) -> Option<f64> {
        self.light
            .map(|(light, _)| (called_for(light) + self.offset).clamp(0.0, 1.0))
    }

    fn step(&mut self, now: Instant) -> Option<f64> {
        if self
            .first_dark
            .is_some_and(|since| now.saturating_duration_since(since) >= FIRST_DARK_WAIT)
        {
            self.first_dark = None;
            self.first_light(0.0, now);
        }
        self.smooth(now);
        self.read = self.filtered(now);
        let target = self.target()?;
        let first = self.aim.is_none();
        if self.following || self.aim.is_none_or(|aim| (target - aim).abs() > HYSTERESIS) {
            self.aim = Some(target);
            self.following = self.light.is_some_and(|(light, _)| {
                (called_for(self.read) - called_for(light)).abs() > SETTLED
            });
        }
        let aim = self.aim?;
        let shown = match (first, self.shown, self.stepped) {
            (false, Some(shown), Some(stepped)) => {
                let most = EASE_RATE * now.saturating_duration_since(stepped).as_secs_f64();
                shown + (aim - shown).clamp(-most, most)
            }
            _ => aim,
        };
        self.stepped = Some(now);
        if self.shown == Some(shown) {
            return None;
        }
        self.shown = Some(shown);
        Some(level(shown).clamp(self.lowest.clamp(0.0, 1.0), 1.0))
    }

    /// How soon to step again: soon while the lightness is on its way, the
    /// light still settling where it will move it, or a first reading of no
    /// light still waiting; less soon while a reading far from the light
    /// taken can still become it; none otherwise.
    fn next_step(&self) -> Option<Duration> {
        if self.first_dark.is_some() {
            return Some(EASE_STEP);
        }
        let aim = self.aim?;
        let settles_at = (called_for(self.read) + self.offset).clamp(0.0, 1.0);
        if self.shown != Some(aim) || self.following || (settles_at - aim).abs() > HYSTERESIS {
            return Some(EASE_STEP);
        }
        let taken = called_for(self.read);
        self.readings
            .iter()
            .any(|&(_, read)| (called_for(read) - taken).abs() > HYSTERESIS)
            .then_some(WATCH_STEP)
    }

    #[cfg(test)]
    fn easing(&self) -> bool {
        self.next_step().is_some()
    }

    fn set_by_hand(&mut self, level: f64, now: Instant) {
        if self.light.is_none() {
            self.hand = Some(level);
            return;
        }
        self.read = self.filtered(now);
        self.light = Some((self.read, now));
        self.following = false;
        let shown = lightness(level);
        self.shown = Some(shown);
        self.aim = Some(shown);
        self.offset = (shown - called_for(self.read)).clamp(-1.0, 1.0);
        self.moved_offset = Some(self.offset);
    }
}

/// Automatic brightness, as the compositor runs it.
#[derive(Default)]
pub(super) struct Light {
    pub(super) claimed: bool,
    easing: Easing,
    ease: Option<RegistrationToken>,
    keep: Option<RegistrationToken>,
    unechoed: Option<f64>,
    times_set_by_hand: u32,
}

impl State {
    fn lit_by_light(&self) -> bool {
        let outputs = &self.shell.outputs;
        self.built_in_output()
            .or_else(|| (outputs.len() == 1).then(|| outputs[0].clone()))
            .is_some_and(|output| self.lit(&output))
    }

    /// Claims the light sensor while automatic brightness is on, its
    /// display lit and the session in front, and lets go of it otherwise:
    /// it costs nothing while the screen is off, locked or not, and a
    /// session out of sight neither may claim it nor sets the brightness of
    /// the one shown.
    pub(crate) fn reconsider_light(&mut self) {
        let settings = self.shell.desktop.auto_brightness;
        let wanted = settings.enabled && self.lit_by_light() && self.in_front();
        let light = &mut self.touch.sensors.light;
        if light.unechoed == Some(settings.offset) {
            light.unechoed = None;
        }
        if light.unechoed.is_none() {
            light.easing.offset = settings.offset;
        }
        light.easing.lowest = settings.lowest;
        let Some(asked) = &self.touch.sensors.asked else {
            return;
        };
        if std::mem::replace(&mut light.claimed, wanted) != wanted {
            let _ = asked.try_send(Asked::LightWanted(wanted));
            if !wanted {
                light.easing.lost();
                if let Some(ease) = light.ease.take() {
                    self.loop_handle.remove(ease);
                }
            }
        }
        if wanted {
            self.ease_light();
        }
    }

    pub(super) fn light_told(&mut self, told: LightEvent) {
        debug!("{told:?}");
        let now = Instant::now();
        match told {
            LightEvent::Light(Some(lux)) if self.touch.sensors.light.claimed => {
                self.touch.sensors.light.easing.read(lux, now);
            }
            LightEvent::Light(_) => self.touch.sensors.light.easing.lost(),
            LightEvent::SetByHand { times, level } => {
                // Another session's backlight is no word on this one's.
                if times
                    != std::mem::replace(&mut self.touch.sensors.light.times_set_by_hand, times)
                    && self.in_front()
                {
                    self.touch.sensors.light.easing.set_by_hand(level, now);
                    self.keep_moved_offset();
                }
                return;
            }
            LightEvent::TimesSetByHand(times) => {
                self.touch.sensors.light.times_set_by_hand = times;
                return;
            }
        }
        self.ease_light();
    }

    fn ease_light(&mut self) {
        self.step_light();
        let Some(wait) = self.touch.sensors.light.easing.next_step() else {
            return;
        };
        if self.touch.sensors.light.ease.is_some() {
            return;
        }
        let token = self.loop_handle.insert_source(
            Timer::from_duration(wait),
            |_, (), state: &mut State| {
                state.step_light();
                if let Some(wait) = state.touch.sensors.light.easing.next_step() {
                    TimeoutAction::ToDuration(wait)
                } else {
                    state.touch.sensors.light.ease = None;
                    TimeoutAction::Drop
                }
            },
        );
        match token {
            Ok(token) => self.touch.sensors.light.ease = Some(token),
            Err(error) => warn!("the brightness cannot ease: {error}"),
        }
    }

    fn step_light(&mut self) {
        if let Some(level) = self.touch.sensors.light.easing.step(Instant::now()) {
            self.set_brightness(level);
        }
        self.keep_moved_offset();
    }

    fn set_brightness(&self, level: f64) {
        let times_set_by_hand = self.touch.sensors.light.times_set_by_hand;
        if let Some(asked) = &self.touch.sensors.asked {
            let _ = asked.try_send(Asked::Brightness(level, times_set_by_hand));
        }
    }

    fn keep_moved_offset(&mut self) {
        let Some(offset) = self.touch.sensors.light.easing.moved_offset.take() else {
            return;
        };
        self.touch.sensors.light.unechoed = Some(offset);
        if let Some(keep) = self.touch.sensors.light.keep.take() {
            self.loop_handle.remove(keep);
        }
        let token = self.loop_handle.insert_source(
            Timer::from_duration(KEEP_AFTER),
            |_, (), state: &mut State| {
                state.touch.sensors.light.keep = None;
                let offset = state.touch.sensors.light.easing.offset;
                if let Some(settings) = &state.runtime.settings {
                    settings.keep_brightness_offset(offset);
                }
                // Back where the settings have it, they will not say so.
                if (state.shell.desktop.auto_brightness.offset - offset).abs() < f64::EPSILON {
                    state.touch.sensors.light.unechoed = None;
                }
                TimeoutAction::Drop
            },
        );
        match token {
            Ok(token) => self.touch.sensors.light.keep = Some(token),
            Err(error) => warn!("the brightness offset cannot be kept: {error}"),
        }
    }
}

#[cfg(test)]
mod tests;
