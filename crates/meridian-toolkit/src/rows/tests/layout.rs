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

struct FormRowGeometry {
    how: crate::tree::How,
    title_x: f32,
    title_y: f32,
    control_x: f32,
    control_y: f32,
    control_right: f32,
    row_right: f32,
    icon_x: Option<f32>,
    label_x: Option<f32>,
    label_width: Option<f32>,
    label_shaped_width: Option<f32>,
    trailing_x: Option<f32>,
    trailing_width: Option<f32>,
    trailing_is_popover: bool,
}

fn find_icon_and_label<M>(
    node: &crate::tree::Node<M>,
    left: f32,
    icon_x: &mut Option<f32>,
    label_info: &mut Option<(f32, f32, f32)>,
) {
    let x = left + node.place.x;
    match &node.shown {
        crate::tree::Shown::Icon(icon)
            if (icon.size - super::super::combo::CHOICE_ICON).abs() < 0.5 =>
        {
            icon_x.get_or_insert(x);
        }
        crate::tree::Shown::Label(text) => {
            let shaped = text.shown().map_or(0.0, |set| set.width);
            label_info.get_or_insert((x, node.place.width, shaped));
        }
        _ => {}
    }
    for child in &node.children {
        find_icon_and_label(child, x, icon_x, label_info);
    }
}

fn collect_form_rows<M>(node: &crate::tree::Node<M>, left: f32, found: &mut Vec<FormRowGeometry>) {
    let left = left + node.place.x;
    if let crate::tree::Shown::Form(crate::tree::Fitted::Row { how }) = node.shown {
        let title = &node.children[0];
        let control = &node.children[1];
        let mut icon_x = None;
        let mut label_info = None;
        find_icon_and_label(control, left, &mut icon_x, &mut label_info);
        let control_left = left + control.place.x;
        let trailing = control.children.last();
        let (trailing_x, trailing_width, trailing_is_popover) =
            trailing.map_or((None, None, false), |slot| {
                (
                    Some(control_left + slot.place.x),
                    Some(slot.place.width),
                    slot.closed_popover.is_some() || slot.popover.is_some(),
                )
            });
        found.push(FormRowGeometry {
            how,
            title_x: left + title.place.x,
            title_y: title.place.y,
            control_x: control_left,
            control_y: control.place.y,
            control_right: control_left + control.place.width,
            row_right: left + node.place.width,
            icon_x,
            label_x: label_info.map(|info| info.0),
            label_width: label_info.map(|info| info.1),
            label_shaped_width: label_info.map(|info| info.2),
            trailing_x,
            trailing_width,
            trailing_is_popover,
        });
        return;
    }
    for child in &node.children {
        collect_form_rows(child, left, found);
    }
}

fn app_choice(name: &str) -> super::super::Choice {
    super::super::Choice::new(name).icon(meridian_desktop::Icon::Named(
        "application-x-executable".to_owned(),
    ))
}

#[test]
fn search_combo_row_single_choice_reserves_chevron_slot() {
    let multi = [app_choice("Reel"), app_choice("Player")];
    let single = [app_choice("Reel")];
    let page = crate::preferences::sections([crate::preferences::section("Apps").rows([
        super::super::search_combo_row("Video", &multi, Some(0), "", |_| (), |_| ()),
        super::super::search_combo_row("Music", &single, Some(0), "", |_| (), |_| ()),
    ])]);

    let root = drawn(page, 500.0, 300.0);
    let mut found = Vec::new();
    collect_form_rows(&root, 0.0, &mut found);
    let [multi_row, single_row] = &found[..] else {
        panic!("two rows: {}", found.len());
    };
    assert!(multi_row.trailing_is_popover);
    assert!(!single_row.trailing_is_popover);
    assert!(
        (multi_row.trailing_width.expect("multi chevron") - 16.0).abs() < 0.01
            && (single_row.trailing_width.expect("single spacer") - 16.0).abs() < 0.01,
        "both rows must reserve a 16 px trailing chevron slot"
    );
    assert!(
        (multi_row.trailing_x.expect("multi chevron x")
            - single_row.trailing_x.expect("single spacer x"))
        .abs()
            < 0.01
    );
    assert!(
        (multi_row.icon_x.expect("multi icon x") - single_row.icon_x.expect("single icon x")).abs()
            < 0.01,
        "single-choice icon must align with multi-choice icon"
    );
    assert!(
        (multi_row.label_x.expect("multi label x") - single_row.label_x.expect("single label x"))
            .abs()
            < 0.01,
        "single-choice label must align with multi-choice label"
    );
    let single_label_right =
        single_row.label_x.expect("label x") + single_row.label_width.expect("label w");
    assert!(
        ((single_row.row_right - single_label_right) - 24.0).abs() < 0.01,
        "single-choice label must keep 24 px right clearance (8 px gap + 16 px chevron slot)"
    );
}

