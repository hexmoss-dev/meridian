use super::super::Steps;
use super::keyed;
use super::take_popover;
use crate::WidgetLayout;
use crate::draw::drawn;
use crate::tree::Node;
use crate::view::Key;

fn collect_ring_rects<M>(
    node: &Node<M>,
    found: &mut Vec<(meridian_canvas::Rect, crate::tree::Place)>,
) {
    if let Some((_, meridian_canvas::NodeData::Rectangle(rect))) = &node.sent.ring {
        found.push((rect.rect, node.place));
    }
    for child in &node.children {
        collect_ring_rects(child, found);
    }
}

#[test]
fn entry_pill_focus_rings_stay_within_bounds_like_spin_button() {
    use meridian_style::{Choices, Style};

    use crate::draw::{Ids, drawn_with};

    let style = Style::new(Choices::default());
    let steps = Steps::new(0.0, 10.0, 1.0);
    let cases: Vec<(&str, crate::View<()>)> = vec![
        (
            "spin_button",
            super::super::spin_button(1.0, steps, |_| ()).into(),
        ),
        (
            "entry_row",
            super::super::entry_row("Display Name", crate::entry("Alice")).into(),
        ),
        (
            "spin_row",
            super::super::spin_row("Port", 1.0, steps, |_| ()).into(),
        ),
        (
            "search_entry",
            super::super::search_entry("", "Search", |_| ()).into(),
        ),
        ("text_area", super::super::text_area("Notes").into()),
        (
            "color_chooser",
            crate::dialog::color_chooser("Color", None, "#112233", |_| (), |_| (), ()),
        ),
    ];

    for (name, view) in cases {
        let mut node = drawn(view.styled_in(&style), 400.0, 400.0);
        let mut focus = crate::focus::Focus::default();
        let mut typesetter = meridian_text::Typesetter::default();
        focus.keyboard(true);
        focus.show();
        let entry_id = find_entry_id(&node).expect("entry inside pill");
        focus.focus_on(entry_id);
        focus.mark(&mut node);
        drawn_with(
            &mut node,
            &mut typesetter,
            &mut Ids::default(),
            &mut Vec::new(),
        );

        let mut rings = Vec::new();
        collect_ring_rects(&node, &mut rings);
        assert!(!rings.is_empty(), "{name}: expected a drawn focus ring");
        for (ring, place) in rings {
            assert!(
                ring.x >= 0.0
                    && ring.y >= 0.0
                    && (ring.width - place.width).abs() < 0.01
                    && (ring.height - place.height).abs() < 0.01,
                "{name}: focus ring {ring:?} must stay within pill bounds {}x{}",
                place.width,
                place.height
            );
        }
    }
}

fn find_entry_id<M>(node: &Node<M>) -> Option<meridian_canvas::NodeId> {
    if matches!(node.shown, crate::tree::Shown::Entry(_)) {
        return crate::input::id_of(node);
    }
    node.children.iter().find_map(find_entry_id)
}

fn assert_density_controls(tier: meridian_style::Density) {
    use crate::{Widget, view::Align};

    let expected = tier.metrics();
    let drop_view: crate::View<()> = super::super::dropdown(["One", "Two"], 0, |_| ()).into();
    let drop_root = drawn(
        crate::column![drop_view.align(Align::Start, Align::Start).key("drop")],
        300.0,
        100.0,
    );
    let drop_node = keyed(&drop_root, Key::of("drop")).expect("dropdown");
    assert_eq!(drop_node.place.height, expected.regular_button);
    assert_eq!(drop_node.look.radii, [expected.regular_button_radius; 4]);

    let spin_row_node = drawn(
        super::super::spin_row("Port", 8.0, Steps::new(0.0, 48.0, 1.0), |_| ()),
        600.0,
        200.0,
    );
    let field = keyed(&spin_row_node, Key::of("field")).expect("spin_row field");
    assert_eq!(field.place.height, expected.small_button);
    assert_eq!(field.look.radii, [expected.small_button_radius; 4]);
    for name in ["list-remove-symbolic", "list-add-symbolic"] {
        let btn = keyed(&spin_row_node, Key::of(name)).expect(name);
        assert_eq!(
            (btn.place.width, btn.place.height),
            (expected.small_button, expected.small_button)
        );
        assert_eq!(btn.look.radii, [expected.small_button_radius; 4]);
    }

    let entry_row_node = drawn(
        super::super::entry_row("Name", crate::entry::<()>("Alice")),
        400.0,
        200.0,
    );
    let pill = keyed(&entry_row_node, Key::of("pill")).expect("entry_row pill");
    assert_eq!(pill.place.height, expected.regular_button);
    assert_eq!(pill.look.radii, [expected.regular_button_radius; 4]);

    let spin_btn_root = drawn(
        crate::column![
            super::super::spin_button(1.0, Steps::new(0.0, 10.0, 1.0), |_| ())
                .align(Align::Start, Align::Start)
                .key("spin-btn")
        ],
        240.0,
        100.0,
    );
    let spin_btn_node = keyed(&spin_btn_root, Key::of("spin-btn")).expect("spin_button");
    assert_eq!(spin_btn_node.place.height, expected.regular_button);
    assert_eq!(
        spin_btn_node.look.radii,
        [expected.regular_button_radius; 4]
    );

    let search_root = drawn(
        crate::column![
            super::super::search_entry("q", "Search", |_| ())
                .align(Align::Fill, Align::Start)
                .key("search")
        ],
        300.0,
        100.0,
    );
    let search_node = keyed(&search_root, Key::of("search")).expect("search_entry");
    assert_eq!(search_node.place.height, expected.regular_button);
    assert_eq!(search_node.look.radii, [expected.regular_button_radius; 4]);
    let clear = keyed(search_node, Key::of("clear")).expect("search clear button");
    assert_eq!(
        (clear.place.width, clear.place.height),
        (expected.small_button, expected.small_button)
    );
}

