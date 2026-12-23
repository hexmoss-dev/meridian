use super::keyed;
use crate::WidgetLayout;
use crate::draw::drawn;
use crate::view::Key;

#[test]
fn a_rows_title_keeps_its_words_whole_beside_a_slider_that_gives_way() {
    use crate::Widget;
    let laid = |width: f32| {
        let slider = crate::empty::<()>()
            .min_size(96.0, 10.0)
            .max_width(280.0)
            .expand_width()
            .key("slider");
        let row = super::super::list_row("Volume").suffix(slider);
        let node = drawn(row, width, 60.0);
        let title = keyed(&node, Key::of("titles")).expect("titles").place.width;
        let slider = keyed(&node, Key::of("slider")).expect("slider").place.width;
        (title, slider)
    };
    let (title, slider) = laid(260.0);
    let mut typesetter = meridian_text::Typesetter::default();
    let word = typesetter
        .set("Volume", &meridian_text::Font::BODY, None)
        .width;
    assert!(title >= word.floor(), "{title} for a word {word} wide");
    assert!(slider > 96.0, "the slider takes what is left: {slider}");
    assert!((laid(800.0).1 - 280.0).abs() < 0.5, "no wider than it asks");

    let wide = crate::empty::<()>().min_size(280.0, 10.0);
    let row = super::super::list_row("Volume").suffix(wide);
    let node = drawn(row, 260.0, 60.0);
    let title = keyed(&node, Key::of("titles")).expect("titles").place.width;
    assert!(
        title >= word.floor(),
        "{title} beside one that does not give way"
    );
}

#[test]
fn entry_row_keeps_entry_node_when_suffix_or_error_toggles() {
    use crate::{View, WidgetInput, entry, icon_button};
    let plain: View<()> = super::super::entry_row("Name", entry("Desk")).into();
    let mut node = drawn(plain, 600.0, 200.0);
    let before = keyed(&node, Key::of("entry"))
        .and_then(crate::input::id_of)
        .expect("drawn entry node");

    let edited: View<()> = super::super::entry_row("Name", entry("Desktop"))
        .suffix(icon_button("object-select-symbolic", "Apply").on_press(()))
        .error("Too short")
        .into();
    let mut gone = Vec::new();
    node.update(edited, &mut gone);
    let after = keyed(&node, Key::of("entry"))
        .and_then(crate::input::id_of)
        .expect("preserved entry node");
    assert_eq!(
        before, after,
        "entry identity preserved across suffix/error change"
    );
    assert!(gone.is_empty());
}

#[test]
fn expander_row_hides_chevron_while_enable_switch_is_off() {
    let disabled_uncontrolled =
        super::super::expander_row("Proxy", [super::super::list_row("Host")])
            .enable_switch(false, ());
    let node = drawn(disabled_uncontrolled, 400.0, 120.0);
    assert!(
        keyed(&node, Key::of("chevron")).is_none(),
        "disabled uncontrolled expander should not show a disclosure chevron"
    );

    let disabled_controlled = super::super::expander_row("Proxy", [super::super::list_row("Host")])
        .on_expand(true, ())
        .enable_switch(false, ());
    let node = drawn(disabled_controlled, 400.0, 120.0);
    assert!(
        keyed(&node, Key::of("chevron")).is_none(),
        "disabled controlled expander should not show a disclosure chevron"
    );

    let enabled = super::super::expander_row("Proxy", [super::super::list_row("Host")])
        .enable_switch(true, ());
    let node = drawn(enabled, 400.0, 120.0);
    assert!(
        keyed(&node, Key::of("chevron")).is_some(),
        "enabled expander should show a disclosure chevron"
    );
}

#[test]
fn toggle_text_sets_accessible_name_without_hover_tooltip() {
    let group = super::super::toggle_group(
        [
            super::super::Toggle::text("Create", 0),
            super::super::Toggle::text("Restore", 1),
        ],
        Some(0),
    );
    let node = drawn(group, 300.0, 60.0);
    let first = keyed(&node, Key::of(("toggle", 0usize))).expect("first toggle");
    let access = first
        .handlers
        .get()
        .and_then(|h| h.access.as_ref())
        .expect("access metadata");
    assert_eq!(access.name.as_deref(), Some("Create"));
    assert!(
        first
            .handlers
            .get()
            .and_then(|h| h.tooltip.as_ref())
            .is_none(),
        "plain text toggle should not attach a redundant hover tooltip"
    );
}

#[test]
fn dropdown_shows_selected_choice_with_combobox_role_and_menu() {
    let choices = vec!["Name".to_owned(), "Date".to_owned(), "Size".to_owned()];
    let view = super::super::dropdown(&choices, 1, |idx| idx);
    let node = drawn(view, 200.0, 60.0);
    let update = crate::access::tree(&node, (crate::access::Role::Window, ""), None, &[]);
    let combo = update
        .nodes
        .iter()
        .find(|(_, n)| n.role() == accesskit::Role::ComboBox)
        .expect("combobox accessible node");
    assert_eq!(combo.1.label(), Some("Date"));
    assert_eq!(combo.1.value(), Some("Date"));
    assert!(node.closed_popover.is_some());
}

