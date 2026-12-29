use super::choices;
use crate::Scheme;

#[test]
fn the_portal_s_scheme_accent_and_rendering_are_chosen() {
    use std::{collections::HashMap, rc::Rc};

    use zbus::{OwnedVariant, Variant};

    use super::{Portal, Rendering, Session, Source};

    let values = |values: Vec<(&str, Variant<'static>)>| -> HashMap<String, OwnedVariant> {
        values
            .into_iter()
            .map(|(key, value)| (key.to_owned(), OwnedVariant::try_from(value).unwrap()))
            .collect()
    };
    let appearance = values(vec![
        ("color-scheme", 1u32.into()),
        ("accent-color", (0.0, 0.5, 1.0).into()),
        ("reduced-motion", 1u32.into()),
    ]);
    let interface = values(vec![
        ("font-name", "Inter 11".into()),
        ("text-scaling-factor", 1.25.into()),
        ("font-hinting", "full".into()),
        ("icon-theme", "example-icons".into()),
    ]);
    let meridian = values(vec![
        ("corners", "large".into()),
        ("simple-corners", true.into()),
        ("density", "comfortable".into()),
        ("submenus", "inline".into()),
    ]);
    let motion = values(vec![
        ("speed", 2.0.into()),
        ("style", "magnetic-fan".into()),
    ]);
    let surfaces = values(vec![("tint", true.into()), ("tint-strength", 0.0.into())]);
    let reply = HashMap::from([
        ("org.freedesktop.appearance".to_owned(), appearance),
        ("org.gnome.desktop.interface".to_owned(), interface),
        ("org.hexmoss.meridian.appearance".to_owned(), meridian),
        ("org.hexmoss.meridian.motion".to_owned(), motion),
        ("org.hexmoss.meridian.surfaces".to_owned(), surfaces),
    ]);
    let session = Session(Source::Portal(Rc::new(Portal::of(reply))));
    let chosen = session.choices();
    assert_eq!((chosen.scheme, chosen.accent), (Scheme::Dark, 0x0080ff));
    assert!((chosen.corner_scale - 1.5).abs() < f32::EPSILON);
    assert!(chosen.simple_corners);
    assert_eq!(chosen.density, crate::Density::Comfortable);
    assert_eq!(chosen.motion_style, crate::MotionStyle::MagneticFan);
    assert!(chosen.inline_submenus);
    assert!((chosen.surface_tint - 0.02).abs() < 1e-6);
    assert_eq!(session.text(), ("Inter 11".to_owned(), 1.25));
    assert_eq!(
        session.rendering(),
        Rendering {
            hinting: "full".to_owned(),
            icon_theme: "example-icons".to_owned(),
            animations: true,
            speed: 2.0,
            reduced_motion: true,
            motion_style: crate::MotionStyle::MagneticFan,
        }
    );
    assert!(session.clock_24h());
}

#[test]
fn clock_format_reads_panel_portal_interface_fallback_and_local_store() {
    use std::{cell::RefCell, collections::HashMap, rc::Rc};

    use meridian_config::{
        Store,
        groups::{HourFormat, Panel},
    };
    use zbus::{OwnedVariant, Variant};

    use super::{Cached, Portal, Session, Source};

    let make_portal = |pairs: Vec<(&str, &str)>| {
        let mut reply: HashMap<String, HashMap<String, OwnedVariant>> = HashMap::new();
        for (namespace, format) in pairs {
            reply.entry(namespace.to_owned()).or_default().insert(
                "clock-format".to_owned(),
                OwnedVariant::try_from(Variant::from(format)).unwrap(),
            );
        }
        Session(Source::Portal(Rc::new(Portal::of(reply))))
    };

    assert!(make_portal(vec![]).clock_24h());
    assert!(!make_portal(vec![("org.hexmoss.meridian.panel", "12h")]).clock_24h());
    assert!(make_portal(vec![("org.hexmoss.meridian.panel", "24h")]).clock_24h());
    assert!(!make_portal(vec![("org.gnome.desktop.interface", "12h")]).clock_24h());
    assert!(
        make_portal(vec![
            ("org.hexmoss.meridian.panel", "24h"),
            ("org.gnome.desktop.interface", "12h"),
        ])
        .clock_24h()
    );

    let dir = tempfile::tempdir().expect("temp config dir");
    let store = Store::desktop_in(dir.path(), dir.path());
    let session = Session(Source::Settings {
        config: store.clone(),
        following: RefCell::default(),
        cached: Rc::new(RefCell::new(Cached::default())),
    });
    assert!(session.clock_24h());
    store
        .update(|panel: &mut Panel| panel.clock_format = HourFormat::TwelveHour)
        .expect("write 12h");
    assert!(!session.clock_24h());
}

