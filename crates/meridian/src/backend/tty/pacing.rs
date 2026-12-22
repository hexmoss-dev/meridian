//! When a display's next frame is drawn and when it is shown, from when
//! it last refreshed.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use crate::performance::Draws;

/// Margin a frame's drawing starts ahead of its refresh beyond the longest
/// recent draw, and the least lead there is. The draw is CPU time; the GPU,
/// the vertical blank and the commit come after it. Measured on an RX 5700
/// XT at 144 Hz, a flip made it nearly always with 3 ms left after the CPU
/// was done, and missed 2-3% of the time with 1-2 ms.
const DRAW_MARGIN: Duration = Duration::from_millis(2);
const MIN_LEAD: Duration = Duration::from_millis(3);
/// How long after a refresh its flip is surely heard: on the tablet's msm
/// within 0.3 ms.
const FLIP_HEARD: Duration = Duration::from_millis(1);
/// The lead of a frame that draws nothing, only putting a client's buffer
/// on the display: listing what it shows, the commit and the display's
/// vertical-blank latch margin.
const DIRECT_LEAD: Duration = Duration::from_micros(2_500);

pub(super) fn shown_at(
    now: Instant,
    refreshed: Instant,
    period: Duration,
    variable: bool,
) -> Instant {
    let next = refreshed + period;
    if now <= next {
        return next;
    }
    if variable || period.is_zero() {
        return now;
    }
    let periods = (now - refreshed).as_nanos().div_ceil(period.as_nanos());
    u64::try_from(periods * period.as_nanos())
        .map_or(now, |since| refreshed + Duration::from_nanos(since))
}

pub(super) fn drawn_for(
    now: Instant,
    refreshed: Instant,
    period: Duration,
    lead: Lead,
    variable: bool,
) -> Instant {
    let mut at = shown_at(now, refreshed, period, variable);
    if variable || period.is_zero() {
        return at;
    }
    while at.saturating_duration_since(now) < lead.least {
        at += period;
    }
    at
}

pub(super) fn callback_time(
    now: Instant,
    refreshed: Instant,
    period: Duration,
    variable: bool,
    told: Option<Instant>,
) -> Instant {
    let at = if variable || period.is_zero() || now <= refreshed {
        now
    } else {
        let periods = (now - refreshed).as_nanos() / period.as_nanos();
        u64::try_from(periods * period.as_nanos())
            .map_or(now, |since| refreshed + Duration::from_nanos(since))
    };
    match told {
        Some(told) if at <= told => now.max(told + Duration::from_millis(1)),
        _ => at,
    }
}

pub(super) fn deadline(
    now: Instant,
    refreshed: Instant,
    drawn: Option<Instant>,
    period: Duration,
    lead: Lead,
    variable: bool,
    queued: bool,
) -> Instant {
    let next = drawn.map_or(now, |drawn| (drawn + period).max(now));
    if variable && !queued {
        return next;
    }
    let mut refresh = shown_at(now, refreshed, period, false);
    if queued {
        refresh += period;
    }
    refresh = refresh.max(next);
    // A GPU waking up can leave a frame needing more than a period.
    while !period.is_zero() && refresh.saturating_duration_since(now) < lead.least {
        refresh += period;
    }
    refresh
        .checked_sub(lead.ahead)
        .map_or(now, |deadline| deadline.max(now))
}

pub(super) fn left_for_later(dues: &[Instant], now: Instant, drawing: Duration) -> Vec<bool> {
    let by = now + drawing;
    if dues.iter().all(|&due| due > by) {
        return vec![false; dues.len()];
    }
    dues.iter().map(|&due| due > by).collect()
}

pub(super) fn sequence_at(last: u64, refreshed: Instant, at: Instant, period: Duration) -> u64 {
    let since = at.saturating_duration_since(refreshed).as_nanos();
    let period = period.as_nanos().max(1);
    let periods = (since + period / 2) / period;
    last + u64::try_from(periods).unwrap_or(u64::MAX).max(1)
}

