use meridian_canvas::NodeData;
use meridian_style::{Choices, Scheme, Style, Tier, alpha};

use super::{app_style, corners_drawn, nodes, rectangles, style};
use crate::{
    WidgetLayout, WidgetLook,
    draw::drawn_edits,
    view::{View, WidgetMaterial, empty},
};

#[test]
fn corners_follow_the_corner_size_and_round_ones_keep_round() {
    let card = |scale| corners_drawn((100.0, 60.0), |view| view.radius(10.0), scale, false);
    let pill = |scale| corners_drawn((80.0, 20.0), |view| view.radius(10.0), scale, false);
    let circle = |scale| corners_drawn((20.0, 20.0), |view| view.radius(10.0), scale, false);
    for (scale, card_radius, pill_radius) in [(0.0, 0.0, 0.0), (0.5, 5.0, 5.0), (2.0, 20.0, 10.0)] {
        assert_eq!(card(scale), [card_radius; 4], "a card at {scale}");
        assert_eq!(pill(scale), [pill_radius; 4], "a pill at {scale}");
        assert_eq!(circle(scale), [10.0; 4], "a circle at {scale}");
    }
}

#[test]
fn a_part_within_another_keeps_the_gap_between_them_even() {
    let within = |scale, simple| {
        corners_drawn(
            (100.0, 60.0),
            |view| view.radius_within(18.5, 12.0),
            scale,
            simple,
        )[0]
    };
    let continuous_gap = 12.0 / meridian_style::CONTINUOUS;
    assert!((within(1.0, false) - (18.5 - continuous_gap)).abs() < 1e-4);
    assert!((within(2.0, false) - 30.0 / meridian_style::CONTINUOUS).abs() < 1e-4);
    assert!((within(2.0, true) - 25.0).abs() < 1e-4);
    assert!(within(0.5, false) > 0.0);
    assert_eq!(within(0.0, false), 0.0);
}

#[test]
fn a_paint_of_the_style_is_the_style_s_own_in_each_style() {
    let window = |scheme| {
        let style = Style::new(Choices {
            scheme,
            ..Choices::default()
        });
        let edits = drawn_edits(
            empty::<()>()
                .background(crate::paint::WINDOW)
                .styled_in(&style),
            40.0,
            40.0,
        );
        (rectangles(&edits)[0].color, style.dialog.background)
    };
    for scheme in [Scheme::Light, Scheme::Dark] {
        let (drawn, styled) = window(scheme);
        assert_eq!(drawn, styled);
    }
    assert_ne!(window(Scheme::Light).0, window(Scheme::Dark).0);
}

#[test]
fn a_paint_of_the_style_at_an_opacity_keeps_following_the_style() {
    let style = style(false);
    let edits = drawn_edits(
        empty::<()>()
            .background(crate::paint::ACCENT.opacity(0.5))
            .styled_in(&style),
        40.0,
        40.0,
    );
    let accent = style.accent.background;
    assert_eq!(rectangles(&edits)[0].color, alpha(accent, 0.5));
}

#[test]
fn a_view_made_in_the_style_is_made_in_the_surface_s() {
    let light = [1.0, 1.0, 0.0, 1.0];
    let dark = [0.0, 0.0, 1.0, 1.0];
    let drawn = |scheme| {
        let style = Style::new(Choices {
            scheme,
            ..Choices::default()
        });
        let view = crate::with_style(move |style: &Style| {
            empty::<()>().background(match style.scheme {
                Scheme::Light => light,
                Scheme::Dark => dark,
            })
        });
        rectangles(&drawn_edits(view.styled_in(&style), 40.0, 40.0))[0].color
    };
    assert_eq!(drawn(Scheme::Light), light);
    assert_eq!(drawn(Scheme::Dark), dark);
}

