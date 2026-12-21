//! Meridian's own animations run on the springs the compositor's do, at
//! the speed set in the motion settings: what is timed here instead is at
//! speed 1.

use std::time::{Duration, Instant};

use meridian_config::groups::Motion;
use meridian_motion::{Animated, Spring};

/// Whether spatial motion (bounces, staggered slides) plays under the current
/// settings.
pub fn spatial_enabled() -> bool {
    spatial_enabled_for(&crate::config::get())
}

pub(crate) fn spatial_enabled_for(motion: &Motion) -> bool {
    motion.animations && !motion.reduced_motion
}

/// How long what goes on `spring` still shows: next to nothing of it is
/// left once its response is up, or zero when animations are turned off.
pub fn lingers(spring: Spring) -> Duration {
    lingers_for(&crate::config::get(), spring)
}

pub(crate) fn lingers_for(motion: &Motion, spring: Spring) -> Duration {
    if !motion.animations {
        return Duration::ZERO;
    }
    Duration::from_secs_f64(spring.at_speed(motion.speed).response)
}

/// How long a transition on `spring` takes to come to rest at the configured
/// animation speed, or zero when animations are turned off.
pub fn settles(spring: Spring) -> Duration {
    settles_for(&crate::config::get(), spring)
}

pub(crate) fn settles_for(motion: &Motion, spring: Spring) -> Duration {
    if !motion.animations {
        return Duration::ZERO;
    }
    let now = Instant::now();
    let fade = Animated::at(1.0).toward(0.0, spring.at_speed(motion.speed), now);
    fade.ends().saturating_duration_since(now)
}

pub(crate) fn at_speed_for(motion: &Motion, msec: u32) -> u32 {
    (f64::from(msec) / motion.speed.max(0.01)).round() as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lingers_and_settles_return_zero_when_animations_are_disabled() {
        let off = Motion {
            animations: false,
            ..Motion::default()
        };
        assert_eq!(lingers_for(&off, Spring::QUICK), Duration::ZERO);
        assert_eq!(lingers_for(&off, Spring::SWIFT), Duration::ZERO);
        assert_eq!(settles_for(&off, Spring::QUICK), Duration::ZERO);
        assert_eq!(settles_for(&off, Spring::SWIFT), Duration::ZERO);
    }

    #[test]
    fn settles_exceeds_lingers_and_scales_with_speed() {
        let normal = Motion::default();
        let fast = Motion {
            speed: 2.0,
            ..Motion::default()
        };
        let linger = lingers_for(&normal, Spring::SWIFT);
        let settle = settles_for(&normal, Spring::SWIFT);
        assert!(settle > linger);
        assert!(lingers_for(&fast, Spring::SWIFT) < linger);
        assert!(settles_for(&fast, Spring::SWIFT) < settle);
    }

    #[test]
    fn spatial_enabled_requires_animations_and_no_reduced_motion() {
        assert!(spatial_enabled_for(&Motion::default()));
        assert!(!spatial_enabled_for(&Motion {
            animations: false,
            reduced_motion: false,
            ..Motion::default()
        }));
        assert!(!spatial_enabled_for(&Motion {
            animations: true,
            reduced_motion: true,
            ..Motion::default()
        }));
        assert!(!spatial_enabled_for(&Motion {
            animations: false,
            reduced_motion: true,
            ..Motion::default()
        }));
    }
}
