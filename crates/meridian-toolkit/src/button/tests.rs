use meridian_style::{Choices, Style};

use super::{Button, button, icon_button};
use crate::view::{Fill, Paint, View, WidgetLook};

fn style() -> Style {
    Style::new(Choices::default())
}

fn fill(button: Button<()>) -> Option<Fill> {
    View::from(button).styled_in(&style()).look.fill
}

#[test]
fn each_kind_of_button_is_filled_as_the_style_says() {
    let style = style();
    assert_eq!(
        fill(button("Save").suggested()),
        Some(style.accent.button.into())
    );
    assert_eq!(
        fill(button("Delete").destructive()),
        Some(style.destructive.button.into())
    );
    assert_eq!(fill(button("Back").flat()), None);
    assert_eq!(
        fill(button("Cancel")),
        Some(Paint::Foreground(style.controls(false).fill).into())
    );
}

#[test]
fn a_suggested_or_destructive_button_changes_under_the_pointer_and_pressed() {
    for made in [
        button::<()>("Save").suggested(),
        button("Delete").destructive(),
    ] {
        let look = View::from(made).styled_in(&style()).look;
        let (fill, hovered, pressed) = (look.fill, look.hovered, look.pressed);
        assert!(hovered.is_some() && hovered != fill, "{hovered:?}");
        assert!(pressed.is_some() && pressed != fill && pressed != hovered);
    }
}

#[test]
fn active_button_uses_soft_accent_fill_accent_ink_and_toggled_access_state() {
    let style = style();
    let on = View::from(
        icon_button::<()>("media-playlist-shuffle-symbolic", "Shuffle")
            .flat()
            .active(true),
    )
    .styled_in(&style);
    assert_eq!(on.look.fill, Some(style.accent.soft.into()));
    assert_eq!(on.look.foreground, Some(style.accent.color.into()));
    assert_ne!(on.look.fill, Some(style.accent.button.into()));
    assert!(on.look.hovered.is_some() && on.look.hovered != on.look.fill);
    assert!(
        on.look.pressed.is_some()
            && on.look.pressed != on.look.fill
            && on.look.pressed != on.look.hovered
    );
    assert_eq!(
        on.handlers
            .get()
            .and_then(|h| h.access.as_deref())
            .and_then(|a| a.toggled),
        Some(accesskit::Toggled::True)
    );

    let off = View::from(
        icon_button::<()>("media-playlist-shuffle-symbolic", "Shuffle")
            .flat()
            .active(false),
    )
    .styled_in(&style);
    assert_eq!(off.look.fill, None);
    assert_eq!(
        off.handlers
            .get()
            .and_then(|h| h.access.as_deref())
            .and_then(|a| a.toggled),
        Some(accesskit::Toggled::False)
    );

    let toolbar_on = View::from(
        icon_button::<()>("edit-find-symbolic", "Filter")
            .active(true)
            .on_toolbar(),
    )
    .styled_in(&style);
    assert_eq!(toolbar_on.look.fill, Some(style.accent.soft.into()));
    assert_eq!(toolbar_on.look.foreground, Some(style.accent.color.into()));

    let toolbar_off = View::from(
        icon_button::<()>("edit-find-symbolic", "Filter")
            .active(false)
            .on_toolbar(),
    )
    .styled_in(&style);
    assert_eq!(toolbar_off.look.fill, None);
}

#[test]
fn a_toolbar_flattens_a_plain_button_and_keeps_a_suggested_one_filled() {
    let style = style();
    assert_eq!(fill(button("Cancel").on_toolbar()), None);
    let save = View::from(button::<()>("Save").suggested().on_toolbar());
    assert_eq!(save.layout.least[1], 28.0);
    assert_eq!(
        save.styled_in(&style).look.fill,
        Some(style.accent.button.into())
    );
}

#[test]
fn a_fill_said_of_a_button_wins_over_its_kind_told_before_or_after() {
    let red = [1.0, 0.0, 0.0, 1.0];
    assert_eq!(
        fill(button("Go").background(red).suggested()),
        Some(red.into())
    );
    assert_eq!(
        fill(button("Go").suggested().background(red)),
        Some(red.into())
    );
}