#[test]
fn the_appearance_s_style_and_accent_are_chosen() {
    use meridian_config::groups::{
        Accent, Appearance, Corners, Density as ConfigDensity, Glass, Style, Submenus, Surfaces,
        WallpaperAccent,
    };
    let (wallpaper, glass, surfaces, motion) = (
        WallpaperAccent::default(),
        Glass::default(),
        Surfaces::default(),
        meridian_config::groups::Motion::default(),
    );
    assert_eq!(
        choices(
            &Appearance::default(),
            &wallpaper,
            &glass,
            &surfaces,
            &motion
        )
        .scheme,
        Scheme::Light
    );
    let appearance = Appearance {
        style: Style::Dark,
        accent: Accent::Blue,
        shell_dark: true,
        corners: Corners::None,
        simple_corners: true,
        density: ConfigDensity::Compact,
        submenus: Submenus::Inline,
        colored_window_buttons: false,
        ..Appearance::default()
    };
    let fan_motion = meridian_config::groups::Motion {
        style: meridian_config::groups::MotionStyle::MagneticFan,
        ..motion
    };
    let chosen = choices(&appearance, &wallpaper, &glass, &surfaces, &fan_motion);
    assert_eq!((chosen.scheme, chosen.accent), (Scheme::Dark, 0x2f6fed));
    assert!(chosen.shell_dark);
    assert!(chosen.corner_scale.abs() < f32::EPSILON && chosen.simple_corners);
    assert_eq!(chosen.density, crate::Density::Compact);
    assert!(chosen.inline_submenus);
    assert!(!chosen.colored_window_buttons);
    assert_eq!(chosen.motion_style, crate::MotionStyle::MagneticFan);
    assert!(chosen.glass);
    assert!(chosen.glass_apps);
    assert!(!chosen.glass_apps_active_only);
    assert!((chosen.glass_apps_clarity - 0.25).abs() < 1e-6);
    assert!(chosen.glass_tint.abs() < f32::EPSILON);
    assert!((chosen.surface_tint - meridian_accent::surface_tint(0.25)).abs() < 1e-6);
    assert!(!chosen.shadows);
    assert_eq!(
        choices(
            &Appearance::default(),
            &wallpaper,
            &glass,
            &surfaces,
            &motion
        ),
        crate::Choices::default()
    );
}

#[test]
fn surfaces_are_tinted_whether_or_not_there_is_glass() {
    use meridian_config::groups::{Appearance, Glass, Motion, Surfaces, WallpaperAccent};
    let tinted = Surfaces {
        tint: true,
        tint_strength: 1.0,
        ..Surfaces::default()
    };
    for enabled in [true, false] {
        let glass = Glass {
            enabled,
            tint: false,
            ..Glass::default()
        };
        let chosen = choices(
            &Appearance::default(),
            &WallpaperAccent::default(),
            &glass,
            &tinted,
            &Motion::default(),
        );
        assert!((chosen.surface_tint - 0.08).abs() < 1e-6);
        assert!(chosen.glass_tint.abs() < f32::EPSILON);
    }
    let glass = Glass {
        tint: true,
        ..Glass::default()
    };
    let untinted_surfaces = Surfaces {
        tint: false,
        ..Surfaces::default()
    };
    let chosen = choices(
        &Appearance::default(),
        &WallpaperAccent::default(),
        &glass,
        &untinted_surfaces,
        &Motion::default(),
    );
    assert!(chosen.surface_tint.abs() < f32::EPSILON && chosen.glass_tint > 0.0);
}

