use super::*;

fn read() -> Desktop {
    read_configured(|_| {})
}

fn read_configured(configure: impl FnOnce(&meridian_config::Store)) -> Desktop {
    let directory = tempfile::tempdir().unwrap();
    let config = meridian_config::Store::at(directory.path());
    configure(&config);
    Store::open(&SettingsSource::Files(config)).read()
}

#[test]
fn the_accent_is_a_named_one_or_the_wallpaper_s() {
    use meridian_config::groups::{Accent, Appearance, Style, WallpaperAccent};
    let accent = |change: fn(&mut Appearance), taken: bool| {
        let desktop = read_configured(|config| {
            config.update(change).expect("the appearance written");
            if taken {
                (config.update(|wallpaper: &mut WallpaperAccent| {
                    "#112233".clone_into(&mut wallpaper.light);
                    "#445566".clone_into(&mut wallpaper.dark);
                }))
                .expect("the wallpaper's accents written");
            }
        });
        (desktop.look.accent, desktop.look.dark)
    };
    assert_eq!(accent(|_| (), false), (0x0f8b8d, false));
    let blue = |appearance: &mut Appearance| appearance.accent = Accent::Blue;
    assert_eq!(accent(blue, false), (0x2f6fed, false));
    assert_eq!(accent(blue, true), (0x2f6fed, false));
    let wallpaper = |appearance: &mut Appearance| appearance.accent_from_wallpaper = true;
    assert_eq!(accent(wallpaper, true), (0x112233, false));
    assert_eq!(
        accent(
            |appearance| {
                appearance.accent_from_wallpaper = true;
                appearance.style = Style::Dark;
            },
            true
        ),
        (0x445566, true)
    );
}

#[test]
fn shell_dark_keeps_shell_dark_without_changing_app_style() {
    use meridian_config::groups::{Appearance, Glass, Style};
    let read = |style: Style, shell_dark: bool, glass_enabled: bool| {
        let desktop = read_configured(|config| {
            config
                .update(|appearance: &mut Appearance| {
                    appearance.style = style;
                    appearance.shell_dark = shell_dark;
                })
                .expect("appearance written");
            config
                .update(|glass: &mut Glass| {
                    glass.enabled = glass_enabled;
                })
                .expect("glass written");
        });
        (
            desktop.look.dark,
            desktop.look.shell_dark,
            desktop.look.shell_is_dark(),
        )
    };
    assert_eq!(read(Style::Light, false, false), (false, false, false));
    assert_eq!(read(Style::Light, true, false), (false, true, true));
    assert_eq!(read(Style::Light, true, true), (false, true, true));
    assert_eq!(read(Style::Dark, false, false), (true, false, true));
    assert_eq!(read(Style::Dark, false, true), (true, false, true));
}

#[test]
fn colored_window_buttons_follows_the_appearance_file() {
    use meridian_config::groups::Appearance;
    let default = read_configured(|_| {});
    assert!(default.look.colored_window_buttons);
    let disabled = read_configured(|config| {
        config
            .update(|appearance: &mut Appearance| appearance.colored_window_buttons = false)
            .expect("appearance written");
    });
    assert!(!disabled.look.colored_window_buttons);
}

#[test]
fn glass_clarity_defaults_match_across_config_style_and_renderer() {
    let defaults = meridian_config::groups::Glass::default();
    assert_eq!(
        Optics::default().clarity.to_bits(),
        defaults.clarity.to_bits()
    );
    assert_eq!(
        meridian_style::Choices::default().glass_clarity.to_bits(),
        (defaults.clarity as f32).to_bits()
    );
    assert_eq!(defaults.apps_clarity.to_bits(), 0.25_f64.to_bits());
    assert_eq!(
        meridian_style::Choices::default()
            .glass_apps_clarity
            .to_bits(),
        (defaults.apps_clarity as f32).to_bits()
    );
}

#[test]
fn glass_follows_the_glass_file_and_is_tinted_only_while_asked() {
    use meridian_config::groups::Glass;
    let glass = |change: fn(&mut Glass)| {
        let desktop = read_configured(|config| {
            config.update(change).expect("the glass settings written");
        });
        (
            desktop.glass,
            desktop.glass_apps,
            desktop.shell_optics,
            desktop.app_optics,
            desktop.look.glass_tint.to_bits(),
        )
    };
    let default_app_optics = Optics { clarity: 0.25 };
    assert_eq!(
        glass(|_| ()),
        (
            true,
            true,
            Optics::default(),
            default_app_optics,
            0.0_f32.to_bits()
        )
    );
    assert_eq!(
        glass(|glass| {
            glass.tint = true;
            glass.tint_strength = 0.5;
        }),
        (
            true,
            true,
            Optics::default(),
            default_app_optics,
            meridian_accent::glass_tint(0.5).to_bits()
        )
    );
    assert_eq!(
        glass(|glass| {
            glass.enabled = false;
            glass.apps = false;
            glass.clarity = 1.0;
            glass.apps_clarity = 0.1;
            glass.tint = true;
            glass.tint_strength = 1.0;
        }),
        (
            false,
            false,
            Optics { clarity: 1.0 },
            Optics { clarity: 0.1 },
            meridian_accent::glass_tint(1.0).to_bits()
        )
    );
}

