use std::time::{Duration, Instant};

use meridian_canvas::Curve;
use meridian_motion::Spring;

use super::speed;
use crate::tree::Glide;

#[test]
fn fling_speed_uses_latest_window_and_drops_after_pause() {
    let start = Instant::now();
    // Slow drag for 60 ms followed by a fast 30 ms flick upward (-30 px in 30 ms = 1000 px/s).
    let recent = [
        (start, 200.0),
        (start + Duration::from_millis(60), 194.0),
        (start + Duration::from_millis(75), 179.0),
        (start + Duration::from_millis(90), 164.0),
    ];
    let lift = start + Duration::from_millis(95);
    let fast = speed(&recent, lift);
    assert!(
        (fast - 1000.0).abs() < 1.0,
        "expected ~1000 px/s from last 30 ms, got {fast}"
    );
    // Pausing > 42 ms before lifting yields zero fling speed.
    assert!(speed(&recent, start + Duration::from_millis(145)).abs() < 1e-6);
}

#[test]
fn glide_state_tracks_pace_and_carries_running_velocity() {
    let now = Instant::now();
    let fast = Glide {
        from: 0.0,
        to: 200.0,
        velocity: None,
        carried: 0.0,
        pace: 2.0,
        style: meridian_motion::MotionStyle::DepthPeel,
        curve: Curve::Spring {
            response: Spring::QUICK.response as f32,
        },
        since: now,
        cookie: None,
    };
    let normal = Glide { pace: 1.0, ..fast };
    let t = now + Duration::from_millis(50);
    let (fast_at, fast_vel) = fast.state(t);
    let (normal_at, _) = normal.state(t);
    assert!(
        fast_at > normal_at + 10.0,
        "higher pace should advance further: fast={fast_at}, normal={normal_at}"
    );
    assert!(
        fast_vel > 100.0,
        "mid-spring should have positive velocity: {fast_vel}"
    );

    // Interrupting with carried velocity keeps moving faster than starting from rest.
    let chained = Glide {
        from: fast_at,
        to: 400.0,
        velocity: None,
        carried: fast_vel,
        pace: 2.0,
        style: fast.style,
        curve: fast.curve,
        since: t,
        cookie: None,
    };
    let zero_vel = Glide {
        carried: 0.0,
        ..chained
    };
    let t2 = t + Duration::from_millis(20);
    assert!(
        chained.at(t2) > zero_vel.at(t2) + 5.0,
        "carried velocity should avoid mid-wheel stall: chained={}, zero={}",
        chained.at(t2),
        zero_vel.at(t2)
    );
}

#[test]
fn glide_follows_motion_style_damping_for_carousel_and_scroll_springs() {
    use meridian_motion::MotionStyle;

    let now = Instant::now();
    let make = |style: MotionStyle| Glide {
        from: 0.0,
        to: 300.0,
        velocity: None,
        carried: 0.0,
        pace: 1.0,
        style,
        curve: Curve::Spring {
            response: Spring::SMOOTH.response as f32,
        },
        since: now,
        cookie: None,
    };
    let dp = make(MotionStyle::DepthPeel);
    let mf = make(MotionStyle::MagneticFan);
    let sl = make(MotionStyle::StackLift);

    let peak = |glide: Glide| {
        (1..=120)
            .map(|step| glide.at(now + Duration::from_millis(step * 10)))
            .fold(0.0_f32, f32::max)
    };
    let dp_peak = peak(dp);
    let mf_peak = peak(mf);
    let sl_peak = peak(sl);
    assert!(
        dp_peak <= 300.1,
        "DepthPeel glide stays critically damped without overshoot: {dp_peak}"
    );
    assert!(
        mf_peak > 303.0,
        "MagneticFan glide overshoots past target on underdamped spring: {mf_peak}"
    );
    assert!(
        sl_peak <= mf_peak,
        "StackLift glide settles crisper than MagneticFan: sl={sl_peak}, mf={mf_peak}"
    );
}