fn wait_for_notification(
    looping: &mut meridian_loop::Loop,
    notified: &std::cell::Cell<usize>,
    expected: usize,
) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while notified.get() < expected && std::time::Instant::now() < deadline {
        looping
            .turn(Some(std::time::Duration::from_millis(20)))
            .expect("loop turn");
    }
    assert!(
        notified.get() >= expected,
        "watcher must fire at least {expected} times"
    );
}

#[test]
fn session_choices_caches_while_following_and_invalidates_on_change() {
    use meridian_config::{
        Store,
        groups::{Appearance, Style},
    };

    use super::{Cached, Cell, Rc, RefCell, Session, Source};

    let mut looping = meridian_loop::Loop::new().expect("loop");
    let dir = tempfile::tempdir().expect("tempdir");
    let config = Store::at(dir.path());
    let cached = Rc::new(RefCell::new(Cached::default()));
    let session = Session(Source::Settings {
        config: config.clone(),
        following: RefCell::default(),
        cached: Rc::clone(&cached),
    });

    let notified = Rc::new(Cell::new(0_usize));
    let bump = Rc::clone(&notified);
    session.connect_changed(move || bump.set(bump.get() + 1));

    assert_eq!(session.choices().scheme, Scheme::Light);
    assert!(
        cached.borrow().choices.is_some(),
        "Session::choices must cache parsed TOML while file watcher is active"
    );

    config
        .update::<Appearance>(|appearance| appearance.style = Style::Dark)
        .expect("update appearance");

    wait_for_notification(&mut looping, &notified, 1);
    assert!(
        cached.borrow().choices.is_none(),
        "watcher must invalidate cached choices before next read"
    );
    assert_eq!(session.choices().scheme, Scheme::Dark);
    assert_eq!(
        cached.borrow().choices.map(|c| c.scheme),
        Some(Scheme::Dark)
    );
}

#[test]
fn session_text_and_rendering_cache_while_following_and_invalidate_on_change() {
    use meridian_config::{
        Store,
        groups::{Fonts, Motion, Themes},
    };

    use super::{Cached, Cell, Rc, RefCell, Session, Source};

    let mut looping = meridian_loop::Loop::new().expect("loop");
    let dir = tempfile::tempdir().expect("tempdir");
    let config = Store::at(dir.path());
    let cached = Rc::new(RefCell::new(Cached::default()));
    let session = Session(Source::Settings {
        config: config.clone(),
        following: RefCell::default(),
        cached: Rc::clone(&cached),
    });

    let notified = Rc::new(Cell::new(0_usize));
    let bump = Rc::clone(&notified);
    session.connect_changed(move || bump.set(bump.get() + 1));

    let _ = session.text();
    let _ = session.rendering();
    assert!(cached.borrow().text.is_some());
    assert!(cached.borrow().rendering.is_some());

    let before = notified.get();
    config
        .update::<Motion>(|motion| {
            motion.speed = 2.0;
            motion.style = meridian_config::groups::MotionStyle::StackLift;
            motion.reduced_motion = true;
        })
        .expect("update motion");
    wait_for_notification(&mut looping, &notified, before + 1);
    assert!(cached.borrow().text.is_none());
    assert!(cached.borrow().rendering.is_none());
    let rendering = session.rendering();
    assert!((rendering.speed - 2.0).abs() < f64::EPSILON);
    assert!(rendering.reduced_motion);
    assert_eq!(rendering.motion_style, crate::MotionStyle::StackLift);
    assert_eq!(
        session.choices().motion_style,
        crate::MotionStyle::StackLift
    );
    assert!(cached.borrow().rendering.is_some());

    let before = notified.get();
    config
        .update::<Fonts>(|fonts| {
            fonts.interface = "Inter 12".to_owned();
            fonts.monospace = "JetBrains Mono 11".to_owned();
            fonts.text_scaling = 1.25;
        })
        .expect("update fonts");
    wait_for_notification(&mut looping, &notified, before + 1);
    assert!(cached.borrow().text.is_none());
    assert!(cached.borrow().monospace.is_none());
    assert!(cached.borrow().rendering.is_none());
    assert_eq!(session.text(), ("Inter 12".to_owned(), 1.25));
    assert_eq!(session.monospace_font(), "JetBrains Mono 11");
    assert!(cached.borrow().text.is_some());
    assert!(cached.borrow().monospace.is_some());

    let before = notified.get();
    config
        .update::<Themes>(|themes| themes.icons = "TestIcons".to_owned())
        .expect("update themes");
    wait_for_notification(&mut looping, &notified, before + 1);
    assert!(cached.borrow().rendering.is_none());
    assert_eq!(session.rendering().icon_theme, "TestIcons");
    assert!(cached.borrow().rendering.is_some());
}

