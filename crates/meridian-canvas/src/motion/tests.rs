use super::*;
use crate::{Animation, Channel, Curve};

#[test]
fn follow_guards_non_finite_and_negative_ago() {
    let now = Instant::now();
    for ago in [f32::NAN, f32::INFINITY, -1.0] {
        let follow = Animation {
            node: crate::NodeId(std::num::NonZeroU32::new(1).expect("non-zero")),
            channel: Channel::Translation,
            target: [10.0, 0.0, 0.0, 0.0],
            velocity: None,
            curve: Curve::Follow { ago },
            cookie: 0,
        };
        let mut motion = Motion::new(&follow, [0.0; 4], [0.0; 4], now, 1.0);
        assert!(motion.amend(&follow, now));
    }
}

#[test]
fn follow_hand_collapses_duplicate_timestamps_and_stays_finite() {
    let t0 = Instant::now();
    let t1 = t0 + Duration::from_millis(16);
    let mut hand = Hand::new(t0, [0.0, 0.0, 0.0, 0.0]);
    hand.push(t1, [160.0, 0.0, 0.0, 0.0]);
    hand.push(t1, [160.0, 0.0, 0.0, 0.0]);

    assert_eq!(hand.count, 2, "duplicate timestamp must replace in place");
    assert!(
        hand.velocity()[0] > 1000.0,
        "duplicate timestamp must not zero out velocity: {:?}",
        hand.velocity()
    );
    let sampled = hand
        .at(t1 + Duration::from_millis(4))
        .expect("follow sample remains active");
    assert!(
        sampled.iter().all(|v| v.is_finite()),
        "sampled channels must be finite: {sampled:?}"
    );
}

fn test_anim(channel: Channel, target: [f32; 4], curve: Curve) -> Animation {
    Animation {
        node: crate::NodeId(std::num::NonZeroU32::new(1).expect("non-zero")),
        channel,
        target,
        velocity: None,
        curve,
        cookie: 0,
    }
}

fn max_value_across(motion: &Motion, t0: Instant, steps: u64, channel_idx: usize) -> f32 {
    (0..=steps)
        .map(|step| motion.value(t0 + Duration::from_millis(step * 5))[channel_idx])
        .fold(f32::NEG_INFINITY, f32::max)
}

#[test]
fn spatial_channels_follow_preset_damping_while_non_spatial_stay_critically_damped() {
    let t0 = Instant::now();
    let smooth = Curve::Spring { response: 0.4 };

    for channel in [
        Channel::Translation,
        Channel::Scale,
        Channel::Turn,
        Channel::Bounds,
    ] {
        let anim = test_anim(channel, [100.0, 100.0, 100.0, 100.0], smooth);
        let depth =
            Motion::new_with_style(&anim, [0.0; 4], [0.0; 4], t0, 1.0, MotionStyle::DepthPeel);
        let fan =
            Motion::new_with_style(&anim, [0.0; 4], [0.0; 4], t0, 1.0, MotionStyle::MagneticFan);
        let lift =
            Motion::new_with_style(&anim, [0.0; 4], [0.0; 4], t0, 1.0, MotionStyle::StackLift);

        let depth_peak = max_value_across(&depth, t0, 200, 0);
        let fan_peak = max_value_across(&fan, t0, 200, 0);
        let lift_peak = max_value_across(&lift, t0, 200, 0);

        assert!(
            depth_peak <= 100.001,
            "{channel:?}: DepthPeel must not overshoot: {depth_peak}"
        );
        assert!(
            fan_peak > 101.5,
            "{channel:?}: MagneticFan must visibly overshoot on spatial channels: {fan_peak}"
        );
        assert!(
            lift_peak <= fan_peak
                && lift.ends().expect("lift end") < depth.ends().expect("depth end"),
            "{channel:?}: StackLift must settle crisper than DepthPeel without MagneticFan bounce: lift_peak={lift_peak}, fan_peak={fan_peak}"
        );
    }

    for channel in [
        Channel::Opacity,
        Channel::Color,
        Channel::Radii,
        Channel::BorderColor,
        Channel::BottomColor,
    ] {
        let target = if channel == Channel::Radii {
            [24.0; 4]
        } else {
            [1.0; 4]
        };
        let anim = test_anim(channel, target, smooth);
        for style in MotionStyle::ALL {
            let motion = Motion::new_with_style(&anim, [0.0; 4], [0.0; 4], t0, 1.0, style);
            let peak = max_value_across(&motion, t0, 200, 0);
            assert!(
                peak <= target[0] + 1e-4,
                "{channel:?} under {style:?} must remain critically damped with zero overshoot: peak={peak}"
            );
        }
    }
}

