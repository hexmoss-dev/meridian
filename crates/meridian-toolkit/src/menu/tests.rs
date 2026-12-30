use super::{CHECK, ITEM_SIDES, MenuItem, PADDING, SPACING, SWATCH, fitted, menu, submenu};
use crate::{WidgetLayout, draw::drawn, view::Align};

#[test]
fn a_menu_fitted_to_a_width_is_no_wider_whatever_its_items() {
    let long = "An item whose label goes on much further than a menu is wide";
    let width = |sections: Vec<Vec<MenuItem<i32>>>| {
        let menu = menu(fitted(260.0, sections)).align(Align::Start, Align::Start);
        drawn(menu, 1000.0, 200.0).place.width
    };
    assert_eq!(width(vec![vec![MenuItem::new(long, 0)]]), 260.0);
    assert_eq!(
        width(vec![
            vec![MenuItem::new(long, 0).checked(true)],
            vec![MenuItem::new(long, 1).opens_submenu()],
        ]),
        260.0
    );
    assert_eq!(
        width(vec![vec![
            MenuItem::new(long, 0)
                .swatch([1.0, 0.0, 0.0, 1.0])
                .checked(true),
        ]]),
        260.0
    );
}

#[test]
fn unchecked_items_do_not_indent_labels() {
    let node = drawn(
        menu([
            vec![MenuItem::new("Open", 0)],
            vec![MenuItem::new("Show Hidden Places", 1).checked(false)],
        ]),
        240.0,
        200.0,
    );
    let column = &node.children[0].children[0];
    for item in [&column.children[0], &column.children[2]] {
        let row = &item.children[0];
        assert_eq!(row.children.len(), 1, "no check slot when nothing is on");
        assert_eq!(row.children[0].place.x, 0.0);
    }
}

#[test]
fn swatched_items_keep_labels_aligned_with_and_without_checks() {
    let red = [0.9, 0.1, 0.1, 1.0];
    let unchecked = drawn(
        menu([
            vec![MenuItem::new("Red", 0).swatch(red).checked(false)],
            vec![MenuItem::new("Custom", 1).checked(false)],
        ]),
        240.0,
        200.0,
    );
    let column = &unchecked.children[0].children[0];
    for item in [&column.children[0], &column.children[2]] {
        let label = &item.children[0].children[1];
        assert_eq!(label.place.x, SWATCH + SPACING);
    }

    let checked = drawn(
        menu([
            vec![MenuItem::new("Red", 0).swatch(red).checked(true)],
            vec![MenuItem::new("Custom", 1).checked(false)],
        ]),
        240.0,
        200.0,
    );
    let column = &checked.children[0].children[0];
    for item in [&column.children[0], &column.children[2]] {
        let label = &item.children[0].children[2];
        assert_eq!(label.place.x, CHECK + SPACING + SWATCH + SPACING);
    }
}

#[test]
fn an_item_cut_short_keeps_its_label_to_its_width() {
    let long = "A window whose title goes on and on, much further than a menu is wide";
    let width = |item: MenuItem<i32>| {
        let menu = menu([vec![item]]).align(Align::Start, Align::Start);
        drawn(menu, 1000.0, 200.0).place.width
    };
    let whole = width(MenuItem::new(long, 0));
    let cut = width(MenuItem::new(long, 0).cut_short(200.0));
    assert_eq!(whole, super::MAX_WIDTH);
    assert_eq!(cut, 200.0 + 2.0 * (ITEM_SIDES + PADDING));
    assert!(cut < whole);
}

#[test]
fn sections_are_parted_by_lines_and_every_label_makes_room_for_a_check() {
    let node = drawn(
        menu([
            vec![MenuItem::new("Minimize", 0)],
            Vec::new(),
            vec![MenuItem::new("Always on Top", 1).checked(true)],
        ]),
        200.0,
        200.0,
    );
    let column = &node.children[0].children[0];
    assert_eq!(column.children.len(), 3, "an item, a line and an item");
    let item_height = column.children[0].place.height;
    assert_eq!(item_height, 32.0);
    assert_eq!(column.children[1].place.height, 1.0);
    for item in [&column.children[0], &column.children[2]] {
        let label = &item.children[0].children[1];
        assert_eq!(label.place.x, 22.0, "the label after the room for a check");
    }
}