#[test]
fn unwatched_session_does_not_cache_and_reads_fresh_updates() {
    use meridian_config::{
        Store,
        groups::{Appearance, Fonts, Motion, Style},
    };

    use super::{Cached, Rc, RefCell, Session, Source};

    let dir = tempfile::tempdir().expect("tempdir");
    let config = Store::at(dir.path());
    let cached = Rc::new(RefCell::new(Cached::default()));
    let session = Session(Source::Settings {
        config: config.clone(),
        following: RefCell::default(),
        cached: Rc::clone(&cached),
    });

    assert_eq!(session.choices().scheme, Scheme::Light);
    let _ = session.text();
    assert!(session.rendering().animations);
    assert!(cached.borrow().choices.is_none());
    assert!(cached.borrow().text.is_none());
    assert!(cached.borrow().rendering.is_none());

    config
        .update::<Appearance>(|appearance| appearance.style = Style::Dark)
        .expect("update appearance");
    config
        .update::<Fonts>(|fonts| {
            fonts.interface = "Sans 13".to_owned();
            fonts.text_scaling = 1.5;
        })
        .expect("update fonts");
    config
        .update::<Motion>(|motion| motion.animations = false)
        .expect("update motion");

    assert_eq!(session.choices().scheme, Scheme::Dark);
    assert_eq!(session.text(), ("Sans 13".to_owned(), 1.5));
    assert!(!session.rendering().animations);
    assert!(cached.borrow().choices.is_none());
    assert!(cached.borrow().text.is_none());
    assert!(cached.borrow().rendering.is_none());
}

#[test]
fn portal_fallback_caches_while_following_and_invalidates_on_change() {
    use meridian_config::{
        Store,
        groups::{Appearance, Fonts, Motion, Style},
    };

    use super::{Cell, Portal, Rc, RefCell, Session, Source};

    let mut looping = meridian_loop::Loop::new().expect("loop");
    let dir = tempfile::tempdir().expect("tempdir");
    let config = Store::at(dir.path());
    let portal = Rc::new(Portal {
        ready: Cell::new(false),
        failed: Cell::new(false),
        fallback: config.clone(),
        following: RefCell::default(),
        cached: RefCell::default(),
        values: RefCell::default(),
        told: RefCell::default(),
        changes: RefCell::default(),
    });
    let session = Session(Source::Portal(Rc::clone(&portal)));

    let _ = session.choices();
    let _ = session.text();
    let _ = session.rendering();
    assert!(portal.cached.borrow().choices.is_none());
    assert!(portal.cached.borrow().text.is_none());
    assert!(portal.cached.borrow().rendering.is_none());

    let notified = Rc::new(Cell::new(0_usize));
    let bump = Rc::clone(&notified);
    session.connect_changed(move || bump.set(bump.get() + 1));
    portal.mark_failed();

    assert_eq!(session.choices().scheme, Scheme::Light);
    let _ = session.text();
    assert!(!session.rendering().reduced_motion);
    assert!(portal.cached.borrow().choices.is_some());
    assert!(portal.cached.borrow().text.is_some());
    assert!(portal.cached.borrow().rendering.is_some());

    config
        .update::<Appearance>(|appearance| appearance.style = Style::Dark)
        .expect("update appearance");
    config
        .update::<Fonts>(|fonts| fonts.text_scaling = 1.25)
        .expect("update fonts");
    config
        .update::<Motion>(|motion| motion.reduced_motion = true)
        .expect("update motion");

    wait_for_notification(&mut looping, &notified, 1);
    assert!(portal.cached.borrow().choices.is_none());
    assert!(portal.cached.borrow().text.is_none());
    assert!(portal.cached.borrow().rendering.is_none());
    assert_eq!(session.choices().scheme, Scheme::Dark);
    assert!((session.text().1 - 1.25).abs() < f64::EPSILON);
    assert!(session.rendering().reduced_motion);
    assert!(portal.cached.borrow().choices.is_some());
    assert!(portal.cached.borrow().text.is_some());
    assert!(portal.cached.borrow().rendering.is_some());
}

