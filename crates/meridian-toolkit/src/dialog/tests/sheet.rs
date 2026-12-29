use meridian_canvas::{Edit, NodeData};
use meridian_style::{Choices, Scheme, Style};

use super::{framed_place, keyed, laid_out_root, render_sheet_surface};
use crate::{draw::drawn_edits, view::View};

#[test]
fn a_dialog_casts_a_dialog_s_shadow_its_header_moving_the_window_its_title_centred() {
    let style = Style::new(Choices {
        scheme: Scheme::Dark,
        glass: false,
        shadows: true,
        ..Choices::default()
    });
    let dialog: View<()> = super::super::dialog("Properties", (), crate::view::empty())
        .width(400.0)
        .no_scrim()
        .into();
    let edits = drawn_edits(dialog.styled_in(&style), 600.0, 400.0);
    let shadow = edits.iter().find_map(|edit| match edit {
        Edit::Node {
            node: NodeData::Shadow(shadow),
            ..
        } => Some(shadow),
        _ => None,
    });
    assert_eq!(
        shadow.map(|shadow| shadow.blur),
        Some(style.shadows.dialog.blur)
    );

    let mut node = crate::tree::Node::new(
        super::super::dialog("Properties", (), crate::view::empty())
            .width(400.0)
            .no_scrim()
            .into(),
    );
    node.allocate(
        crate::tree::Place {
            x: 0.0,
            y: 0.0,
            width: 600.0,
            height: 400.0,
        },
        &mut meridian_text::Typesetter::default(),
    );
    let header = keyed(&node, crate::view::Key::of("header")).expect("the header");
    assert!(
        header.handlers.get().is_some_and(|h| h.moves_window),
        "the header moves the window"
    );
    let title = &header.children[0].place;
    let middle = header.place.x + header.place.width / 2.0;
    assert!(
        (title.x + title.width / 2.0 - middle).abs() < 1.0,
        "the title at {title:?} in the middle of {:?}",
        header.place
    );
}

#[test]
fn a_dialog_that_is_the_whole_of_its_window_fills_it_and_one_over_a_window_lies_along_its_bottom() {
    use crate::WidgetLayout;
    // On a surface as large as it asks for, as a window sized to its
    // view is.
    let laid = |dialog: View<()>| {
        let mut typesetter = meridian_text::Typesetter::default();
        let mut node = crate::tree::Node::new(dialog);
        let height = node
            .measure(crate::Axis::Down, Some(400.0), &mut typesetter)
            .1;
        let whole = crate::tree::Place {
            x: 0.0,
            y: 0.0,
            width: 400.0,
            height,
        };
        node.allocate_root(whole, &mut typesetter);
        (whole, node.place)
    };
    let (_, over) = laid(
        super::super::dialog("Rename", (), crate::view::empty())
            .width(400.0)
            .no_scrim()
            .into(),
    );
    assert_eq!(
        (over.x, over.width),
        (
            super::super::BOTTOM_INSET,
            400.0 - 2.0 * super::super::BOTTOM_INSET
        ),
        "along the bottom: {over:?}"
    );
    let (whole, card) = laid(
        super::super::dialog("Rename", (), crate::view::empty())
            .width(400.0)
            .whole_window()
            .into(),
    );
    assert_eq!(card, whole);
}

#[test]
fn a_toast_floats_in_the_shade_and_shadow_of_a_pill() {
    let solid_style = Style::new(Choices {
        scheme: Scheme::Dark,
        app: true,
        glass_apps: false,
        shadows: true,
        ..Choices::default()
    });
    let toast: View<()> = super::super::toast("Saved", ()).into();
    let edits = drawn_edits(toast.styled_in(&solid_style), 300.0, 100.0);
    let nodes: Vec<&NodeData> = edits
        .iter()
        .filter_map(|edit| match edit {
            Edit::Node { node, .. } => Some(node),
            _ => None,
        })
        .collect();
    assert!(!nodes.iter().any(|node| matches!(node, NodeData::Glass(_))));
    let fill = nodes.iter().find_map(|node| match node {
        NodeData::Rectangle(rectangle) => Some(rectangle),
        _ => None,
    });
    assert_eq!(
        fill.map(|fill| fill.color),
        Some(solid_style.floating.background)
    );
    let shadow = nodes.iter().find_map(|node| match node {
        NodeData::Shadow(shadow) => Some(shadow),
        _ => None,
    });
    let shadow = shadow.expect("a shadow");
    assert_eq!(
        (shadow.offset.y, shadow.blur, shadow.color),
        (
            solid_style.shadows.bar.y,
            solid_style.shadows.bar.blur,
            solid_style.shadows.bar.color
        )
    );

    let glass_style = Style::new(Choices {
        scheme: Scheme::Dark,
        app: true,
        glass: true,
        glass_apps: true,
        shadows: true,
        ..Choices::default()
    });
    let glass_toast: View<()> = super::super::toast("Saved", ()).into();
    let glass_edits = drawn_edits(glass_toast.styled_in(&glass_style), 300.0, 100.0);
    let glass_nodes: Vec<&NodeData> = glass_edits
        .iter()
        .filter_map(|edit| match edit {
            Edit::Node { node, .. } => Some(node),
            _ => None,
        })
        .collect();
    assert!(
        glass_nodes
            .iter()
            .any(|node| matches!(node, NodeData::Glass(_)))
    );
    let glass_fill = glass_nodes.iter().find_map(|node| match node {
        NodeData::Rectangle(rectangle) => Some(rectangle.color),
        _ => None,
    });
    assert_eq!(
        glass_fill,
        Some(
            glass_style
                .app_glass_surface(meridian_style::Tier::Menu)
                .fill
        )
    );
}