#[test]
fn a_submenu_heads_its_items_with_a_way_back_and_marks_those_opening_more() {
    let node = drawn(
        submenu(
            "More",
            0,
            [vec![
                MenuItem::new("Even more", 1).opens_submenu(),
                MenuItem::new("Refresh", 2),
            ]],
        ),
        300.0,
        300.0,
    );
    let column = &node.children[0].children[0];
    assert_eq!(column.children.len(), 4, "the title, a line and two items");
    assert_eq!(column.children[1].place.height, 1.0);
    let title = &column.children[0].children[0];
    let (back, words) = (&title.children[0], &title.children[1]);
    assert_eq!(back.place.x, 0.0, "the arrow back at the start");
    let middle = words.place.x + words.place.width / 2.0;
    assert!((middle - title.place.width / 2.0).abs() <= 0.5, "{middle}");
    let opening = &column.children[2];
    let arrow = &opening.children[0].children[1];
    let inner = opening.place.width - 2.0 * ITEM_SIDES;
    assert_eq!(
        arrow.place.x + arrow.place.width,
        inner,
        "its arrow at the end"
    );
    assert_eq!(arrow.place.width, CHECK);
    assert_eq!(column.children[3].children[0].children.len(), 1, "no arrow");
}

#[test]
fn menu_item_leading_renders_before_label() {
    use crate::Widget;
    let node = drawn(
        menu([vec![MenuItem::new("Profile", 1).leading(
            crate::view::empty().min_size(12.0, 12.0).key("lead"),
        )]]),
        200.0,
        100.0,
    );
    let column = &node.children[0].children[0];
    let row = &column.children[0].children[0];
    assert_eq!(row.children.len(), 2);
    assert_eq!(row.children[0].key, Some(crate::view::Key::of("lead")));
}

#[test]
fn menu_item_heading_is_non_interactive_and_autofocus_lands_on_first_item() {
    let node = drawn(
        menu([vec![
            MenuItem::heading("Recent"),
            MenuItem::new("Open", 1),
            MenuItem::new("Save", 2),
        ]]),
        200.0,
        150.0,
    );
    let column = &node.children[0].children[0];
    assert_eq!(column.children.len(), 3);
    let heading = &column.children[0];
    let open = &column.children[1];
    assert!(!heading.handlers.pressable());
    assert!(!heading.handlers.autofocus());
    assert!(open.handlers.pressable());
    assert!(open.handlers.autofocus());
}

#[test]
fn menu_autofocus_skips_disabled_leading_items() {
    let node = drawn(
        menu([vec![
            MenuItem::heading("Edit"),
            MenuItem::new("Undo", 1).enabled(false),
            MenuItem::new("Redo", 2),
        ]]),
        200.0,
        150.0,
    );
    let column = &node.children[0].children[0];
    assert!(!column.children[1].handlers.autofocus());
    assert!(column.children[2].handlers.autofocus());
}

#[test]
fn menu_item_hover_stays_squircle_and_concentric_at_large_and_largest() {
    use meridian_style::{CONTINUOUS, Choices, Style};

    let radii = |corner_scale, simple_corners| {
        let style = Style::new(Choices {
            corner_scale,
            simple_corners,
            ..Choices::default()
        });
        (super::card_radius(&style), super::item_radius(&style))
    };

    let half = super::ITEM / 2.0;
    for scale in [1.5, 2.0] {
        let (card, item) = radii(scale, false);
        assert!(
            item < half - 0.01,
            "at scale {scale}, item radius {item} must stay below circular threshold {half}"
        );
        assert!((item * CONTINUOUS - half).abs() < 1e-4);
        assert!((card * CONTINUOUS - (item * CONTINUOUS + PADDING)).abs() < 1e-4);
    }

    let (simple_card, simple_item) = radii(2.0, true);
    assert!((simple_item - half).abs() < 1e-4);
    assert!((simple_card - (half + PADDING)).abs() < 1e-4);
}

#[test]
fn menu_scrollbar_clears_inner_corner_radius_across_corner_presets() {
    use meridian_style::{Choices, Style};

    for simple in [false, true] {
        for scale in [0.0, 0.5, 1.0, 1.5, 2.0] {
            let style = Style::new(Choices {
                corner_scale: scale,
                simple_corners: simple,
                ..Choices::default()
            });
            let view =
                menu([vec![MenuItem::new("Open", 0), MenuItem::new("Save", 1)]]).styled_in(&style);
            let node = drawn(view, 220.0, 200.0);
            let scroll = crate::draw::find_scroll(&node).expect("menu scroll");
            let expected = super::item_radius(&style);
            assert!(
                (scroll.bar_ends.0 - expected).abs() < 1e-4
                    && (scroll.bar_ends.1 - expected).abs() < 1e-4,
                "scale={scale} simple={simple}: bar_ends {:?} expected {expected}",
                scroll.bar_ends
            );
        }
    }
}

