//! A display that exists only as memory beside the seat's real ones. It
//! keeps a clock of its own: a frame waits for the next tick as one on a real
//! display waits for its flip, so clients are paced the same way.

use std::time::{Duration, Instant};

use meridian_vulkan::{self as vulkan, Ended};

use super::pacing::{DrawnFor, Lead, callback_time, deadline, drawn_for, sequence_at, shown_at};
use crate::{
    backend::{flip_log::Flip, memory::MemoryScreen},
    clock,
    outputs::Output,
    presentation::{Presented, Refresh},
    protocols::presentation_time::wp_presentation_feedback::Kind,
    state::{FRAME, refresh_period},
};

pub(super) struct VirtualDisplay {
    pub screen: MemoryScreen,
    /// Set while the desktop has it turned off, for its clock to ask for no
    /// frames.
    pub dark: bool,
    pub drawn_for: DrawnFor,
    /// When a frame was first asked for since it last drew one.
    pub asked: Option<Instant>,
    clock: Clock,
    queued: Option<Queued>,
    feedback: Option<Presented>,
}

pub(super) struct Queued {
    pub at: Instant,
    pub ended: Ended,
    pub flip: Flip,
}

pub(super) struct Tick {
    pub at: Instant,
    pub sequence: u64,
    pub flip: Flip,
    /// The GPU was not done with the frame by its tick.
    pub late: bool,
}

#[derive(Debug, Clone, Copy)]
struct Clock {
    refreshed: Instant,
    sequence: u64,
    told: Option<Instant>,
    pending_shift_ns: i64,
}

fn shift_instant(instant: Instant, shift_ns: i64) -> Instant {
    if shift_ns == 0 {
        return instant;
    }
    let delta = Duration::from_nanos(shift_ns.unsigned_abs());
    if shift_ns < 0 {
        instant.checked_sub(delta).unwrap_or(instant)
    } else {
        instant + delta
    }
}

fn clamp_shift_ns(shift_ns: i64, period: Duration) -> i64 {
    let cap = i64::try_from(period.as_nanos()).unwrap_or(i64::MAX);
    shift_ns.clamp(-cap, cap)
}

impl Clock {
    fn next_refresh(&self, now: Instant, period: Duration) -> (Instant, u64) {
        let at = shown_at(now, self.refreshed, period, false);
        (at, sequence_at(self.sequence, self.refreshed, at, period))
    }

    fn callback_time(&mut self, now: Instant, period: Duration) -> Instant {
        let at = callback_time(now, self.refreshed, period, false, self.told);
        self.told = Some(at);
        at
    }

    fn steer(&mut self, shift_ns: i32, period: Duration, queued: bool) -> i64 {
        let shift = i64::from(shift_ns);
        if queued {
            self.pending_shift_ns =
                clamp_shift_ns(self.pending_shift_ns.saturating_add(shift), period);
            0
        } else {
            let clamped = clamp_shift_ns(shift, period);
            self.refreshed = shift_instant(self.refreshed, clamped);
            clamped
        }
    }

    fn take_pending_shift(&mut self) -> i64 {
        let shift = std::mem::take(&mut self.pending_shift_ns);
        self.refreshed = shift_instant(self.refreshed, shift);
        shift
    }

    fn ticked(&mut self, at: Instant, period: Duration) -> (u64, i64) {
        self.sequence = sequence_at(self.sequence, self.refreshed, at, period);
        let shift = std::mem::take(&mut self.pending_shift_ns);
        self.refreshed = shift_instant(at, shift);
        (self.sequence, shift)
    }
}

impl VirtualDisplay {
    pub fn new(screen: MemoryScreen, now: Instant) -> Self {
        Self {
            screen,
            dark: false,
            drawn_for: DrawnFor::default(),
            asked: None,
            clock: Clock {
                refreshed: now,
                sequence: 0,
                told: None,
                pending_shift_ns: 0,
            },
            queued: None,
            feedback: None,
        }
    }

    pub fn output(&self) -> &Output {
        &self.screen.output
    }

    pub fn drop_gpu_caches(&mut self) {
        self.queued = None;
        let shift = self.clock.take_pending_shift();
        self.drawn_for.shift(shift);
        self.screen.drop_gpu_caches();
    }

    pub fn period(&self) -> Duration {
        self.screen.steered.map_or_else(
            || refresh_period(self.output()).unwrap_or(FRAME),
            |steered| steered.period,
        )
    }

    /// Moves its ticks as what shows it elsewhere says: `period_ns` apart, if
    /// not zero, and `shift_ns` later.
    pub fn steer(&mut self, period_ns: u32, shift_ns: i32) {
        self.screen.steer(period_ns, shift_ns);
        let period = self.period();
        let applied = self.clock.steer(shift_ns, period, self.queued.is_some());
        self.drawn_for.shift(applied);
    }

    pub fn is_queued(&self) -> bool {
        self.queued.is_some()
    }

    /// The tick a frame started at `now` with `lead` is drawn for.
    pub fn drawn_for(&self, now: Instant, lead: Lead) -> Instant {
        drawn_for(now, self.clock.refreshed, self.period(), lead, false)
    }

    pub fn next_refresh(&self, now: Instant) -> (Instant, Refresh, u64) {
        let period = self.period();
        let (at, sequence) = self.clock.next_refresh(now, period);
        (at, Refresh::Fixed(period), sequence)
    }

    pub fn callback_time(&mut self, now: Instant) -> Instant {
        let period = self.period();
        self.clock.callback_time(now, period)
    }