#[test]
fn reduced_motion_infinite_pace_snaps_all_curves_and_scale_clamps_non_negative() {
    let t0 = Instant::now();
    let curves = [
        Curve::Spring { response: 0.4 },
        Curve::Leap {
            height: [0.0, -12.0, 0.0, 0.0],
            period: 0.4,
            leaps: 1,
        },
        Curve::Shake {
            swing: [12.0, 0.0, 0.0, 0.0],
        },
        Curve::Decay { rate: 3.0 },
    ];
    for curve in curves {
        let anim = test_anim(Channel::Translation, [40.0, 20.0, 0.0, 0.0], curve);
        for style in MotionStyle::ALL {
            let motion =
                Motion::new_with_style(&anim, [0.0; 4], [0.0; 4], t0, f64::INFINITY, style);
            assert!(
                motion.done(t0),
                "{curve:?} under {style:?} must snap immediately"
            );
            assert_eq!(motion.value(t0), [40.0, 20.0, 0.0, 0.0]);
        }
    }

    let mut scale_anim = test_anim(
        Channel::Scale,
        [0.1, 0.1, 0.0, 0.0],
        Curve::Spring { response: 0.3 },
    );
    scale_anim.velocity = Some([-50.0, -50.0, 0.0, 0.0]);
    let motion = Motion::new_with_style(
        &scale_anim,
        [0.1, 0.1, 0.0, 0.0],
        [0.0; 4],
        t0,
        1.0,
        MotionStyle::MagneticFan,
    );
    for step in 0..100 {
        let val = motion.value(t0 + Duration::from_millis(step * 4));
        assert!(
            val[0] >= 0.0 && val[1] >= 0.0,
            "scale must never invert below zero: {val:?}"
        );
    }
}

#[test]
fn bounds_channel_clamps_size_preserves_negative_origin_and_critically_damps_collapse() {
    let t0 = Instant::now();

    // Negative x/y bleed is preserved while negative velocity on width/height clamps >= 0.
    let mut anim = test_anim(
        Channel::Bounds,
        [-12.0, -8.0, 20.0, 10.0],
        Curve::Spring { response: 0.3 },
    );
    anim.velocity = Some([0.0, 0.0, -800.0, -800.0]);
    let bleed = Motion::new_with_style(
        &anim,
        [-12.0, -8.0, 20.0, 10.0],
        [0.0; 4],
        t0,
        1.0,
        MotionStyle::MagneticFan,
    );
    for step in 0..100 {
        let val = bleed.value(t0 + Duration::from_millis(step * 4));
        assert!(
            (val[0] + 12.0).abs() < 1e-4 && (val[1] + 8.0).abs() < 1e-4,
            "negative bounds origin bleed must be preserved: {val:?}"
        );
        assert!(
            val[2] >= 0.0 && val[3] >= 0.0,
            "bounds width and height must stay non-negative: {val:?}"
        );
    }

    // Collapsing height H -> 0 stays critically damped (monotonic, zero positive rebound).
    let collapse = test_anim(
        Channel::Bounds,
        [0.0, 0.0, 200.0, 0.0],
        Curve::Spring { response: 0.3 },
    );
    for style in [MotionStyle::MagneticFan, MotionStyle::StackLift] {
        let motion = Motion::new_with_style(
            &collapse,
            [0.0, 0.0, 200.0, 120.0],
            [0.0; 4],
            t0,
            1.0,
            style,
        );
        let mut prev = 120.0_f32;
        for step in 1..=200 {
            let h = motion.value(t0 + Duration::from_millis(step * 5))[3];
            assert!(
                h >= 0.0 && h <= prev + 1e-4,
                "{style:?} collapsing bounds must decrease monotonically without rebound: prev={prev}, h={h} at step {step}"
            );
            prev = h;
        }
        assert!(prev <= 1e-3, "{style:?} collapse must settle at 0: {prev}");
    }
}