#[test]
fn compact_inline_caps_each_corner_without_rounding_square_ones() {
    use crate::{Widget, WidgetLayout, WidgetLook, empty};

    let suffix = empty::<()>()
        .min_size(34.0, 34.0)
        .radii([9.0, 0.0, 0.0, 9.0])
        .key("custom-suffix");
    let row = super::super::entry_row("Name", crate::entry("Ada")).suffix(suffix);
    let node = drawn(row, 400.0, 60.0);
    let found = keyed(&node, Key::of("custom-suffix")).expect("inline suffix");
    assert_eq!(
        found.look.radii.map(f32::to_bits),
        [
            crate::button::SMALL_RADIUS,
            0.0,
            0.0,
            crate::button::SMALL_RADIUS,
        ]
        .map(f32::to_bits)
    );
}

#[test]
fn revealer_collapses_when_hidden_and_shows_child_when_revealed() {
    use crate::{Widget, WidgetLayout, empty};

    let hidden = drawn(
        super::super::revealer::<()>(false, empty().min_size(100.0, 48.0).key("child"))
            .align(crate::Align::Start, crate::Align::Start),
        200.0,
        200.0,
    );
    assert!(hidden.place.height.abs() < 0.01);
    assert!(keyed(&hidden, Key::of("child")).is_none());

    let shown = drawn(
        super::super::revealer::<()>(true, empty().min_size(100.0, 48.0).key("child"))
            .align(crate::Align::Start, crate::Align::Start),
        200.0,
        200.0,
    );
    assert!(shown.place.height >= 48.0);
    assert!(keyed(&shown, Key::of("child")).is_some());
}

#[test]
fn progress_row_renders_header_value_and_bar() {
    let row = super::super::progress_row::<()>("Downloading archive.tar.zst", 0.65)
        .subtitle("24 MB/s")
        .value_text("65%")
        .warn_at(0.8)
        .danger_at(0.95);
    let node = drawn(row, 400.0, 120.0);
    let update = crate::access::tree(&node, (crate::access::Role::Window, ""), None, &[]);
    let texts: Vec<&str> = update.nodes.iter().filter_map(|(_, n)| n.value()).collect();
    assert!(texts.contains(&"Downloading archive.tar.zst"));
    assert!(texts.contains(&"24 MB/s"));
    assert!(texts.contains(&"65%"));

    let nan_row = super::super::progress_row::<()>("Unknown", f32::NAN);
    assert!(nan_row.fraction.is_finite() && nan_row.fraction == 0.0);
}

#[test]
fn toggle_group_uses_inner_padding_segment_spacing_and_aligned_thumb() {
    let pad = super::super::TOGGLE_PADDING;
    for chosen in 0..3 {
        let group = super::super::toggle_group(
            [
                super::super::Toggle::text("Day", 0),
                super::super::Toggle::text("Week", 1),
                super::super::Toggle::text("Month", 2),
            ],
            Some(chosen),
        );
        let root = drawn(group, 400.0, 80.0);
        let track = keyed(&root, Key::of("track")).expect("track");
        let buttons = keyed(&root, Key::of("buttons")).expect("buttons");
        let thumb = keyed(&root, Key::of("thumb")).expect("thumb");

        assert!((track.place.x - pad).abs() < 0.01, "left padding");
        assert!((track.place.y - pad).abs() < 0.01, "top padding");
        assert!((buttons.place.x - pad).abs() < 0.01, "buttons left padding");
        assert!((buttons.place.y - pad).abs() < 0.01, "buttons top padding");
        assert!(
            ((root.place.width - (buttons.place.x + buttons.place.width)) - pad).abs() < 0.01,
            "right padding"
        );
        assert!(
            ((root.place.height - (buttons.place.y + buttons.place.height)) - pad).abs() < 0.01,
            "bottom padding"
        );
        assert!((root.place.height - super::super::TOGGLE).abs() < 0.01);

        for pair in buttons.children.windows(2) {
            let gap = pair[1].place.x - (pair[0].place.x + pair[0].place.width);
            assert!(
                (gap - pad).abs() < 0.01,
                "inter-segment clearance must be {pad}, got {gap}"
            );
        }

        let active = &buttons.children[chosen];
        assert!(
            ((track.place.x + thumb.place.x) - (buttons.place.x + active.place.x)).abs() < 0.01
        );
        assert!(
            ((track.place.y + thumb.place.y) - (buttons.place.y + active.place.y)).abs() < 0.01
        );
        assert!((thumb.place.width - active.place.width).abs() < 0.01);
        assert!((thumb.place.height - active.place.height).abs() < 0.01);
    }
}

