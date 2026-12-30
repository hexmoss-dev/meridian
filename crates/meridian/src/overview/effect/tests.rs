use std::time::{Duration, Instant};

use super::*;
use crate::geometry::Rectangle;

fn rect(x: f64, y: f64, w: f64, h: f64) -> Rectangle<f64, Logical> {
    Rectangle::new((x, y).into(), (w, h).into())
}

fn pose(x: f64, y: f64, w: f64, h: f64, round: f64) -> Pose {
    Pose {
        frame: rect(x, y, w, h),
        alpha: 1.0,
        round,
        rotation: 0.0,
    }
}

#[test]
fn wallpaper_breath_scales_from_1_to_1_03_and_stays_still_under_reduced_motion() {
    let closed = backdrop_pose(0.0, false);
    assert!((closed.wallpaper_scale - 1.0).abs() < 1e-9);
    assert_eq!(closed.blur_alpha, 0.0);
    assert_eq!(closed.dim_alpha, 0.0);

    let open = backdrop_pose(1.0, false);
    assert!((open.wallpaper_scale - 1.03).abs() < 1e-9);
    assert!((open.blur_alpha - 1.0).abs() < 1e-6);
    assert!((open.dim_alpha - 1.0).abs() < 1e-6);

    let reduced = backdrop_pose(1.0, true);
    assert!((reduced.wallpaper_scale - 1.0).abs() < 1e-9);
    assert!((reduced.blur_alpha - 1.0).abs() < 1e-6);
}

#[test]
fn scrub_evaluators_hit_exact_endpoints_for_all_effects_and_directions() {
    let stage = rect(48.0, 128.0, 1184.0, 520.0);
    let target = Point::from((920.0, 340.0));
    for effect in [
        MotionStyle::DepthPeel,
        MotionStyle::StackLift,
        MotionStyle::MagneticFan,
    ] {
        for direction in [Direction::Enter, Direction::Exit] {
            for is_focused in [false, true] {
                let timing = window_timing(effect, direction, 0.4, is_focused, target, stage);
                assert_eq!(scrub_channel(effect, direction, 0.0, timing), 0.0);
                assert_eq!(scrub_channel(effect, direction, 1.0, timing), 1.0);
                let mid = scrub_channel(effect, direction, 0.5, timing);
                assert!(mid > 0.0 && mid < 1.2, "{effect:?} {direction:?} mid={mid}");
                assert_eq!(scrub_lift(effect, direction, 0.0, 0.0), 0.0);
                assert_eq!(scrub_lift(effect, direction, 1.0, 1.0), 0.0);
            }
        }
    }
}

#[test]
fn depth_peel_staggers_background_windows_ahead_of_focused_and_unfurls_strip() {
    let stage = rect(48.0, 128.0, 1184.0, 520.0);
    let center = Point::from((640.0, 380.0));
    let bg_back = window_timing(
        MotionStyle::DepthPeel,
        Direction::Enter,
        0.0,
        false,
        center,
        stage,
    );
    let bg_mid = window_timing(
        MotionStyle::DepthPeel,
        Direction::Enter,
        0.5,
        false,
        center,
        stage,
    );
    let focused = window_timing(
        MotionStyle::DepthPeel,
        Direction::Enter,
        1.0,
        true,
        center,
        stage,
    );
    assert!(bg_back.delay < bg_mid.delay && bg_mid.delay < focused.delay);

    let start = compose_strip_pose(MotionStyle::DepthPeel, 0, 4, 0.0, false);
    assert!(
        start.offset_y < -40.0,
        "strip must unfurl from behind top bar"
    );
    assert_eq!(start.alpha, 0.0);
    let settled = compose_strip_pose(MotionStyle::DepthPeel, 0, 4, 1.0, false);
    assert_eq!(settled, StripPose::IDENTITY);
}

#[test]
fn stack_lift_pops_off_plane_on_enter_and_dives_focused_first_on_exit() {
    let now = Instant::now();
    let lift = Channel::stack_lift_impulse(1.0, now);
    assert!((lift.value(now) - 0.0).abs() < 1e-6);
    let peak = lift.value(now + Duration::from_millis(60));
    assert!(
        peak > 0.95 && peak < 1.05,
        "expected ~1.0 pop peak, got {peak}"
    );
    // Impulse must settle within StackLift enter window_timing (~650 ms) so
    // Overview interaction never locks after visual settle.
    assert!(lift.done(now + Duration::from_millis(650)));
    assert_eq!(lift.value(now + Duration::from_millis(650)), 0.0);

    let stage = rect(48.0, 128.0, 1184.0, 520.0);
    let here = pose(200.0, 150.0, 500.0, 400.0, 1.0);
    let placed = pose(100.0, 200.0, 360.0, 288.0, 1.0);
    let popped = compose_window_pose(
        WindowPoseContext {
            effect: MotionStyle::StackLift,
            direction: Direction::Enter,
            z_norm: 0.5,
            is_focused: false,
            stage,
            reduced: false,
        },
        here,
        placed,
        0.05,
        peak,
    );
    assert!(
        popped.frame.loc.y < here.frame.loc.y - 4.0,
        "expected vertical detach lift during pop: {:?}",
        popped.frame
    );
    assert!(popped.frame.size.w > here.frame.size.w);
    assert_eq!(popped.rotation, 0.0);

    let focused_exit = window_timing(
        MotionStyle::StackLift,
        Direction::Exit,
        1.0,
        true,
        Point::from((640.0, 380.0)),
        stage,
    );
    let other_exit = window_timing(
        MotionStyle::StackLift,
        Direction::Exit,
        0.5,
        false,
        Point::from((640.0, 380.0)),
        stage,
    );
    assert_eq!(focused_exit.delay, 0.0);
    assert!(other_exit.delay > focused_exit.delay);
}