#[test]
fn destructive_item_uses_destructive_color_and_strip_lays_out_horizontally() {
    use crate::tree::{Node, Shown};
    use meridian_style::{Choices, Style};

    fn first_label_color<M>(node: &Node<M>) -> Option<crate::view::Paint> {
        if let Shown::Label(lbl) = &node.shown {
            return lbl.label.color;
        }
        node.children.iter().find_map(first_label_color)
    }

    let style = Style::new(Choices::default());
    let view = menu([
        vec![MenuItem::strip([
            MenuItem::new("👍", 1),
            MenuItem::new("❤️", 2),
            MenuItem::new("🔥", 3),
        ])],
        vec![MenuItem::new("Delete", 4).destructive()],
    ])
    .styled_in(&style);
    let node = drawn(view, 260.0, 200.0);
    let column = &node.children[0].children[0];
    let strip = &column.children[0];
    assert_eq!(strip.children.len(), 3);
    assert!(strip.children[0].handlers.autofocus());
    assert_eq!(strip.children[0].place.y, strip.children[1].place.y);
    assert!(strip.children[1].place.x > strip.children[0].place.x);
    assert!(strip.children[2].place.x > strip.children[1].place.x);

    let destructive_row = &column.children[2];
    let paint = first_label_color(destructive_row).expect("destructive label paint");
    assert_eq!(
        paint,
        crate::view::Paint::Color(style.glass_destructive().color),
        "destructive menu item on glass must resolve to style.glass_destructive().color"
    );

    let empty_strip_menu = menu([vec![
        MenuItem::strip(std::iter::empty::<MenuItem<i32>>()),
        MenuItem::new("Only", 1),
    ]])
    .styled_in(&style);
    let empty_node = drawn(empty_strip_menu, 260.0, 200.0);
    let empty_col = &empty_node.children[0].children[0];
    assert_eq!(
        empty_col.children.len(),
        1,
        "empty MenuItem::strip must not emit a blank menu row"
    );
    assert!(empty_col.children[0].handlers.autofocus());
}

fn tap_key<M: Clone>(
    focus: &mut crate::focus::Focus,
    root: &mut crate::tree::Node<M>,
    keysym: xkbcommon::xkb::Keysym,
    typesetter: &mut meridian_text::Typesetter,
) -> Vec<M> {
    let strike = |pressed| crate::Keystroke {
        keysym,
        plain: keysym,
        text: String::new(),
        modifiers: crate::Modifiers::default(),
        pressed,
        repeat: false,
        keycode: 0,
        latin_keysym: None,
    };
    let mut told = Vec::new();
    focus.key(root, &strike(true), typesetter, &mut told);
    focus.key(root, &strike(false), typesetter, &mut told);
    told
}

fn layout_unseen<M>(
    root: &mut crate::tree::Node<M>,
    typesetter: &mut meridian_text::Typesetter,
    ids: &mut crate::draw::Ids,
) {
    root.allocate_root(
        crate::tree::Place {
            x: 0.0,
            y: 0.0,
            width: 240.0,
            height: 240.0,
        },
        typesetter,
    );
    crate::draw::unseen(root, typesetter, ids);
}

#[test]
fn submenu_autofocuses_back_row() {
    let sub_node = drawn(
        submenu("Back", 0, [vec![MenuItem::new("Item", 1)]]),
        240.0,
        200.0,
    );
    let sub_col = &sub_node.children[0].children[0];
    assert!(
        sub_col.children[0].handlers.autofocus(),
        "focusable submenu back row keeps autofocus"
    );
    assert!(!sub_col.children[2].handlers.autofocus());
}

fn assert_submenu_inline_preference_and_density() {
    let cascading_view = crate::density::with_inline_submenus(false, || {
        submenu(
            "Parent",
            0,
            [vec![MenuItem::submenu(
                "More",
                [vec![MenuItem::new("Deep", 2)]],
            )]],
        )
    });
    let cascading_node = drawn(cascading_view, 240.0, 240.0);
    let cascading_trigger = &cascading_node.children[0].children[0].children[2];
    assert!(
        cascading_trigger
            .handlers
            .get()
            .and_then(|h| h.switch_page)
            .is_none(),
        "cascading submenus preference keeps popover submenus"
    );

    let inline_view = crate::density::with_inline_submenus(true, || {
        submenu(
            "Parent",
            0,
            [vec![MenuItem::submenu(
                "More",
                [vec![MenuItem::new("Deep", 2)]],
            )]],
        )
    });
    let inline_node = drawn(inline_view, 240.0, 240.0);
    let trigger = &inline_node.children[0].children[0].children[0].children[2];
    assert!(
        trigger.handlers.get().and_then(|h| h.switch_page).is_some(),
        "inline submenus preference switches nested submenus in place"
    );
    assert!(trigger.popover.is_none());

    for tier in meridian_style::Density::ALL {
        crate::density::with_density(tier, || {
            assert_eq!(super::item_height(), tier.metrics().menu_item);
        });
    }
}

