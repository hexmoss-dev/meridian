use std::{cell::RefCell, rc::Rc, time::Duration};

use meridian_locale::tr;
use meridian_services::audio::{KEY_ACTION, KEY_PRESS};
use meridian_toolkit::{
    Context, Widget, WidgetLayout, WidgetLook,
    canvas::Contrast,
    empty, label,
    style::{Choices, Scheme, Style, Tier},
    surface::{Component, Output, Surface, WindowOptions, window},
    testing::Driver,
};

use super::*;
use crate::keypad::KeySound;

struct FaceProbe {
    face: Face,
    output: Output,
    choices: Choices,
    with_card: bool,
    submitted: u32,
    sounds: Rc<RefCell<Vec<(&'static str, f64)>>>,
}

impl FaceProbe {
    fn new(
        sender: &Sender<Said>,
        choices: Choices,
        pin: Option<usize>,
        open_menu: Option<Menu>,
    ) -> Self {
        let output = Output::new("eDP-1", 1280, 800);
        let told = sender.clone();
        let sounds: Rc<RefCell<Vec<(&'static str, f64)>>> = Rc::default();
        let played = Rc::clone(&sounds);
        let face = Face {
            power: Power::All,
            tell: Rc::new(move |said| told.send(said)),
            time: ("12:34".to_owned(), "Monday, December 21".to_owned()),
            name: "Alex".to_owned(),
            picture: None,
            pickable: false,
            password: Secret::default(),
            placeholder: "Password".to_owned(),
            secret: true,
            revealed: false,
            refusals: 0,
            line: Line::Hint,
            hint: String::new(),
            caps_lock: false,
            waiting: false,
            disabled: false,
            pin,
            pin_offered: pin.is_some(),
            touchscreen: pin.is_some(),
            menu: open_menu.map(|menu| (output.name.clone(), menu)),
            layouts: Layouts {
                names: vec!["English".to_owned(), "German".to_owned()],
                short: vec!["en".to_owned(), "de".to_owned()],
                active: 1,
            },
            keys: Keys {
                available: true,
                ..Keys::default()
            },
            battery: None,
            heights: HashMap::new(),
            desktops: vec!["Meridian".to_owned(), "Fallback".to_owned()],
            desktop: 0,
            key_sound: KeySound {
                enabled: true,
                volume: 0.5,
            },
            play_sound: Rc::new(move |name, volume| played.borrow_mut().push((name, volume))),
            _clock: sender.after(Duration::from_secs(3600), Said::Tick),
            _settings: None,
            _keyboard: None,
            _battery: Battery::inert(),
        };
        Self {
            face,
            output,
            choices,
            with_card: true,
            submitted: 0,
            sounds,
        }
    }
}

impl Component for FaceProbe {
    type Message = Said;

    fn choices(&self, _session: Choices) -> Choices {
        self.choices
    }

    fn update(&mut self, message: Said) {
        if matches!(self.face.update(message), Some(Said::Submitted)) {
            self.submitted += 1;
        }
    }