#[test]
fn search_combo_row_value_width_aligns_icons_names_and_chevrons() {
    let column_width = 180.0;
    let web = [app_choice("Firefox"), app_choice("Chromium")];
    let video = [app_choice("Reel")];
    let editor = [app_choice(
        "Extremely Long Application Name That Needs Ellipsis",
    )];
    let files = [app_choice("Locus"), app_choice("Files")];
    let make = || {
        crate::preferences::sections([crate::preferences::section("Default Apps").rows([
            super::super::search_combo_row("Web", &web, Some(0), "", |_| (), |_| ())
                .value_width(column_width),
            super::super::search_combo_row("Video", &video, Some(0), "", |_| (), |_| ())
                .value_width(column_width),
            super::super::search_combo_row("Text Editor", &editor, Some(0), "", |_| (), |_| ())
                .value_width(column_width),
            super::super::search_combo_row("Files", &files, Some(0), "", |_| (), |_| ())
                .value_width(column_width),
        ])])
    };

    let root = drawn(make(), 640.0, 400.0);
    let mut found = Vec::new();
    collect_form_rows(&root, 0.0, &mut found);
    assert_eq!(found.len(), 4);

    let expected_icon_x = found[0].row_right - (column_width + 24.0);
    let expected_label_x = expected_icon_x + super::super::combo::CHOICE_ICON + 8.0;
    for (idx, row) in found.iter().enumerate() {
        assert_eq!(row.how, crate::tree::How::Trailing);
        let icon_x = row.icon_x.expect("row icon x");
        let label_x = row.label_x.expect("row label x");
        let trailing_x = row.trailing_x.expect("row chevron x");
        let trailing_w = row.trailing_width.expect("row chevron w");
        assert!(
            (icon_x - expected_icon_x).abs() < 0.01,
            "row {idx} icon x={icon_x} expected {expected_icon_x}"
        );
        assert!(
            (label_x - expected_label_x).abs() < 0.01,
            "row {idx} label x={label_x} expected {expected_label_x}"
        );
        assert!(
            (trailing_w - 16.0).abs() < 0.01
                && (trailing_x + trailing_w - row.row_right).abs() < 0.01,
            "row {idx} trailing slot must be 16 px flush right"
        );
    }
    let long_label_w = found[2].label_width.expect("long label w");
    let long_shaped_w = found[2].label_shaped_width.expect("long shaped w");
    assert!(
        long_label_w <= column_width - super::super::combo::CHOICE_ICON - 8.0 + 0.01,
        "long label must fit inside shared column width, got {long_label_w}"
    );
    assert!(
        long_shaped_w <= long_label_w + 0.01,
        "long label must ellipsize within {long_label_w}, shaped {long_shaped_w}"
    );

    // At 220 px (inner row width 144 px < 204 px), rows shrink without overflow.
    let narrow_root = drawn(make(), 220.0, 500.0);
    let mut narrow = Vec::new();
    collect_form_rows(&narrow_root, 0.0, &mut narrow);
    assert_eq!(narrow.len(), 4);
    for (idx, row) in narrow.iter().enumerate() {
        assert_eq!(row.how, crate::tree::How::Stacked);
        assert!(
            row.control_right <= row.row_right + 0.01,
            "narrow row {idx} control overflowed row edge"
        );
        let trailing_x = row.trailing_x.expect("narrow chevron x");
        let trailing_w = row.trailing_width.expect("narrow chevron w");
        assert!(
            (trailing_x + trailing_w - row.row_right).abs() < 0.01,
            "narrow row {idx} chevron must stay flush right"
        );
    }
}