#[test]
fn surfaces_are_tinted_apart_from_glass() {
    use meridian_config::groups::{Glass, Surfaces};
    let look = read_configured(|config| {
        config
            .update(|glass: &mut Glass| {
                glass.enabled = false;
                glass.tint = false;
            })
            .expect("the glass settings written");
        config
            .update(|surfaces: &mut Surfaces| {
                surfaces.tint = true;
                surfaces.tint_strength = 1.0;
            })
            .expect("the surface settings written");
    })
    .look;
    assert_eq!(
        (look.surface_tint.to_bits(), look.glass_tint.to_bits()),
        (
            meridian_accent::surface_tint(1.0).to_bits(),
            0.0_f32.to_bits()
        )
    );
    assert_eq!(
        read().look.surface_tint.to_bits(),
        meridian_accent::surface_tint(0.25).to_bits()
    );
    let untinted = read_configured(|config| {
        config
            .update(|surfaces: &mut Surfaces| surfaces.tint = false)
            .expect("the surface settings written");
    })
    .look;
    assert_eq!(untinted.surface_tint.to_bits(), 0.0_f32.to_bits());
}

#[test]
fn corners_follow_the_appearance_file() {
    use meridian_config::groups::{Appearance, Corners};
    let corners = |change: fn(&mut Appearance)| {
        let look = read_configured(|config| {
            config
                .update(change)
                .expect("the appearance settings written");
        })
        .look;
        (look.corner_scale.to_bits(), look.simple_corners)
    };
    assert_eq!(corners(|_| ()), (1.5_f32.to_bits(), false));
    assert_eq!(
        corners(|appearance| {
            appearance.corners = Corners::None;
            appearance.simple_corners = true;
        }),
        (0.0_f32.to_bits(), true)
    );
    assert_eq!(
        corners(|appearance| appearance.corners = Corners::Largest),
        (2.0_f32.to_bits(), false)
    );
}

#[test]
fn animations_follow_the_motion_file() {
    use meridian_config::groups::{MinimizeEffect, Motion, MotionStyle as ConfigMotionStyle};
    assert!(!read().animations.reduced);
    assert_eq!(
        read().animations.style,
        crate::settings::MotionStyle::DepthPeel
    );
    let set = read_configured(|config| {
        (config.update(|motion: &mut Motion| {
            motion.animations = false;
            motion.speed = 4.0;
            motion.minimize_effect = MinimizeEffect::MagicLamp;
            motion.style = ConfigMotionStyle::MagneticFan;
            motion.reduced_motion = true;
        }))
        .expect("the motion settings written");
    });
    assert_eq!(
        set.animations,
        crate::settings::Animations {
            enabled: false,
            speed: 4.0,
            minimize: MinimizeEffect::MagicLamp,
            style: crate::settings::MotionStyle::MagneticFan,
            reduced: true,
        }
    );
}

#[test]
fn mice_touchpads_and_the_pointer_hiding_follow_the_mouse_file() {
    use meridian_config::groups::{AccelProfile, Mouse, ScrollMethod};
    let unset = read();
    assert_eq!(unset.input.mouse, Mouse::default());
    assert_eq!(unset.input.mouse.accel_profile, AccelProfile::Flat);
    assert_eq!(
        unset.input.mouse.touchpad_accel_profile,
        AccelProfile::Default
    );
    assert!(!unset.behaviour.pointer_hides_while_typing);
    assert_eq!(unset.behaviour.pointer_hides_when_still, None);
    let set = read_configured(|config| {
        (config.update(|mouse: &mut Mouse| {
            mouse.speed = -0.5;
            mouse.touchpad_scrolling = ScrollMethod::Edge;
            mouse.pointer_hides_while_typing = true;
            mouse.pointer_hides_when_still = 3;
        }))
        .expect("the mouse settings written");
    });
    assert_eq!(
        set.input.mouse,
        Mouse {
            speed: -0.5,
            touchpad_scrolling: ScrollMethod::Edge,
            pointer_hides_while_typing: true,
            pointer_hides_when_still: 3,
            ..Mouse::default()
        }
    );
    assert!(set.behaviour.pointer_hides_while_typing);
    assert_eq!(
        set.behaviour.pointer_hides_when_still,
        Some(Duration::from_secs(3))
    );
}