pub(super) fn hitch(
    shown: Instant,
    flipped: Option<Instant>,
    asked: Option<Instant>,
    aimed: Option<Instant>,
    period: Duration,
    cadence: Duration,
) -> Option<(Duration, u32)> {
    let step = cadence.max(period);
    let next = flipped.and_then(|flipped| flipped.checked_add(step));
    let expected = match (asked, next) {
        (Some(asked), Some(next)) if asked < next => aimed.map_or(next, |aimed| next.min(aimed)),
        _ => aimed?,
    };
    let late = shown.saturating_duration_since(expected);
    if period.is_zero() || late < period / 2 {
        return None;
    }
    let skipped = (late + period / 2).as_nanos() / period.as_nanos();
    Some((late, u32::try_from(skipped).unwrap_or(u32::MAX)))
}

/// The refresh a display's last frame was drawn or held for, whether or
/// not it changed anything, so that a frame asked for again with nothing
/// new is not drawn for it twice. One that changed nothing gives way, once,
/// to an update applied after it, as a frame asked for by input that only
/// a client takes changes nothing: a client whose update comes just after
/// the frame started would otherwise miss every other refresh.
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct DrawnFor {
    refresh: Option<Instant>,
    changed: bool,
    given_way: Option<Instant>,
}

impl DrawnFor {
    pub fn drawn(&mut self, refresh: Instant, changed: bool) {
        self.refresh = Some(refresh);
        self.changed = changed;
    }

    /// An update was applied, held back first or not.
    pub fn let_through(&mut self) {
        if !self.changed && self.refresh.is_some() && self.given_way != self.refresh {
            self.given_way = self.refresh.take();
        }
    }

    pub fn refresh(&self) -> Option<Instant> {
        self.refresh
    }

    /// Reclaims an over-aimed refresh when a queued frame finishes and flips
    /// on an earlier refresh than `drawn_for` predicted.
    pub fn shown(&mut self, refreshed: Instant, period: Duration) {
        if !period.is_zero()
            && self
                .refresh
                .is_some_and(|drawn| drawn > refreshed + period / 2)
        {
            self.refresh = Some(refreshed);
        }
    }

