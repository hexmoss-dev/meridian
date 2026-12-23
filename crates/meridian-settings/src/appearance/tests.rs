use meridian_toolkit::testing::AppDriver;

use super::{Chosen, Message, Shown};
use crate::window::Settings;

#[test]
fn color_chooser_cancel_and_escape_clear_hex_draft() {
    let mut app = AppDriver::new(|sender| Settings::new(sender, None));
    app.send(Shown::Show("appearance".to_owned()));

    app.send(Shown::Appearance(Message::ChooseColor(Chosen::Background)));
    let initial = app.value_of("#rrggbb").expect("hex entry");
    let draft = if initial == "#123456" {
        "#654321"
    } else {
        "#123456"
    };
    app.type_into("#rrggbb", draft);
    assert_eq!(app.value_of("#rrggbb").as_deref(), Some(draft));
    app.press("Close");

    app.send(Shown::Appearance(Message::ChooseColor(Chosen::Background)));
    assert_eq!(
        app.value_of("#rrggbb").as_deref(),
        Some(initial.as_str()),
        "closing the color chooser must clear the hex draft"
    );

    app.type_into("#rrggbb", draft);
    app.send(Shown::Escape);
    app.send(Shown::Appearance(Message::ChooseColor(Chosen::Background)));
    assert_eq!(
        app.value_of("#rrggbb").as_deref(),
        Some(initial.as_str()),
        "escaping the color chooser must clear the hex draft"
    );
}

#[test]
fn trashing_wallpaper_stays_hidden_until_relisting_completes() {
    let mut app = AppDriver::new(|sender| Settings::new(sender, None));
    let mut appearance = super::Appearance {
        sender: app.sender(),
        width: super::CONTENT,
        listed: Some(std::rc::Rc::from([
            super::Wallpaper::single("file:///tmp/a.png", true),
            super::Wallpaper::single("file:///tmp/b.png", true),
        ])),
        listing: 1,
        thumbnails: std::collections::HashMap::new(),
        wanted: std::rc::Rc::default(),
        decoding: std::rc::Rc::default(),
        decoders: std::rc::Rc::default(),
        dark: super::DarkChoice::default(),
        choosing_color: None,
        removed: None,
        trashing: std::collections::HashMap::from([("file:///tmp/a.png".to_owned(), None)]),
        all: false,
        page_at: None,
        background_at: None,
    };
    let shown: Vec<String> = appearance
        .shown()
        .into_iter()
        .map(|wallpaper| wallpaper.light)
        .collect();
    assert!(!shown.iter().any(|uri| uri == "file:///tmp/a.png"));

    let ui = crate::window::Ui::default();
    super::Page::update(
        &mut appearance,
        &ui,
        &Shown::Appearance(Message::Forgotten("file:///tmp/a.png".to_owned())),
    );
    assert_eq!(appearance.listing, 2);
    assert_eq!(appearance.trashing.get("file:///tmp/a.png"), Some(&Some(2)));
    super::Page::update(
        &mut appearance,
        &ui,
        &Shown::Appearance(Message::Listed {
            listing: 2,
            listed: std::rc::Rc::from([super::Wallpaper::single("file:///tmp/b.png", true)]),
            thumbnails: std::rc::Rc::from([]),
        }),
    );
    assert!(appearance.trashing.is_empty());
    app.settle();
}

#[test]
fn layout_section_renders_density_and_submenus_rows() {
    let mut app = AppDriver::new(|sender| Settings::new(sender, None));
    app.send(Shown::Show("appearance".to_owned()));
    assert!(app.shows("Shadows"));
    assert!(app.shows("Layout"));
    assert!(app.shows("Density"));
    assert!(app.shows("Submenus"));
    assert!(app.shows("Colored Window Buttons"));
    assert!(
        app.shows("Use red, yellow, and green colors for close, minimize, and maximize buttons")
    );
}

struct GlassHarness {
    glass: meridian_config::groups::Glass,
    ui: crate::window::Ui,
}

impl meridian_toolkit::App for GlassHarness {
    type Message = meridian_config::groups::Glass;

    fn update(&mut self, glass: meridian_config::groups::Glass) {
        self.glass = glass;
    }

    fn body(&self, _: &meridian_toolkit::Context) -> meridian_toolkit::Body<Self::Message> {
        use meridian_toolkit::{Body, Page, Widget};
        Body::page(Page::new(
            super::Appearance::shell_group_for(&self.ui, &self.glass)
                .map(|_| meridian_config::groups::Glass::default()),
        ))
    }
}

fn focusable_names(app: &mut AppDriver<GlassHarness>) -> Vec<String> {
    let mut seen = Vec::new();
    for _ in 0..25 {
        app.shortcut("Tab");
        let Some(name) = app.focused() else {
            break;
        };
        if seen.contains(&name) {
            break;
        }
        seen.push(name);
    }
    seen
}