#[test]
fn submenu_follows_inline_submenus_preference_and_item_density() {
    let mut typesetter = meridian_text::Typesetter::default();
    let mut ids = crate::draw::Ids::default();
    let mut root = crate::tree::Node::new(submenu(
        "Parent",
        0,
        [vec![
            MenuItem::inline_submenu("More", [vec![MenuItem::new("Deep", 2)]]),
            MenuItem::new("Stay", 1),
        ]],
    ));
    layout_unseen(&mut root, &mut typesetter, &mut ids);

    let mut focus = crate::focus::Focus::default();
    focus.keyboard(true);
    focus.mark(&mut root);
    assert_eq!(
        tap_key(
            &mut focus,
            &mut root,
            xkbcommon::xkb::Keysym::Left,
            &mut typesetter
        ),
        [0],
        "Left on the root submenu page emits back"
    );

    let _ = tap_key(
        &mut focus,
        &mut root,
        xkbcommon::xkb::Keysym::Down,
        &mut typesetter,
    );
    let told = tap_key(
        &mut focus,
        &mut root,
        xkbcommon::xkb::Keysym::Right,
        &mut typesetter,
    );
    assert_eq!(told, [0; 0]);
    assert_eq!(
        focus.pressed.switches.len(),
        1,
        "Right on inline submenu inside submenu() must switch page in place"
    );
    let (switch_id, page) = focus.pressed.switches.remove(0);
    assert!(root.switch_stack(switch_id, page));
    layout_unseen(&mut root, &mut typesetter, &mut ids);
    focus.mark(&mut root);

    let back_told = tap_key(
        &mut focus,
        &mut root,
        xkbcommon::xkb::Keysym::Left,
        &mut typesetter,
    );
    assert!(
        back_told.is_empty(),
        "Left on nested inline page must not emit outer submenu back message"
    );
    assert_eq!(focus.pressed.switches.len(), 1);
    let (back_id, parent) = focus.pressed.switches.remove(0);
    assert!(root.switch_stack(back_id, parent));
    layout_unseen(&mut root, &mut typesetter, &mut ids);
    focus.mark(&mut root);
    assert_eq!(
        tap_key(
            &mut focus,
            &mut root,
            xkbcommon::xkb::Keysym::Left,
            &mut typesetter
        ),
        [0],
        "Left on root submenu page emits back after returning from nested page"
    );

    assert_submenu_inline_preference_and_density();
}

#[test]
fn submenu_back_rows_expose_accessible_names() {
    use crate::access::{self, Role};

    let sub_root = drawn(
        submenu("More", 0, [vec![MenuItem::new("Item", 1)]]),
        240.0,
        200.0,
    );
    let sub_tree = access::tree(&sub_root, (Role::Window, ""), None, &[]);
    let sub_names: Vec<Option<&str>> = sub_tree
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == accesskit::Role::MenuItem)
        .map(|(_, node)| node.label())
        .collect();
    assert_eq!(
        sub_names,
        [Some("More"), Some("Item")],
        "submenu title_row must expose accessible_name"
    );

    let mut typesetter = meridian_text::Typesetter::default();
    let mut ids = crate::draw::Ids::default();
    let mut inline_root = crate::tree::Node::new(menu([vec![MenuItem::inline_submenu(
        "More",
        [vec![MenuItem::new("Deep", 2)]],
    )]]));
    layout_unseen(&mut inline_root, &mut typesetter, &mut ids);
    let mut focus = crate::focus::Focus::default();
    focus.keyboard(true);
    focus.mark(&mut inline_root);
    let _ = tap_key(
        &mut focus,
        &mut inline_root,
        xkbcommon::xkb::Keysym::Right,
        &mut typesetter,
    );
    let (switch_id, page) = focus.pressed.switches.remove(0);
    assert!(inline_root.switch_stack(switch_id, page));
    layout_unseen(&mut inline_root, &mut typesetter, &mut ids);
    let inline_tree = access::tree(&inline_root, (Role::Window, ""), None, &[]);
    let inline_names: Vec<Option<&str>> = inline_tree
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == accesskit::Role::MenuItem)
        .map(|(_, node)| node.label())
        .collect();
    assert_eq!(
        inline_names,
        [Some("More"), Some("Deep")],
        "inline submenu title_row_switch must expose accessible_name"
    );
}

#[test]
fn menu_gives_duplicate_label_items_distinct_sibling_keys() {
    use std::collections::HashSet;

    fn menu_column<M>(node: &crate::tree::Node<M>) -> Option<&crate::tree::Node<M>> {
        if node
            .handlers
            .get()
            .and_then(|h| h.access.as_deref())
            .and_then(|a| a.role)
            == Some(crate::access::Role::Menu)
        {
            return Some(node);
        }
        node.children.iter().find_map(menu_column)
    }

    let root = crate::tree::Node::new(menu([
        vec![MenuItem::new("Delete", 1), MenuItem::new("Delete", 2)],
        vec![MenuItem::new("Delete", 3)],
    ]));
    let column = menu_column(&root).expect("menu column");
    let mut seen = HashSet::new();
    for child in &column.children {
        if let Some(key) = child.key {
            assert!(
                seen.insert(key),
                "duplicate sibling key {key:?} among menu rows"
            );
        }
    }
}