#[test]
fn dropdown_spin_row_and_field_controls_follow_density_metrics() {
    use meridian_style::Density;

    for tier in [Density::Compact, Density::Default, Density::Comfortable] {
        crate::density::with_density(tier, || assert_density_controls(tier));
    }
}

#[test]
fn toggle_group_and_toolbar_controls_follow_density_metrics() {
    use crate::{Widget, WidgetLayout, view::Align};
    use meridian_style::Density;

    for tier in Density::ALL {
        let expected = tier.metrics();
        crate::density::with_density(tier, || {
            let toggle_root = drawn(
                crate::column![
                    super::super::toggle_group(
                        [
                            super::super::Toggle::text("All", ()),
                            super::super::Toggle::text("Active", ())
                        ],
                        Some(0),
                    )
                    .align(Align::Start, Align::Start)
                    .key("toggles")
                ],
                300.0,
                100.0,
            );
            let toggle_node = keyed(&toggle_root, Key::of("toggles")).expect("toggle_group");
            assert_eq!(toggle_node.place.height, expected.regular_button);
            assert_eq!(toggle_node.look.radii, [expected.regular_button_radius; 4]);

            let bar_root = drawn(
                crate::navigation::capsule([
                    crate::ToolbarItem::into_toolbar_item(
                        crate::icon_button("system-search-symbolic", "Search").key("btn"),
                    ),
                    crate::ToolbarItem::into_toolbar_item(
                        super::super::dropdown(["All", "Active"], 0, |_| ()).key("drop"),
                    ),
                    crate::ToolbarItem::into_toolbar_item(
                        super::super::search_entry("q", "Search", |_| ()).key("tb-search"),
                    ),
                    crate::ToolbarItem::into_toolbar_item(
                        super::super::spin_button(1.0, Steps::new(0.0, 10.0, 1.0), |_| ())
                            .key("tb-spin"),
                    ),
                ])
                .align(Align::Start, Align::Start),
                500.0,
                80.0,
            );
            assert_eq!(bar_root.place.height, expected.capsule_height);
            for key in ["btn", "drop", "tb-search", "tb-spin"] {
                let item = keyed(&bar_root, Key::of(key)).expect(key);
                assert_eq!(
                    item.place.height, expected.small_button,
                    "{tier:?} toolbar item {key} must fit capsule interior"
                );
            }
        });
    }
}

#[test]
fn control_pills_preserve_custom_radius_and_keep_small_search_suffixes_square() {
    use crate::{Widget, WidgetLayout, WidgetLook, view::Align};
    use meridian_style::Density;

    let custom = 13.0;
    let custom_root = drawn(
        crate::column![
            super::super::dropdown(["One", "Two"], 0, |_| ())
                .radius(custom)
                .key("drop"),
            super::super::spin_button(1.0, Steps::new(0.0, 10.0, 1.0), |_| ())
                .radius(custom)
                .key("spin"),
            super::super::search_entry("", "Search", |_| ())
                .radius(custom)
                .key("search"),
        ],
        400.0,
        200.0,
    );
    for key in ["drop", "spin", "search"] {
        let node = keyed(&custom_root, Key::of(key)).expect(key);
        assert_eq!(
            node.look.radii, [custom; 4],
            "{key} must keep caller custom radius"
        );
    }

    for tier in Density::ALL {
        let expected_side = (tier.metrics().small_button - 4.0).max(16.0);
        crate::density::with_density(tier, || {
            let root = drawn(
                super::super::search_entry("", "Search", |_| ())
                    .on_toolbar()
                    .suffix(
                        crate::icon_button("view-more-symbolic", "Filter")
                            .flat()
                            .key("suffix-icon"),
                    )
                    .align(Align::Start, Align::Start),
                300.0,
                60.0,
            );
            let suffix = keyed(&root, Key::of("suffix-icon")).expect("suffix icon");
            assert_eq!(
                (suffix.place.width, suffix.place.height),
                (expected_side, expected_side),
                "{tier:?} small search square suffix must stay square"
            );
        });
    }
}

