use std::{
    cell::Cell,
    io,
    os::fd::OwnedFd,
    rc::Rc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use rustix::time::{Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags, Timespec};

use crate::{Source, after, readable};

/// Arms a non-blocking `CLOCK_REALTIME` timerfd for `target` with
/// `TFD_TIMER_ABSTIME | TFD_TIMER_CANCEL_ON_SET` so wall-clock jumps wake
/// the descriptor immediately.
///
/// # Errors
///
/// Creating or arming the kernel timer descriptor failed.
pub fn realtime_timerfd(target: SystemTime) -> io::Result<OwnedFd> {
    let clock = rustix::time::timerfd_create(
        TimerfdClockId::Realtime,
        TimerfdFlags::CLOEXEC | TimerfdFlags::NONBLOCK,
    )?;
    let since_epoch = target.duration_since(UNIX_EPOCH).unwrap_or(Duration::ZERO);
    let at = Itimerspec {
        it_interval: Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        },
        // `tv_sec == 0` with `tv_nsec == 0` disarms timerfd instead of firing immediately.
        it_value: Timespec {
            tv_sec: i64::try_from(since_epoch.as_secs())
                .unwrap_or(i64::MAX)
                .max(1),
            tv_nsec: i64::from(since_epoch.subsec_nanos()),
        },
    };
    rustix::time::timerfd_settime(
        &clock,
        TimerfdTimerFlags::ABSTIME | TimerfdTimerFlags::CANCEL_ON_SET,
        &at,
    )?;
    Ok(clock)
}

/// Monotonic delay until `target`, clamped to at least one millisecond, for
/// falling back when a realtime timerfd cannot be armed.
#[must_use]
pub fn fallback_delay(now: SystemTime, target: SystemTime) -> Duration {
    target
        .duration_since(now)
        .unwrap_or(Duration::ZERO)
        .max(Duration::from_millis(1))
}

/// Calls `once` at wall-clock `target` (or if the wall clock jumps), falling
/// back to a monotonic [`after`] timer if the realtime timerfd cannot be
/// armed.
pub fn at_realtime(now: SystemTime, target: SystemTime, once: impl FnOnce() + 'static) -> Source {
    let once = Rc::new(Cell::new(Some(once)));
    match arm_realtime(target, Rc::clone(&once)) {
        Ok(source) => source,
        Err(error) => {
            tracing::warn!("cannot wait on realtime clock: {error}");
            after(fallback_delay(now, target), move || {
                if let Some(once) = once.take() {
                    once();
                }
            })
        }
    }
}

fn arm_realtime(
    target: SystemTime,
    once: Rc<Cell<Option<impl FnOnce() + 'static>>>,
) -> io::Result<Source> {
    let clock = realtime_timerfd(target)?;
    let waited = clock.try_clone()?;
    readable(waited, move || {
        // Fails with ECANCELED when the wall clock jumps.
        let _ = rustix::io::read(&clock, &mut [0; 8]);
        if let Some(once) = once.take() {
            once();
        }
        false
    })
}