#[test]
fn app_glass_menu_items_use_visible_hover_focus_pressed_shades_and_inset_rim() {
    use meridian_style::{Choices, Scheme, Style};

    use crate::view::Paint;

    let shell_glass = Style::new(Choices {
        scheme: Scheme::Dark,
        glass: true,
        ..Choices::default()
    });
    let app_glass = Style::new(Choices {
        scheme: Scheme::Dark,
        app: true,
        glass: true,
        glass_apps: true,
        ..Choices::default()
    });

    for (label_name, style) in [("shell", &shell_glass), ("app", &app_glass)] {
        let root = drawn(
            menu([vec![MenuItem::new("Open", 1)]]).styled_in(style),
            240.0,
            200.0,
        );
        let item = &root.children[0].children[0].children[0];
        let shades = style.controls(true);
        assert_eq!(
            item.look.hovered,
            Some(Paint::Foreground(shades.hover).into()),
            "{label_name}: menu item hover must use shades.hover ({})",
            shades.hover
        );
        assert_eq!(
            item.look.focused,
            Some(Paint::Foreground(shades.hover).into()),
            "{label_name}: menu item focus must use shades.hover ({})",
            shades.hover
        );
        assert_eq!(
            item.look.pressed,
            Some(Paint::Foreground(shades.pressed).into()),
            "{label_name}: menu item pressed must use shades.pressed ({})",
            shades.pressed
        );
        assert!(
            item.look.touched_only,
            "{label_name}: menu item on glass must keep touched_only rim"
        );
        assert_eq!(
            item.look.border,
            Some((1.0, style.inset().rim.into())),
            "{label_name}: menu item on glass must take inset rim"
        );
    }
}

#[test]
fn menu_arrows_dividers_headings_and_shortcuts_keep_glass_legibility() {
    use meridian_style::{Choices, Glass, Scheme, Style};

    const {
        assert!(super::ARROW_OPACITY >= 0.60);
        assert!(super::LINE >= 0.14);
    }

    let glass_styles = [
        Style::new(Choices {
            scheme: Scheme::Dark,
            glass: true,
            ..Choices::default()
        }),
        Style::new(Choices {
            scheme: Scheme::Light,
            app: true,
            glass: true,
            glass_apps: true,
            ..Choices::default()
        }),
    ];
    for style in &glass_styles {
        let root = drawn(
            menu([vec![
                MenuItem::heading("Edit"),
                MenuItem::new("Copy", 1).shortcut("<Control>c"),
            ]])
            .styled_in(style),
            260.0,
            200.0,
        );
        let column = &root.children[0].children[0];
        let heading = &column.children[0];
        assert_eq!(
            heading.look.opacity,
            Glass::DIM_OPACITY,
            "menu heading on glass must use Glass::DIM_OPACITY"
        );
        let shortcut = &column.children[1].children[0].children[1];
        assert_eq!(
            shortcut.look.opacity,
            Glass::DIM_OPACITY,
            "menu shortcut on glass must use Glass::DIM_OPACITY"
        );
    }
}

fn first_menu_label<M>(node: &crate::tree::Node<M>) -> Option<&crate::tree::Text> {
    if let crate::tree::Shown::Label(text) = &node.shown {
        return Some(text);
    }
    node.children.iter().find_map(first_menu_label)
}

#[test]
fn menu_caps_long_labels_at_max_width_with_ellipsis_and_keeps_accessories() {
    use super::MAX_WIDTH;

    let long = "Very long file or folder action label ".repeat(6);
    assert!(long.len() >= 200);
    let lay = |view: crate::View<i32>| drawn(view.align(Align::Start, Align::Start), 1200.0, 240.0);

    let plain = lay(menu([vec![MenuItem::new(long.clone(), 0)]]));
    assert!(plain.place.width <= MAX_WIDTH, "{}", plain.place.width);
    let plain_text = first_menu_label(&plain).expect("menu item label");
    assert!(plain_text.label.ellipsize);
    let (_, fitted_set) = plain_text.fitted.as_ref().expect("ellipsized menu label");
    assert!(fitted_set.width < plain_text.whole.as_ref().expect("whole text").width);

    let adorned = lay(menu([vec![
        MenuItem::new(long.clone(), 0)
            .checked(true)
            .shortcut("<Control><Shift>k")
            .opens_submenu(),
    ]]));
    assert!(adorned.place.width <= MAX_WIDTH, "{}", adorned.place.width);
    let item = &adorned.children[0].children[0].children[0];
    let row = &item.children[0];
    let [check, text_node, shortcut, arrow] = &row.children[..4] else {
        panic!("expected check, label, shortcut, and arrow");
    };
    let inner = item.place.width - 2.0 * ITEM_SIDES;
    assert_eq!(check.place.x, 0.0);
    assert_eq!(text_node.place.x, CHECK + SPACING);
    assert!(text_node.place.x + text_node.place.width <= shortcut.place.x + 0.5);
    assert!(shortcut.place.width > 0.0);
    assert_eq!(arrow.place.width, CHECK);
    assert!((arrow.place.x + arrow.place.width - inner).abs() <= 0.5);

    let cascading = lay(menu([vec![MenuItem::submenu(
        long.clone(),
        [vec![MenuItem::new(long.clone(), 1)]],
    )]]));
    assert!(cascading.place.width <= MAX_WIDTH);
    assert!(
        first_menu_label(&cascading)
            .expect("submenu label")
            .fitted
            .is_some()
    );

    let inline = lay(menu([vec![MenuItem::inline_submenu(
        long.clone(),
        [vec![MenuItem::new(long.clone(), 1)]],
    )]]));
    assert!(inline.place.width <= MAX_WIDTH);

    let heading_menu = lay(menu([vec![
        MenuItem::heading(long.clone()),
        MenuItem::new("Open", 1),
    ]]));
    assert!(heading_menu.place.width <= MAX_WIDTH);
    assert!(
        first_menu_label(&heading_menu)
            .expect("heading label")
            .fitted
            .is_some()
    );

    let sub = lay(submenu(long.clone(), 0, [vec![MenuItem::new(long, 1)]]));
    assert!(sub.place.width <= MAX_WIDTH);

    let compact = lay(menu([vec![
        MenuItem::new("Open", 0),
        MenuItem::new("Save", 1),
    ]]));
    assert!(compact.place.width < 200.0, "{}", compact.place.width);
}