#[test]
fn stacked_combo_row_and_search_combo_row_align_right() {
    let browsers = [app_choice("Firefox"), app_choice("Chromium")];
    let players = [app_choice("Reel"), app_choice("Player")];
    let page = crate::preferences::sections([crate::preferences::section("Display").rows([
        crate::View::from(
            super::super::combo_row("Blank", ["5 minutes", "Never"], 0, |_| ())
                .subtitle("Turn off the display automatically after inactivity"),
        ),
        super::super::search_combo_row("Browser", &browsers, Some(0), "", |_| (), |_| ())
            .subtitle("Choose the default application for web links")
            .into(),
        super::super::search_combo_row("Video", &players, Some(0), "", |_| (), |_| ())
            .subtitle("Choose the default application for video files")
            .value_width(140.0)
            .into(),
        super::super::switch_row("Night Light", true, ()).into(),
    ])]);

    let root = drawn(page, 280.0, 600.0);
    let mut found = Vec::new();
    collect_form_rows(&root, 0.0, &mut found);
    let [combo, search, aligned_search, switch] = &found[..] else {
        panic!("four rows: {}", found.len());
    };
    assert_eq!(switch.how, crate::tree::How::Trailing);
    for (label, row) in [
        ("combo_row", combo),
        ("search_combo_row", search),
        ("aligned search_combo_row", aligned_search),
    ] {
        assert_eq!(row.how, crate::tree::How::Stacked, "{label} must stack");
        assert!(
            row.control_y > row.title_y,
            "{label} control must sit below its title"
        );
        assert!(
            row.control_x > row.title_x,
            "{label} stacked control must not hang on the left edge"
        );
        assert!(
            (row.control_right - switch.control_right).abs() < 0.01
                && (row.control_right - row.row_right).abs() < 0.01,
            "{label} stacked control right edge {} must match row edge {}",
            row.control_right,
            row.row_right
        );
    }
}

#[test]
fn combo_and_search_combo_menus_use_glass_item_controls_and_dropdown_hover_brightens() {
    use meridian_style::{Choices, Scheme, Style};

    use crate::view::{Fill, Paint, View};

    let app_glass = Style::new(Choices {
        scheme: Scheme::Dark,
        app: true,
        glass: true,
        glass_apps: true,
        ..Choices::default()
    });
    let shades = app_glass.controls(true);

    let choice_root = drawn(
        super::super::choice_menu(&["Small".to_owned(), "Large".to_owned()], 0, |i| i)
            .styled_in(&app_glass),
        240.0,
        200.0,
    );
    let choice_item = &choice_root.children[0].children[0];
    assert_eq!(
        choice_item.look.hovered,
        Some(Paint::Foreground(shades.hover).into())
    );
    assert_eq!(
        choice_item.look.focused,
        Some(Paint::Foreground(shades.hover).into())
    );
    assert_eq!(
        choice_item.look.pressed,
        Some(Paint::Foreground(shades.pressed).into())
    );
    assert!(choice_item.look.touched_only);
    assert_eq!(
        choice_item.look.border,
        Some((1.0, app_glass.inset().rim.into()))
    );

    let choices = [app_choice("Editor"), app_choice("Viewer")];
    let combo = super::super::search_combo_row("App", &choices, Some(0), "", |_| 0, |i| i + 1);
    let search_root = drawn(
        combo
            .menu
            .expect("search combo popup")
            .styled_in(&app_glass),
        300.0,
        240.0,
    );
    let search_item = keyed(&search_root, Key::of(("choice", 0usize))).expect("search item");
    assert_eq!(
        search_item.look.hovered,
        Some(Paint::Foreground(shades.hover).into())
    );
    assert_eq!(
        search_item.look.focused,
        Some(Paint::Foreground(shades.hover).into())
    );
    assert_eq!(
        search_item.look.pressed,
        Some(Paint::Foreground(shades.pressed).into())
    );
    assert!(search_item.look.touched_only);
    assert_eq!(
        search_item.look.border,
        Some((1.0, app_glass.inset().rim.into()))
    );

    for scheme in [Scheme::Light, Scheme::Dark] {
        let opaque = Style::new(Choices {
            scheme,
            app: true,
            glass: false,
            glass_apps: false,
            ..Choices::default()
        });
        let view =
            View::from(super::super::dropdown(["Name", "Date"], 0, |i| i)).styled_in(&opaque);
        let alpha = |fill: Option<Fill>| match fill {
            Some(Fill::Paint(Paint::Foreground(a))) => a,
            other => panic!("{scheme:?}: expected Foreground fill, got {other:?}"),
        };
        let rest = alpha(view.look.fill);
        let hovered = alpha(view.look.hovered);
        let pressed = alpha(view.look.pressed);
        assert!(
            hovered > rest && pressed > hovered,
            "{scheme:?}: opaque Dropdown must brighten rest ({rest}) < hover ({hovered}) < pressed ({pressed})"
        );
    }
}