#[test]
fn control_pills_preserve_zero_and_exact_zero_radius_in_all_call_orders() {
    use crate::{View, Widget, WidgetLook, view::CornerScaling};
    use meridian_style::{Choices, Style};

    let style = Style::new(Choices::default());
    let check = |name: &str, view: View<()>, expect_exact: bool| {
        let root = drawn(view.key(name).styled_in(&style), 300.0, 80.0);
        let node = keyed(&root, Key::of(name)).expect(name);
        assert_eq!(node.look.radii, [0.0; 4], "{name} must keep zero radius");
        if expect_exact {
            assert_eq!(
                node.look.corner_scale,
                Some(CornerScaling::Exact),
                "{name} must keep CornerScaling::Exact"
            );
        }
    };

    let drop = || super::super::dropdown(["A", "B"], 0, |_| ());
    let spin = || super::super::spin_button(1.0, Steps::new(0.0, 10.0, 1.0), |_| ());
    let search = || super::super::search_entry("", "Search", |_| ());

    check("drop-zero", drop().radius(0.0).into(), false);
    check("drop-small-zero", drop().small().radius(0.0).into(), false);
    check("drop-zero-small", drop().radius(0.0).small().into(), false);
    check(
        "drop-tb-zero",
        drop().on_toolbar().radius(0.0).into(),
        false,
    );
    check(
        "drop-zero-tb",
        drop().radius(0.0).on_toolbar().into(),
        false,
    );
    check(
        "drop-exact-tb",
        drop().exact_radius(0.0).on_toolbar().into(),
        true,
    );

    check("spin-small-zero", spin().small().radius(0.0).into(), false);
    check("spin-zero-small", spin().radius(0.0).small().into(), false);
    check(
        "spin-tb-zero",
        spin().on_toolbar().radius(0.0).into(),
        false,
    );
    check(
        "spin-zero-tb",
        spin().radius(0.0).on_toolbar().into(),
        false,
    );
    check("spin-exact", spin().exact_radius(0.0).into(), true);

    check(
        "search-small-zero",
        search().small().radius(0.0).into(),
        false,
    );
    check(
        "search-zero-small",
        search().radius(0.0).small().into(),
        false,
    );
    check(
        "search-tb-zero",
        search().on_toolbar().radius(0.0).into(),
        false,
    );
    check(
        "search-zero-tb",
        search().radius(0.0).on_toolbar().into(),
        false,
    );
    check(
        "search-tb-exact",
        search().on_toolbar().exact_radius(0.0).into(),
        true,
    );
}

#[test]
fn inline_search_dropdown_and_spin_button_stay_flat_while_search_bar_uses_crystal_glass() {
    use meridian_style::{Choices, Scheme, Style, Tier};

    fn first_glass<M>(node: &crate::tree::Node<M>) -> Option<crate::view::Glass> {
        if let Some(glass) = node.look.glass {
            return Some(glass);
        }
        node.children.iter().find_map(first_glass)
    }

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
        let bar = app_on.app_glass_surface(Tier::Bar);

        let cases: [(&str, crate::View<()>); 3] = [
            (
                "search",
                super::super::search_entry("", "Find", |_| ()).into(),
            ),
            (
                "dropdown",
                super::super::dropdown(["Anything", "Images"], 0, |_| ()).into(),
            ),
            (
                "spin",
                super::super::spin_button(4.0, Steps::new(0.0, 10.0, 1.0), |_| ()).into(),
            ),
        ];
        for (name, view) in cases {
            let on_look = view.styled_in(&app_on).look;
            assert!(
                on_look.glass.is_none() && on_look.box_shadow.is_none(),
                "inline {name} on flat opaque page must stay standard flat/tinted ({scheme:?})"
            );
        }

        let bar_node = crate::draw::drawn_in_style(
            super::super::search_bar(true, super::super::search_entry("", "Find", |_| ())),
            &app_on,
            400.0,
            60.0,
        );
        let bar_glass =
            first_glass(&bar_node).expect("floating search_bar must emit crystal glass");
        let expected_contrast = if matches!(scheme, Scheme::Dark) {
            meridian_canvas::Contrast::AdaptiveDark
        } else {
            meridian_canvas::Contrast::Adaptive
        };
        assert_eq!(bar_glass.frost, bar.frost);
        assert_eq!(bar_glass.contrast, expected_contrast);

        for view in [
            crate::View::from(super::super::search_entry("", "Find", |_| ())),
            super::super::dropdown(["Anything", "Images"], 0, |_| ()).into(),
            super::super::spin_button(4.0, Steps::new(0.0, 10.0, 1.0), |_| ()).into(),
        ] {
            let off_look = view.styled_in(&app_off).look;
            assert!(off_look.glass.is_none() && off_look.box_shadow.is_none());
        }

        let drop_look = crate::View::from(super::super::dropdown(["A", "B"], 0, |_| ()))
            .styled_in(&app_on)
            .look;
        assert!(drop_look.hovered.is_some() && drop_look.hovered != drop_look.fill);
        assert!(drop_look.pressed.is_some() && drop_look.pressed != drop_look.hovered);
    }
}