#[test]
fn menu_at_uses_pointer_offset_and_menu_at_touch_uses_touch_offset() {
    use super::{FROM_POINT, FROM_POINT_TOUCH, menu_at, menu_at_touch};
    use crate::view::Side;

    let sample = || menu([vec![MenuItem::new("Open", 1)]]);

    let pointer_down = crate::tree::Node::new(menu_at((40.0, 50.0), true, sample(), 0));
    let pop = pointer_down.popover.as_ref().expect("pointer downward");
    assert_eq!(pop.side, Side::Bottom);
    assert_eq!(pop.options.offset, FROM_POINT);
    assert!(pop.options.pointer);

    let pointer_up = crate::tree::Node::new(menu_at((40.0, 50.0), false, sample(), 0));
    let pop = pointer_up.popover.as_ref().expect("pointer upward");
    assert_eq!(pop.side, Side::Top);
    assert_eq!(pop.options.offset, (FROM_POINT.0, -FROM_POINT.1));

    let touch_down = crate::tree::Node::new(menu_at_touch((40.0, 50.0), true, sample(), 0));
    let pop = touch_down.popover.as_ref().expect("touch downward");
    assert_eq!(pop.side, Side::Bottom);
    assert_eq!(pop.options.offset, FROM_POINT_TOUCH);
    assert!(pop.options.pointer);

    let touch_up = crate::tree::Node::new(menu_at_touch((40.0, 50.0), false, sample(), 0));
    let pop = touch_up.popover.as_ref().expect("touch upward");
    assert_eq!(pop.side, Side::Top);
    assert_eq!(
        pop.options.offset,
        (FROM_POINT_TOUCH.0, -FROM_POINT_TOUCH.1)
    );
}

fn find_switch_page_node<M>(node: &crate::tree::Node<M>) -> Option<&crate::tree::Node<M>> {
    if node.handlers.get().and_then(|h| h.switch_page).is_some() {
        return Some(node);
    }
    node.children
        .iter()
        .filter(|child| node.shown.shows(child))
        .find_map(find_switch_page_node)
}

fn tap_node_with_touch<M: Clone + 'static>(
    root: &mut crate::tree::Node<M>,
    target: meridian_canvas::NodeId,
    finger: crate::view::Finger,
) -> (crate::input::Fingers, Vec<M>) {
    use std::time::Instant;

    use crate::{seat::Input, view::Modifiers};

    let (node, frame) =
        crate::input::find(root, target, crate::input::Frame::SURFACE).expect("target frame");
    let tap_at = (
        frame.x + node.place.width / 2.0,
        frame.y + node.place.height / 2.0,
    );
    let mut fingers = crate::input::Fingers::default();
    let now = Instant::now();
    let mut told = Vec::new();
    let mut lifts = Vec::new();
    let _ = fingers.take(
        root,
        &Input::Down {
            by: finger,
            x: tap_at.0,
            y: tap_at.1,
            keys: Modifiers::default(),
        },
        now,
        now,
        &mut told,
        &mut lifts,
    );
    let _ = fingers.take(
        root,
        &Input::Up { by: finger },
        now,
        now,
        &mut told,
        &mut lifts,
    );
    (fingers, told)
}

