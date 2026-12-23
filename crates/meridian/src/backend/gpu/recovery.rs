use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

/// Maximum device-loss recoveries inside `RECOVERY_WINDOW` before falling back
/// to software or stopping.
pub const MAX_RECOVERIES: usize = 5;
/// Sliding window for counting consecutive device losses.
pub(super) const RECOVERY_WINDOW: Duration = Duration::from_mins(1);
/// Backoff before each consecutive recovery attempt inside the window.
pub(super) const RECOVERY_BACKOFFS: [Duration; MAX_RECOVERIES] = [
    Duration::ZERO,
    Duration::from_millis(100),
    Duration::from_millis(250),
    Duration::from_millis(500),
    Duration::from_secs(1),
];

/// What the compositor should do when the Vulkan logical device is lost.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LossAction {
    WaitUntil(Instant),
    RecoverNow { attempt: usize, software_only: bool },
    FallbackSoftware,
    Stop,
}

/// Tracks recent GPU device-loss recoveries to apply backoff and cap retries.
#[derive(Debug, Default)]
pub struct Recovery {
    attempts: VecDeque<Instant>,
    retry_at: Option<Instant>,
    software_only: bool,
    logged: bool,
}

impl Recovery {
    /// Deadline of a pending backoff wait, if any.
    pub fn retry_at(&self) -> Option<Instant> {
        self.retry_at
    }

    /// Returns true once per loss incident so warnings do not spam at refresh rate.
    pub fn take_log_once(&mut self) -> bool {
        !std::mem::replace(&mut self.logged, true)
    }

    /// Clears the pending wait after a recovery succeeds.
    pub fn on_recovered(&mut self) {
        self.retry_at = None;
        self.logged = false;
    }

    /// Schedules the next backoff after a failed recovery attempt.
    pub fn on_failure(&mut self, now: Instant) {
        self.prune(now);
        let delay = self.attempts.len().min(RECOVERY_BACKOFFS.len() - 1);
        self.retry_at = Some(now + RECOVERY_BACKOFFS[delay]);
        self.logged = false;
    }

    /// Decides whether to wait, recreate the GPU renderer, fall back to
    /// software, or stop when the logical device is lost at `now`.
    pub fn on_loss(&mut self, now: Instant, already_software: bool) -> LossAction {
        if already_software {
            self.software_only = true;
        }
        let was_waiting = if let Some(at) = self.retry_at {
            if now < at {
                return LossAction::WaitUntil(at);
            }
            self.retry_at = None;
            true
        } else {
            false
        };
        self.prune(now);
        if self.attempts.len() >= MAX_RECOVERIES {
            if !self.software_only {
                self.software_only = true;
                self.attempts.clear();
                self.logged = false;
                return LossAction::FallbackSoftware;
            }
            return LossAction::Stop;
        }
        let delay = RECOVERY_BACKOFFS[self.attempts.len()];
        if !was_waiting && !delay.is_zero() {
            let at = now + delay;
            self.retry_at = Some(at);
            return LossAction::WaitUntil(at);
        }
        self.attempts.push_back(now);
        self.logged = false;
        LossAction::RecoverNow {
            attempt: self.attempts.len(),
            software_only: self.software_only,
        }
    }

    fn prune(&mut self, now: Instant) {
        while self
            .attempts
            .front()
            .is_some_and(|&at| now.saturating_duration_since(at) >= RECOVERY_WINDOW)
        {
            self.attempts.pop_front();
        }
    }
}
