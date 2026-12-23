use std::time::Duration;

use super::*;
use crate::{
    geometry::{Size, Transform},
    outputs::{Mode, PhysicalProperties, Subpixel},
    seat::events::{Axis, InputTime},
};

fn make_output(
    name: &str,
    loc: (i32, i32),
    mode_size: (i32, i32),
    scale: f64,
    transform: Transform,
) -> Output {
    let output = Output::new(
        name.to_owned(),
        PhysicalProperties {
            size: Size::default(),
            subpixel: Subpixel::Unknown,
            make: String::new(),
            model: String::new(),
            serial_number: String::new(),
        },
    );
    output.change_current_state(
        Some(Mode {
            size: mode_size.into(),
            refresh: 60_000,
        }),
        Some(transform),
        Some(scale),
        Some(loc.into()),
    );
    output
}

fn wheel(down_v120: i32) -> AxisFrame {
    AxisFrame::new(InputTime::now())
        .value(Axis::Vertical, f64::from(down_v120) / 120.0)
        .v120(Axis::Vertical, down_v120)
}

fn instant_animations() -> Animations {
    Animations {
        enabled: false,
        ..Animations::default()
    }
}

#[test]
fn identity_zoom_returns_none_and_scroll_down_snaps_back_to_one() {
    let output = make_output("DP-1", (0, 0), (1920, 1080), 1.0, Transform::Normal);
    let mut loupe = ScreenLoupe::default();
    let now = Instant::now();

    assert!(!loupe.active_at(now));
    assert_eq!(loupe.view(&output, (400.0, 300.0).into(), now), None);

    assert!(loupe.scroll(&wheel(-120), instant_animations(), now));
    assert!(loupe.active_at(now));
    assert!(loupe.view(&output, (400.0, 300.0).into(), now).is_some());

    assert!(loupe.scroll(&wheel(120), instant_animations(), now));
    assert!(!loupe.active_at(now));
    assert_eq!(loupe.factor(now), 1.0);
    assert_eq!(loupe.view(&output, (400.0, 300.0).into(), now), None);
}

#[test]
fn zoom_keeps_cursor_pinned_and_pans_across_full_output() {
    let output = make_output("DP-1", (0, 0), (1600, 900), 1.5, Transform::Normal);
    let mut loupe = ScreenLoupe::default();
    let now = Instant::now();

    for _ in 0..4 {
        loupe.scroll(&wheel(-120), instant_animations(), now);
    }
    let cursor_logical = Point::<f64, Logical>::from((320.0, 180.0));
    let view = loupe
        .view(&output, cursor_logical, now)
        .expect("zoomed view");
    let cursor_phys = cursor_logical.to_physical(1.5);
    let screen_x = (cursor_phys.x - view.origin.x) * view.zoom;
    let screen_y = (cursor_phys.y - view.origin.y) * view.zoom;
    assert!((screen_x - cursor_phys.x).abs() < 1e-6);
    assert!((screen_y - cursor_phys.y).abs() < 1e-6);

    let top_left = loupe
        .view(&output, (0.0, 0.0).into(), now)
        .expect("top-left view");
    assert_eq!(top_left.origin, Point::from((0.0, 0.0)));

    let bottom_right = loupe
        .view(&output, (1066.5, 599.5).into(), now)
        .expect("bottom-right view");
    let max_x = 1600.0 - 1600.0 / bottom_right.zoom;
    let max_y = 900.0 - 900.0 / bottom_right.zoom;
    assert!((bottom_right.origin.x - max_x).abs() < 2.0);
    assert!((bottom_right.origin.y - max_y).abs() < 2.0);
}

#[test]
fn rotated_display_and_multi_monitor_use_pointer_output_upright_size() {
    let left = make_output("DP-1", (0, 0), (1920, 1080), 1.0, Transform::_90);
    let right = make_output("DP-2", (1080, 0), (1920, 1080), 2.0, Transform::Normal);
    let mut loupe = ScreenLoupe::default();
    let now = Instant::now();
    loupe.scroll(&wheel(-360), instant_animations(), now);

    // Pointer on rotated 1080x1920 left display magnifies left only.
    let left_view = loupe
        .view(&left, (540.0, 960.0).into(), now)
        .expect("left view");
    assert!(loupe.view(&right, (540.0, 960.0).into(), now).is_none());
    let expected_w = 1080.0 / left_view.zoom;
    let expected_h = 1920.0 / left_view.zoom;
    assert!((left_view.origin.x - (1080.0 - expected_w) / 2.0).abs() < 1e-6);
    assert!((left_view.origin.y - (1920.0 - expected_h) / 2.0).abs() < 1e-6);

    // Moving pointer to right display shifts magnification there.
    let right_view = loupe
        .view(&right, (1560.0, 270.0).into(), now)
        .expect("right view");
    assert!(loupe.view(&left, (1560.0, 270.0).into(), now).is_none());
    let expected_right_x = (1560.0 - 1080.0) * 2.0 * (1.0 - 1.0 / right_view.zoom);
    assert!((right_view.origin.x - expected_right_x).abs() < 1e-6);
}

#[test]
fn smooth_animation_progresses_and_resets_cleanly() {
    let mut loupe = ScreenLoupe::default();
    let start = Instant::now();
    let animated = Animations::default();

    assert!(loupe.scroll(&wheel(-240), animated, start));
    assert!(loupe.animating(start));
    let mid = start + Duration::from_millis(40);
    let mid_factor = loupe.factor(mid);
    assert!(mid_factor > 1.0 && mid_factor < loupe.zoom.target());
    let settled = start + Duration::from_secs(2);
    assert!(!loupe.animating(settled));
    assert!((loupe.factor(settled) - loupe.zoom.target()).abs() < 1e-3);

    assert!(loupe.reset(animated, settled));
    let done = settled + Duration::from_secs(2);
    assert!(!loupe.animating(done));
    assert!(!loupe.active_at(done));
    assert_eq!(loupe.factor(done), 1.0);
}

#[test]
fn animating_stops_once_reset_snaps_to_identity() {
    let mut loupe = ScreenLoupe::default();
    let start = Instant::now();
    let animated = Animations::default();
    let output = make_output("DP-1", (0, 0), (1920, 1080), 1.0, Transform::Normal);

    // Small zoom (1.06x) then reset: spring settling time (NEAR * 0.06 = 6e-5)
    // extends past ACTIVE_EPSILON (1e-4) where factor() already snapped to 1.0.
    assert!(loupe.scroll(&wheel(-30), instant_animations(), start));
    assert!(loupe.reset(animated, start));

    let mut saw_snapped_tail = false;
    for ms in 1..400 {
        let at = start + Duration::from_millis(ms);
        if loupe.view(&output, (960.0, 540.0).into(), at).is_none() {
            if !loupe.zoom.done(at) {
                saw_snapped_tail = true;
            }
            assert!(
                !loupe.animating(at),
                "animating must stop once view() snaps to None at +{ms}ms"
            );
        }
    }
    assert!(saw_snapped_tail, "expected spring tail past ACTIVE_EPSILON");
}