#[test]
fn touch_opened_context_menu_and_lazy_popover_render_submenus_inline_without_hover() {
    use std::{cell::RefCell, rc::Rc};

    use meridian_style::{Choices, Style};

    use crate::{
        WidgetInput,
        input::ContextMenuOpen,
        view::{Finger, Side, empty},
    };

    let sample_menu = || {
        menu([vec![
            MenuItem::submenu("More", [vec![MenuItem::new("Deep", 2)]]),
            MenuItem::new("Direct", 1),
        ]])
    };

    crate::density::with_inline_submenus(false, || {
        let mut typesetter = meridian_text::Typesetter::default();
        let mut ids = crate::draw::Ids::default();

        let mut pointer_root = drawn(
            empty::<i32>()
                .min_size(100.0, 40.0)
                .context_menu(sample_menu),
            200.0,
            100.0,
        );
        let pointer_id = crate::input::id_of(&pointer_root).expect("pointer root id");
        assert!(pointer_root.open_context_menu(ContextMenuOpen {
            id: pointer_id,
            local: (10.0, 10.0),
            keyed: false,
            touch: None,
            builtin_text: false,
        }));
        let pointer_pop = pointer_root.popover.as_ref().expect("pointer context menu");
        assert!(!pointer_pop.touch_inline);
        assert!(
            find_switch_page_node(&pointer_pop.root).is_none(),
            "pointer context menu keeps cascading submenus when inline_submenus is off"
        );

        let mut touch_root = drawn(
            empty::<i32>()
                .min_size(100.0, 40.0)
                .context_menu(sample_menu),
            200.0,
            100.0,
        );
        let touch_id = crate::input::id_of(&touch_root).expect("touch root id");
        assert!(touch_root.open_context_menu(ContextMenuOpen {
            id: touch_id,
            local: (10.0, 10.0),
            keyed: false,
            touch: Some(Finger::Touch(0)),
            builtin_text: false,
        }));
        {
            let touch_pop = touch_root.popover.as_mut().expect("touch context menu");
            assert!(touch_pop.touch_inline);
            layout_unseen(&mut touch_pop.root, &mut typesetter, &mut ids);
            let trigger = find_switch_page_node(&touch_pop.root)
                .expect("touch context menu renders submenus inline");
            let target_id = crate::input::id_of(trigger).expect("trigger id");
            let (mut fingers, told) =
                tap_node_with_touch(&mut touch_pop.root, target_id, Finger::Touch(1));
            assert_eq!(told, [] as [i32; 0]);
            assert_eq!(fingers.pressed.switches.len(), 1);
            let (switch_id, page) = fingers.pressed.switches.remove(0);
            assert!(touch_pop.root.switch_stack(switch_id, page));
        }

        let style = Style::new(Choices::default());
        assert!(!style.inline_submenus);
        let text_actions = Rc::new(RefCell::new(Vec::new()));
        assert!(touch_root.restyle_lazy_popover(touch_id, &style, &text_actions));
        assert!(
            find_switch_page_node(&touch_root.popover.as_ref().expect("restyled").root).is_some(),
            "restyling a touch-opened context menu preserves inline submenus"
        );

        let mut lazy_touch = drawn(
            empty::<i32>().min_size(100.0, 40.0).popover_on_press_lazy(
                Side::Bottom,
                sample_menu,
                None,
            ),
            200.0,
            100.0,
        );
        let lazy_id = crate::input::id_of(&lazy_touch).expect("lazy root id");
        assert!(lazy_touch.open_popover_for_touch(lazy_id));
        let lazy_pop = lazy_touch.popover.as_ref().expect("lazy touch popover");
        assert!(lazy_pop.touch_inline);
        assert!(
            find_switch_page_node(&lazy_pop.root).is_some(),
            "touch-opened lazy popover renders submenus inline"
        );
    });
}

#[test]
fn touch_tap_opens_cascading_submenu_without_hover() {
    let mut typesetter = meridian_text::Typesetter::default();
    let mut ids = crate::draw::Ids::default();
    let mut root = crate::density::with_inline_submenus(false, || {
        crate::tree::Node::new(menu([vec![MenuItem::submenu(
            "More",
            [vec![MenuItem::new("Deep", 2)]],
        )]]))
    });
    layout_unseen(&mut root, &mut typesetter, &mut ids);
    let trigger = &root.children[0].children[0].children[0];
    assert!(trigger.has_submenu_popover());
    assert!(trigger.popover.is_none());
    let trigger_id = crate::input::id_of(trigger).expect("trigger id");

    let (fingers, told) = tap_node_with_touch(&mut root, trigger_id, crate::view::Finger::Touch(0));
    assert_eq!(told, [] as [i32; 0]);
    assert_eq!(fingers.pressed.opened, vec![trigger_id]);
    assert!(root.open_popover(trigger_id, false));
    assert!(root.children[0].children[0].children[0].popover.is_some());
}