#[test]
fn opaque_page_toggle_group_thumb_ignores_surface_glass_dark_ink() {
    use meridian_style::{Choices, Scheme, Style};

    use crate::view::{Fill, Paint};

    let light_app_flipped = Style::new(Choices {
        scheme: Scheme::Light,
        app: true,
        glass: true,
        glass_apps: true,
        ..Choices::default()
    })
    .for_glass_polarity(false);
    let dark_app_flipped = Style::new(Choices {
        scheme: Scheme::Dark,
        app: true,
        glass: true,
        glass_apps: true,
        ..Choices::default()
    })
    .for_glass_polarity(true);
    let shell_light_flipped = Style::new(Choices {
        scheme: Scheme::Light,
        app: false,
        glass: true,
        ..Choices::default()
    })
    .for_glass_polarity(false);

    let thumb_fill = |style: &Style| {
        let group = super::super::toggle_group(
            [
                super::super::Toggle::text("Day", 0),
                super::super::Toggle::text("Week", 1),
            ],
            Some(0),
        )
        .styled_in(style);
        let root = drawn(group, 240.0, 60.0);
        let thumb = keyed(&root, Key::of("thumb")).expect("thumb");
        match thumb.look.fill {
            Some(Fill::Paint(Paint::Color(color))) => color,
            other => panic!("expected Color thumb fill, got {other:?}"),
        }
    };

    assert_eq!(
        thumb_fill(&light_app_flipped),
        [1.0, 1.0, 1.0, 1.0],
        "Light app page toggle_group must keep solid white thumb when toolbar polarity flips dark"
    );
    assert_eq!(
        thumb_fill(&dark_app_flipped),
        [1.0, 1.0, 1.0, 0.2],
        "Dark app page toggle_group must keep dark-scheme thumb when toolbar polarity flips light"
    );
    assert_eq!(
        thumb_fill(&shell_light_flipped),
        [1.0, 1.0, 1.0, 0.2],
        "shell glass toggle_group still follows glass_dark_ink()"
    );
}

#[test]
fn choice_menu_caps_long_choice_at_menu_max_width_with_ellipsis() {
    use crate::tree::{Node, Shown};

    fn first_label<M>(node: &Node<M>) -> Option<&crate::tree::Text> {
        if let Shown::Label(text) = &node.shown {
            return Some(text);
        }
        node.children.iter().find_map(first_label)
    }

    let long = "Very long combo row choice entry label ".repeat(6);
    let node = drawn(
        super::super::choice_menu(&[long], 0, |at| at)
            .align(crate::view::Align::Start, crate::view::Align::Start),
        1200.0,
        240.0,
    );
    assert!(
        node.place.width <= crate::MENU_MAX_WIDTH,
        "choice_menu must cap at MENU_MAX_WIDTH ({}), got {}",
        crate::MENU_MAX_WIDTH,
        node.place.width
    );
    let text = first_label(&node).expect("choice label");
    assert!(text.label.ellipsize && text.fitted.is_some());
}