#[test]
fn a_button_uses_squircle_corners_at_every_size() {
    let small = View::from(button::<()>("Find").small());
    assert_eq!(small.layout.least[1], 28.0);
    assert_eq!(small.look.radii, [7.0; 4]);
    let large = View::from(button::<()>("Call").large());
    assert_eq!(large.layout.least[1], 44.0);
    assert_eq!(large.look.radii, [12.0; 4]);
    let symbol = View::from(icon_button::<()>("edit-symbolic", "Edit"));
    assert_eq!(symbol.layout.least, [34.0, 34.0]);
    assert_eq!(symbol.look.radii, [9.0; 4]);
}

#[test]
fn icon_adds_a_leading_symbol_and_toolbar_buttons_keep_full_label_width() {
    let mut typesetter = meridian_text::Typesetter::default();
    let plain = View::from(button::<()>("Save Changes"));
    let with_icon = View::from(button::<()>("Save Changes").icon("document-save-symbolic"));
    let on_bar = View::from(button::<()>("Save Changes").on_toolbar());

    let mut plain_node = crate::tree::Node::new(plain);
    let mut icon_node = crate::tree::Node::new(with_icon);
    let mut bar_node = crate::tree::Node::new(on_bar);

    let (plain_min, plain_nat) =
        plain_node.measure(crate::view::Axis::Across, None, &mut typesetter);
    let (_, icon_nat) = icon_node.measure(crate::view::Axis::Across, None, &mut typesetter);
    let (bar_min, bar_nat) = bar_node.measure(crate::view::Axis::Across, None, &mut typesetter);

    assert!(plain_min < plain_nat, "plain button may ellipsize");
    assert!(
        icon_nat > plain_nat + 16.0,
        "icon+label button widens for its symbol: {icon_nat} vs {plain_nat}"
    );
    assert_eq!(
        bar_min, bar_nat,
        "toolbar text button keeps full width so it overflows instead of clipping"
    );
}

#[test]
fn buttons_and_toolbar_capsules_scale_proportionally_across_density_tiers() {
    assert_eq!(crate::density(), meridian_style::Density::Default);

    for tier in meridian_style::Density::ALL {
        let expected = tier.metrics();
        let style = meridian_style::Style::new(meridian_style::Choices {
            density: tier,
            ..meridian_style::Choices::default()
        });
        crate::density::with_density(tier, || {
            assert_eq!(crate::density(), tier);

            let regular = View::from(button::<()>("Save"));
            assert_eq!(regular.layout.least[1], expected.regular_button);
            assert_eq!(regular.look.radii, [expected.regular_button_radius; 4]);

            let small = View::from(button::<()>("Find").small());
            assert_eq!(small.layout.least[1], expected.small_button);
            assert_eq!(small.look.radii, [expected.small_button_radius; 4]);

            let large = View::from(button::<()>("Continue").large());
            assert_eq!(large.layout.least[1], expected.large_button);
            assert_eq!(large.look.radii, [expected.large_button_radius; 4]);

            let toolbar_from_large = View::from(button::<()>("Save").large().on_toolbar());
            assert_eq!(toolbar_from_large.layout.least[1], expected.small_button);
            let large_from_small = View::from(button::<()>("Continue").small().large());
            assert_eq!(large_from_small.layout.least[1], expected.large_button);

            let toolbar = View::from(button::<()>("Save").on_toolbar()).styled_in(&style);
            assert_eq!(toolbar.layout.least[1], expected.small_button);

            let toolbar_icon =
                View::from(icon_button::<()>("list-add-symbolic", "Add").on_toolbar())
                    .styled_in(&style);
            assert_eq!(
                toolbar_icon.layout.least,
                [expected.small_button, expected.small_button]
            );

            assert_eq!(crate::navigation::capsule_height(), expected.capsule_height);
            assert_eq!(crate::navigation::capsule_radius(), expected.capsule_radius);
            assert_eq!(
                crate::navigation::capsule_height(),
                expected.small_button + 2.0 * crate::navigation::CAPSULE_ROOM
            );
        });
    }
}

