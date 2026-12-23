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
