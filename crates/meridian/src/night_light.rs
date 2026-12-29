//! Night light: the displays shown warmer, all the time or from one hour of
//! the day to another, fading in and out over half an hour, through each
//! display's gamma ramp so that it costs no drawing. A change moves to the
//! new warmth on a spring instead of snapping immediately, like the wallpaper.

use std::{
    os::fd::{AsFd, OwnedFd},
    time::{Duration, Instant},
};

use calloop::{
    Interest, Mode, PostAction, RegistrationToken,
    generic::Generic,
    timer::{TimeoutAction, Timer},
};
use jiff::{SignedDuration, Span, Timestamp, ZonedDateTime, tz::AmbiguousOffset};
use rustix::time::{Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags, Timespec};

use crate::{
    animation::{Animated, Spring},
    settings::NightLight,
    state::State,
};

/// The warmth displays show as they are, in kelvin.
pub const NEUTRAL: u32 = 6500;
const FADE_HOURS: f64 = 0.5;
const FADE_MINUTES: u32 = 30;
const DAY_MINUTES: u32 = 24 * 60;
const STEP: Duration = Duration::from_millis(33);

/// How far into the night `hour`, 0 to 24 with fractions, is as the
/// settings have it: 0 by day, 1 by night.
pub fn nightness(settings: &NightLight, hour: f64) -> f64 {
    if !settings.enabled {
        return 0.0;
    }
    let (from, to) = (settings.from % 24, settings.to % 24);
    if !settings.scheduled || from == to {
        return 1.0;
    }
    let (from, to) = (f64::from(from), f64::from(to));
    let night = (to - from).rem_euclid(24.0);
    let into = (hour - from).rem_euclid(24.0);
    if into < night {
        (into / FADE_HOURS).min(1.0)
    } else {
        (1.0 - (into - night) / FADE_HOURS).max(0.0)
    }
}

/// The warmth to show `nightness` into the night.
pub fn warmth(settings: &NightLight, nightness: f64) -> f64 {
    let neutral = f64::from(NEUTRAL);
    neutral - (neutral - f64::from(settings.temperature)) * nightness
}

/// How much of red, green and blue a display shows at a warmth, of what it
/// shows at [`NEUTRAL`], after the usual fit of the color of a black body.
pub fn gains(kelvin: f64) -> [f64; 3] {
    let color = |kelvin: f64| {
        let t = (kelvin / 100.0).clamp(10.0, 400.0);
        let red = if t <= 66.0 {
            255.0
        } else {
            329.698_727_446 * (t - 60.0).powf(-0.133_204_759_2)
        };
        let green = if t <= 66.0 {
            99.470_802_586_1 * t.ln() - 161.119_568_166_1
        } else {
            288.122_169_528_3 * (t - 60.0).powf(-0.075_514_849_2)
        };
        let blue = if t >= 66.0 {
            255.0
        } else if t <= 19.0 {
            0.0
        } else {
            138.517_731_223_1 * (t - 10.0).ln() - 305.044_792_730_7
        };
        [red, green, blue].map(|channel| channel.clamp(0.0, 255.0))
    };
    let (shown, neutral) = (color(kelvin), color(f64::from(NEUTRAL)));
    [0, 1, 2].map(|channel| (shown[channel] / neutral[channel]).min(1.0))
}

/// A gamma ramp of `size` entries for each of red, green and blue.
pub fn ramps(kelvin: f64, size: usize) -> [Vec<u16>; 3] {
    let last = size.saturating_sub(1).max(1) as f64;
    gains(kelvin).map(|gain| {
        (0..size)
            .map(|entry| (entry as f64 / last * gain * 65535.0).round() as u16)
            .collect()
    })
}

fn in_fade_window(at: &ZonedDateTime, from: u32, to: u32) -> (bool, bool) {
    let now_min =
        u32::try_from(i32::from(at.hour()) * 60 + i32::from(at.minute())).unwrap_or_default();
    let from_min = from * 60;
    let night_min = ((to + 24 - from) % 24) * 60;
    let into_min = (now_min + DAY_MINUTES - from_min) % DAY_MINUTES;
    let in_ramp =
        into_min < FADE_MINUTES || (into_min >= night_min && into_min < night_min + FADE_MINUTES);
    (in_ramp, into_min < night_min)
}

/// Exact UTC instant when scheduled night light next needs to re-evaluate:
/// the next minute during either 30-minute fade ramp, or the next ramp start
/// across flat day or flat night.
pub(crate) fn next_schedule_wake(settings: &NightLight, now: &ZonedDateTime) -> Option<Timestamp> {
    if !settings.enabled || !settings.scheduled {
        return None;
    }
    let (from, to) = (settings.from % 24, settings.to % 24);
    if from == to {
        return None;
    }
    let now_ts = now.timestamp();
    let (in_ramp, in_night) = in_fade_window(now, from, to);
    if in_ramp {
        let next_min_sec = (now_ts.as_second().div_euclid(60) + 1) * 60;
        return Timestamp::from_second(next_min_sec).ok();
    }
    let target_hour = if in_night { to } else { from };
    next_wall_hour(now, target_hour, from, to, settings)
}

