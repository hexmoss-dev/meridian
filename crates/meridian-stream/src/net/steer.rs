//! Keeps pictures arriving just before the client's display takes them: the
//! PC's display is moved to where pictures committed here wait the least for the
//! screen, as they are spread by what they go through on the way.
//!
//! Nothing here is told how long the compositor needs before a refresh, as that
//! differs for each of them and with what they have to draw. A picture that came
//! too late shows it: it waits a refresh, less how late it was, more than it
//! would have had to.
//!
//! The period sent is measured from the times pictures were shown. The one a
//! compositor tells comes from the display's mode, a few microseconds off what
//! its panel does, which would take the PC's display round a whole refresh in
//! under a minute.

use std::time::{Duration, Instant};

use super::wire::{Reader, STEER};

const INITIAL_EVERY: Duration = Duration::from_secs(1);
const INITIAL_STEERS: u32 = 2;
const EVERY: Duration = Duration::from_secs(2);
const FEWEST: usize = 40;
const MARGIN_US: i64 = 750;
const MULTI_REFRESH_MARGIN_US: i64 = 1_000;
/// One picture may come too late for the place chosen in this many refreshes: a
/// place that no picture misses at all is often much later than need be. Each
/// one shows the picture before it a refresh longer, so this keeps that under
/// 10 ms a second at any rate and however many refreshes a picture takes.
const REFRESHES_A_STRAGGLER: u64 = 100;
const MAX_AT_ONCE_US: i64 = 3000;
const INITIAL_MAX_AT_ONCE_US: i64 = 4500;
/// What is known of the compositor's need is forgotten this fast, for it to be
/// found again should it have become less.
const FORGOTTEN_A_STEP_US: i64 = 2;
const STALE_GAP_US: i64 = 60_000_000;

/// What to tell the PC.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Steer {
    pub period_ns: u32,
    /// How much later the PC's display is to show frames, or if less than none,
    /// sooner.
    pub shift_ns: i32,
}

impl Steer {
    pub fn datagram(self) -> Vec<u8> {
        let mut out = vec![STEER];
        out.extend_from_slice(&self.period_ns.to_le_bytes());
        out.extend_from_slice(&self.shift_ns.to_le_bytes());
        out
    }

    pub fn read(plain: &[u8]) -> Option<Self> {
        let mut reader = Reader(plain);
        if reader.u8()? != STEER {
            return None;
        }
        Some(Self {
            period_ns: reader.u32()?,
            shift_ns: reader.u32()?.cast_signed(),
        })
    }
}

/// What the last while of pictures came to.
#[derive(Debug)]
pub struct Steering {
    from: Instant,
    stream_millihertz: Option<u32>,
    steers: u32,
    period_ns: u32,
    waits_us: Vec<i64>,
    need_us: i64,
    measured_from_us: Option<i64>,
    last_shown_us: i64,
    told_period_ns: u32,
    measured_period_ns: f64,
}

fn time_to_spare(
    waits: &[i64],
    need: i64,
    period: i64,
    refreshes: u64,
    margin_us: i64,
) -> Option<i64> {
    let mut spare: Vec<i64> = waits
        .iter()
        .map(|&wait| (wait - need).rem_euclid(period))
        .collect();
    spare.sort_unstable();
    let count = spare.len();
    let stragglers = usize::try_from(refreshes / REFRESHES_A_STRAGGLER)
        .unwrap_or(usize::MAX)
        .min(count.saturating_sub(1));
    let (quiet, first) = (0..count)
        .map(|from| {
            let to = from + stragglers + 1;
            let past = if to < count { 0 } else { period };
            let first = spare[to % count];
            (first + past - spare[from], first)
        })
        .max()?;
    (quiet >= 2 * margin_us).then_some(first)
}

fn move_for(spare: i64, period: i64, margin_us: i64, initial: bool) -> i64 {
    if (margin_us..=2 * margin_us).contains(&spare) {
        return 0;
    }
    let aim = margin_us * 3 / 2;
    let later = (spare - aim + period / 2).rem_euclid(period) - period / 2;
    let step = if later > 0 {
        if initial { later * 3 / 4 } else { later / 2 }
    } else {
        later
    };
    let cap = if initial {
        INITIAL_MAX_AT_ONCE_US
    } else {
        MAX_AT_ONCE_US
    };
    step.clamp(-cap, cap)
}

/// How many refreshes of a display at `panel_millihertz` a picture every
/// `millihertz` takes, if it comes to a whole number.
pub fn refreshes_a_picture(panel_millihertz: u32, millihertz: u32) -> Option<u32> {
    let refreshes = (f64::from(panel_millihertz) / f64::from(millihertz.max(1))).round();
    let fits = (f64::from(panel_millihertz) / refreshes / f64::from(millihertz) - 1.0).abs() < 0.01;
    (refreshes >= 1.0 && fits).then_some(refreshes as u32)
}