#[test]
fn what_is_said_of_a_part_after_it_wins_over_the_part_s_own() {
    let red = [1.0, 0.0, 0.0, 1.0];
    let styled = style(false);
    let edits = drawn_edits(
        empty::<()>()
            .part(Tier::Card)
            .background(red)
            .styled_in(&styled),
        100.0,
        40.0,
    );
    let fill = rectangles(&edits)[0];
    assert_eq!(fill.color, red);
    assert!(fill.border.is_none());
    let rims: Vec<_> = nodes(&edits)
        .into_iter()
        .filter_map(|node| match node {
            NodeData::Rim(rim) => Some(rim),
            _ => None,
        })
        .collect();
    assert_eq!(rims.len(), 2, "the card's double-hairline rim is kept");
    let expected = styled.floating_rim();
    assert!(
        rims.iter()
            .any(|rim| rim.outer && rim.color == expected.outer_color())
    );
    assert!(rims.iter().any(|rim| {
        !rim.outer
            && rim.color == expected.inner_top()
            && rim.bottom == Some(expected.inner_bottom())
    }));
}

#[test]
fn a_part_is_glass_while_the_style_has_it_and_a_card_otherwise() {
    let glassy = style(true);
    let edits = drawn_edits(
        empty::<()>().part(Tier::Bar).styled_in(&glassy),
        100.0,
        40.0,
    );
    let nodes = nodes(&edits);
    let glass = nodes.iter().find_map(|node| match node {
        NodeData::Glass(glass) => Some(glass),
        _ => None,
    });
    assert_eq!(
        glass.map(|glass| glass.frost),
        Some(glassy.glass(Tier::Bar).frost)
    );
    let fill = nodes.iter().find_map(|node| match node {
        NodeData::Rectangle(rectangle) => Some(rectangle),
        _ => None,
    });
    let fill = fill.expect("a fill");
    assert_eq!(fill.color, glassy.glass(Tier::Bar).fill);
    assert!(nodes.iter().any(|node| matches!(node, NodeData::Shadow(_))));

    let plain = style(false);
    let edits = drawn_edits(empty::<()>().part(Tier::Bar).styled_in(&plain), 100.0, 40.0);
    let nodes = self::nodes(&edits);
    assert!(!nodes.iter().any(|node| matches!(node, NodeData::Glass(_))));
    let fill = nodes.iter().find_map(|node| match node {
        NodeData::Rectangle(rectangle) => Some(rectangle),
        _ => None,
    });
    let fill = fill.expect("a fill");
    assert_eq!(fill.color, plain.overlay.background);
    assert_eq!(
        fill.border.map(|border| border.color),
        Some(plain.overlay.rim)
    );

    let edits = drawn_edits(empty::<()>().dialog().styled_in(&plain), 100.0, 40.0);
    let fill = self::nodes(&edits).into_iter().find_map(|node| match node {
        NodeData::Rectangle(rectangle) => Some(rectangle),
        _ => None,
    });
    assert_eq!(fill.map(|fill| fill.color), Some(plain.overlay.background));
}

#[test]
fn a_menu_floats_as_an_overlay_in_both_apps_and_the_shell() {
    let fill_and_shadow = |style: &Style| {
        let edits = drawn_edits(empty::<()>().part(Tier::Menu).styled_in(style), 100.0, 40.0);
        let nodes = self::nodes(&edits);
        let fill = nodes.iter().find_map(|node| match node {
            NodeData::Rectangle(rectangle) => Some(rectangle.color),
            _ => None,
        });
        let blur = nodes.iter().find_map(|node| match node {
            NodeData::Shadow(shadow) => Some(shadow.blur),
            _ => None,
        });
        (fill, blur)
    };
    let app = Style::new(Choices {
        scheme: Scheme::Dark,
        app: true,
        glass_apps: false,
        shadows: true,
        ..Choices::default()
    });
    assert!(!app.glass);
    assert_eq!(app.floating.background, app.overlay.background);
    assert_eq!(
        fill_and_shadow(&app),
        (Some(app.floating.background), Some(app.shadows.bar.blur))
    );
    let shell = style(false);
    assert_eq!(
        fill_and_shadow(&shell),
        (Some(shell.overlay.background), Some(shell.shadows.bar.blur))
    );
}