#[test]
fn dialog_form_and_busy_builders_bundle_scrim_and_support_max_height() {
    let plain: View<()> = super::super::dialog("Info", (), crate::view::label("Details"))
        .max_height(200.0)
        .into();
    let node = crate::tree::Node::new(plain);
    assert_eq!(node.children.len(), 2, "scrim + sheet");

    let form: View<()> = super::super::form_dialog("Edit", crate::view::label("Field"))
        .max_height(240.0)
        .cancel("Cancel", ())
        .destructive_confirm("Delete", Some(()))
        .into();
    let form_node = crate::tree::Node::new(form);
    assert_eq!(form_node.children.len(), 2, "form bundles scrim + sheet");

    let busy: View<()> = super::super::busy_dialog("Working", "Please wait...").into();
    let busy_node = crate::tree::Node::new(busy);
    assert_eq!(busy_node.children.len(), 2, "busy bundles scrim + sheet");
}

#[test]
fn bottom_sheet_inset_and_corners_follow_window_across_corner_presets() {
    use crate::WidgetLayout;
    use meridian_style::CONTINUOUS;

    for (scale, simple, expected_inset) in [
        (0.0, false, 3.0),
        (0.5, false, 3.0),
        (1.0, false, 5.0),
        (1.5, false, 8.0),
        (2.0, false, 10.0),
        (2.0, true, 10.0),
    ] {
        let style = Style::new(Choices {
            corner_scale: scale,
            simple_corners: simple,
            ..Choices::default()
        });
        let view: View<()> =
            super::super::dialog("Rename", (), crate::view::empty().min_size(0.0, 160.0))
                .width(400.0)
                .no_scrim()
                .into();
        let mut node = crate::tree::Node::new(view.styled_in(&style));
        let mut typesetter = meridian_text::Typesetter::default();
        node.allocate_root(
            crate::tree::Place {
                x: 0.0,
                y: 0.0,
                width: 360.0,
                height: 600.0,
            },
            &mut typesetter,
        );
        assert!(
            (node.place.x - expected_inset).abs() < 0.01
                && (node.place.width - (360.0 - 2.0 * expected_inset)).abs() < 0.01
                && (600.0 - (node.place.y + node.place.height) - expected_inset).abs() < 0.01,
            "scale={scale}: bottom sheet place {:?}",
            node.place
        );
        let divisor = if simple { 1.0 } else { CONTINUOUS };
        let expected_radius =
            (meridian_style::WINDOW_RADIUS * scale - expected_inset / divisor).max(0.0);
        let drawn = node.look.drawn_radii(node.place.width, node.place.height)[0];
        assert!(
            (drawn - expected_radius).abs() < 1e-4,
            "scale={scale} simple={simple}: drawn={drawn} expected={expected_radius}"
        );
    }
}

#[test]
fn dialog_close_button_is_equidistant_from_top_and_right_and_scroll_clears_sheet_corner() {
    use crate::WidgetLayout;

    let style = Style::new(Choices {
        corner_scale: 2.0,
        ..Choices::default()
    });
    let view: View<()> =
        super::super::dialog("Details", (), crate::view::empty().min_size(0.0, 600.0))
            .max_height(200.0)
            .no_scrim()
            .into();
    let node = crate::draw::drawn(view.styled_in(&style), 600.0, 500.0);
    let header = keyed(&node, crate::view::Key::of("header")).expect("header");
    let close = keyed(header, crate::view::Key::of("close")).expect("close");
    let top_gap = close.place.y;
    let right_gap = header.place.width - (close.place.x + close.place.width);
    assert!(
        (top_gap - right_gap).abs() < 0.01,
        "close button gaps top={top_gap} right={right_gap}"
    );

    let scrolled = crate::draw::find_scroll(&node).expect("scrolled dialog content");
    assert!(
        (scrolled.bar_ends.1 - super::super::SHEET_RADIUS * 2.0).abs() < 1e-4,
        "dialog scrollbar end should clear scaled sheet corner: {:?}",
        scrolled.bar_ends
    );
}