#[test]
fn the_portal_reads_glass_settings() {
    use std::collections::HashMap;

    use zbus::{OwnedVariant, Variant};

    use super::Portal;

    let values = |entries: Vec<(&str, Variant<'static>)>| -> HashMap<String, OwnedVariant> {
        entries
            .into_iter()
            .map(|(key, value)| {
                (
                    key.to_owned(),
                    OwnedVariant::try_from(value).expect("zvariant"),
                )
            })
            .collect()
    };
    let glass = values(vec![
        ("enabled", false.into()),
        ("apps", true.into()),
        ("apps-active-only", true.into()),
        ("apps-clarity", 0.15_f64.into()),
        ("clarity", 0.25_f64.into()),
        ("tint", true.into()),
        ("tint-strength", 1.0_f64.into()),
    ]);
    let reply = HashMap::from([("org.hexmoss.meridian.glass".to_owned(), glass)]);
    let chosen = Portal::of(reply).choices();
    assert!(
        !chosen.glass,
        "portal org.hexmoss.meridian.glass enabled must apply"
    );
    assert!(chosen.glass_apps);
    assert!(chosen.glass_apps_active_only);
    assert!((chosen.glass_apps_clarity - 0.15).abs() < 1e-6);
    assert!((chosen.glass_clarity - 0.25).abs() < 1e-6);
    assert!((chosen.glass_tint - 0.16).abs() < 1e-6);
}

#[test]
fn the_portal_falls_back_to_local_surface_and_glass_settings_when_absent() {
    use std::collections::HashMap;

    use meridian_config::{
        Store,
        groups::{Glass, Surfaces},
    };

    use super::Portal;

    let dir = tempfile::tempdir().expect("tempdir");
    let store = Store::at(dir.path());
    store
        .update::<Surfaces>(|surfaces| {
            surfaces.tint = true;
            surfaces.tint_strength = 1.0;
            surfaces.shadows = false;
        })
        .expect("write surfaces");
    store
        .update::<Glass>(|glass| {
            glass.enabled = false;
            glass.apps = true;
            glass.apps_active_only = true;
            glass.apps_clarity = 0.3;
            glass.clarity = 0.2;
            glass.tint = true;
            glass.tint_strength = 1.0;
        })
        .expect("write glass");

    let chosen = Portal::of(HashMap::new()).choices_with(&store);
    assert!((chosen.surface_tint - 0.08).abs() < 1e-6);
    assert!(!chosen.shadows);
    assert!(!chosen.glass);
    assert!(chosen.glass_apps);
    assert!(chosen.glass_apps_active_only);
    assert!((chosen.glass_apps_clarity - 0.3).abs() < 1e-6);
    assert!((chosen.glass_clarity - 0.2).abs() < 1e-6);
    assert!((chosen.glass_tint - 0.16).abs() < 1e-6);
}