fn is_mode_change(previous_ns: u32, next_ns: u32) -> bool {
    previous_ns == 0
        || next_ns == 0
        || u64::from(previous_ns.abs_diff(next_ns)) * 100 > u64::from(previous_ns)
}

impl Steering {
    /// For pictures streamed at `stream_millihertz`; recomputes the display
    /// refresh divisor dynamically when the panel's refresh period changes.
    pub fn new(now: Instant, stream_millihertz: Option<u32>) -> Self {
        Self {
            from: now,
            stream_millihertz,
            steers: 0,
            period_ns: 0,
            waits_us: Vec::new(),
            need_us: 0,
            measured_from_us: None,
            last_shown_us: 0,
            told_period_ns: 0,
            measured_period_ns: 0.0,
        }
    }

    /// Discards samples collected before a pause or hide.
    pub fn reset(&mut self, now: Instant) {
        self.from = now;
        self.steers = 0;
        self.waits_us.clear();
        self.measured_from_us = None;
    }

    /// A picture committed `took_us` before it went on the display at
    /// `shown_us`, which is told to refresh every `period_ns`; zero for one
    /// with no such thing.
    pub fn shown(&mut self, took_us: i64, shown_us: i64, period_ns: u32) {
        if is_mode_change(self.told_period_ns, period_ns) {
            self.told_period_ns = period_ns;
            self.measured_period_ns = f64::from(period_ns);
            self.measured_from_us = None;
            self.waits_us.clear();
            self.need_us = 0;
            self.steers = 0;
        }
        if self.measured_from_us.is_some()
            && (shown_us < self.last_shown_us || shown_us - self.last_shown_us > STALE_GAP_US)
        {
            self.measured_from_us = None;
        }
        self.period_ns = period_ns;
        self.measured_from_us.get_or_insert(shown_us);
        self.last_shown_us = shown_us;
        if took_us >= 0 {
            self.waits_us.push(took_us);
        }
    }

    fn refreshes_for(&self, period_ns: u32) -> Option<u32> {
        let stream_mhz = self.stream_millihertz?;
        if period_ns == 0 {
            return None;
        }
        let period = u64::from(period_ns);
        let panel_mhz = (1_000_000_000_000_u64 + period / 2) / period;
        refreshes_a_picture(u32::try_from(panel_mhz).ok()?, stream_mhz)
    }

    fn measure(&mut self) -> u32 {
        let Some(from) = self.measured_from_us else {
            return self.period_ns;
        };
        let nanos = (self.last_shown_us - from) as f64 * 1000.0;
        let refreshes = (nanos / self.measured_period_ns).round();
        if refreshes >= 1.0 {
            self.measured_period_ns = nanos / refreshes;
        }
        self.measured_period_ns.round() as u32
    }

    /// What a picture has lately been seen to need, from commit to the screen.
    pub fn need_us(&self) -> i64 {
        self.need_us
    }

    /// What to tell the PC, once enough has been seen.
    pub fn due(&mut self, now: Instant) -> Option<Steer> {
        let initial = self.steers < INITIAL_STEERS;
        let interval = if initial { INITIAL_EVERY } else { EVERY };
        let looked = now.duration_since(self.from);
        if looked < interval {
            return None;
        }
        self.from = now;
        let waits = std::mem::take(&mut self.waits_us);
        if waits.len() < FEWEST || self.period_ns == 0 {
            return None;
        }
        let period_ns = self.measure();
        let refreshes = self.refreshes_for(period_ns)?;
        let period = i64::from(period_ns) / 1000;
        let seen = u64::try_from(looked.as_micros() / u128::from(period.unsigned_abs().max(1)))
            .unwrap_or(u64::MAX);
        let mut sorted = waits.clone();
        sorted.sort_unstable();
        let shortest = *sorted.first()?;
        let stragglers = usize::try_from(seen / REFRESHES_A_STRAGGLER)
            .unwrap_or(usize::MAX)
            .min(sorted.len().saturating_sub(1));
        let longest = sorted[..sorted.len() - stragglers]
            .iter()
            .copied()
            .rfind(|&wait| wait < period * 2)
            .unwrap_or(0);
        let need = (self.need_us - FORGOTTEN_A_STEP_US)
            .max(longest - period)
            .clamp(0, shortest.max(0));
        self.need_us = need;
        let margin_us = if refreshes > 1 {
            MULTI_REFRESH_MARGIN_US
        } else {
            MARGIN_US
        };
        let later = time_to_spare(&waits, need, period, seen, margin_us)
            .map_or(0, |spare| move_for(spare, period, margin_us, initial));
        self.steers = self.steers.saturating_add(1);
        Some(Steer {
            period_ns: period_ns.saturating_mul(refreshes),
            shift_ns: i32::try_from(later * 1000).unwrap_or(0),
        })
    }
}

#[cfg(test)]
mod tests;
