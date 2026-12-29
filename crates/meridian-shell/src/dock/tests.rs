use meridian_config::groups::Motion;

use super::*;

#[test]
fn dock_magnification_uses_critically_damped_magnify_track_across_presets() {
    use meridian_motion::MotionStyle;
    use meridian_toolkit::Spring;

    assert_eq!(view::moving_spring(true, true), view::MAGNIFY_TRACK);
    assert_eq!(view::moving_spring(false, true), view::MAGNIFY_TRACK);
    assert_eq!(view::moving_spring(true, false), view::MAGNIFY_TRACK);
    assert_eq!(view::moving_spring(false, false), Spring::SWIFT);
    for style in MotionStyle::ALL {
        assert_eq!(
            view::MAGNIFY_TRACK.for_style(style).damping,
            1.0,
            "dock hover magnification must stay critically damped under {style:?}"
        );
    }
}

#[test]
fn launch_bounce_skips_when_animations_off_or_reduced_motion() {
    let off = Motion {
        animations: false,
        ..Motion::default()
    };
    let reduced = Motion {
        animations: true,
        reduced_motion: true,
        ..Motion::default()
    };
    let elapsed = Duration::from_millis(100);
    assert_eq!(bounce_leaps_for(&off, elapsed), None);
    assert_eq!(bounce_leaps_for(&reduced, elapsed), None);
    assert_eq!(bounce_remaining_for(&off, elapsed, 1), None);
    assert_eq!(bounce_remaining_for(&reduced, elapsed, 1), None);

    let full = Motion::default();
    assert_eq!(bounce_leaps_for(&full, elapsed), Some(1));
    assert_eq!(
        bounce_remaining_for(&full, elapsed, 1),
        Some(BOUNCE.saturating_sub(elapsed))
    );
}

#[test]
fn dock_wheel_is_blocked_over_apps_with_open_menu_or_when_hidden() {
    assert!(!dock_wheel_blocked(false, false, 0.0));
    assert!(!dock_wheel_blocked(false, false, 0.4));
    assert!(dock_wheel_blocked(true, false, 0.0));
    assert!(dock_wheel_blocked(false, true, 0.0));
    assert!(dock_wheel_blocked(false, false, 1.0));
}

#[test]
fn dock_activation_filters_multi_workspace_windows_to_target_workspace() {
    let window =
        |id: u32, minimized: bool, workspace: Option<(&str, &str)>| crate::wayland::Window {
            id,
            title: String::new(),
            app_id: "org.example.App".to_owned(),
            activated: false,
            minimized,
            fullscreen: false,
            last_active: 0,
            frame: None,
            corners: 0,
            tiled: false,
            identifier: None,
            icon_name: None,
            icon_image: None,
            preview: None,
            attention: false,
            parent: None,
            workspace: workspace.map(|(out, ws)| (out.to_owned(), ws.to_owned())),
        };

    // Most-recent window on WS 1 + older window on WS 2 must not touch WS 2.
    let mixed = [
        window(10, false, Some(("HDMI-1", "1"))),
        window(20, false, Some(("HDMI-1", "2"))),
        window(30, false, Some(("HDMI-1", "1"))),
        window(40, false, Some(("HDMI-1", "*"))),
    ];
    assert_eq!(windows_to_activate(&mixed), vec![40, 30, 10]);

    // All minimized brings back only the most recent window.
    let all_min = [
        window(10, true, Some(("HDMI-1", "2"))),
        window(20, true, Some(("HDMI-1", "1"))),
    ];
    assert_eq!(windows_to_activate(&all_min), vec![10]);
}

#[test]
fn covered_dock_clears_hover_and_under_state() {
    let mut hovered = Some("app:org.example.App".to_owned());
    let mut under = Some("app:org.example.App".to_owned());

    apply_covered_hover(false, &mut hovered, &mut under);
    assert_eq!(hovered.as_deref(), Some("app:org.example.App"));
    assert_eq!(under.as_deref(), Some("app:org.example.App"));

    apply_covered_hover(true, &mut hovered, &mut under);
    assert!(hovered.is_none());
    assert!(under.is_none());
}
