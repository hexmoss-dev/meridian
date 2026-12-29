use std::time::{Duration, Instant};

use super::{
    HeldLens, LensMotion, TAB_TEAR_OFF_Y, crossed_tear_off, in_bar_tab_x, scrub_segment_at,
    scrub_thumb_x, target_stretch,
};
use meridian_style::{Choices, Style};

#[test]
fn target_stretch_is_bounded_monotonic_and_safe_on_non_finite() {
    assert_eq!(target_stretch(0.0), 0.0);
    assert_eq!(target_stretch(f32::NAN), 0.0);
    assert_eq!(target_stretch(f32::INFINITY), 0.0);
    let slow = target_stretch(250.0);
    let fast = target_stretch(1500.0);
    let extreme = target_stretch(50_000.0);
    assert!(slow > 0.1 && slow < fast);
    assert!(fast < extreme && extreme <= 1.0);
    assert!((target_stretch(-900.0) - target_stretch(900.0)).abs() < 1e-6);
}

#[test]
fn lens_motion_damps_velocity_stretch_and_relaxes_when_pointer_stops() {
    let t0 = Instant::now();
    let mut motion = LensMotion::new(0.0, t0);
    assert_eq!(motion.quantized(), 0);

    let step1 = motion.moved(40.0, t0 + Duration::from_millis(16));
    let step2 = motion.moved(90.0, t0 + Duration::from_millis(32));
    assert!(step1 > 0 && step2 > step1 && step2 <= 1000);

    // Holding pointer still lets the spring relax back toward zero.
    let mut relaxed = step2;
    for frame in 1..=12 {
        relaxed = motion.moved(90.0, t0 + Duration::from_millis(32 + frame * 16));
    }
    assert!(
        relaxed < step2 / 2,
        "spring must relax stretch when velocity drops to zero: peak={step2}, relaxed={relaxed}"
    );

    let mut fan = LensMotion::with_style(0.0, t0, meridian_motion::MotionStyle::MagneticFan);
    let mut lift = LensMotion::with_style(0.0, t0, meridian_motion::MotionStyle::StackLift);
    let fan_step = fan.moved(90.0, t0 + Duration::from_millis(16));
    let lift_step = lift.moved(90.0, t0 + Duration::from_millis(16));
    assert!(fan_step > 0 && lift_step > 0 && fan_step <= 1000 && lift_step <= 1000);
}

#[test]
fn held_lens_constructors_respect_app_glass_and_shell_slider_flags() {
    let on = Style::new(Choices {
        app: true,
        glass: true,
        glass_apps: true,
        ..Choices::default()
    });
    let off = Style::new(Choices {
        app: true,
        glass: true,
        glass_apps: false,
        ..Choices::default()
    });
    let master_off = Style::new(Choices {
        app: true,
        glass: false,
        glass_apps: true,
        ..Choices::default()
    });
    let shell_on = Style::new(Choices {
        app: false,
        glass: true,
        glass_apps: false,
        ..Choices::default()
    });
    let shell_off = Style::new(Choices {
        app: false,
        glass: false,
        glass_apps: true,
        ..Choices::default()
    });

    let slider_lens = HeldLens::slider_thumb(&on).expect("slider lens when app_glass on");
    assert_eq!(slider_lens.glass.frost, 0);
    assert!(!slider_lens.glass.behind_window);
    assert!(
        slider_lens.lift_scale.0 > slider_lens.lift_scale.1 + 0.25,
        "held slider thumb lens should form an elongated horizontal capsule: {:?}",
        slider_lens.lift_scale
    );
    let level_lens = HeldLens::level_pill(&on).expect("level lens when app_glass on");
    assert_eq!(level_lens.glass.frost, 0);
    assert!(HeldLens::slider_thumb(&shell_on).is_some());
    let switch_lens = HeldLens::switch_thumb(&on, true).expect("switch lens when app_glass on");
    assert_eq!(switch_lens.glass.frost, 0);
    let toggle_lens = HeldLens::toggle_pill(&on, 1).expect("toggle lens when app_glass on");
    assert_eq!(toggle_lens.glass.frost, 0);

    assert!(HeldLens::level_pill(&shell_on).is_none());
    assert!(HeldLens::switch_thumb(&shell_on, true).is_none());
    assert!(HeldLens::toggle_pill(&shell_on, 1).is_none());

    for disabled in [&off, &master_off, &shell_off] {
        assert!(HeldLens::slider_thumb(disabled).is_none());
        assert!(HeldLens::level_pill(disabled).is_none());
        assert!(HeldLens::switch_thumb(disabled, true).is_none());
        assert!(HeldLens::toggle_pill(disabled, 1).is_none());
    }
}