#[test]
fn app_glass_lifts_plain_suggested_destructive_and_active_buttons_across_schemes() {
    use meridian_canvas::Contrast;
    use meridian_style::{Scheme, Tier};

    for scheme in [Scheme::Light, Scheme::Dark] {
        let app_on = Style::new(Choices {
            scheme,
            app: true,
            glass: true,
            glass_apps: true,
            shadows: true,
            ..Choices::default()
        });
        let app_off = Style::new(Choices {
            scheme,
            app: true,
            glass: true,
            glass_apps: false,
            shadows: true,
            ..Choices::default()
        });
        let shell = Style::new(Choices {
            scheme,
            app: false,
            glass: true,
            glass_apps: true,
            shadows: true,
            ..Choices::default()
        });

        // Ordinary inline buttons on flat opaque pages stay flat/tinted without glass.
        for inline in [
            button::<()>("Cancel"),
            button("Save").suggested(),
            button("Delete").destructive(),
            button("Filter").active(true),
        ] {
            let look = View::from(inline).styled_in(&app_on).look;
            assert!(
                look.glass.is_none(),
                "ordinary inline button on flat page must stay flat/tinted"
            );
        }

        // Floating / dialog standalone action buttons emit physical crystal glass.
        let bar = app_on.app_glass_surface(Tier::Bar);
        let plain = View::from(button::<()>("Cancel").floating())
            .styled_in(&app_on)
            .look;
        let plain_glass = plain.glass.expect("floating plain button app glass");
        let expected_contrast = if matches!(scheme, Scheme::Dark) {
            Contrast::AdaptiveDark
        } else {
            Contrast::Adaptive
        };
        assert_eq!(plain_glass.frost, bar.frost);
        assert_eq!(plain_glass.contrast, expected_contrast);
        assert_eq!(plain.fill, Some(bar.fill.into()));
        assert!(plain.hovered.is_some() && plain.hovered != plain.fill);
        assert!(plain.pressed.is_some() && plain.pressed != plain.hovered);
        assert!(plain.border.is_none() && plain.box_shadow.is_some());

        let active = View::from(button::<()>("Filter").floating().active(true))
            .styled_in(&app_on)
            .look;
        assert!(active.glass.is_some());
        assert_eq!(active.foreground, Some(app_on.glass_accent().color.into()));
        assert!(active.border.is_none() && active.box_shadow.is_some());

        for (btn, token) in [
            (
                button::<()>("Save").floating().suggested(),
                app_on.app_glass_suggested(),
            ),
            (
                button::<()>("Delete").floating().destructive(),
                app_on.app_glass_destructive(),
            ),
        ] {
            let look = View::from(btn).styled_in(&app_on).look;
            let glass = look.glass.expect("toned button app glass");
            assert_eq!(glass.frost, token.frost);
            assert_eq!(glass.contrast, Contrast::Dark);
            assert_eq!(look.fill, Some(token.fill.into()));
            assert_eq!(look.foreground, Some(token.foreground.into()));
            assert!(look.hovered.is_some() && look.hovered != look.fill);
            assert!(look.pressed.is_some() && look.pressed != look.hovered);
            assert!(look.border.is_none() && look.box_shadow.is_some());
        }

        // App Glass OFF and shell surfaces keep non-glass button styling.
        for other in [&app_off, &shell] {
            for btn in [
                button::<()>("Cancel").floating(),
                button("Save").floating().suggested(),
                button("Delete").floating().destructive(),
                button("Filter").floating().active(true),
            ] {
                assert!(View::from(btn).styled_in(other).look.glass.is_none());
            }
        }
    }
}

#[test]
fn flat_toolbar_and_on_glass_buttons_never_nest_app_glass() {
    let app_on = Style::new(Choices {
        app: true,
        glass: true,
        glass_apps: true,
        shadows: true,
        ..Choices::default()
    });

    for btn in [
        button::<()>("Back").flat(),
        button("Filter").flat().active(true),
        button("Cancel").on_toolbar(),
        button("Filter").active(true).on_toolbar(),
        button("Save").suggested().on_toolbar(),
        button("Delete").destructive().on_toolbar(),
        button("Tab").on_glass(),
        button("Save").suggested().on_glass(),
        button("Delete").destructive().on_glass(),
    ] {
        let look = View::from(btn).styled_in(&app_on).look;
        assert!(
            look.glass.is_none(),
            "flat/toolbar/on_glass button must not nest compositor glass"
        );
        assert!(look.box_shadow.is_none());
    }
}