#[test]
fn magnetic_fan_tilts_mid_flight_within_2_5_deg_and_zeroes_at_endpoints() {
    let stage = rect(48.0, 128.0, 1184.0, 520.0);
    let here = pose(120.0, 100.0, 520.0, 400.0, 1.0);
    let placed = pose(860.0, 210.0, 340.0, 260.0, 1.0);
    let ctx = WindowPoseContext {
        effect: MotionStyle::MagneticFan,
        direction: Direction::Enter,
        z_norm: 0.25,
        is_focused: false,
        stage,
        reduced: false,
    };

    let at_zero = compose_window_pose(ctx, here, placed, 0.0, 0.0);
    assert_eq!(at_zero.rotation, 0.0);
    assert_eq!(at_zero.frame, here.frame);

    let mid = compose_window_pose(
        WindowPoseContext {
            effect: MotionStyle::MagneticFan,
            direction: Direction::Enter,
            z_norm: 0.25,
            is_focused: false,
            stage,
            reduced: false,
        },
        here,
        placed,
        0.5,
        0.0,
    );
    let deg = mid.rotation.to_degrees().abs();
    assert!(
        deg > 1.0 && deg <= 2.5 + 1e-6,
        "unexpected fan tilt {deg} deg"
    );

    let overshoot = compose_window_pose(
        WindowPoseContext {
            effect: MotionStyle::MagneticFan,
            direction: Direction::Enter,
            z_norm: 0.25,
            is_focused: false,
            stage,
            reduced: false,
        },
        here,
        placed,
        1.015,
        0.0,
    );
    assert!(
        overshoot.rotation * mid.rotation < 0.0,
        "overshoot tail should counter-tilt through zero: mid={} overshoot={}",
        mid.rotation,
        overshoot.rotation
    );

    let at_one = compose_window_pose(
        WindowPoseContext {
            effect: MotionStyle::MagneticFan,
            direction: Direction::Enter,
            z_norm: 0.25,
            is_focused: false,
            stage,
            reduced: false,
        },
        here,
        placed,
        1.0,
        0.0,
    );
    assert_eq!(at_one.rotation, 0.0);
    assert_eq!(at_one.frame, placed.frame);
}

#[test]
fn infinite_speed_snaps_all_channels_immediately() {
    let now = Instant::now();
    let timing = ChannelTiming {
        delay: 0.125,
        spring: Spring::damped(0.42, 0.72),
    };
    let snapped = Channel::launch(0.0, 0.0, 1.0, timing, f64::INFINITY, now);
    assert!(snapped.done(now));
    assert_eq!(snapped.value(now), 1.0);
    assert_eq!(snapped.velocity(now), 0.0);

    let lift = Channel::stack_lift_impulse(f64::INFINITY, now);
    assert!(lift.done(now));
    assert_eq!(lift.value(now), 0.0);
}

#[test]
fn scrub_channel_tracks_travel_proportionally_without_front_loading_or_slope_spike() {
    let stage = rect(48.0, 128.0, 1184.0, 520.0);
    let target = Point::from((920.0, 340.0));
    for effect in [
        MotionStyle::DepthPeel,
        MotionStyle::StackLift,
        MotionStyle::MagneticFan,
    ] {
        let veil = veil_timing(effect);
        for direction in [Direction::Enter, Direction::Exit] {
            let at_20 = scrub_channel(effect, direction, 0.20, veil);
            assert!(
                (at_20 - 0.20).abs() <= 0.05,
                "{effect:?} {direction:?} veil at u=0.20 must track finger travel proportionally, got {at_20:.3}"
            );
            let blur_20 = backdrop_pose(at_20, false).blur_alpha;
            assert!(
                blur_20 <= 0.20,
                "{effect:?} {direction:?} blur_alpha at u=0.20 must not flash high, got {blur_20:.3}"
            );
            let at_50 = scrub_channel(effect, direction, 0.50, veil);
            assert!(
                (at_50 - 0.50).abs() <= 0.05,
                "{effect:?} {direction:?} veil at u=0.50 must sit near midpoint, got {at_50:.3}"
            );

            for is_focused in [false, true] {
                let win = window_timing(effect, direction, 0.4, is_focused, target, stage);
                for step in 1..50 {
                    let u = f64::from(step) / 50.0;
                    let slope = scrub_slope(effect, direction, u, win);
                    assert!(
                        (0.0..=1.6).contains(&slope),
                        "{effect:?} {direction:?} focused={is_focused} slope at u={u:.2} must stay bounded (<= 1.6x), got {slope:.3}"
                    );
                }
            }
        }
    }
}