#[test]
fn glass_section_gates_app_glass_and_hides_translucent_sidebars() {
    use meridian_config::groups;

    let mut app = AppDriver::new(|_| GlassHarness {
        glass: groups::Glass::default(),
        ui: crate::window::Ui::default(),
    });
    assert!(app.shows("Glass"));
    assert!(app.shows("App Glass"));
    assert!(app.shows("Active Window Only"));
    assert!(app.shows("App Clarity"));
    assert!(app.shows("App Refraction"));
    assert!(!app.shows("Translucent Sidebars"));

    app.send(groups::Glass {
        enabled: true,
        apps: true,
        ..groups::Glass::default()
    });
    assert!(app.shows("App Glass"));
    assert!(app.shows("Active Window Only"));
    assert!(app.shows("App Clarity"));
    assert!(app.shows("App Refraction"));
    assert!(!app.shows("Translucent Sidebars"));

    app.send(groups::Glass {
        enabled: false,
        apps: true,
        ..groups::Glass::default()
    });
    assert!(!app.shows("App Glass"));
    assert!(!app.shows("Active Window Only"));
    assert!(!app.shows("App Clarity"));
    assert!(!app.shows("App Refraction"));
    assert!(!app.shows("Translucent Sidebars"));
}

#[test]
fn active_window_only_switch_disables_when_app_glass_is_off() {
    use meridian_config::groups;

    let mut app = AppDriver::new(|_| GlassHarness {
        glass: groups::Glass {
            enabled: true,
            apps: true,
            ..groups::Glass::default()
        },
        ui: crate::window::Ui::default(),
    });
    assert!(
        focusable_names(&mut app)
            .iter()
            .any(|name| name == "Active Window Only"),
        "Active Window Only must be enabled when App Glass is on"
    );

    app.send(groups::Glass {
        enabled: true,
        apps: false,
        ..groups::Glass::default()
    });
    assert!(
        !focusable_names(&mut app)
            .iter()
            .any(|name| name == "Active Window Only"),
        "Active Window Only must be disabled when App Glass is off"
    );
}

#[test]
fn always_dark_stays_shown_and_disables_while_glass_is_on() {
    use meridian_config::groups;

    let mut app = AppDriver::new(|_| GlassHarness {
        glass: groups::Glass {
            enabled: true,
            ..groups::Glass::default()
        },
        ui: crate::window::Ui::default(),
    });
    assert!(app.shows("Always Dark"));
    assert!(
        !focusable_names(&mut app)
            .iter()
            .any(|name| name == "Always Dark"),
        "Always Dark must be disabled while Glass is on"
    );

    app.send(groups::Glass {
        enabled: false,
        ..groups::Glass::default()
    });
    assert!(app.shows("Always Dark"));
    assert!(
        focusable_names(&mut app)
            .iter()
            .any(|name| name == "Always Dark"),
        "Always Dark must enable when Glass is off"
    );
}

#[test]
fn corner_size_slider_tracks_continuous_share_while_dragging_and_snaps_on_release() {
    use meridian_config::groups::Corners;
    use meridian_toolkit::{App, Body, Context, Page};

    struct CornersHarness {
        ui: crate::window::Ui,
        committed: Vec<f64>,
    }

    impl App for CornersHarness {
        type Message = Shown;

        fn update(&mut self, message: Shown) {
            if let Shown::LiveSlide {
                key,
                value,
                held,
                share,
                ..
            } = message
            {
                self.ui.set_sliding(key, held.then_some(value));
                self.committed.push(share);
            }
        }

        fn body(&self, _: &Context) -> Body<Self::Message> {
            Body::page(Page::new(super::Appearance::corners_group(&self.ui)))
        }
    }

    let mut app = AppDriver::new(|_| CornersHarness {
        ui: crate::window::Ui::default(),
        committed: Vec::new(),
    });
    // Mid-drag between Default (0.5) and Large (0.75): continuous share
    // stays at 0.61 in UI state while detent resolves to Default (0.5).
    app.send(Shown::LiveSlide {
        key: "corner-size",
        share: 0.5,
        value: 0.61,
        held: true,
        commit: std::rc::Rc::new(|_| {}),
    });
    assert_eq!(app.with(|h| h.ui.sliding("corner-size")), Some(0.61));
    assert!(app.shows("Default"));

    // Crossing past 0.625 updates live subtitle to Large while keeping
    // continuous thumb position 0.68.
    app.send(Shown::LiveSlide {
        key: "corner-size",
        share: 0.75,
        value: 0.68,
        held: true,
        commit: std::rc::Rc::new(|_| {}),
    });
    assert_eq!(app.with(|h| h.ui.sliding("corner-size")), Some(0.68));
    assert!(app.shows("Large"));

    // Release clears sliding state so the slider snaps to the saved stop.
    app.send(Shown::LiveSlide {
        key: "corner-size",
        share: 0.75,
        value: 0.68,
        held: false,
        commit: std::rc::Rc::new(|_| {}),
    });
    assert_eq!(app.with(|h| h.ui.sliding("corner-size")), None);
    assert_eq!(Corners::ALL[3], Corners::Large);
}