#[test]
fn button_badge_and_badge_dot_preserve_toolbar_styling_and_window_menu_overflow() {
    use crate::{
        App, Body, Context, Page, ToolbarItem, WidgetInput, WidgetLayout, testing::AppDriver,
        view::Kind,
    };

    fn badge_label_text<M>(view: &View<M>) -> Option<String> {
        let Kind::Overlay(children) = &view.kind else {
            return None;
        };
        let badge = children.get(1)?;
        let Kind::Overlay(inner) = &badge.kind else {
            return None;
        };
        match &inner.first()?.kind {
            Kind::Label(text) => Some(text.text.clone()),
            _ => None,
        }
    }

    struct BadgedToolbarApp {
        opened: usize,
    }

    #[derive(Clone)]
    enum Msg {
        OpenInbox,
    }

    impl App for BadgedToolbarApp {
        type Message = Msg;

        fn update(&mut self, msg: Msg) {
            match msg {
                Msg::OpenInbox => self.opened += 1,
            }
        }

        fn body(&self, _: &Context) -> Body<Msg> {
            Body::page(
                Page::new(crate::view::empty().expand())
                    .title("Workspace Documents")
                    .action(
                        icon_button("mail-unread-symbolic", "Notifications")
                            .badge(4)
                            .on_press(Msg::OpenInbox),
                    )
                    .action(
                        button("Activity Log")
                            .badge_dot(true)
                            .on_press(Msg::OpenInbox),
                    ),
            )
        }
    }

    let style = style();
    let plain_icon: View<()> = icon_button("mail-unread-symbolic", "Inbox").into();
    let Kind::Overlay(plain_children) = &plain_icon.kind else {
        panic!("expected overlay");
    };
    assert_eq!(plain_children.len(), 1);

    let dot_toolbar = icon_button::<()>("mail-unread-symbolic", "Inbox")
        .badge_dot(true)
        .into_toolbar_item()
        .styled_in(&style);
    assert_eq!(dot_toolbar.layout.least, [28.0, 28.0]);
    assert_eq!(dot_toolbar.look.fill, None);
    let Kind::Overlay(dot_children) = &dot_toolbar.kind else {
        panic!("expected overlay");
    };
    assert_eq!(dot_children.len(), 2);
    assert_eq!(dot_children[1].layout.least, [7.0, 7.0]);
    assert_eq!(dot_children[1].look.radii, [3.5; 4]);

    let cleared: View<()> = icon_button("mail-unread-symbolic", "Inbox")
        .badge_dot(true)
        .badge_dot(false)
        .into();
    let Kind::Overlay(cleared_children) = &cleared.kind else {
        panic!("expected overlay");
    };
    assert_eq!(cleared_children.len(), 1);

    let counted = icon_button::<()>("mail-unread-symbolic", "Inbox")
        .badge(3)
        .on_toolbar()
        .into();
    assert_eq!(badge_label_text(&counted).as_deref(), Some("3"));

    let capped = button::<()>("Updates").badge(150).on_toolbar().into();
    assert_eq!(badge_label_text(&capped).as_deref(), Some("99+"));

    let zero: View<()> = icon_button("mail-unread-symbolic", "Inbox").badge(0).into();
    let Kind::Overlay(zero_children) = &zero.kind else {
        panic!("expected overlay");
    };
    assert_eq!(zero_children.len(), 1);

    let mut driver = AppDriver::with_size(260.0, 600.0, |_| BadgedToolbarApp { opened: 0 });
    driver.press("Window Menu");
    assert!(
        driver.shows("Notifications"),
        "badged icon_button must overflow into window menu"
    );
    assert!(
        driver.shows("Activity Log"),
        "badged text button must overflow into window menu with its own label"
    );
    driver.press("Notifications");
    assert_eq!(driver.with(|app| app.opened), 1);
}