#[test]
fn narrow_dialog_sheet_uses_opaque_window_surface_and_shadow() {
    for scheme in [Scheme::Light, Scheme::Dark] {
        for glass in [false, true] {
            for app in [false, true] {
                let style = Style::new(Choices {
                    scheme,
                    glass,
                    app,
                    shadows: true,
                    ..Choices::default()
                });
                let wide = render_sheet_surface(&style, 700.0);
                let narrow = render_sheet_surface(&style, 360.0);

                assert!(wide.place.width <= 400.0 + 1e-3 && wide.place.x > 100.0);
                let inset = crate::app_window::window_inset(style.corner_scale);
                assert!((narrow.place.x - inset).abs() < 0.01);
                assert!((narrow.place.width - (360.0 - 2.0 * inset)).abs() < 0.01);
                assert!(!wide.has_glass && !narrow.has_glass);
                assert_eq!(wide.fill, Some(style.dialog.background));
                assert_eq!(narrow.fill, wide.fill);
                assert_eq!(narrow.shadow, wide.shadow);
                assert_eq!(
                    narrow.shadow,
                    Some((
                        style.shadows.dialog.y,
                        style.shadows.dialog.blur,
                        style.shadows.dialog.color,
                    ))
                );
            }
        }
    }
}

#[test]
fn toast_color_chooser_banner_and_bottom_answers_follow_density() {
    use crate::WidgetLayout;
    use meridian_style::Density;

    for tier in Density::ALL {
        let expected = tier.metrics();
        let style = Style::new(Choices {
            density: tier,
            ..Choices::default()
        });
        crate::density::with_density(tier, || {
            let toast_view = View::from(super::super::toast("Saved", ()).action("Undo", ()))
                .align(crate::Align::Center, crate::Align::End)
                .styled_in(&style);
            let toast_node = crate::draw::drawn(toast_view, 500.0, 200.0);
            assert!((toast_node.place.height - (expected.small_button + 12.0)).abs() < 0.5);
            let action = keyed(&toast_node, crate::view::Key::of("action")).expect("action");
            assert!((action.place.height - expected.small_button).abs() < 0.5);
            assert!((action.look.radii[0] - expected.small_button_radius).abs() < 0.01);

            let chooser_view =
                super::super::color_chooser("Color", Some(0x3584e4), "#3584e4", |_| (), |_| (), ())
                    .styled_in(&style);
            let chooser_node = crate::draw::drawn(chooser_view, 600.0, 600.0);
            let field = keyed(&chooser_node, crate::view::Key::of("field")).expect("field");
            let preview = keyed(&chooser_node, crate::view::Key::of("preview")).expect("preview");
            assert!((field.place.height - expected.regular_button).abs() < 0.5);
            assert!((preview.place.width - expected.regular_button).abs() < 0.5);
            assert!((preview.place.height - expected.regular_button).abs() < 0.5);
            assert!((field.look.radii[0] - expected.regular_button_radius).abs() < 0.01);
            assert!((preview.look.radii[0] - expected.regular_button_radius).abs() < 0.01);

            let banner_view = View::from(super::super::banner("Offline").action("Retry", ()))
                .align(crate::Align::Fill, crate::Align::Start)
                .styled_in(&style);
            let banner_node = crate::draw::drawn(banner_view, 500.0, 200.0);
            assert!(
                banner_node.place.height >= expected.regular_button + 14.0 - 0.5,
                "{tier:?} banner height {}",
                banner_node.place.height
            );

            let alert_view: View<u8> = super::super::alert("Delete")
                .answer("Cancel", super::super::Answer::Plain, 0)
                .into();
            let narrow_alert = laid_out_root(alert_view, &style, 360.0, 600.0);
            let (_, _, _, answer_h) = framed_place(
                &narrow_alert.children[1],
                crate::view::Key::of(("answer", 0_usize)),
            );
            assert!((answer_h - (expected.large_button + 6.0)).abs() < 0.5);
        });
    }
}