fn next_wall_hour(
    now: &ZonedDateTime,
    target_hour: u32,
    from: u32,
    to: u32,
    settings: &NightLight,
) -> Option<Timestamp> {
    let now_ts = now.timestamp();
    let tz = now.time_zone();
    let mut earliest: Option<Timestamp> = None;
    let mut consider = |ts: Timestamp| {
        if ts > now_ts && earliest.is_none_or(|best| ts < best) {
            earliest = Some(ts);
        }
    };

    for day_offset in [0i64, 1, 2] {
        let Ok(date) = now.date().checked_add(Span::new().days(day_offset)) else {
            continue;
        };
        let dt = date.at(target_hour as i8, 0, 0, 0);
        let amb = tz.to_ambiguous_timestamp(dt);
        match amb.offset() {
            AmbiguousOffset::Unambiguous { .. } => {
                if let Ok(ts) = amb.compatible() {
                    consider(ts);
                }
            }
            AmbiguousOffset::Fold { .. } => {
                if let Ok(ts) = amb.earlier() {
                    consider(ts);
                }
                if let Ok(ts) = amb.later() {
                    consider(ts);
                }
            }
            AmbiguousOffset::Gap { .. } => {
                if let Some(tr) = tz.following(now_ts).next() {
                    consider(tr.timestamp());
                }
            }
        }
    }

    if let Some(tr) = tz.following(now_ts).next() {
        let ts = tr.timestamp();
        let after = ts.to_zoned_datetime(tz.clone());
        let before = (ts - SignedDuration::from_secs(1)).to_zoned_datetime(tz.clone());
        let after_hour = f64::from(after.hour()) + f64::from(after.minute()) / 60.0;
        let before_hour = f64::from(before.hour()) + f64::from(before.minute()) / 60.0;
        let (enters_ramp, _) = in_fade_window(&after, from, to);
        if enters_ramp
            || (nightness(settings, after_hour) - nightness(settings, before_hour)).abs() > 1e-9
        {
            consider(ts);
        }
    }

    earliest
}

fn realtime_timerfd(target: Timestamp) -> std::io::Result<OwnedFd> {
    let clock = rustix::time::timerfd_create(
        TimerfdClockId::Realtime,
        TimerfdFlags::CLOEXEC | TimerfdFlags::NONBLOCK,
    )?;
    let at = Itimerspec {
        it_interval: Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        },
        it_value: Timespec {
            tv_sec: target.as_second().max(1),
            tv_nsec: i64::from(target.subsec_nanosecond().max(0)),
        },
    };
    rustix::time::timerfd_settime(
        &clock,
        TimerfdTimerFlags::ABSTIME | TimerfdTimerFlags::CANCEL_ON_SET,
        &at,
    )?;
    Ok(clock)
}

fn fallback_delay(now: Timestamp, target: Timestamp) -> Duration {
    Duration::try_from(target.duration_since(now))
        .unwrap_or_default()
        .max(Duration::from_millis(1))
}

/// The warmth shown, and where it goes.
#[derive(Debug)]
pub struct Warmth {
    pub shown: f64,
    going: Animated,
    moving: bool,
    schedule: Option<RegistrationToken>,
}

impl Default for Warmth {
    fn default() -> Self {
        let neutral = f64::from(NEUTRAL);
        Self {
            shown: neutral,
            going: Animated::at(neutral),
            moving: false,
            schedule: None,
        }
    }
}

impl State {
    pub(crate) fn follow_night_light(&mut self) {
        let now = meridian_time::now();
        self.sync_night_light_schedule(&now);
        let hour = f64::from(now.hour()) + f64::from(now.minute()) / 60.0;
        let settings = self.shell.desktop.night_light;
        let target = warmth(&settings, nightness(&settings, hour));
        let spring = self.shell.desktop.animations.spring_calm(Spring::SLOW);
        let warmth = &mut self.shell.warmth;
        if (target - warmth.going.target()).abs() < 1.0 {
            return;
        }
        warmth.going = warmth.going.toward(target, spring, Instant::now());
        if warmth.moving {
            return;
        }
        warmth.moving = true;
        let started = self
            .loop_handle
            .insert_source(Timer::immediate(), |_, (), state| {
                if state.step_night_light() {
                    TimeoutAction::ToDuration(STEP)
                } else {
                    TimeoutAction::Drop
                }
            });
        if let Err(error) = started {
            tracing::warn!("night light cannot change: {error}");
            self.shell.warmth.moving = false;
        }
    }

    fn sync_night_light_schedule(&mut self, now: &ZonedDateTime) {
        if let Some(token) = self.shell.warmth.schedule.take() {
            self.loop_handle.remove(token);
        }
        let Some(target) = next_schedule_wake(&self.shell.desktop.night_light, now) else {
            return;
        };
        let inserted = match realtime_timerfd(target) {
            Ok(fd) => self
                .loop_handle
                .insert_source(
                    Generic::new(fd, Interest::READ, Mode::Level),
                    |_, fd, state| {
                        // Fails with ECANCELED when the wall clock jumps.
                        let _ = rustix::io::read(fd.as_fd(), &mut [0; 8]);
                        state.shell.warmth.schedule = None;
                        state.follow_night_light();
                        Ok(PostAction::Remove)
                    },
                )
                .map_err(|err| err.error),
            Err(error) => {
                tracing::warn!("night light cannot wait on realtime clock: {error}");
                let delay = fallback_delay(now.timestamp(), target);
                self.loop_handle
                    .insert_source(Timer::from_duration(delay), |_, (), state| {
                        state.shell.warmth.schedule = None;
                        state.follow_night_light();
                        TimeoutAction::Drop
                    })
                    .map_err(|err| err.error)
            }
        };
        match inserted {
            Ok(token) => self.shell.warmth.schedule = Some(token),
            Err(error) => tracing::warn!("night light schedule cannot wait: {error}"),
        }
    }

    fn step_night_light(&mut self) -> bool {
        let warmth = &mut self.shell.warmth;
        let now = Instant::now();
        warmth.shown = warmth.going.value(now);
        warmth.moving = !warmth.going.done(now);
        let (shown, moving) = (warmth.shown, warmth.moving);
        self.backend.set_warmth(shown);
        moving
    }
}

#[cfg(test)]
mod tests;