#[test]
fn toggle_group_ellipsizes_and_clips_long_labels_within_narrow_pills() {
    let group = super::super::toggle_group(
        [
            super::super::Toggle::text("Automatically Follow System", 0),
            super::super::Toggle::text("Always Light Appearance", 1),
            super::super::Toggle::text("Always Dark Appearance", 2),
        ],
        Some(0),
    );
    let root = drawn(group, 220.0, 60.0);
    assert!(
        root.place.width <= 220.0 + 0.01,
        "narrow toggle_group exceeded container width: {}",
        root.place.width
    );
    let buttons = keyed(&root, Key::of("buttons")).expect("buttons");
    assert_eq!(buttons.children.len(), 3);
    for (idx, segment) in buttons.children.iter().enumerate() {
        assert!(
            segment.look.clip,
            "toggle segment {idx} must clip content to pill bounds"
        );
        let label = &segment.children[0];
        assert!(
            label.place.x >= -0.01
                && label.place.x + label.place.width <= segment.place.width + 0.01,
            "segment {idx} label {:?} overflowed pill width {}",
            label.place,
            segment.place.width
        );
        let crate::tree::Shown::Label(text) = &label.shown else {
            panic!("expected label child in text toggle");
        };
        let set = text.shown().expect("laid out toggle label");
        assert!(
            set.width <= segment.place.width + 0.01,
            "segment {idx} shaped text width {} overflowed pill width {}",
            set.width,
            segment.place.width
        );
    }
}

#[test]
fn row_menus_expose_accessible_item_names() {
    use meridian_style::{Choices, Style};

    use crate::access::{self, Role};

    let style = Style::new(Choices::default());

    let choice_root = drawn(
        super::super::choice_menu(&["Small".to_owned(), "Large".to_owned()], 1, |i| i)
            .styled_in(&style),
        240.0,
        200.0,
    );
    let choice_tree = access::tree(&choice_root, (Role::Window, ""), None, &[]);
    let choice_names: Vec<Option<&str>> = choice_tree
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == accesskit::Role::MenuItemRadio)
        .map(|(_, node)| node.label())
        .collect();
    assert_eq!(
        choice_names,
        [Some("Small"), Some("Large")],
        "choice_menu items must carry accessible_name"
    );

    let choices = [
        super::super::Choice {
            icon: None,
            name: "Editor".to_owned(),
        },
        super::super::Choice {
            icon: None,
            name: "Viewer".to_owned(),
        },
    ];
    let combo = super::super::search_combo_row("App", &choices, Some(0), "", |_| 0, |i| i + 1);
    let combo_popup = combo.menu.expect("search combo popup").styled_in(&style);
    let combo_root = drawn(combo_popup, 300.0, 240.0);
    let combo_tree = access::tree(&combo_root, (Role::Window, ""), None, &[]);
    let combo_names: Vec<Option<&str>> = combo_tree
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == accesskit::Role::MenuItemRadio)
        .map(|(_, node)| node.label())
        .collect();
    assert_eq!(
        combo_names,
        [Some("Editor"), Some("Viewer")],
        "search_combo_row items must carry accessible_name"
    );
}

#[test]
fn progress_row_and_disabled_expander_expose_accessible_state() {
    use meridian_style::{Choices, Style};

    use crate::access::{self, Role};

    let style = Style::new(Choices::default());

    let progress_view: crate::View<()> =
        super::super::progress_row("Disk", 0.75).warn_at(0.7).into();
    let progress_root = drawn(progress_view.styled_in(&style), 320.0, 80.0);
    let progress_tree = access::tree(&progress_root, (Role::Window, ""), None, &[]);
    let indicators: Vec<_> = progress_tree
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == accesskit::Role::ProgressIndicator)
        .map(|(_, node)| node)
        .collect();
    assert_eq!(
        indicators.len(),
        1,
        "ProgressRow with warn_at must preserve ProgressIndicator role"
    );
    assert_eq!(indicators[0].numeric_value(), Some(75.0));
    assert_eq!(indicators[0].min_numeric_value(), Some(0.0));
    assert_eq!(indicators[0].max_numeric_value(), Some(100.0));

    let disabled_expander: crate::View<i32> =
        super::super::expander_row("Advanced", [super::super::list_row("Inner")])
            .on_expand(false, 0)
            .enable_switch(false, 1)
            .into();
    let disabled_root = drawn(disabled_expander.styled_in(&style), 320.0, 120.0);
    let disabled_tree = access::tree(&disabled_root, (Role::Window, ""), None, &[]);
    assert!(
        disabled_tree
            .nodes
            .iter()
            .all(|(_, node)| node.is_expanded().is_none()
                && !node.supports_action(accesskit::Action::Expand)
                && !node.supports_action(accesskit::Action::Collapse)),
        "controlled ExpanderRow with enable_switch(false) must not expose expanded state"
    );

    let enabled_expander: crate::View<i32> =
        super::super::expander_row("Advanced", [super::super::list_row("Inner")])
            .on_expand(false, 0)
            .enable_switch(true, 1)
            .into();
    let enabled_root = drawn(enabled_expander.styled_in(&style), 320.0, 120.0);
    let enabled_tree = access::tree(&enabled_root, (Role::Window, ""), None, &[]);
    assert!(
        enabled_tree
            .nodes
            .iter()
            .any(|(_, node)| node.is_expanded() == Some(false)),
        "controlled ExpanderRow with enable_switch(true) keeps expanded state"
    );
}
