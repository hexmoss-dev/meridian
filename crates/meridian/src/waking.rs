//! Whether the machine just woke: the time it spends asleep counts on the
//! boot clock and not on the monotonic one input is stamped with, so the
//! gap between the two grows by each sleep.

use std::time::Duration;

use rustix::time::{ClockId, clock_gettime};

use crate::seat::events::InputTime;

/// How long after waking a press of the power button is still the one
/// that woke the machine.
const WAKING: Duration = Duration::from_secs(2);
const SLEPT: Duration = Duration::from_millis(50);

#[derive(Default)]
pub struct Waking {
    /// How long the machine had slept since it booted, first looked at
    /// and as of each wake since.
    asleep: Option<Duration>,
    woke: Option<InputTime>,
}

impl Waking {
    /// Notes a sleep that ended since the last look.
    pub fn look(&mut self) {
        // The boot clock read first: a pause between the reads only makes
        // the gap look smaller.
        let boot = duration(clock_gettime(ClockId::Boottime));
        let now = InputTime::now();
        self.looked(
            boot.saturating_sub(Duration::from_micros(now.micros())),
            now,
        );
    }

    fn looked(&mut self, asleep: Duration, now: InputTime) {
        match self.asleep {
            None => self.asleep = Some(asleep),
            Some(before) if asleep > before + SLEPT => {
                self.woke = Some(now);
                self.asleep = Some(asleep);
            }
            Some(_) => {}
        }
    }

    /// Records a resume reported by logind so subsequent idle polls do not
    /// misclassify a later power press as the waking press.
    pub fn resumed(&mut self, now: InputTime) {
        let boot = duration(clock_gettime(ClockId::Boottime));
        self.record_resume(
            boot.saturating_sub(Duration::from_micros(now.micros())),
            now,
        );
    }

    fn record_resume(&mut self, asleep: Duration, now: InputTime) {
        self.asleep = Some(asleep);
        self.woke = Some(now);
    }

    /// Ends the post-wake grace window once non-power input wakes the screen.
    pub fn clear_wake(&mut self) {
        self.woke = None;
    }

    /// Whether input at `time` came as the machine woke.
    pub fn woke_by(&mut self, time: InputTime) -> bool {
        self.look();
        self.waking_at(time)
    }

    fn waking_at(&self, time: InputTime) -> bool {
        self.woke.is_some_and(|woke| {
            Duration::from_micros(time.micros().saturating_sub(woke.micros())) < WAKING
        })
    }
}

fn duration(time: rustix::time::Timespec) -> Duration {
    Duration::new(
        time.tv_sec.unsigned_abs(),
        time.tv_nsec.unsigned_abs() as u32,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOOTED: Duration = Duration::ZERO;

    fn at(seconds: u64) -> InputTime {
        InputTime::from_micros(seconds * 1_000_000)
    }

    #[test]
    fn a_press_as_the_machine_wakes_woke_it_and_one_later_did_not() {
        let mut waking = Waking::default();
        waking.looked(BOOTED, at(10));
        waking.looked(BOOTED, at(11));
        assert!(!waking.waking_at(at(11)));
        let slept = BOOTED + Duration::from_mins(10);
        waking.looked(slept, at(12));
        assert!(waking.waking_at(at(12)), "the waking press");
        waking.looked(slept, at(13));
        assert!(waking.waking_at(at(13)), "still waking");
        waking.looked(slept, at(15));
        assert!(!waking.waking_at(at(15)), "awake by then");
    }

    #[test]
    fn a_press_stamped_before_the_wake_was_seen_woke_it() {
        let mut waking = Waking::default();
        waking.looked(BOOTED, at(10));
        waking.looked(BOOTED + Duration::from_mins(1), at(12));
        assert!(waking.waking_at(at(11)));
    }

    #[test]
    fn the_clocks_read_apart_are_no_wake() {
        let mut waking = Waking::default();
        waking.looked(BOOTED, at(10));
        waking.looked(BOOTED + Duration::from_micros(3), at(11));
        assert!(!waking.waking_at(at(11)));
    }

    #[test]
    fn a_sleep_before_the_session_started_is_no_wake() {
        let mut waking = Waking::default();
        waking.looked(BOOTED + Duration::from_mins(1), at(100));
        assert!(!waking.waking_at(at(100)));
    }

    #[test]
    fn record_resume_advances_baseline_so_later_power_press_is_not_swallowed() {
        let mut waking = Waking::default();
        waking.looked(BOOTED, at(10));
        let slept = BOOTED + Duration::from_mins(5);
        waking.record_resume(slept, at(12));
        assert!(waking.waking_at(at(13)));
        waking.looked(slept, at(20));
        assert!(!waking.waking_at(at(20)));
    }

    #[test]
    fn clear_wake_allows_immediate_power_press_after_non_power_wake() {
        let mut waking = Waking::default();
        waking.looked(BOOTED, at(10));
        let slept = BOOTED + Duration::from_mins(5);
        waking.record_resume(slept, at(12));
        assert!(waking.waking_at(at(12)));
        waking.clear_wake();
        waking.looked(slept, at(13));
        assert!(!waking.waking_at(at(13)));
    }
}