#[test]
fn a_control_is_shaded_in_what_is_drawn_on_it() {
    let edits = drawn_edits(
        empty::<()>()
            .foreground([1.0; 4])
            .control(true)
            .styled_in(&style(false)),
        100.0,
        40.0,
    );
    let fill = nodes(&edits).into_iter().find_map(|node| match node {
        NodeData::Rectangle(rectangle) => Some(rectangle.color),
        _ => None,
    });
    // Without glass, a control set into a part is filled as any other.
    let shades = style(false).controls(false);
    assert_eq!(fill, Some([1.0, 1.0, 1.0, shades.fill]));
}

#[test]
fn an_icon_control_is_lit_only_while_chosen_or_under_the_pointer() {
    let drawn = |glass, chosen| {
        let edits = drawn_edits(
            empty::<()>()
                .foreground([1.0; 4])
                .icon_control(chosen)
                .styled_in(&style(glass)),
            100.0,
            40.0,
        );
        let nodes = nodes(&edits);
        let fill = nodes.iter().find_map(|node| match node {
            NodeData::Rectangle(rectangle) => Some(rectangle.color),
            _ => None,
        });
        let rimmed = nodes.iter().any(
            |node| matches!(node, NodeData::Rectangle(rectangle) if rectangle.border.is_some()),
        );
        (fill, rimmed)
    };
    assert_eq!(drawn(false, false), (None, false));
    let pressed = style(false).controls(false).pressed;
    assert_eq!(drawn(false, true), (Some([1.0, 1.0, 1.0, pressed]), false));
    assert!(!drawn(true, false).1, "set into the glass at rest");
    assert!(drawn(true, true).1, "chosen, not set into the glass");
}

#[test]
fn a_held_control_is_filled_pressed_as_its_component_says() {
    let fill = |pressed| {
        let edits = drawn_edits(
            empty::<()>()
                .foreground([1.0; 4])
                .held_control(true, pressed)
                .styled_in(&style(false)),
            100.0,
            40.0,
        );
        nodes(&edits).into_iter().find_map(|node| match node {
            NodeData::Rectangle(rectangle) => Some(rectangle.color),
            _ => None,
        })
    };
    let shades = style(false).controls(false);
    assert_eq!(fill(false), Some([1.0, 1.0, 1.0, shades.fill]));
    assert_eq!(fill(true), Some([1.0, 1.0, 1.0, shades.pressed]));
}

