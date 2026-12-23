//! When the pointer may refresh a display whose VRR follows a fullscreen
//! window: with the window's frames while it draws above the display's lowest
//! VRR rate, evenly spaced between them below it, never delaying one.

use std::time::{Duration, Instant};

/// Frame intervals kept, to predict the next frame from.
const KEPT: usize = 4;

const EARLY: Duration = Duration::from_millis(1);

/// Mean frame interval up to which other changes wait for the window: 30 fps.
const STEADY: Duration = Duration::from_nanos(1_000_000_000 / 30);

/// No frame for this long: the window has stopped drawing.
const STOPPED: Duration = Duration::from_millis(100);

/// Frame pacing of the window covering a display.
#[derive(Default)]
pub struct Rhythm {
    last: Option<Instant>,
    intervals: [Duration; KEPT],
    commits: [u64; KEPT],
    counted: usize,
}

impl Rhythm {
    /// Records a frame of the window shown at `at`, carrying `commits` new
    /// client frames since the previous shown frame.
    pub fn shown(&mut self, at: Instant, commits: u64) {
        if let Some(last) = self.last.filter(|&last| at > last) {
            let slot = self.counted % KEPT;
            self.intervals[slot] = at - last;
            self.commits[slot] = commits.max(1);
            self.counted += 1;
        }
        self.last = Some(at);
    }

    /// Drops the pace, for another window or none.
    pub fn forget(&mut self) {
        *self = Self::default();
    }

    /// Whether the window draws at 30 fps or more, and drew lately.
    pub fn steady(&self, now: Instant) -> bool {
        let Some(last) = self.last.filter(|_| self.counted >= KEPT) else {
            return false;
        };
        self.mean() <= STEADY && now.saturating_duration_since(last) < STOPPED
    }

    fn mean(&self) -> Duration {
        self.intervals.iter().sum::<Duration>() / KEPT as u32
    }

    /// Whether recent client commits outpace half the display refresh rate,
    /// so pipelining a second composited frame avoids collapsing to half rate.
    pub fn exceeds_half_rate(&self, period: Duration) -> bool {
        if self.counted == 0 || period.is_zero() {
            return false;
        }
        let samples = self.counted.min(KEPT);
        let elapsed_ns: u128 = self.intervals[..samples]
            .iter()
            .map(Duration::as_nanos)
            .sum();
        let commits: u128 = self.commits[..samples]
            .iter()
            .map(|&count| u128::from(count.max(1)))
            .sum();
        if self.counted < KEPT && commits <= samples as u128 {
            return false;
        }
        elapsed_ns.saturating_mul(2) < commits.saturating_mul(3).saturating_mul(period.as_nanos())
    }

    /// Median kept interval when enough samples are recorded and the window
    /// runs at or faster than `longest`.
    pub fn expected_interval(&self, longest: Duration) -> Option<Duration> {
        if self.counted < KEPT {
            return None;
        }
        let mut sorted = self.intervals;
        sorted.sort_unstable();
        let median = sorted[KEPT / 2 - 1];
        (median <= longest).then_some(median)
    }
    /// Integer multiple of `period` when every kept interval sits on that same
    /// multiple, or `1` otherwise.
    pub fn steady_multiple(&self, period: Duration) -> u32 {
        if self.counted < KEPT || period.is_zero() {
            return 1;
        }
        let period_ns = period.as_nanos();
        let half = period / 2;
        let round = |interval: Duration| {
            let steps = (interval.saturating_add(half).as_nanos() / period_ns).max(1);
            u32::try_from(steps).ok()
        };
        let Some(first) = round(self.intervals[0]) else {
            return 1;
        };
        let Some(expected) = period.checked_mul(first) else {
            return 1;
        };
        if self
            .intervals
            .iter()
            .all(|&interval| interval.abs_diff(expected) < half)
        {
            first
        } else {
            1
        }
    }

    /// Median kept interval when every kept interval stays within half of
    /// `period` of it, for steady variable-refresh pacing below top rate.
    pub fn steady_interval(&self, period: Duration) -> Option<Duration> {
        if self.counted < KEPT || period.is_zero() {
            return None;
        }
        let mut sorted = self.intervals;
        sorted.sort_unstable();
        let median = sorted[KEPT / 2 - 1];
        let half = period / 2;
        self.intervals
            .iter()
            .all(|&interval| interval.abs_diff(median) < half)
            .then_some(median)
    }

    /// When a pointer move at `now` may be shown, if not at once. `refreshed`
    /// is the display's last refresh, `period` its shortest, `longest` its
    /// longest under VRR and the most the pointer waits for the window.
    pub fn pointer_held(
        &self,
        now: Instant,
        refreshed: Instant,
        period: Duration,
        longest: Duration,
    ) -> Option<Instant> {
        let due = self.pointer_due(now, refreshed, period, longest);
        (due > now + EARLY).then_some(due)
    }

    fn pointer_due(
        &self,
        now: Instant,
        refreshed: Instant,
        period: Duration,
        longest: Duration,
    ) -> Instant {
        let waited = refreshed + longest;
        let Some(last) = self.last.filter(|_| self.counted >= KEPT) else {
            let drawing = self.last.is_some_and(|last| now < last + longest);
            return if drawing { waited } else { now };
        };
        let mut sorted = self.intervals;
        sorted.sort_unstable();
        let shortest = sorted[0];
        let below = self.mean() > longest;
        // Above the lowest VRR rate the median: a jittery game's shortest
        // interval would let a pointer refresh in ahead of a frame that is
        // only a little late. Below it the gaps must end before the soonest
        // frame.
        let expected = last
            + if below {
                shortest
            } else {
                sorted[KEPT / 2 - 1]
            };
        // Stopped drawing, like an idle terminal.
        if now >= expected + longest {
            return now;
        }
        let gaps = shortest.as_nanos() / period.as_nanos().max(1);
        // Above the lowest VRR rate the window alone sets a steady rate;
        // pointer refreshes of its own would raise it while the pointer
        // moves, and many panels flicker as the rate changes.
        if gaps >= 2 && below {
            let gap = shortest / gaps as u32;
            let from = now
                .max(refreshed + period)
                .saturating_duration_since(last)
                .saturating_sub(EARLY);
            let next = from.as_nanos().div_ceil(gap.as_nanos()).max(1);
            if next < gaps {
                return last + gap * next as u32;
            }
        }
        // No gap left: wait for its frame, with a refresh of slack.
        waited.max(expected + period)
    }
}

#[cfg(test)]
mod tests;