    pub fn shift(&mut self, shift_ns: i64) {
        if shift_ns == 0 {
            return;
        }
        let delta = Duration::from_nanos(shift_ns.unsigned_abs());
        let moved = |instant: Instant| {
            if shift_ns < 0 {
                instant.checked_sub(delta).unwrap_or(instant)
            } else {
                instant + delta
            }
        };
        if let Some(refresh) = &mut self.refresh {
            *refresh = moved(*refresh);
        }
        if let Some(given_way) = &mut self.given_way {
            *given_way = moved(*given_way);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Lead {
    pub ahead: Duration,
    pub least: Duration,
}

pub(super) fn lead(draw: Option<Duration>, wait: Duration, period: Duration) -> Lead {
    let most = most_lead(period);
    match draw {
        Some(draw) => waiting(alone(draw).min(most), wait, period),
        None => Lead {
            ahead: most,
            least: most / 2,
        },
    }
}

/// The lead of the first frame after the GPU rested, which took `draw` when
/// frames were last drawn: its draw is given its whole margin, past the
/// most, as the clock it starts at is low. At 120 Hz the app grid's first
/// frame after a rest of under a second, its GPU waking for 4-5.6 ms, took
/// 12.5-15 ms against a lead capped at the most of 11.3-12.7. Frames in a
/// row stay within the most: one at a time, a lead past a period would
/// leave every other refresh without a frame.
pub(super) fn rested_lead(draw: Duration, wait: Duration, period: Duration) -> Lead {
    waiting(alone(draw), wait, period)
}

/// Idle span after which a GPU may have dropped clocks or powered down.
const REST_THRESHOLD: Duration = Duration::from_millis(50);

pub(super) fn after_a_rest(wake: &Wake, now: Instant, period: Duration) -> bool {
    wake.rested(now, (period * 3).max(REST_THRESHOLD))
}

fn alone(draw: Duration) -> Duration {
    (draw * 3 / 2 + DRAW_MARGIN).max(MIN_LEAD)
}

fn waiting(alone: Duration, wait: Duration, period: Duration) -> Lead {
    let ahead = (alone + wait).min(period + most_lead(period));
    // Keep `least` below `ahead` so normal timer wakeup jitter after
    // `deadline` still targets the same refresh instead of bumping by +1 period.
    let least_cap = ahead.saturating_sub(FLIP_HEARD).max(ahead / 2);
    Lead {
        ahead,
        least: (alone / 2 + wait).min(least_cap),
    }
}

impl Lead {
    /// The lead of a frame drawn once the one queued is shown, which it
    /// cannot start before: the most at most.
    pub fn behind_one(self, period: Duration) -> Self {
        let ahead = self.ahead.min(most_lead(period));
        Self {
            ahead,
            least: self.least.min(ahead),
        }
    }
}

fn most_lead(period: Duration) -> Duration {
    period.saturating_sub(FLIP_HEARD).max(period * 3 / 4)
}

pub(super) fn ahead_lead(
    draws: Draws,
    wake: &Wake,
    wait: Duration,
    period: Duration,
    now: Instant,
) -> Option<Lead> {
    let draw = draws.for_lead()?;
    let mostly = draws.mostly.max(draws.run)?;
    let most = most_lead(period);
    let one_at_a_time = wake.expected_after(period.saturating_sub(mostly), now);
    (mostly + one_at_a_time + DRAW_MARGIN > most).then(|| {
        let alone = draw * 3 / 2 + DRAW_MARGIN;
        let ahead = (alone + wait).min(period + most);
        let least_cap = ahead.saturating_sub(FLIP_HEARD).max(ahead / 2);
        Lead {
            ahead,
            least: (alone / 2 + wait).min(least_cap),
        }
    })
}

pub(super) fn direct_lead(period: Duration) -> Lead {
    let ahead = DIRECT_LEAD.min(period.saturating_sub(FLIP_HEARD));
    Lead {
        ahead,
        least: ahead / 2,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LastFlip {
    Drawn,
    DirectScanout,
    CursorOnly { shown: bool },
}

pub(super) fn uses_direct_lead(last: LastFlip, cursor_only_expected: bool) -> bool {
    match last {
        LastFlip::DirectScanout => true,
        LastFlip::CursorOnly { shown } => shown && cursor_only_expected,
        LastFlip::Drawn => false,
    }
}

/// How many refreshes back the flips a display's grid is fitted to reach.
const GRID_SPAN: u32 = 64;
/// Largest gap in refreshes bridged into one period-calibration run so
/// integer period counting stays unambiguous even at the drift cap.
const MAX_FIT_GAP: i128 = 150;
/// Shortest continuous refresh span before a fitted period is used.
const MIN_FIT_SPAN: i128 = 240;
const MIN_FIT_SAMPLES: u64 = 4;
/// Cap on samples per run so thermal crystal drift can still be re-estimated.
const MAX_FIT_SAMPLES: u64 = 8_192;
/// Largest accepted deviation from the nominal mode period (0.5%).
const MAX_DRIFT_PPM: i128 = 5_000;
/// Minimum change in nanoseconds before updating a locked period estimate,
/// preventing 1 ns flip-to-flip oscillation in presentation refresh events.
const PERIOD_DEADBAND_NS: u128 = 50;

/// Online ordinary-least-squares fit of actual panel refresh period from
/// flip timestamps, tracking residuals against the mode's nominal period.
#[derive(Debug, Default)]
struct PeriodFit {
    origin: Option<Instant>,
    last: Option<Instant>,
    last_n: i128,
    count: u64,
    sum_n: i128,
    sum_n2: i128,
    sum_y: i128,
    sum_ny: i128,
    measured: Option<Duration>,
}

impl PeriodFit {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn start_run(&mut self, at: Instant) {
        self.origin = Some(at);
        self.last = Some(at);
        self.last_n = 0;
        self.count = 1;
        self.sum_n = 0;
        self.sum_n2 = 0;
        self.sum_y = 0;
        self.sum_ny = 0;
    }

    fn observe(&mut self, at: Instant, nominal: Duration) {
        let (Some(origin), Some(last)) = (self.origin, self.last) else {
            self.start_run(at);
            return;
        };
        if at <= last || self.count >= MAX_FIT_SAMPLES {
            self.start_run(at);
            return;
        }
        let step_ns = nanos(self.measured.unwrap_or(nominal));
        let delta_n = (apart(at, last) + step_ns / 2) / step_ns;
        if delta_n == 0 {
            return;
        }
        if delta_n > MAX_FIT_GAP {
            self.start_run(at);
            return;
        }
        let nominal_ns = nanos(nominal);
        let n = self.last_n + delta_n;
        let y = apart(at, origin) - n * nominal_ns;
        self.last = Some(at);
        self.last_n = n;
        self.count += 1;
        self.sum_n += n;
        self.sum_n2 += n * n;
        self.sum_y += y;
        self.sum_ny += n * y;
        if self.count >= MIN_FIT_SAMPLES && n >= MIN_FIT_SPAN {
            self.update_estimate(nominal_ns);
        }
    }

    fn update_estimate(&mut self, nominal_ns: i128) {
        let count = i128::from(self.count);
        let denom = count * self.sum_n2 - self.sum_n * self.sum_n;
        if denom <= 0 {
            return;
        }
        let num = count * self.sum_ny - self.sum_n * self.sum_y;
        let slope = if num >= 0 {
            (num + denom / 2) / denom
        } else {
            (num - denom / 2) / denom
        };
        let max_delta = nominal_ns * MAX_DRIFT_PPM / 1_000_000;
        if slope.abs() <= max_delta
            && let Ok(ns) = u64::try_from(nominal_ns + slope)
            && ns > 0
            && self
                .measured
                .is_none_or(|prev| prev.as_nanos().abs_diff(u128::from(ns)) >= PERIOD_DEADBAND_NS)
        {
            self.measured = Some(Duration::from_nanos(ns));
        }
    }
}

/// A display's refreshes, placed by the flips it told of lately. The time a
/// flip event carries can be off its refresh: on the tablet's msm they lie
/// in a band 0.75 ms wide, enough for a client timing its frames 0.5 ms
/// ahead of a refresh by one flip to be a refresh late by the next. Each
/// refresh is placed where the flips of the last [`GRID_SPAN`] refreshes
/// put it on average, whole periods apart; after a longer rest, where its
/// own flip does. The periods between flips are counted from their times:
/// msm's vblank count stands still while its interrupt is off, 6 across a
/// rest of 34 refreshes.
#[derive(Debug, Default)]
pub(super) struct Grid {
    heard: VecDeque<Instant>,
    period: Duration,
    fit: PeriodFit,
}

impl Grid {
    /// Where the refresh whose flip was told at `at` lies on the grid of a
    /// display refreshing every `period`.
    pub fn place(&mut self, at: Instant, period: Duration) -> Instant {
        if period != self.period {
            self.heard.clear();
            self.fit.reset();
            self.period = period;
        }
        if period.is_zero() {
            return at;
        }
        self.fit.observe(at, period);
        let active = self.period(period);
        let reach = active * GRID_SPAN;
        self.heard
            .retain(|&time| time <= at && at.duration_since(time) < reach);
        self.heard.push_back(at);
        let period = nanos(active);
        let sum: i128 = self
            .heard
            .iter()
            .map(|&time| {
                let before = -apart(time, at);
                let periods = (before + period / 2) / period;
                periods * period - before
            })
            .sum();
        let count = i128::try_from(self.heard.len()).unwrap_or(1);
        shifted(at, sum / count)
    }

    /// Flips that come as soon as a frame is ready say nothing of a grid.
    pub fn forget(&mut self) {
        self.heard.clear();
        self.fit.reset();
    }

    /// Calibrated panel period when enough flips of `nominal` have been
    /// observed, otherwise `nominal`.
    pub fn period(&self, nominal: Duration) -> Duration {
        if nominal == self.period {
            self.fit.measured.unwrap_or(nominal)
        } else {
            nominal
        }
    }
}

fn nanos(span: Duration) -> i128 {
    i128::try_from(span.as_nanos()).unwrap_or(i128::MAX)
}

fn apart(at: Instant, from: Instant) -> i128 {
    match at.checked_duration_since(from) {
        Some(later) => nanos(later),
        None => -nanos(from - at),
    }
}

fn shifted(at: Instant, by: i128) -> Instant {
    let span = Duration::from_nanos(u64::try_from(by.unsigned_abs()).unwrap_or(u64::MAX));
    if by >= 0 {
        at.checked_add(span).unwrap_or(at)
    } else {
        at.checked_sub(span).unwrap_or(at)
    }
}

pub(super) fn vrr_fence_deadline(
    refreshed: Instant,
    period: Duration,
    longest: Duration,
    expected: Option<Duration>,
) -> Option<Instant> {
    let lead = direct_lead(period);
    let interval = expected.unwrap_or(longest).min(longest);
    let margin = if interval < longest {
        lead.least
    } else {
        lead.ahead
    };
    let target = refreshed.checked_add(interval)?;
    Some(target.checked_sub(margin).unwrap_or(refreshed))
}

pub(super) fn fence_deadline(shown: Instant, period: Duration, blank: (u16, u16)) -> Instant {
    let (start, lines) = blank;
    if lines == 0 || start >= lines {
        return shown;
    }
    let blank_span = period.saturating_sub(period * u32::from(start) / u32::from(lines));
    shown.checked_sub(blank_span).unwrap_or(shown)
}

/// Rests told apart: under 1 ms, 1-2, 2-4 and on, doubling, the last for
/// 256 ms and over.
const RESTS: usize = 10;
/// The waits kept for each, the longest of them expected.
const KEPT: usize = 4;
/// How much longer than after the shortest rest a wait after a longer one
/// has to be for frames drawn while something moves to be spared it, the
/// GPU kept from that rest instead.
const WORTH_KEEPING_AWAKE: Duration = Duration::from_millis(1);
/// Active-interval wait samples expire faster so transient contention spikes
/// do not inflate leads indefinitely; cold-wake samples live longer because
/// they are observed rarely.
const SHORT_WAIT_EXPIRY: Duration = Duration::from_secs(30);
const COLD_WAIT_EXPIRY: Duration = Duration::from_secs(300);

/// The most unpaired display frames or GPU runs kept waiting for their
/// counterpart's ticket.
const UNPAIRED: usize = 8;

/// How long the GPU waits before it runs a frame handed to it, by how long
/// it rested before: one that powered down wakes first (up to ~6 ms after a
/// 50 ms idle on mobile GPUs), and drawing has to start early enough for
/// that too. Learned from the frames shown, each rest on its own, so that
/// the rare frames after a rest are not forgotten among the many in a row.
#[derive(Debug, Default)]
pub(super) struct Wake {
    rested_since: Option<Instant>,
    in_flight: usize,
    unpaired_shown: VecDeque<(u64, Duration, Duration, Instant)>,
    unpaired_gpu: VecDeque<(u64, Duration)>,
    waits: [[Option<(Duration, Instant)>; KEPT]; RESTS],
    next: [usize; RESTS],
}

impl Wake {
    /// A frame was handed to the GPU.
    pub fn handed(&mut self) {
        self.in_flight += 1;
    }

    /// A frame handed to the GPU finished without a fence timestamp or was
    /// dropped before showing.
    pub fn cancelled(&mut self) {
        self.in_flight = self.in_flight.saturating_sub(1);
    }

    /// Reconciles the in-flight counter with the backend's active GPU frames.
    pub fn set_in_flight(&mut self, count: usize) {
        self.in_flight = count;
    }

    fn record(&mut self, rest: Duration, handed: Duration, took: Duration, at_time: Instant) {
        let at = rested(rest);
        self.waits[at][self.next[at]] = Some((handed.saturating_sub(took), at_time));
        self.next[at] = (self.next[at] + 1) % KEPT;
    }

    /// A frame handed to the GPU at `submitted` with timeline `ticket` was
    /// done at `fenced`. One that waited there for clients' buffers tells
    /// nothing of how long the GPU itself waits.
    pub fn shown(&mut self, ticket: u64, submitted: Instant, fenced: Instant, for_clients: bool) {
        if let Some(since) = self.rested_since.filter(|_| !for_clients) {
            let rest = submitted.saturating_duration_since(since);
            let handed = fenced.saturating_duration_since(submitted.max(since));
            let matched = self
                .unpaired_gpu
                .iter()
                .position(|&(t, _)| t == ticket)
                .and_then(|pos| self.unpaired_gpu.remove(pos));
            if let Some((_, took)) = matched {
                self.record(rest, handed, took, fenced);
            } else {
                if self.unpaired_shown.len() >= UNPAIRED {
                    self.unpaired_shown.pop_front();
                }
                self.unpaired_shown
                    .push_back((ticket, rest, handed, fenced));
            }
        }
        self.rested_since = Some(self.rested_since.map_or(fenced, |since| since.max(fenced)));
        self.in_flight = self.in_flight.saturating_sub(1);
    }

    /// What the GPU itself took over the run with timeline `ticket`: the
    /// rest of its time to the fence it waited. Runs that are not a display
    /// frame are ignored once displaced.
    pub fn gpu_took(&mut self, ticket: u64, took: Duration) {
        let matched = self
            .unpaired_shown
            .iter()
            .position(|&(t, _, _, _)| t == ticket)
            .and_then(|pos| self.unpaired_shown.remove(pos));
        if let Some((_, rest, handed, fenced)) = matched {
            self.record(rest, handed, took, fenced);
        } else {
            if self.unpaired_gpu.len() >= UNPAIRED {
                self.unpaired_gpu.pop_front();
            }
            self.unpaired_gpu.push_back((ticket, took));
        }
    }

    /// Whether the GPU, handed nothing until `next`, would have rested long
    /// enough by then to wait as it did after rests as long, which a frame
    /// is better spared: it is kept from that rest.
    pub fn rests_too_long_by(&self, next: Instant) -> bool {
        if self.in_flight > 0 || self.rested_since.is_none() {
            return false;
        }
        let shortest = (0..RESTS)
            .find_map(|at| self.longest(at, next))
            .unwrap_or_default();
        self.expected(next) >= shortest + WORTH_KEEPING_AWAKE
    }

    /// The GPU was handed a run with nothing in it at `at`, which it is
    /// done with at once: it rests from then on.
    pub fn kept_awake(&mut self, at: Instant) {
        self.rested_since = Some(self.rested_since.map_or(at, |since| since.max(at)));
    }

    /// Whether the GPU has had nothing to do for a whole `period` by `now`,
    /// its clock coming down meanwhile.
    pub fn rested(&self, now: Instant, period: Duration) -> bool {
        self.in_flight == 0
            && self
                .rested_since
                .is_some_and(|since| now.saturating_duration_since(since) >= period)
    }

    /// How long a frame handed over now is expected to wait: the longest
    /// lately after a rest as long, or the nearest shorter one known; with
    /// a frame still on the GPU, as after the shortest rest known.
    pub fn expected(&self, now: Instant) -> Duration {
        let Some(since) = self.rested_since else {
            return Duration::ZERO;
        };
        if self.in_flight > 0 {
            return (0..RESTS)
                .find_map(|at| self.longest(at, now))
                .unwrap_or_default();
        }
        self.expected_after(now.saturating_duration_since(since), now)
    }

    fn expected_after(&self, rest: Duration, now: Instant) -> Duration {
        (0..=rested(rest))
            .rev()
            .find_map(|at| self.longest(at, now))
            .unwrap_or_default()
    }

    fn longest(&self, at: usize, now: Instant) -> Option<Duration> {
        let expiry = wait_expiry(at);
        self.waits[at]
            .iter()
            .flatten()
            .filter(|&&(_, recorded)| now.saturating_duration_since(recorded) <= expiry)
            .map(|&(wait, _)| wait)
            .max()
    }
}

fn wait_expiry(bucket: usize) -> Duration {
    if bucket < rested(REST_THRESHOLD) {
        SHORT_WAIT_EXPIRY
    } else {
        COLD_WAIT_EXPIRY
    }
}

fn rested(rest: Duration) -> usize {
    let ms = rest.as_millis();
    let at = u128::BITS - ms.leading_zeros();
    usize::try_from(at).map_or(RESTS - 1, |at| at.min(RESTS - 1))
}

#[cfg(test)]
mod tests;