#[test]
fn toolbar_search_bar_suffix_and_combo_filter_avoid_nested_app_glass() {
    use crate::Widget;
    use meridian_style::{Choices, Style};

    let app_on = Style::new(Choices {
        app: true,
        glass: true,
        glass_apps: true,
        shadows: true,
        ..Choices::default()
    });

    for view in [
        crate::View::from(super::super::dropdown(["A", "B"], 0, |_| ()).flat()),
        super::super::dropdown(["A", "B"], 0, |_| ())
            .on_toolbar()
            .into(),
        super::super::search_entry("", "Find", |_| ())
            .on_toolbar()
            .into(),
        super::super::spin_button(1.0, Steps::new(0.0, 10.0, 1.0), |_| ())
            .on_toolbar()
            .into(),
    ] {
        let look = view.styled_in(&app_on).look;
        assert!(look.glass.is_none() && look.box_shadow.is_none());
    }

    let bar = super::super::search_bar(
        true,
        super::super::search_entry("", "Find", |_| ()).key("inner"),
    );
    let bar_node = crate::draw::drawn_in_style(bar, &app_on, 500.0, 80.0);
    let inner = keyed(&bar_node, Key::of("inner")).expect("inner search_entry");
    assert!(inner.look.glass.is_none() && inner.look.fill.is_none());
    assert!(inner.look.box_shadow.is_none());

    let with_suffix = super::super::search_entry("q", "Find", |_| ())
        .suffix(crate::icon_button("edit-find-symbolic", "Go").key("sfx"));
    let sfx_node = crate::draw::drawn_in_style(with_suffix, &app_on, 300.0, 60.0);
    assert!(sfx_node.look.glass.is_none());
    let sfx = keyed(&sfx_node, Key::of("sfx")).expect("suffix");
    assert!(sfx.look.glass.is_none() && sfx.look.box_shadow.is_none());

    let combo: crate::View<()> = super::super::search_combo_row(
        "City",
        &[
            super::super::Choice::new("Kyiv"),
            super::super::Choice::new("Lviv"),
        ],
        Some(0),
        "",
        |_| (),
        |_| (),
    )
    .into();
    let popup = take_popover(combo).expect("search combo popover");
    let popup_node = crate::draw::drawn_in_style(popup, &app_on, 320.0, 300.0);
    assert!(popup_node.look.glass.is_some());
    let filter = keyed(&popup_node, Key::of("search")).expect("combo search filter");
    assert!(filter.look.glass.is_none() && filter.look.box_shadow.is_none());
}

#[test]
fn toggle_group_selected_thumb_follows_glass_polarity() {
    use meridian_style::{Choices, Scheme, Style};

    use crate::view::{Fill, Paint};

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

    let thumb_fill = |style: &Style| {
        let root = crate::draw::drawn_in_style(
            super::super::toggle_group(
                [
                    super::super::Toggle::text("One", 0),
                    super::super::Toggle::text("Two", 1),
                ],
                Some(0),
            ),
            style,
            240.0,
            60.0,
        );
        keyed(&root, Key::of("thumb"))
            .expect("selected thumb")
            .look
            .fill
    };

    assert_eq!(
        thumb_fill(&light_on_dark),
        Some(Fill::Paint(Paint::Color([1.0, 1.0, 1.0, 0.2]))),
        "Light Mode over dark glass must not paint a solid white thumb under white ink"
    );
    assert_eq!(
        thumb_fill(&dark_on_light),
        Some(Fill::Paint(Paint::Color([1.0, 1.0, 1.0, 1.0]))),
        "Dark Mode over bright glass must paint a solid white thumb under dark ink"
    );
}