#[test]
fn the_power_button_suspends_unless_set_to_power_off() {
    use meridian_config::groups::{Power, PowerButton};
    assert_eq!(read().behaviour.power_button, PowerButton::Suspend);
    let set = read_configured(|config| {
        (config.update(|power: &mut Power| power.power_button = PowerButton::PowerOff))
            .expect("the power settings written");
    });
    assert_eq!(set.behaviour.power_button, PowerButton::PowerOff);
}

#[test]
fn performance_follows_its_file() {
    use meridian_config::groups::Performance;
    let read = read();
    assert!(read.behaviour.cpu_for_focused_app && read.behaviour.vram_for_focused_app);
    assert!(!read.behaviour.performance_overlay);
    let set = read_configured(|config| {
        (config.update(|performance: &mut Performance| {
            performance.overlay = true;
            performance.cpu_for_focused_app = false;
        }))
        .expect("the performance settings written");
    });
    assert!(set.behaviour.performance_overlay);
    assert!(!set.behaviour.cpu_for_focused_app);
    assert!(set.behaviour.vram_for_focused_app);
}

#[test]
fn screen_time_follows_the_privacy_file() {
    use meridian_config::groups::Privacy;
    assert!(!read().behaviour.screen_time);
    let set = read_configured(|config| {
        (config.update(|privacy: &mut Privacy| privacy.screen_time = true))
            .expect("the privacy settings written");
    });
    assert!(set.behaviour.screen_time);
}

#[test]
fn window_rules_follow_the_session() {
    use meridian_config::groups::{self, WindowRules};

    let desktop = read_configured(|config| {
        (config.update(|kept: &mut WindowRules| {
            kept.rules = vec![groups::WindowRule {
                app_id: "org.example.Chat".to_owned(),
                workspace: Some(2),
                width: Some(800),
                height: Some(600),
                above: true,
                ..groups::WindowRule::default()
            }];
        }))
        .expect("the window rules written");
    });
    assert_eq!(
        desktop.window_rules,
        [crate::settings::WindowRule {
            app_id: "org.example.Chat".to_owned(),
            workspace: Some(2),
            size: Some((800, 600)),
            above: true,
            ..crate::settings::WindowRule::default()
        }]
    );
}

#[test]
fn glass_apps_active_only_and_cascade_windows_defaults_follow_config() {
    use meridian_config::groups::{Glass, Windows};

    let defaults = read();
    assert!(!defaults.glass_apps_active_only);
    assert!(defaults.behaviour.cascade_windows);

    let updated = read_configured(|config| {
        config
            .update(|glass: &mut Glass| glass.apps_active_only = true)
            .expect("glass settings written");
        config
            .update(|windows: &mut Windows| windows.cascade_windows = false)
            .expect("windows settings written");
    });
    assert!(updated.glass_apps_active_only);
    assert!(!updated.behaviour.cascade_windows);
}

#[test]
fn clipboard_history_shortcut_is_bound_only_when_opted_in() {
    use super::super::shortcuts::{Action, ShellAction, default_shortcuts};
    use meridian_config::groups::Privacy;

    let has_clipboard = |shortcuts: &[super::super::shortcuts::Shortcut]| {
        shortcuts
            .iter()
            .any(|s| s.action == Action::Shell(ShellAction::ClipboardHistory))
    };
    assert!(!has_clipboard(&default_shortcuts()));
    assert!(!has_clipboard(&read().input.shortcuts));

    let enabled = read_configured(|config| {
        config
            .update(|privacy: &mut Privacy| privacy.clipboard_history = true)
            .expect("privacy settings written");
    });
    assert!(has_clipboard(&enabled.input.shortcuts));
}

#[test]
fn spring_calm_keeps_non_spatial_ramps_critically_damped_under_magnetic_fan() {
    use std::time::{Duration, Instant};

    use crate::{
        animation::{Animated, Spring},
        settings::{Animations, MotionStyle},
    };

    let fan = Animations {
        enabled: true,
        speed: 1.0,
        reduced: false,
        style: MotionStyle::MagneticFan,
        ..Animations::default()
    };
    let spatial = fan.spring(Spring::SMOOTH);
    let calm = fan.spring_calm(Spring::SMOOTH);
    assert!(spatial.damping < 0.9, "spatial magnetic-fan is underdamped");
    assert!((calm.damping - 1.0).abs() < 1e-6);

    let start = Instant::now();
    let fade_down = Animated::at(1.0).toward(0.0, calm, start);
    let fade_up = Animated::at(0.0).toward(1.0, calm, start);
    for msec in (10..=1000).step_by(10) {
        let t = start + Duration::from_millis(msec);
        let down = fade_down.value(t);
        let up = fade_up.value(t);
        assert!(
            (0.0..=1.0).contains(&down),
            "fade_down overshot at {msec}ms: {down}"
        );
        assert!(
            (0.0..=1.0).contains(&up),
            "fade_up overshot at {msec}ms: {up}"
        );
    }
}