#[test]
fn inline_submenu_switch_resets_parent_scroll_offset_to_top() {
    let mut typesetter = meridian_text::Typesetter::default();
    let mut ids = crate::draw::Ids::default();
    let sub_items: Vec<MenuItem<i32>> = (0..20)
        .map(|i| MenuItem::new(format!("Sub Item {i}"), 100 + i))
        .collect();
    let mut root_items: Vec<MenuItem<i32>> = (0..20)
        .map(|i| MenuItem::new(format!("Root Item {i}"), i))
        .collect();
    root_items.push(MenuItem::inline_submenu("Deep List", [sub_items]));

    let mut root = crate::tree::Node::new(menu([root_items]));
    let viewport = crate::tree::Place {
        x: 0.0,
        y: 0.0,
        width: 240.0,
        height: 220.0,
    };
    root.allocate(viewport, &mut typesetter);
    crate::draw::unseen(&mut root, &mut typesetter, &mut ids);

    // Scroll down on the root page before opening the submenu at the bottom.
    if let crate::tree::Shown::Scroll(scrolled) = &mut root.children[0].shown {
        assert!(scrolled.most > 100.0, "root menu must overflow viewport");
        scrolled.offset = 150.0;
    } else {
        panic!("expected scroll wrapper inside menu_card");
    }
    root.allocate(viewport, &mut typesetter);

    let trigger = find_switch_page_node(&root).expect("inline submenu trigger");
    let trigger_id = crate::input::id_of(trigger).expect("trigger id");
    let target_page = trigger
        .handlers
        .get()
        .and_then(|h| h.switch_page)
        .expect("switch_page");
    assert!(root.switch_stack(trigger_id, target_page));
    root.allocate(viewport, &mut typesetter);

    let offset = match &root.children[0].shown {
        crate::tree::Shown::Scroll(scrolled) => scrolled.offset,
        _ => panic!("expected scroll wrapper inside menu_card"),
    };
    assert!(
        offset.abs() < 1e-4,
        "switching to a tall inline submenu must reset menu scroll offset to 0, got {offset}"
    );
}

#[test]
fn reset_owned_stacks_resets_menu_scroll_and_switch_preserves_outer_scroll() {
    let mut typesetter = meridian_text::Typesetter::default();
    let mut ids = crate::draw::Ids::default();
    let sub_items: Vec<MenuItem<i32>> = (0..18)
        .map(|i| MenuItem::new(format!("Sub {i}"), 100 + i))
        .collect();
    let mut root_items: Vec<MenuItem<i32>> = (0..18)
        .map(|i| MenuItem::new(format!("Root {i}"), i))
        .collect();
    root_items.push(MenuItem::inline_submenu("More", [sub_items]));

    // Wrap the menu card inside an outer page scroll view to ensure switch_stack
    // only resets the menu's own scroll parent and leaves outer scroll intact.
    let mut page = crate::tree::Node::new(
        crate::view::scroll(
            crate::view::Axis::Down,
            crate::column![
                crate::view::empty().min_size(240.0, 400.0),
                menu([root_items]).max_height(200.0),
                crate::view::empty().min_size(240.0, 400.0),
            ],
        )
        .into(),
    );
    let viewport = crate::tree::Place {
        x: 0.0,
        y: 0.0,
        width: 260.0,
        height: 220.0,
    };
    page.allocate(viewport, &mut typesetter);
    crate::draw::unseen(&mut page, &mut typesetter, &mut ids);

    if let crate::tree::Shown::Scroll(outer) = &mut page.shown {
        outer.offset = 90.0;
    } else {
        panic!("expected outer scroll");
    }
    let menu_card = &mut page.children[0].children[1];
    if let crate::tree::Shown::Scroll(inner) = &mut menu_card.children[0].shown {
        inner.offset = 120.0;
    } else {
        panic!("expected menu scroll");
    }

    let trigger = find_switch_page_node(&page).expect("inline submenu trigger");
    let trigger_id = crate::input::id_of(trigger).expect("trigger id");
    let target_page = trigger
        .handlers
        .get()
        .and_then(|h| h.switch_page)
        .expect("switch_page");
    assert!(page.switch_stack(trigger_id, target_page));

    let outer_offset = match &page.shown {
        crate::tree::Shown::Scroll(outer) => outer.offset,
        _ => panic!("expected outer scroll"),
    };
    let inner_offset = match &page.children[0].children[1].children[0].shown {
        crate::tree::Shown::Scroll(inner) => inner.offset,
        _ => panic!("expected menu scroll"),
    };
    assert_eq!(
        outer_offset, 90.0,
        "unrelated outer scroll must remain untouched"
    );
    assert_eq!(
        inner_offset, 0.0,
        "inline submenu scroll parent must reset to top"
    );

    // Closing an owned menu via reset_owned_stacks also resets its scroll offset.
    if let crate::tree::Shown::Scroll(inner) = &mut page.children[0].children[1].children[0].shown {
        inner.offset = 80.0;
    }
    page.children[0].children[1].reset_owned_stacks();
    let reset_offset = match &page.children[0].children[1].children[0].shown {
        crate::tree::Shown::Scroll(inner) => inner.offset,
        _ => panic!("expected menu scroll"),
    };
    assert_eq!(
        reset_offset, 0.0,
        "reset_owned_stacks must clear menu scroll offset"
    );
}