#[test]
fn bend_outward_stays_enabled_when_only_app_refraction_is_active() {
    use meridian_config::groups;

    let mut app = AppDriver::new(|_| GlassHarness {
        glass: groups::Glass {
            enabled: true,
            refraction: 0.0,
            apps: false,
            apps_refraction: 0.5,
            ..groups::Glass::default()
        },
        ui: crate::window::Ui::default(),
    });
    assert!(
        !focusable_names(&mut app)
            .iter()
            .any(|n| n == "Bend Outward")
    );

    app.send(groups::Glass {
        enabled: true,
        refraction: 0.0,
        apps: true,
        apps_refraction: 0.5,
        ..groups::Glass::default()
    });
    assert!(
        focusable_names(&mut app)
            .iter()
            .any(|n| n == "Bend Outward"),
        "Bend Outward must be enabled when App Glass refraction is active"
    );

    app.send(groups::Glass {
        enabled: true,
        refraction: 0.0,
        apps: true,
        apps_refraction: 0.0,
        ..groups::Glass::default()
    });
    assert!(
        !focusable_names(&mut app)
            .iter()
            .any(|n| n == "Bend Outward")
    );
}

#[test]
fn default_glass_enables_app_controls_and_gates_tint_strength_until_opted_in() {
    use meridian_config::groups;

    let mut app = AppDriver::new(|_| GlassHarness {
        glass: groups::Glass::default(),
        ui: crate::window::Ui::default(),
    });
    let defaults = focusable_names(&mut app);
    assert!(defaults.iter().any(|n| n == "App Clarity"));
    assert!(defaults.iter().any(|n| n == "App Refraction"));
    assert!(
        !defaults.iter().any(|n| n == "Tint Strength"),
        "Tint Strength must be disabled by default while glass.tint is false"
    );

    app.send(groups::Glass {
        tint: true,
        ..groups::Glass::default()
    });
    assert!(
        focusable_names(&mut app)
            .iter()
            .any(|n| n == "Tint Strength"),
        "Tint Strength must enable when glass.tint is opted in"
    );
}

#[test]
fn preview_surface_tint_tracks_toggle_and_live_slider_strength() {
    use meridian_config::groups::Surfaces;

    let untinted = Surfaces {
        tint: false,
        tint_strength: 0.8,
        ..Surfaces::default()
    };
    assert_eq!(super::preview_surface_tint(&untinted, None), 0.0);
    assert_eq!(super::preview_surface_tint(&untinted, Some(1.0)), 0.0);

    let tinted = Surfaces {
        tint: true,
        tint_strength: 0.5,
        ..Surfaces::default()
    };
    assert_eq!(
        super::preview_surface_tint(&tinted, None),
        meridian_accent::surface_tint(0.5)
    );
    assert_eq!(
        super::preview_surface_tint(&tinted, Some(0.9)),
        meridian_accent::surface_tint(0.9)
    );
}

#[test]
fn admin_locked_custom_sliders_are_detected_by_config_cache() {
    use std::fs;

    use meridian_config::{
        Group, Store,
        groups::{Keyboard, Motion, Sound},
    };

    let dir = tempfile::tempdir().expect("tempdir");
    let store = Store::at(dir.path());
    let locked_dir = dir.path().join("system/locked");
    fs::create_dir_all(&locked_dir).expect("create locked dir");
    fs::write(
        locked_dir.join(format!("{}.toml", Motion::NAME)),
        "speed = 1.0\n",
    )
    .expect("lock motion.speed");
    fs::write(
        locked_dir.join(format!("{}.toml", Sound::NAME)),
        "alert-volume = 0.5\n",
    )
    .expect("lock sound.alert-volume");
    fs::write(
        locked_dir.join(format!("{}.toml", Keyboard::NAME)),
        "key-sound-volume = 0.5\nrepeat-delay = 500\nrepeat-interval = 30\n",
    )
    .expect("lock keyboard sliders");

    fs::write(
        locked_dir.join(format!("{}.toml", meridian_config::groups::Glass::NAME)),
        "apps-active-only = false\n",
    )
    .expect("lock glass.apps-active-only");

    assert!(store.is_locked::<meridian_config::groups::Glass>(|g| g.apps_active_only = true));
    assert!(store.is_locked::<Motion>(|m| m.speed = 2.0));
    assert!(store.is_locked::<Sound>(|s| s.alert_volume = 1.0));
    assert!(store.is_locked::<Keyboard>(|k| k.key_sound_volume = 1.0));
    assert!(store.is_locked::<Keyboard>(|k| k.repeat_delay = 100));
    assert!(store.is_locked::<Keyboard>(|k| k.repeat_interval = 100));
}