#[test]
fn scrub_and_in_bar_tab_geometry_clamp_and_detect_tear_off() {
    let slots = [(0.0, 90.0), (94.0, 90.0), (188.0, 90.0)];
    assert_eq!(scrub_segment_at(-10.0, &slots), Some(0));
    assert_eq!(scrub_segment_at(45.0, &slots), Some(0));
    assert_eq!(scrub_segment_at(120.0, &slots), Some(1));
    assert_eq!(scrub_segment_at(240.0, &slots), Some(2));
    assert_eq!(scrub_segment_at(400.0, &slots), Some(2));

    assert_eq!(scrub_thumb_x(-20.0, 10.0, 278.0, 90.0), 0.0);
    assert_eq!(scrub_thumb_x(400.0, 10.0, 278.0, 90.0), 188.0);
    assert_eq!(in_bar_tab_x(-10.0, 20.0, 360.0, 120.0), 0.0);
    assert_eq!(in_bar_tab_x(500.0, 20.0, 360.0, 120.0), 240.0);

    assert!(!crossed_tear_off(20.0, 0.0, 34.0, TAB_TEAR_OFF_Y));
    assert!(!crossed_tear_off(70.0, 0.0, 34.0, TAB_TEAR_OFF_Y));
    assert!(crossed_tear_off(80.0, 0.0, 34.0, TAB_TEAR_OFF_Y));
    assert!(crossed_tear_off(-45.0, 0.0, 34.0, TAB_TEAR_OFF_Y));
}

#[test]
fn held_lens_parameters_differ_across_motion_presets() {
    use meridian_motion::MotionStyle;

    let style_for = |motion_style: MotionStyle| {
        Style::new(Choices {
            app: true,
            glass: true,
            glass_apps: true,
            motion_style,
            ..Choices::default()
        })
    };
    let dp = style_for(MotionStyle::DepthPeel);
    let mf = style_for(MotionStyle::MagneticFan);
    let sl = style_for(MotionStyle::StackLift);

    let dp_slider = HeldLens::slider_thumb(&dp).expect("DepthPeel slider lens");
    let mf_slider = HeldLens::slider_thumb(&mf).expect("MagneticFan slider lens");
    let sl_slider = HeldLens::slider_thumb(&sl).expect("StackLift slider lens");
    assert_eq!(dp_slider.lift_y, 0.0);
    assert!(mf_slider.max_stretch_x > dp_slider.max_stretch_x);
    assert!(sl_slider.lift_y < -2.0);
    assert_eq!(sl_slider.shadow, dp_slider.shadow);

    let dp_sw = HeldLens::switch_thumb(&dp, true).expect("DepthPeel switch lens");
    let mf_sw = HeldLens::switch_thumb(&mf, true).expect("MagneticFan switch lens");
    let sl_sw = HeldLens::switch_thumb(&sl, true).expect("StackLift switch lens");
    assert!(mf_sw.max_stretch_x > dp_sw.max_stretch_x);
    assert!(sl_sw.lift_y < -1.0);
    assert_eq!(sl_sw.shadow, dp_sw.shadow);

    let dp_tog = HeldLens::toggle_pill(&dp, 0).expect("DepthPeel toggle lens");
    let mf_tog = HeldLens::toggle_pill(&mf, 0).expect("MagneticFan toggle lens");
    let sl_tog = HeldLens::toggle_pill(&sl, 0).expect("StackLift toggle lens");
    assert!(mf_tog.max_stretch_x > dp_tog.max_stretch_x);
    assert!(sl_tog.lift_y < -1.0);
    assert_eq!(sl_tog.shadow, dp_tog.shadow);
}

#[test]
fn lens_motion_tick_relaxes_stationary_hold_to_zero_and_honors_pace_speed() {
    use crate::draw::Pace;
    use meridian_motion::MotionStyle;

    let t0 = Instant::now();
    // Unmoved press needs no idle timer ticks.
    let mut idle = LensMotion::with_pace(0.0, t0, Pace::default());
    assert!(!idle.tick(t0 + Duration::from_millis(16)));
    assert_eq!(idle.quantized(), 0);

    // Dragging then stopping without further pointer events decays back to 0 via tick().
    let mut held = LensMotion::with_pace(0.0, t0, Pace::default());
    let peak = held.moved(120.0, t0 + Duration::from_millis(16));
    assert!(peak > 100, "drag should build stretch: {peak}");
    let mut now = t0 + Duration::from_millis(16);
    let mut settled = false;
    for _ in 0..40 {
        now += Duration::from_millis(16);
        if !held.tick(now) {
            settled = true;
            break;
        }
    }
    assert!(
        settled && held.quantized() == 0,
        "stationary tick must relax stretch to 0 and stop scheduling ticks: settled={settled}, stretch={}",
        held.quantized()
    );

    // Higher pace speed advances faster; reduced motion snaps immediately.
    let mut normal = LensMotion::with_pace(
        0.0,
        t0,
        Pace {
            speed: 1.0,
            reduced: false,
            style: MotionStyle::DepthPeel,
        },
    );
    let mut fast = LensMotion::with_pace(
        0.0,
        t0,
        Pace {
            speed: 2.5,
            reduced: false,
            style: MotionStyle::DepthPeel,
        },
    );
    let mut reduced = LensMotion::with_pace(
        0.0,
        t0,
        Pace {
            speed: 1.0,
            reduced: true,
            style: MotionStyle::MagneticFan,
        },
    );
    let n1 = normal.moved(60.0, t0 + Duration::from_millis(16));
    let f1 = fast.moved(60.0, t0 + Duration::from_millis(16));
    let r1 = reduced.moved(60.0, t0 + Duration::from_millis(16));
    assert!(
        f1 > n1 && r1 >= f1,
        "faster pace must approach target sooner and reduced motion must snap: normal={n1}, fast={f1}, reduced={r1}"
    );
}