#[test]
fn non_meridian_portal_uses_standalone_defaults_ignoring_appearance_toml() {
    use std::collections::HashMap;

    use meridian_config::{
        Store,
        groups::{Appearance, Corners},
    };
    use zbus::{OwnedVariant, Variant};

    use super::{APPEARANCE, Portal};

    let dir = tempfile::tempdir().expect("tempdir");
    let store = Store::at(dir.path());
    store
        .update::<Appearance>(|appearance| {
            appearance.corners = Corners::Largest;
            appearance.simple_corners = false;
        })
        .expect("write appearance");

    let freedesktop: HashMap<String, OwnedVariant> = HashMap::from([
        (
            "color-scheme".to_owned(),
            OwnedVariant::try_from(Variant::from(1u32)).expect("zvariant"),
        ),
        (
            "accent-color".to_owned(),
            OwnedVariant::try_from(Variant::from((0.0_f64, 0.5_f64, 1.0_f64))).expect("zvariant"),
        ),
    ]);
    let portal = Portal::of(HashMap::from([(APPEARANCE.to_owned(), freedesktop)]));
    let chosen = portal.choices_with(&store);

    assert_eq!((chosen.scheme, chosen.accent), (Scheme::Dark, 0x0080ff));
    assert!(
        (chosen.corner_scale - 1.0).abs() < f32::EPSILON,
        "expected standalone corner_scale 1.0, got {}",
        chosen.corner_scale
    );
    assert!(
        chosen.simple_corners,
        "expected standalone simple_corners = true"
    );
}

#[test]
fn non_meridian_portal_honors_valid_standalone_appearance_toml() {
    use std::{collections::HashMap, fs};

    use meridian_config::Store;

    use super::Portal;

    let dir = tempfile::tempdir().expect("tempdir");
    let store = Store::at(dir.path());
    let file = store.file("standalone-appearance");
    fs::create_dir_all(file.parent().expect("config folder")).expect("create config folder");
    fs::write(&file, "corners = \"large\"\nsimple-corners = false\n")
        .expect("write standalone-appearance.toml");

    let chosen = Portal::of(HashMap::new()).choices_with(&store);
    assert!((chosen.corner_scale - 1.5).abs() < f32::EPSILON);
    assert!(!chosen.simple_corners);
}

#[test]
fn non_meridian_portal_falls_back_on_malformed_standalone_appearance_toml() {
    use std::{collections::HashMap, fs};

    use meridian_config::Store;

    use super::Portal;

    let dir = tempfile::tempdir().expect("tempdir");
    let store = Store::at(dir.path());
    let file = store.file("standalone-appearance");
    fs::create_dir_all(file.parent().expect("config folder")).expect("create config folder");
    fs::write(&file, "corners = [broken\n").expect("write malformed standalone-appearance.toml");

    let chosen = Portal::of(HashMap::new()).choices_with(&store);
    assert!((chosen.corner_scale - 1.0).abs() < f32::EPSILON);
    assert!(chosen.simple_corners);
}

#[test]
fn meridian_session_uses_appearance_defaults() {
    use std::collections::HashMap;

    use meridian_config::Store;
    use zbus::{OwnedVariant, Variant};

    use super::{MERIDIAN_APPEARANCE, Portal, cached_choices};

    let dir = tempfile::tempdir().expect("tempdir");
    let store = Store::at(dir.path());

    let direct = cached_choices(&store, false, &std::cell::RefCell::default());
    assert!((direct.corner_scale - 1.5).abs() < f32::EPSILON);
    assert!(!direct.simple_corners);

    let meridian: HashMap<String, OwnedVariant> = HashMap::from([(
        "corners".to_owned(),
        OwnedVariant::try_from(Variant::from("large")).expect("zvariant"),
    )]);
    let chosen = Portal::of(HashMap::from([(MERIDIAN_APPEARANCE.to_owned(), meridian)]))
        .choices_with(&store);
    assert!((chosen.corner_scale - 1.5).abs() < f32::EPSILON);
    assert!(!chosen.simple_corners);
    assert!(chosen.colored_window_buttons);

    let neutral_buttons: HashMap<String, OwnedVariant> = HashMap::from([(
        "colored-window-buttons".to_owned(),
        OwnedVariant::try_from(Variant::from(false)).expect("zvariant"),
    )]);
    let chosen_neutral = Portal::of(HashMap::from([(
        MERIDIAN_APPEARANCE.to_owned(),
        neutral_buttons,
    )]))
    .choices_with(&store);
    assert!(!chosen_neutral.colored_window_buttons);
}