    fn view(&self, _cx: &Context) -> Vec<Surface<Said>> {
        let cards = if self.with_card {
            vec![look::card(label("Now Playing").into()).key("face-test-card")]
        } else {
            Vec::new()
        };
        let parts = Parts {
            cards,
            ..Parts::default()
        };
        vec![window(
            "face-probe",
            WindowOptions::new(),
            self.face.view(&self.output, |said| said, parts),
        )]
    }
}

fn close_color(left: [f32; 4], right: [f32; 4]) -> bool {
    left.into_iter()
        .zip(right)
        .all(|(a, b)| (a - b).abs() < 0.002)
}

#[test]
fn pill_layout_corner_card_and_menu_use_shell_glass_when_enabled() {
    let choices = Choices {
        scheme: Scheme::Dark,
        glass: true,
        ..Choices::default()
    };
    let style = Style::new(choices);
    let driver = Driver::with_size(1280.0, 800.0, move |sender| {
        FaceProbe::new(&sender, choices, None, Some(Menu::Power))
    });

    let card_glass = style.glass(Tier::Card).fill;
    let menu_glass = style.glass(Tier::Menu).fill;

    // Untinted Dark Tier::Bar uses shader contrast with zero fill paint.
    for key in ["face-password-pill", "face-layout-pill"] {
        assert!(
            driver.drawn_background_of_key(key).is_none(),
            "{key} on untinted Dark glass relies on shader contrast with no solid fill"
        );
        let glass = driver
            .drawn_glass_of_key(key)
            .unwrap_or_else(|| panic!("expected glass node for {key}"));
        assert_eq!(glass.contrast, Contrast::AdaptiveDark);
    }
    assert!(driver.drawn_background_of_key(Part::Corner).is_none());
    assert_eq!(
        driver
            .drawn_glass_of_key(Part::Corner)
            .expect("corner glass")
            .contrast,
        Contrast::AdaptiveDark
    );

    let expected_rim = Style::new(choices).floating_rim();
    let card_bg = driver
        .drawn_background_of_key("face-test-card")
        .expect("media/notifications card background");
    assert!(
        close_color(card_bg.color, card_glass),
        "look::card should paint Tier::Card glass fill"
    );
    assert!(
        card_bg.border.is_none(),
        "frosted Tier::Card uses double-hairline SurfaceRim without plain border"
    );
    let (card_outer, card_inner) = driver.drawn_rims_of_key("face-test-card");
    assert_eq!(
        card_outer.expect("card outer rim").color,
        expected_rim.outer_color()
    );
    let card_inner = card_inner.expect("card inner rim");
    assert_eq!(card_inner.color, expected_rim.inner_top());
    assert_eq!(card_inner.bottom, Some(expected_rim.inner_bottom()));

    let menu_bg = driver
        .drawn_background_of_key(Part::Menu)
        .expect("open power menu background");
    assert!(
        close_color(menu_bg.color, menu_glass),
        "open power menu should paint Tier::Menu glass fill: got {:?}, expected {:?}",
        menu_bg.color,
        menu_glass
    );
    assert!(
        menu_bg.border.is_none(),
        "frosted Tier::Menu uses double-hairline SurfaceRim without plain border"
    );
    let (menu_outer, menu_inner) = driver.drawn_rims_of_key(Part::Menu);
    assert_eq!(
        menu_outer.expect("menu outer rim").color,
        expected_rim.outer_color()
    );
    let menu_inner = menu_inner.expect("menu inner rim");
    assert_eq!(menu_inner.color, expected_rim.inner_top());
    assert_eq!(menu_inner.bottom, Some(expected_rim.inner_bottom()));

    // Cards and menus on Lock/Greeter sample the intra-canvas wallpaper, not
    // behind the surface window.
    let card_pane = driver
        .drawn_glass_of_key("face-test-card")
        .expect("card glass");
    assert_eq!(card_pane.contrast, Contrast::None);
    assert_eq!(card_pane.at_edge, [true; 4]);
    assert!(!card_pane.behind_window);

    let menu_pane = driver.drawn_glass_of_key(Part::Menu).expect("menu glass");
    assert_eq!(menu_pane.contrast, Contrast::None);
    assert_eq!(menu_pane.at_edge, [true; 4]);
    assert!(!menu_pane.behind_window);
}

#[test]
fn face_surfaces_fall_back_to_solid_rimmed_chrome_when_glass_is_off() {
    let choices = Choices {
        scheme: Scheme::Dark,
        glass: false,
        ..Choices::default()
    };
    let style = Style::new(choices);
    let driver = Driver::with_size(1280.0, 800.0, move |sender| {
        FaceProbe::new(&sender, choices, None, Some(Menu::Power))
    });

    for key in ["face-password-pill", "face-layout-pill"] {
        let bg = driver
            .drawn_background_of_key(key)
            .unwrap_or_else(|| panic!("expected solid background for {key}"));
        assert!(
            close_color(bg.color, style.overlay.background),
            "{key} with glass off should paint solid overlay fill: got {:?}, expected {:?}",
            bg.color,
            style.overlay.background
        );
        assert!(
            bg.border.is_some(),
            "{key} with glass off should draw a 1 px rim"
        );
    }

    let expected_rim = style.floating_rim();
    let card_bg = driver
        .drawn_background_of_key("face-test-card")
        .expect("expected solid background for face-test-card");
    assert!(
        close_color(card_bg.color, style.overlay.background),
        "face-test-card with glass off should paint solid overlay fill"
    );
    assert!(card_bg.border.is_none());
    let (card_outer, card_inner) = driver.drawn_rims_of_key("face-test-card");
    assert_eq!(
        card_outer.expect("card outer rim").color,
        expected_rim.outer_color()
    );
    assert_eq!(
        card_inner.expect("card inner rim").color,
        expected_rim.inner_top()
    );

    let corner_bg = driver
        .drawn_background_of_key(Part::Corner)
        .expect("expected solid background for Part::Corner");
    assert!(close_color(corner_bg.color, style.overlay.background));
    assert!(corner_bg.border.is_some());

    let menu_bg = driver
        .drawn_background_of_key(Part::Menu)
        .expect("open power menu solid background");
    assert!(
        close_color(menu_bg.color, style.floating.background),
        "open power menu with glass off should paint solid floating fill"
    );
    assert!(menu_bg.border.is_none());
    let (menu_outer, menu_inner) = driver.drawn_rims_of_key(Part::Menu);
    assert_eq!(
        menu_outer.expect("menu outer rim").color,
        expected_rim.outer_color()
    );
    assert_eq!(
        menu_inner.expect("menu inner rim").color,
        expected_rim.inner_top()
    );
}

#[test]
fn touch_pin_pad_renders_individual_glass_buttons_without_outer_card_border() {
    let choices = Choices {
        scheme: Scheme::Dark,
        glass: true,
        ..Choices::default()
    };
    let driver = Driver::with_size(1280.0, 800.0, move |sender| {
        let mut probe = FaceProbe::new(&sender, choices, Some(4), None);
        probe.with_card = false;
        probe
    });

    assert!(
        driver.drawn_background_of_key("face-pin-pad").is_none(),
        "PIN pad container must not draw an outer glass card or border"
    );

    // Dark untinted Tier::Bar glass relies on shader contrast with zero solid
    // fill paint, while Light keeps its subtle cool glass sheen.
    for slot in 0_usize..11 {
        assert!(
            driver
                .drawn_background_of_key(("face-pin-key", slot))
                .is_none(),
            "Dark PIN key {slot} relies on shader contrast with no solid fill"
        );
        assert_eq!(
            driver
                .drawn_glass_of_key(("face-pin-key", slot))
                .unwrap_or_else(|| panic!("expected dark PIN glass {slot}"))
                .contrast,
            Contrast::AdaptiveDark
        );
    }

    let light_choices = Choices {
        scheme: Scheme::Light,
        glass: true,
        ..Choices::default()
    };
    let light_bar = Style::new(light_choices).glass(Tier::Bar).fill;
    let light_driver = Driver::with_size(1280.0, 800.0, move |sender| {
        let mut probe = FaceProbe::new(&sender, light_choices, Some(4), None);
        probe.with_card = false;
        probe
    });
    assert!(
        light_driver
            .drawn_background_of_key("face-pin-pad")
            .is_none(),
        "PIN pad container must not draw an outer glass card or border in Light mode"
    );
    assert!(light_driver.drawn_glass_of_key("face-pin-pad").is_none());
    for slot in 0_usize..11 {
        let key_bg = light_driver
            .drawn_background_of_key(("face-pin-key", slot))
            .unwrap_or_else(|| panic!("expected light PIN sheen {slot}"));
        assert!(close_color(key_bg.color, light_bar));
        assert!(key_bg.border.is_none());
        let key_glass = light_driver
            .drawn_glass_of_key(("face-pin-key", slot))
            .unwrap_or_else(|| panic!("expected light PIN glass {slot}"));
        assert_eq!(key_glass.frost, 2);
        assert_eq!(key_glass.contrast, Contrast::Adaptive);
    }
    assert!(light_driver.drawn_glass_of_key("face-pin-pill").is_some());
    assert!(light_driver.drawn_glass_of_key(Part::Corner).is_some());

    let opaque_choices = Choices {
        scheme: Scheme::Dark,
        glass: false,
        ..Choices::default()
    };
    let opaque_style = Style::new(opaque_choices);
    let opaque_driver = Driver::with_size(1280.0, 800.0, move |sender| {
        let mut probe = FaceProbe::new(&sender, opaque_choices, Some(4), None);
        probe.with_card = false;
        probe
    });
    assert!(
        opaque_driver
            .drawn_background_of_key("face-pin-pad")
            .is_none(),
        "PIN pad container must not draw an outer panel or border when glass is off"
    );
    for slot in 0_usize..11 {
        let key_bg = opaque_driver
            .drawn_background_of_key(("face-pin-key", slot))
            .unwrap_or_else(|| panic!("expected opaque PIN key {slot}"));
        assert!(close_color(key_bg.color, opaque_style.overlay.background));
        assert!(key_bg.border.is_some());
    }
}

#[test]
fn pin_keypad_plays_press_and_action_sounds_when_enabled_and_skips_when_disabled() {
    let choices = Choices {
        scheme: Scheme::Dark,
        glass: true,
        ..Choices::default()
    };
    let mut enabled = Driver::with_size(1280.0, 800.0, move |sender| {
        let mut probe = FaceProbe::new(&sender, choices, Some(4), None);
        probe.face.key_sound = KeySound {
            enabled: true,
            volume: 0.65,
        };
        probe
    });
    enabled.press("1");
    enabled.press("2");
    enabled.press(&tr!("delete"));
    enabled.press("3");
    enabled.press("4");
    enabled.press("5");
    assert_eq!(enabled.with(|probe| probe.submitted), 1);
    assert_eq!(
        enabled.with(|probe| probe.face.password.as_str().to_owned()),
        "1345"
    );
    assert_eq!(
        enabled.with(|probe| probe.sounds.borrow().clone()),
        vec![
            (KEY_PRESS, 0.65),
            (KEY_PRESS, 0.65),
            (KEY_ACTION, 0.65),
            (KEY_PRESS, 0.65),
            (KEY_PRESS, 0.65),
            (KEY_PRESS, 0.65),
        ]
    );

    // Hardware keyboard input updates the PIN without playing touch OSK clicks.
    enabled.send(Said::Erase);
    enabled.send(Said::Digit('9'));
    assert_eq!(enabled.with(|probe| probe.submitted), 2);
    assert_eq!(
        enabled.with(|probe| probe.face.password.as_str().to_owned()),
        "1349"
    );
    assert_eq!(
        enabled.with(|probe| probe.sounds.borrow().len()),
        6,
        "hardware keyboard PIN input must not trigger touch keypad click sounds"
    );

    let mut disabled = Driver::with_size(1280.0, 800.0, move |sender| {
        let mut probe = FaceProbe::new(&sender, choices, Some(4), None);
        probe.face.key_sound = KeySound {
            enabled: false,
            volume: 0.65,
        };
        probe
    });
    disabled.press("7");
    disabled.press(&tr!("delete"));
    assert!(
        disabled.with(|probe| probe.sounds.borrow().is_empty()),
        "disabled key_sound must skip click sounds"
    );
    assert!(disabled.with(|probe| probe.face.password.is_empty()));

    let mut muted = Driver::with_size(1280.0, 800.0, move |sender| {
        let mut probe = FaceProbe::new(&sender, choices, Some(4), None);
        probe.face.key_sound = KeySound {
            enabled: true,
            volume: 0.0,
        };
        probe
    });
    muted.press("8");
    assert!(
        muted.with(|probe| probe.sounds.borrow().is_empty()),
        "zero volume must skip click sounds"
    );
}

#[test]
fn face_glass_tracks_light_scheme_tokens_without_hardcoded_white_fills() {
    let choices = Choices {
        scheme: Scheme::Light,
        glass: true,
        ..Choices::default()
    };
    let style = Style::new(choices);
    let driver = Driver::with_size(1280.0, 800.0, move |sender| {
        FaceProbe::new(&sender, choices, None, Some(Menu::Layouts))
    });

    let bar_glass = style.glass(Tier::Bar).fill;
    let menu_glass = style.glass(Tier::Menu).fill;
    for key in ["face-password-pill", "face-layout-pill"] {
        let bg = driver
            .drawn_background_of_key(key)
            .unwrap_or_else(|| panic!("expected light glass cool sheen for {key}"));
        assert!(close_color(bg.color, bar_glass));
        assert!(bg.border.is_none());
        let glass = driver
            .drawn_glass_of_key(key)
            .unwrap_or_else(|| panic!("expected light glass for {key}"));
        assert_eq!(glass.frost, 2);
        assert_eq!(glass.contrast, Contrast::Adaptive);
    }
    let layouts_bg = driver
        .drawn_background_of_key(Part::Layouts)
        .expect("open layouts menu background");
    assert!(close_color(layouts_bg.color, menu_glass));
    assert!(layouts_bg.border.is_none());
    let expected_rim = style.floating_rim();
    let (outer, inner) = driver.drawn_rims_of_key(Part::Layouts);
    assert_eq!(
        outer.expect("layouts outer rim").color,
        expected_rim.outer_color()
    );
    let inner = inner.expect("layouts inner rim");
    assert_eq!(inner.color, expected_rim.inner_top());
    assert_eq!(inner.bottom, Some(expected_rim.inner_bottom()));
}

#[test]
fn face_root_foreground_adapts_to_glass_polarity_and_stays_white_when_opaque() {
    use meridian_toolkit::Paint;

    struct ForegroundProbe {
        face: Face,
        output: Output,
        choices: Choices,
    }

    impl Component for ForegroundProbe {
        type Message = Said;

        fn choices(&self, _session: Choices) -> Choices {
            self.choices
        }

        fn update(&mut self, message: Said) {
            let _ = self.face.update(message);
        }

        fn view(&self, _cx: &Context) -> Vec<Surface<Said>> {
            let probe = empty()
                .min_size(16.0, 16.0)
                .background(Paint::Foreground(1.0))
                .key("face-fg-probe");
            let parts = Parts {
                cards: vec![probe],
                ..Parts::default()
            };
            vec![window(
                "face-fg",
                WindowOptions::new(),
                self.face.view(&self.output, |said| said, parts),
            )]
        }
    }

    let measure_fg = |choices: Choices| {
        let driver = Driver::with_size(1280.0, 800.0, move |sender| {
            let base = FaceProbe::new(&sender, choices, None, None);
            ForegroundProbe {
                face: base.face,
                output: base.output,
                choices,
            }
        });
        driver
            .drawn_background_of_key("face-fg-probe")
            .expect("foreground probe")
            .color
    };

    let light_glass = Choices {
        scheme: Scheme::Light,
        glass: true,
        ..Choices::default()
    };
    let dark_glass = Choices {
        scheme: Scheme::Dark,
        glass: true,
        ..Choices::default()
    };
    let opaque_light = Choices {
        scheme: Scheme::Light,
        glass: false,
        ..Choices::default()
    };

    assert!(close_color(
        measure_fg(light_glass),
        Style::new(light_glass).glass(Tier::Card).foreground
    ));
    assert!(close_color(
        measure_fg(dark_glass),
        Style::new(dark_glass).glass(Tier::Card).foreground
    ));
    assert!(close_color(measure_fg(opaque_light), look::WHITE));

    // Frosted Tier::Card stays anchored to the active scheme across polarity
    // flips while adaptive Tier::Bar and glass error ink follow bright flips.
    let flipped = Style::new(dark_glass).for_glass_polarity(true);
    assert!(close_color(
        flipped.glass(Tier::Card).foreground,
        Style::new(dark_glass).glass(Tier::Card).foreground
    ));
    assert!(close_color(
        flipped.glass(Tier::Bar).foreground,
        Style::new(light_glass).glass(Tier::Bar).foreground
    ));
    assert!(meridian_toolkit::style::contrast_ratio(flipped.error.color, look::WHITE) >= 4.5);
}

#[test]
fn corner_and_layout_buttons_expose_accessible_names() {
    use meridian_toolkit::Role;

    let mut driver = Driver::with_size(1280.0, 800.0, |sender| {
        FaceProbe::new(&sender, Choices::default(), None, None)
    });
    assert!(driver.shows(&tr!("on-screen-keyboard")));
    assert!(driver.shows(&tr!("power")));
    assert!(driver.shows("English"));

    driver.press_as(Role::Button, &tr!("power"));
    assert!(driver.with(|probe| probe.face.menu == Some(("eDP-1".to_owned(), Menu::Power))));

    driver.press_as(Role::Button, "English");
    assert!(driver.with(|probe| probe.face.menu == Some(("eDP-1".to_owned(), Menu::Layouts))));
}

#[test]
fn escape_on_another_output_closes_open_menu_and_consumes_press() {
    let driver = Driver::with_size(1280.0, 800.0, |sender| {
        FaceProbe::new(&sender, Choices::default(), None, Some(Menu::Power))
    });
    let leaked = driver.with(|probe| probe.face.menu.clone());
    assert_eq!(leaked, Some(("eDP-1".to_owned(), Menu::Power)));

    let mut probe = FaceProbe::new(
        &driver.sender(),
        Choices::default(),
        None,
        Some(Menu::Power),
    );
    let forwarded = probe.face.update(Said::Escape {
        output: "HDMI-1".to_owned(),
        pressed: true,
    });
    assert!(forwarded.is_none());
    assert_eq!(probe.face.menu, None);

    // Pressing Escape once the menu is already closed still forwards to caller.
    let forwarded = probe.face.update(Said::Escape {
        output: "HDMI-1".to_owned(),
        pressed: true,
    });
    assert!(matches!(
        forwarded,
        Some(Said::Escape { pressed: true, .. })
    ));
}

#[test]
fn clicking_outside_open_menu_dismisses_it() {
    let choices = Choices {
        scheme: Scheme::Dark,
        glass: true,
        ..Choices::default()
    };
    let mut driver = Driver::with_size(1280.0, 800.0, move |sender| {
        FaceProbe::new(&sender, choices, None, Some(Menu::Power))
    });
    assert!(driver.with(|probe| probe.face.menu.is_some()));
    driver.click_at(100.0, 100.0);
    assert!(
        driver.with(|probe| probe.face.menu.is_none()),
        "clicking outside an open menu must dismiss it"
    );
}

#[test]
fn logind_refusal_reports_greeter_and_lock_errors_while_skipping_polkit_cancel() {
    let denied = zbus::Error::Failure("access denied".into());
    assert_eq!(
        logind_refusal(Power::Suspend, &denied),
        Some(tr!("not-allowed-while-locked"))
    );
    assert_eq!(
        logind_refusal(Power::All, &denied),
        Some(tr!("not-allowed"))
    );

    let dismissed = zbus::Error::MethodError(
        zbus::names::OwnedErrorName::try_from(
            "org.freedesktop.PolicyKit1.Error.NotAuthorizedDismissed",
        )
        .expect("error name"),
        Some("Authentication dialog was dismissed by the user".into()),
        zbus::Message::method_call("/", "Test")
            .build(&())
            .expect("message"),
    );
    assert_eq!(logind_refusal(Power::All, &dismissed), None);
    assert_eq!(
        logind_refusal(Power::Suspend, &dismissed),
        Some(tr!("not-allowed-while-locked"))
    );
}