fn sample_lightbox_view() -> View<()> {
    use crate::{
        Align, Insets, MenuItem, Side, Widget, WidgetLayout, WidgetLook, button, icon_button,
        label, menu, navigation, paint,
    };

    let loading_card = crate::overlay![label("Loading...")]
        .min_size(200.0, 80.0)
        .background(paint::WINDOW)
        .foreground(paint::ON_WINDOW)
        .align(Align::Center, Align::Center)
        .key("loading-card");
    let stage_pill = navigation::pill(label("1 / 4"), Insets::x(12.0))
        .align(Align::Start, Align::End)
        .key("stage-pill");
    let menu_trigger = icon_button("view-more-horizontal-symbolic", "More")
        .on_toolbar()
        .popover_on_press(
            Side::Bottom,
            menu([vec![MenuItem::new("Download", ())]]),
            None,
        )
        .key("menu-trigger");
    let top = crate::row![
        navigation::pill(label("photo.jpg"), Insets::x(12.0)).key("top-pill"),
        navigation::capsule([menu_trigger]),
    ]
    .spacing(8.0);
    let bottom = crate::row![
        navigation::capsule([icon_button("media-playback-start-symbolic", "Play").on_toolbar()])
            .key("bottom-capsule"),
        button("Details").floating().key("floating-btn"),
    ]
    .spacing(8.0);
    super::super::lightbox(crate::overlay![loading_card, stage_pill], ())
        .top(top)
        .bottom(bottom)
        .into()
}

#[test]
fn dark_scrim_lightbox_locks_pills_to_dark_crystal_without_mutating_cards_or_menus() {
    use crate::{Insets, Widget, label, navigation};
    use meridian_canvas::Contrast;
    use meridian_style::{DARK_GLASS_INK, LIGHT_GLASS_INK, Tier};

    for scheme in [Scheme::Light, Scheme::Dark] {
        let base = Style::new(Choices {
            scheme,
            app: true,
            glass: true,
            glass_apps: true,
            shadows: true,
            ..Choices::default()
        });
        let bright_flipped = base.for_glass_polarity(true);
        let root =
            crate::draw::drawn_in_style(sample_lightbox_view(), &bright_flipped, 800.0, 600.0);

        for name in ["top-pill", "bottom-capsule", "stage-pill", "floating-btn"] {
            let node = keyed(&root, crate::view::Key::of(name))
                .unwrap_or_else(|| panic!("{scheme:?} missing {name}"));
            let glass = node
                .look
                .glass
                .unwrap_or_else(|| panic!("{scheme:?} {name} must keep crystal glass"));
            assert_eq!(glass.frost, 3, "{scheme:?} {name}");
            assert_eq!(glass.contrast, Contrast::Dark, "{scheme:?} {name}");
            assert_eq!(
                node.look.foreground,
                Some(DARK_GLASS_INK.into()),
                "{scheme:?} {name}"
            );
        }

        let card = keyed(&root, crate::view::Key::of("loading-card")).expect("loading-card");
        assert!(card.look.glass.is_none());
        assert_eq!(card.look.fill, Some(base.dialog.background.into()));
        assert_eq!(card.look.foreground, Some(base.dialog.foreground.into()));

        let trigger = keyed(&root, crate::view::Key::of("menu-trigger")).expect("menu-trigger");
        let menu_root = &trigger
            .closed_popover
            .as_ref()
            .expect("lightbox menu popover")
            .root;
        let expected_menu_ink = if scheme == Scheme::Light {
            LIGHT_GLASS_INK
        } else {
            DARK_GLASS_INK
        };
        assert_eq!(
            menu_root.look.glass.expect("menu glass").contrast,
            Contrast::None
        );
        assert_eq!(menu_root.look.foreground, Some(expected_menu_ink.into()));
        assert_eq!(
            menu_root.look.fill,
            Some(base.app_glass_surface(Tier::Menu).fill.into())
        );
        assert_eq!(crate::app::active_glass_bounds(&root, (800, 600)), None);

        if scheme == Scheme::Light {
            let light_lb: View<()> = super::super::lightbox(crate::empty(), ())
                .scrim_opacity(0.2)
                .top(navigation::pill(label("Light"), Insets::x(12.0)).key("light-top-pill"))
                .into();
            let light_root = crate::draw::drawn_in_style(light_lb, &base, 800.0, 600.0);
            let pill =
                keyed(&light_root, crate::view::Key::of("light-top-pill")).expect("light-top-pill");
            assert_eq!(
                pill.look.glass.expect("pill glass").contrast,
                Contrast::Light
            );
            assert_eq!(pill.look.foreground, Some(LIGHT_GLASS_INK.into()));
        }
    }
}