#[test]
fn non_meridian_portal_watches_and_reloads_standalone_appearance_toml() {
    use std::fs;

    use meridian_config::Store;

    use super::{Cell, Portal, Rc, RefCell, Session, Source};

    let mut looping = meridian_loop::Loop::new().expect("loop");
    let dir = tempfile::tempdir().expect("tempdir");
    let store = Store::at(dir.path());
    let portal = Rc::new(Portal {
        ready: Cell::new(true),
        failed: Cell::new(false),
        fallback: store.clone(),
        following: RefCell::default(),
        cached: RefCell::default(),
        values: RefCell::default(),
        told: RefCell::default(),
        changes: RefCell::default(),
    });
    let session = Session(Source::Portal(Rc::clone(&portal)));
    let notified = Rc::new(Cell::new(0_usize));
    let bump = Rc::clone(&notified);
    session.connect_changed(move || bump.set(bump.get() + 1));

    let initial = session.choices();
    assert!((initial.corner_scale - 1.0).abs() < f32::EPSILON);
    assert!(initial.simple_corners);

    let file = store.file("standalone-appearance");
    fs::create_dir_all(file.parent().expect("config folder")).expect("create config folder");
    fs::write(&file, "corners = \"small\"\nsimple-corners = false\n")
        .expect("write standalone-appearance.toml");

    wait_for_notification(&mut looping, &notified, 1);
    let updated = session.choices();
    assert!((updated.corner_scale - 0.5).abs() < f32::EPSILON);
    assert!(!updated.simple_corners);
}

#[test]
fn portal_ignores_non_finite_tint_strength_and_text_scale() {
    use std::collections::HashMap;

    use meridian_config::Store;
    use zbus::{OwnedVariant, Variant};

    use super::{
        Cell, INTERFACE, MERIDIAN_GLASS, MERIDIAN_SURFACES, Portal, Rc, RefCell, Session, Source,
    };

    let dir = tempfile::tempdir().expect("tempdir");
    let store = Store::at(dir.path());
    let surfaces = HashMap::from([
        (
            "tint".to_owned(),
            OwnedVariant::try_from(Variant::from(true)).expect("zvariant"),
        ),
        (
            "tint-strength".to_owned(),
            OwnedVariant::try_from(Variant::from(f64::NAN)).expect("zvariant"),
        ),
    ]);
    let glass = HashMap::from([
        (
            "tint".to_owned(),
            OwnedVariant::try_from(Variant::from(true)).expect("zvariant"),
        ),
        (
            "tint-strength".to_owned(),
            OwnedVariant::try_from(Variant::from(f64::NAN)).expect("zvariant"),
        ),
    ]);
    let iface = HashMap::from([(
        "text-scaling-factor".to_owned(),
        OwnedVariant::try_from(Variant::from(f64::NAN)).expect("zvariant"),
    )]);
    let portal = Portal::of(HashMap::from([
        (MERIDIAN_SURFACES.to_owned(), surfaces),
        (MERIDIAN_GLASS.to_owned(), glass),
        (INTERFACE.to_owned(), iface),
    ]));
    let chosen = portal.choices_with(&store);
    assert!(chosen.surface_tint.is_finite());
    assert!(chosen.glass_tint.is_finite());

    let live = Rc::new(Portal {
        ready: Cell::new(true),
        failed: Cell::new(false),
        fallback: store,
        following: RefCell::default(),
        cached: RefCell::default(),
        values: portal.values,
        told: RefCell::default(),
        changes: RefCell::default(),
    });
    let session = Session(Source::Portal(live));
    let (_, scale) = session.text();
    assert!(scale.is_finite() && scale > 0.0);
}