    /// When to start drawing the next frame, the `lead` a period has ahead
    /// of its tick.
    pub fn due(&self, now: Instant, lead: impl Fn(Duration) -> Lead) -> Instant {
        let period = self.period();
        let lead = if self.is_queued() {
            lead(period).behind_one(period)
        } else {
            lead(period)
        };
        deadline(
            now,
            self.clock.refreshed,
            self.drawn_for.refresh(),
            period,
            lead,
            false,
            self.is_queued(),
        )
    }

    pub fn queue(&mut self, queued: Queued) {
        self.queued = Some(queued);
    }

    /// Keeps what clients asked to hear of the frame queued until its tick;
    /// gives it back when none is.
    pub fn hold_feedback(&mut self, feedback: Presented) -> Option<Presented> {
        if self.is_queued() {
            self.feedback = Some(feedback);
            None
        } else {
            Some(feedback)
        }
    }

    /// The tick of the frame queued came.
    pub fn ticked(&mut self) -> Option<Tick> {
        let Queued {
            at,
            ended,
            mut flip,
        } = self.queued.take()?;
        let period = self.period();
        let (sequence, shift) = self.clock.ticked(at, period);
        self.drawn_for.shift(shift);
        flip.fenced = ended.sync_file().and_then(vulkan::signalled_at);
        let late = ended.sync_file().is_some() && flip.fenced.is_none_or(|done| done > at);
        if let Some(feedback) = self.feedback.take() {
            feedback.presented(clock::of(at), Refresh::Fixed(period), sequence, Kind::Vsync);
        }
        Some(Tick {
            at,
            sequence,
            flip,
            late,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PERIOD: Duration = Duration::from_millis(10);

    #[test]
    fn a_frame_after_a_rest_counts_the_ticks_it_missed() {
        let start = Instant::now();
        let mut clock = Clock {
            refreshed: start,
            sequence: 7,
            told: None,
            pending_shift_ns: 0,
        };
        let (at, sequence) = clock.next_refresh(start + PERIOD * 3 + PERIOD / 2, PERIOD);
        assert_eq!(at, start + PERIOD * 4);
        assert_eq!(sequence, 11);
        assert_eq!(clock.ticked(at, PERIOD), (11, 0));
        assert_eq!(clock.next_refresh(at, PERIOD), (at + PERIOD, 12));
    }

    #[test]
    fn callbacks_carry_the_last_tick_and_never_repeat_one() {
        let start = Instant::now();
        let mut clock = Clock {
            refreshed: start,
            sequence: 0,
            told: None,
            pending_shift_ns: 0,
        };
        let now = start + PERIOD * 2 + PERIOD / 2;
        let first = clock.callback_time(now, PERIOD);
        assert_eq!(first, start + PERIOD * 2);
        assert!(clock.callback_time(now, PERIOD) > first);
    }

    #[test]
    fn steering_while_queued_keeps_the_phase_shift_after_tick() {
        let start = Instant::now();
        let mut clock = Clock {
            refreshed: start,
            sequence: 0,
            told: None,
            pending_shift_ns: 0,
        };
        let mut drawn_for = DrawnFor::default();
        let queued_at = start + PERIOD;
        drawn_for.drawn(queued_at, true);
        let shift_ns = -3_000_000_i32;
        let shift = Duration::from_millis(3);
        assert_eq!(clock.steer(shift_ns, PERIOD, true), 0);
        let (_, applied) = clock.ticked(queued_at, PERIOD);
        assert_eq!(applied, i64::from(shift_ns));
        drawn_for.shift(applied);
        let now = queued_at + Duration::from_micros(100);
        let expected_next = start + (PERIOD * 2).saturating_sub(shift);
        let (next, _) = clock.next_refresh(now, PERIOD);
        assert_eq!(next, expected_next);
        let lead = Lead {
            ahead: Duration::from_millis(3),
            least: Duration::from_millis(1),
        };
        let due = deadline(
            now,
            clock.refreshed,
            drawn_for.refresh(),
            PERIOD,
            lead,
            false,
            false,
        );
        assert_eq!(
            due,
            start
                + (PERIOD * 2)
                    .saturating_sub(shift)
                    .saturating_sub(lead.ahead)
        );
    }

    #[test]
    fn steering_while_idle_shifts_immediately() {
        let start = Instant::now();
        let mut clock = Clock {
            refreshed: start,
            sequence: 0,
            told: None,
            pending_shift_ns: 0,
        };
        let mut drawn_for = DrawnFor::default();
        drawn_for.drawn(start, true);
        let shift = Duration::from_millis(2);
        let applied = clock.steer(2_000_000, PERIOD, false);
        assert_eq!(applied, 2_000_000);
        drawn_for.shift(applied);
        assert_eq!(clock.refreshed, start + shift);
        assert_eq!(drawn_for.refresh(), Some(start + shift));
    }

    #[test]
    fn steering_clamps_immediate_and_accumulated_queued_shifts_to_one_period() {
        let start = Instant::now();
        let mut clock = Clock {
            refreshed: start,
            sequence: 0,
            told: None,
            pending_shift_ns: 0,
        };
        let period_ns = i64::try_from(PERIOD.as_nanos()).unwrap();
        // Repeated steers while queued must clamp accumulated shift to [-period, +period].
        assert_eq!(clock.steer(7_000_000, PERIOD, true), 0);
        assert_eq!(clock.steer(7_000_000, PERIOD, true), 0);
        let (_, applied) = clock.ticked(start + PERIOD, PERIOD);
        assert_eq!(applied, period_ns);

        // Oversized negative steer while idle clamps to -period.
        let idle_applied = clock.steer(-25_000_000, PERIOD, false);
        assert_eq!(idle_applied, -period_ns);
    }
}