#[test]
fn a_radio_chosen_is_an_accent_disc_with_a_dot_and_otherwise_a_faint_ring() {
    let dark = style(false);
    let rectangles = |chosen| {
        let edits = drawn_edits(
            super::super::radio::<()>(chosen).styled_in(&dark),
            20.0,
            20.0,
        );
        nodes(&edits)
            .into_iter()
            .filter_map(|node| match node {
                NodeData::Rectangle(rectangle) => Some(*rectangle),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let chosen = rectangles(true);
    assert_eq!(chosen[0].color, dark.accent.background);
    assert_eq!(chosen[0].radii, [10.0; 4]);
    assert_eq!(chosen[1].color, dark.accent.foreground);
    assert_eq!(chosen[1].rect.width, 6.0);
    let ring = rectangles(false)[0];
    let border = ring.border.expect("a ring");
    assert_eq!(border.width, 1.5);
    assert_eq!(border.color[3], 0.12);
}

#[test]
fn a_washed_item_chosen_is_the_accent_s_soft_tint_and_bare_at_rest() {
    let red = Style::new(Choices {
        scheme: Scheme::Dark,
        accent: 0xff0000,
        app: true,
        ..Choices::default()
    });
    let drawn = |chosen| {
        let view = empty::<()>().min_size(40.0, 20.0).washed_item(chosen);
        rectangles(&drawn_edits(view.styled_in(&red), 40.0, 20.0))
    };
    let chosen = drawn(true);
    assert_eq!(chosen[0].color, red.accent.soft);
    assert_eq!(chosen[0].color[..3], [1.0, 0.0, 0.0]);
    assert!(drawn(false).is_empty(), "no fill at rest");
}

#[test]
fn a_check_box_uses_squircle_corners_and_a_radio_stays_round() {
    let dark = style(false);
    let first_check = |checked, corner_scale, simple_corners| {
        let styled = Style::new(Choices {
            scheme: Scheme::Dark,
            glass: false,
            corner_scale,
            simple_corners,
            ..Choices::default()
        });
        let edits = drawn_edits(
            super::super::check::<()>(checked).styled_in(&styled),
            20.0,
            20.0,
        );
        rectangles(&edits)[0]
    };
    let expected = meridian_style::control_radius(super::super::RADIO);
    assert_eq!(first_check(true, 1.0, false).radii, [expected; 4]);
    assert_eq!(first_check(true, 1.0, false).color, dark.accent.background);
    let ring = first_check(false, 1.0, false);
    assert_eq!(ring.radii, [expected; 4]);
    assert_eq!(ring.border.expect("a ring").width, 1.5);
    assert_eq!(first_check(true, 0.0, false).radii, [0.0; 4]);
    let max_squircle = (super::super::RADIO / 2.0) / meridian_style::CONTINUOUS;
    assert!((first_check(true, 2.0, false).radii[0] - max_squircle).abs() < 1e-4);
    assert!((first_check(true, 2.0, true).radii[0] - super::super::RADIO / 2.0).abs() < 1e-4);

    let square = Style::new(Choices {
        corner_scale: 0.0,
        ..Choices::default()
    });
    let radio_rect = rectangles(&drawn_edits(
        super::super::radio::<()>(true).styled_in(&square),
        20.0,
        20.0,
    ))[0];
    assert_eq!(radio_rect.radii, [super::super::RADIO / 2.0; 4]);
}

#[test]
fn exact_radius_passes_through_without_session_corner_scaling() {
    for (corner_scale, simple_corners) in [
        (0.0, false),
        (0.6, false),
        (1.5, false),
        (2.0, false),
        (2.0, true),
    ] {
        let styled = Style::new(Choices {
            corner_scale,
            simple_corners,
            ..Choices::default()
        });
        let view: View<()> = empty()
            .min_size(120.0, 80.0)
            .background([1.0; 4])
            .exact_radius(23.0)
            .styled_in(&styled);
        let rect = rectangles(&drawn_edits(view, 120.0, 80.0))[0];
        assert!(
            rect.radii.iter().all(|&r| (r - 23.0).abs() < 1e-4),
            "scale={corner_scale} simple={simple_corners}: got {:?}",
            rect.radii
        );
    }
}

#[test]
fn a_list_renders_as_a_flat_block_with_inset_dividers_and_unboxed_drops_them() {
    let dark = style(false);
    let rows = || (0..3).map(|_| empty::<()>().min_size(0.0, 50.0));
    let edits = drawn_edits(
        View::from(super::super::card_list(rows())).styled_in(&dark),
        300.0,
        152.0,
    );
    let rects = rectangles(&edits);
    assert!(
        nodes(&edits)
            .iter()
            .any(|node| matches!(node, NodeData::Shadow(_))),
        "boxed card casts a soft shadow when shadows are enabled"
    );
    let flat = Style::new(Choices {
        scheme: Scheme::Dark,
        glass: false,
        shadows: false,
        ..Choices::default()
    });
    let flat_edits = drawn_edits(
        View::from(super::super::card_list(rows())).styled_in(&flat),
        300.0,
        152.0,
    );
    assert!(
        !nodes(&flat_edits)
            .iter()
            .any(|node| matches!(node, NodeData::Shadow(_))),
        "boxed card casts no shadow when surface shadows are off"
    );
    assert_eq!(rects[0].color, dark.sidebar.background);
    assert_eq!(rects[0].border.map(|b| b.color), Some(dark.card.rim));
    let dividers = rects
        .iter()
        .filter(|rect| rect.color == dark.list.separator)
        .count();
    assert_eq!(dividers, 2);

    let node = crate::draw::drawn(
        View::from(super::super::card_list(rows()).radius(20.0)).styled_in(&dark),
        300.0,
        152.0,
    );
    let radii: Vec<_> = node
        .children
        .iter()
        .step_by(2)
        .map(|row| row.look.radii)
        .collect();
    assert_eq!(
        radii,
        [[20.0, 20.0, 0.0, 0.0], [0.0; 4], [0.0, 0.0, 20.0, 20.0]]
    );

    let unboxed_edits = drawn_edits(
        View::from(super::super::card_list(rows()).unboxed()).styled_in(&dark),
        300.0,
        150.0,
    );
    assert!(
        !nodes(&unboxed_edits)
            .iter()
            .any(|node| matches!(node, NodeData::Rectangle(_) | NodeData::Shadow(_))),
        "unboxed list draws no card, divider, or shadow"
    );
}

#[test]
fn a_scrolled_list_holds_its_height_and_cuts_its_rows_round() {
    let dark = style(false);
    let rows = (0..10).map(|_| empty::<()>().min_size(0.0, 50.0));
    let node = crate::draw::drawn(
        View::from(super::super::card_list(rows).radius(20.0).scrolled(120.0))
            .align(super::super::Align::Fill, super::super::Align::Start)
            .styled_in(&dark),
        300.0,
        600.0,
    );
    assert_eq!(node.place.height, 120.0);
    assert!(node.look.clip);
    assert_eq!(node.look.radii, [20.0; 4]);
    let scroll = &node.children[0];
    let children = &scroll.children[0].children;
    assert_eq!(children.len(), 19, "10 rows and 9 inset dividers");
    assert_eq!(children[0].look.radii, [20.0, 20.0, 0.0, 0.0]);
    assert_eq!(children[18].look.radii, [0.0, 0.0, 20.0, 20.0]);
}

#[test]
fn a_list_on_glass_parts_its_rows_with_lines_and_rounds_only_its_ends() {
    let glass = style(true);
    let list = || super::super::card_list((0..3).map(|_| empty::<()>().min_size(0.0, 50.0)));
    let edits = drawn_edits(
        View::from(list().on_glass()).styled_in(&glass),
        300.0,
        152.0,
    );
    let lines = nodes(&edits)
        .into_iter()
        .filter(|node| matches!(node, NodeData::Rectangle(line) if line.color == glass.inset().rim))
        .count();
    assert_eq!(lines, 2);
    let node = crate::draw::drawn(
        View::from(list().on_glass().radius(20.0)).styled_in(&glass),
        300.0,
        152.0,
    );
    let radii: Vec<_> = node
        .children
        .iter()
        .step_by(2)
        .map(|row| row.look.radii)
        .collect();
    assert_eq!(
        radii,
        [[20.0, 20.0, 0.0, 0.0], [0.0; 4], [0.0, 0.0, 20.0, 20.0]]
    );
}

#[test]
fn animated_card_list_preserves_second_row_state_when_first_row_is_removed() {
    use crate::Widget;

    let style = style(false);
    let build = |keys: &[&str]| -> View<()> {
        View::from(
            super::super::card_list(keys.iter().map(|&k| crate::list_row(k).key(k))).animated(),
        )
        .styled_in(&style)
    };
    let mut root = crate::draw::drawn(build(&["a", "b"]), 300.0, 200.0);
    // Row "b" sits at index 1 in the card column, inside wrapper column [sep, row].
    let row_b = &mut root.children[1].children[1];
    let id_before = crate::input::id_of(row_b).expect("row b drawn");
    row_b.touched.focused = true;

    root.update(build(&["b"]), &mut Vec::new());
    // Row "b" moved to index 0 (no leading separator); its inner row node stays the same.
    let row_b_after = &root.children[0].children[0];
    assert_eq!(crate::input::id_of(row_b_after), Some(id_before));
    assert!(row_b_after.touched.focused, "row b keeps focus state");
}

#[test]
fn check_state_renders_unchecked_checked_and_mixed_visuals() {
    let dark = style(false);
    let unchecked = crate::draw::drawn(
        super::super::check_state::<()>(super::super::CheckState::Unchecked).styled_in(&dark),
        40.0,
        40.0,
    );
    assert!(unchecked.look.fill.is_none());
    assert!(unchecked.look.border.is_some());
    assert_eq!(unchecked.children.len(), 2);
    assert_eq!(unchecked.children[0].look.opacity, 0.0);
    assert_eq!(unchecked.children[1].look.opacity, 0.0);

    let checked_edits = drawn_edits(
        super::super::check_state::<()>(super::super::CheckState::Checked).styled_in(&dark),
        40.0,
        40.0,
    );
    let checked_rects = rectangles(&checked_edits);
    assert_eq!(checked_rects[0].color, dark.accent.background);
    let checked = crate::draw::drawn(
        super::super::check_state::<()>(super::super::CheckState::Checked).styled_in(&dark),
        40.0,
        40.0,
    );
    assert_eq!(checked.look.border, None);
    assert_eq!(checked.children[0].look.opacity, 1.0);
    assert_eq!(checked.children[0].look.scale, 1.0);
    assert_eq!(checked.children[1].look.opacity, 0.0);

    let mixed_edits = drawn_edits(
        super::super::check_state::<()>(super::super::CheckState::Mixed).styled_in(&dark),
        40.0,
        40.0,
    );
    let mixed_rects = rectangles(&mixed_edits);
    assert_eq!(mixed_rects.len(), 2);
    assert_eq!(mixed_rects[0].color, dark.accent.background);
    assert_eq!(mixed_rects[1].color, dark.accent.foreground);
    assert_eq!(mixed_rects[1].rect.width, super::super::CHECK_DASH_WIDTH);
    assert_eq!(mixed_rects[1].rect.height, super::super::CHECK_DASH_HEIGHT);

    let mixed = crate::draw::drawn(
        super::super::check_state::<()>(super::super::CheckState::Mixed).styled_in(&dark),
        40.0,
        40.0,
    );
    assert_eq!(mixed.look.border, None);
    assert_eq!(mixed.children[0].look.opacity, 0.0);
    assert_eq!(mixed.children[1].look.opacity, 1.0);
    assert_eq!(mixed.children[1].look.scale, 1.0);

    assert_eq!(
        super::super::CheckState::from(false),
        super::super::CheckState::Unchecked
    );
    assert_eq!(
        super::super::CheckState::from(true),
        super::super::CheckState::Checked
    );
    assert!(!super::super::CheckState::Mixed.is_checked());
    assert!(super::super::CheckState::Mixed.is_mixed());
    assert!(super::super::CheckState::Checked.is_checked());
}

#[test]
fn app_glass_surfaces_preserve_custom_foreground_and_destructive_dialog_ink() {
    use crate::{
        Answer,
        draw::{Ids, drawn_with},
        tree::{Node, Place},
        view::Look,
    };

    let red = [0.9, 0.1, 0.1, 1.0];
    let narrow = Place {
        x: 0.0,
        y: 0.0,
        width: 360.0,
        height: 480.0,
    };
    for scheme in [Scheme::Light, Scheme::Dark] {
        let glass = app_style(true, scheme);

        let mut plate = Look {
            foreground: Some(red.into()),
            ..Look::default()
        };
        super::super::app_glass_plate(&mut plate, &glass);
        assert_eq!(plate.foreground, Some(red.into()));

        let mut interactive = Look {
            foreground: Some(red.into()),
            ..Look::default()
        };
        super::super::app_glass_interactive(&mut interactive, &glass);
        assert_eq!(interactive.foreground, Some(red.into()));

        let mut default_interactive = Look::default();
        super::super::app_glass_interactive(&mut default_interactive, &glass);
        assert_eq!(
            default_interactive.foreground,
            Some(glass.app_glass_surface(Tier::Bar).foreground.into())
        );

        // Stacked narrow Alert and FormDialog keep destructive red text ink.
        let mut typesetter = meridian_text::Typesetter::default();
        for (kind, view) in [
            (
                "Alert",
                View::<u8>::from(
                    crate::alert("Delete Item?")
                        .answer("Cancel", Answer::Plain, 0)
                        .answer("Delete", Answer::Destructive, 1)
                        .no_scrim(),
                ),
            ),
            (
                "FormDialog",
                View::<u8>::from(
                    crate::form_dialog("Delete Account", empty())
                        .cancel("Cancel", 0)
                        .destructive_confirm("Delete", Some(1))
                        .no_scrim(),
                ),
            ),
        ] {
            let mut root = Node::new(view.styled_in(&glass));
            root.allocate_root(narrow, &mut typesetter);
            let mut edits = Vec::new();
            drawn_with(&mut root, &mut typesetter, &mut Ids::default(), &mut edits);
            assert!(
                nodes(&edits).iter().any(|node| matches!(
                    node,
                    NodeData::Text(text) if text.color == glass.destructive.color
                )),
                "{scheme:?}: stacked {kind} destructive button must keep destructive.color ink"
            );
        }
    }
}

#[test]
fn card_list_on_glass_separator_and_bar_control_follow_glass_tokens() {
    let light_on_dark = Style::new(Choices {
        scheme: Scheme::Light,
        glass: true,
        ..Choices::default()
    })
    .for_glass_polarity(false);
    let dark_on_light = Style::new(Choices {
        scheme: Scheme::Dark,
        glass: true,
        ..Choices::default()
    })
    .for_glass_polarity(true);

    for style in [&light_on_dark, &dark_on_light] {
        let list = super::super::card_list([
            empty::<()>().min_size(120.0, 24.0),
            empty::<()>().min_size(120.0, 24.0),
        ])
        .on_glass();
        let edits = drawn_edits(View::from(list).styled_in(style), 140.0, 60.0);
        let sep = rectangles(&edits)
            .into_iter()
            .find(|rect| (rect.rect.height - 1.0).abs() < 0.01)
            .expect("card_list row separator");
        assert_eq!(sep.color, style.inset().rim);
    }

    let dark_glass = Style::new(Choices {
        scheme: Scheme::Dark,
        glass: true,
        ..Choices::default()
    });
    let bar_open = empty::<()>().bar_control(true, true).styled_in(&dark_glass);
    assert_eq!(
        bar_open.look.fill,
        Some(crate::view::Paint::Foreground(dark_glass.controls(true).pressed).into())
    );
}

#[test]
fn bar_glass_hover_emits_adaptive_glass_on_hover_and_open_only() {
    use meridian_canvas::Contrast;

    use crate::{
        draw::{Ids, drawn_with},
        tree::{Node, Place},
    };

    let glass_style = Style::new(Choices {
        glass: true,
        ..Choices::default()
    });
    let area = Place {
        x: 0.0,
        y: 0.0,
        width: 80.0,
        height: 32.0,
    };
    let mut typesetter = meridian_text::Typesetter::default();

    let mut closed = Node::new(
        empty::<()>()
            .min_size(40.0, 24.0)
            .radius(12.0)
            .bar_glass_hover(false)
            .styled_in(&glass_style),
    );
    closed.allocate_root(area, &mut typesetter);
    let mut edits = Vec::new();
    drawn_with(
        &mut closed,
        &mut typesetter,
        &mut Ids::default(),
        &mut edits,
    );
    assert!(
        !nodes(&edits)
            .iter()
            .any(|node| matches!(node, NodeData::Glass(_)))
    );

    closed.touched.hovered = true;
    edits.clear();
    drawn_with(
        &mut closed,
        &mut typesetter,
        &mut Ids::default(),
        &mut edits,
    );
    let hovered_glass: Vec<_> = nodes(&edits)
        .into_iter()
        .filter_map(|node| match node {
            NodeData::Glass(glass) => Some(glass),
            _ => None,
        })
        .collect();
    assert_eq!(hovered_glass.len(), 1);
    assert_eq!(hovered_glass[0].contrast, Contrast::Adaptive);

    let open_edits = drawn_edits(
        empty::<()>()
            .min_size(40.0, 24.0)
            .radius(12.0)
            .bar_glass_hover(true)
            .styled_in(&glass_style),
        80.0,
        32.0,
    );
    assert_eq!(
        nodes(&open_edits)
            .iter()
            .filter(|node| matches!(node, NodeData::Glass(glass) if glass.contrast == Contrast::Adaptive))
            .count(),
        1
    );

    let opaque_style = Style::new(Choices {
        glass: false,
        ..Choices::default()
    });
    let opaque_edits = drawn_edits(
        empty::<()>()
            .min_size(40.0, 24.0)
            .radius(12.0)
            .bar_glass_hover(true)
            .styled_in(&opaque_style),
        80.0,
        32.0,
    );
    assert!(
        !nodes(&opaque_edits)
            .iter()
            .any(|node| matches!(node, NodeData::Glass(_)))
    );
}

#[test]
fn app_glass_controls_tooltip_and_paint_tokens_match_shell_glass() {
    use meridian_style::Tier;

    use crate::{
        button, paint,
        surface::WidgetMaterial,
        view::{Paint, View},
    };

    let app_glass = app_style(true, Scheme::Dark).for_glass_polarity(true);
    let shades = app_glass.controls(true);

    let tip = super::super::tooltip::<()>("Info").styled_in(&app_glass);
    assert!(
        tip.look.glass.is_some(),
        "controls::tooltip must emit glass when app_glass() is active"
    );

    let menu_part = empty::<()>().part(Tier::Menu).styled_in(&app_glass);
    assert!(
        menu_part.look.glass.is_some(),
        "part(Tier::Menu) must emit glass when app_glass() is active"
    );

    let portal_dialog = empty::<()>().dialog().styled_in(&app_glass);
    assert!(
        portal_dialog.look.glass.is_none(),
        "app dialog() must stay solid so portal prompts never turn glass"
    );

    let ctrl = empty::<()>().control(true).styled_in(&app_glass);
    assert_eq!(ctrl.look.fill, Some(Paint::Foreground(shades.fill).into()));
    assert_eq!(ctrl.look.border, Some((1.0, app_glass.inset().rim.into())));

    let inset_box = empty::<()>().inset().styled_in(&app_glass);
    assert_eq!(
        inset_box.look.border,
        Some((1.0, app_glass.inset().rim.into()))
    );

    let on_glass_btn = View::from(button::<()>("Tab").on_glass()).styled_in(&app_glass);
    assert_eq!(
        on_glass_btn.look.fill,
        Some(Paint::Foreground(shades.fill).into())
    );
    assert_eq!(
        on_glass_btn.look.border,
        Some((1.0, app_glass.inset().rim.into()))
    );

    let on_glass_suggested =
        View::from(button::<()>("Apply").suggested().on_glass()).styled_in(&app_glass);
    assert_eq!(
        on_glass_suggested.look.fill,
        Some(app_glass.app_glass_surface(Tier::Card).accent.into())
    );

    let on_glass_destructive =
        View::from(button::<()>("Remove").destructive().on_glass()).styled_in(&app_glass);
    assert_eq!(
        on_glass_destructive.look.fill,
        Some(app_glass.app_glass_surface(Tier::Card).destructive.into())
    );

    assert_eq!(
        paint::GLASS_CONTROL.in_style(&app_glass),
        Paint::Foreground(shades.fill)
    );
    assert_eq!(
        paint::GLASS_CONTROL_HOVER.in_style(&app_glass),
        Paint::Foreground(shades.hover)
    );
    assert_eq!(
        paint::GLASS_CONTROL_PRESSED.in_style(&app_glass),
        Paint::Foreground(shades.pressed)
    );
    assert_eq!(
        paint::GLASS_ACCENT.in_style(&app_glass),
        Paint::Color(app_glass.app_glass_surface(Tier::Card).accent)
    );
    assert_eq!(
        paint::GLASS_DESTRUCTIVE.in_style(&app_glass),
        Paint::Color(app_glass.app_glass_surface(Tier::Card).destructive)
    );
}
