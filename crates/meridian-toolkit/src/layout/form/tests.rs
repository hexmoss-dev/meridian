use super::CONTROL_WIDTH;
use crate::{
    View, WidgetLayout,
    access::Role,
    controls::slider,
    draw::drawn,
    empty, entry,
    preferences::{section, sections},
    rows::{entry_row, list_row, switch_row},
    tree::{Fitted, Node, Shown},
};

fn rows(node: &Node<()>, left: f32, found: &mut Vec<(f32, f32, f32, f32)>) {
    let left = left + node.place.x;
    if let Shown::Form(Fitted::Row { .. }) = node.shown {
        let control = node.children[1].place;
        found.push((
            left + node.children[0].place.x,
            left + control.x,
            left + control.x + control.width,
            left + node.place.width,
        ));
        return;
    }
    for child in &node.children {
        rows(child, left, found);
    }
}

fn laid(width: f32) -> Vec<(f32, f32, f32, f32)> {
    let page = sections([
        section("Windows").rows([
            switch_row("Snap", true, ()),
            switch_row("Cascade New Windows", false, ()),
        ]),
        section("Overview").rows([switch_row("Hot Corner", true, ())]),
    ]);
    let mut found = Vec::new();
    rows(&drawn(page, width, 900.0), 0.0, &mut found);
    found
}

fn mixed(width: f32) -> Vec<(f32, f32, f32, f32)> {
    let page = sections([section("Account").rows([
        entry_row("Name", entry("")).into(),
        list_row("Speed")
            .in_form()
            .suffix(slider(0.5, |_, _| ()))
            .into(),
        View::from(switch_row("Snap", true, ())),
    ])]);
    let mut found = Vec::new();
    rows(&drawn(page, width, 900.0), 0.0, &mut found);
    found
}

#[test]
fn every_control_stands_at_its_row_s_end_whatever_the_room() {
    for width in [260.0, 700.0] {
        let found = laid(width);
        assert!(found.iter().all(|row| row.2 == row.3), "{found:?}");
        let titles = found[0].0;
        assert!(found.iter().all(|row| row.0 == titles), "{found:?}");
    }
}

#[test]
fn a_field_and_a_slider_line_up_at_their_rows_ends() {
    let found = mixed(700.0);
    let [field, slider, switch] = found[..] else {
        panic!("three rows: {found:?}");
    };
    for control in [field, slider] {
        assert_eq!(control.2, control.3, "at the row's end: {found:?}");
        assert_eq!(control.2 - control.1, CONTROL_WIDTH, "{found:?}");
    }
    assert_eq!(switch.2, switch.3, "{found:?}");
}

#[test]
fn a_slider_with_a_button_before_it_lines_up_with_a_slider_alone() {
    let page = sections([section("Sound").rows([
        list_row("Volume")
            .in_form()
            .suffix(crate::row![
                empty().min_size(34.0, 34.0),
                slider(0.5, |_, _| ()),
            ])
            .into(),
        View::from(list_row("Alerts").in_form().suffix(slider(0.5, |_, _| ()))),
    ])]);
    let root = drawn(page, 700.0, 900.0);
    let mut found = Vec::new();
    sliders(&root, 0.0, &mut found);
    let [with_button, alone] = found[..] else {
        panic!("two sliders: {found:?}");
    };
    assert_eq!(with_button, alone);
    assert_eq!(alone.1 - alone.0, CONTROL_WIDTH, "{found:?}");
}

#[test]
fn entry_rows_with_inline_or_row_suffixes_align_with_plain_entries_and_sliders() {
    let browse = crate::icon_button("folder-open-symbolic", "Browse").flat();
    let delete = crate::icon_button("user-trash-symbolic", "Delete").flat();
    let page = sections([section("Paths").rows([
        entry_row("Name", entry("")).into(),
        entry_row("Folder", entry("")).suffix(browse).into(),
        entry_row("Extra", entry("")).row_suffix(delete).into(),
        View::from(list_row("Scale").in_form().suffix(slider(0.5, |_, _| ()))),
    ])]);
    let mut found = Vec::new();
    rows(&drawn(page, 700.0, 900.0), 0.0, &mut found);
    let [plain, inline, trailing, slider_row] = found[..] else {
        panic!("four rows: {found:?}");
    };
    for row in [plain, inline, trailing, slider_row] {
        assert_eq!(row.1, plain.1, "left edge aligned: {found:?}");
        assert_eq!(row.2, plain.2, "right edge aligned: {found:?}");
        assert_eq!(
            row.2 - row.1,
            CONTROL_WIDTH,
            "exact control width: {found:?}"
        );
    }
}

fn sliders(node: &Node<()>, left: f32, found: &mut Vec<(f32, f32)>) {
    let left = left + node.place.x;
    if node
        .handlers
        .get()
        .and_then(|h| h.access.as_deref())
        .and_then(|access| access.role)
        == Some(Role::Slider)
    {
        found.push((left, left + node.place.width));
        return;
    }
    for child in &node.children {
        sliders(child, left, found);
    }
}

#[test]
fn in_less_room_fields_and_sliders_go_under_their_titles() {
    let found = mixed(300.0);
    let [field, slider, switch] = found[..] else {
        panic!("three rows: {found:?}");
    };
    for control in [field, slider] {
        assert_eq!(control.1, control.0, "under its title: {found:?}");
        assert_eq!(control.2, control.3, "across the row: {found:?}");
    }
    assert_eq!(switch.2, switch.3, "the switch at its row's end: {found:?}");
    assert!(switch.1 > switch.0, "beside its title: {found:?}");
}

#[test]
fn a_wide_page_keeps_its_column_in_the_middle_its_headings_over_their_groups() {
    let narrow = laid(700.0);
    let wide = laid(1400.0);
    for (narrow, wide) in narrow.iter().zip(&wide) {
        assert_eq!(wide.0 - narrow.0, 350.0, "{narrow:?} {wide:?}");
        assert_eq!(wide.2 - narrow.2, 350.0, "{narrow:?} {wide:?}");
    }
}

#[test]
fn wide_non_expanding_suffix_stacks_in_form_at_narrow_width() {
    use crate::rows::{Toggle, toggle_group};

    let make = || {
        sections([
            section("Theme").rows([list_row("Appearance").in_form().suffix(toggle_group(
                [
                    Toggle::text("System", ()),
                    Toggle::text("Light", ()),
                    Toggle::text("Dark", ()),
                ],
                Some(0),
            ))]),
        ])
    };

    let mut wide = Vec::new();
    rows(&drawn(make(), 700.0, 400.0), 0.0, &mut wide);
    let [wide_row] = wide[..] else {
        panic!("one row: {wide:?}");
    };
    assert!(
        wide_row.1 > wide_row.0,
        "at 700 px toggle_group stays trailing beside title: {wide_row:?}"
    );

    let mut narrow = Vec::new();
    rows(&drawn(make(), 360.0, 400.0), 0.0, &mut narrow);
    let [narrow_row] = narrow[..] else {
        panic!("one row: {narrow:?}");
    };
    assert_eq!(
        narrow_row.1, narrow_row.0,
        "at 360 px wide toggle_group must stack under title: {narrow_row:?}"
    );
    assert!(
        narrow_row.2 <= narrow_row.3 + 0.5,
        "stacked toggle_group must fit within row width: {narrow_row:?}"
    );
}

#[test]
fn multi_word_title_with_subtitle_and_toggle_group_stacks_at_narrow_width() {
    let make = || {
        sections([section("Form Controls").rows([
            list_row("Playback Quality")
                .subtitle("Select preferred video streaming bitrate")
                .in_form()
                .suffix(empty().min_size(205.0, 32.0)),
            list_row("DPI")
                .in_form()
                .suffix(empty().min_size(205.0, 32.0)),
        ])])
    };

    let mut wide = Vec::new();
    rows(&drawn(make(), 700.0, 400.0), 0.0, &mut wide);
    let [wide_long, wide_short] = wide[..] else {
        panic!("two rows: {wide:?}");
    };
    assert!(
        wide_long.1 > wide_long.0 && wide_short.1 > wide_short.0,
        "at 700 px both controls stay trailing beside their titles: {wide:?}"
    );

    for width in [360.0, 380.0] {
        let mut narrow = Vec::new();
        rows(&drawn(make(), width, 400.0), 0.0, &mut narrow);
        let [narrow_long, narrow_short] = narrow[..] else {
            panic!("two rows at {width}: {narrow:?}");
        };
        assert_eq!(
            narrow_long.1, narrow_long.0,
            "at {width} px wide suffix must stack instead of crushing title/subtitle: {narrow_long:?}"
        );
        assert!(
            narrow_short.1 > narrow_short.0,
            "at {width} px short single-line title keeps suffix trailing: {narrow_short:?}"
        );
    }
}

#[test]
fn slider_row_with_title_and_subtitle_stacks_at_medium_pane_widths_and_trails_when_wide() {
    let make = || {
        sections([section("Glass").rows([list_row("App Glass Clarity")
            .subtitle("Controls how frosted floating app surfaces appear over content")
            .in_form()
            .suffix(slider(0.25, |_, _| ()))])])
    };

    for medium in [460.0, 500.0] {
        let mut found = Vec::new();
        rows(&drawn(make(), medium, 400.0), 0.0, &mut found);
        let [row] = found[..] else {
            panic!("one row at {medium}: {found:?}");
        };
        assert_eq!(
            row.1, row.0,
            "at {medium} px slider row with subtitle must stack under full-width labels: {row:?}"
        );
        assert_eq!(row.2, row.3, "stacked slider spans full row width: {row:?}");
    }

    for wide in [650.0, 700.0] {
        let mut found = Vec::new();
        rows(&drawn(make(), wide, 400.0), 0.0, &mut found);
        let [row] = found[..] else {
            panic!("one row at {wide}: {found:?}");
        };
        assert!(
            row.1 > row.0,
            "at {wide} px slider row with subtitle stays trailing: {row:?}"
        );
        assert_eq!(row.2 - row.1, CONTROL_WIDTH, "{row:?}");
    }
}

#[test]
fn short_title_slider_and_switch_stay_trailing_at_compact_widths() {
    let short_slider = || {
        sections([
            section("Motion").rows([list_row("Speed").in_form().suffix(slider(0.5, |_, _| ()))])
        ])
    };
    let mut slider_rows = Vec::new();
    rows(&drawn(short_slider(), 460.0, 400.0), 0.0, &mut slider_rows);
    let [slider_row] = slider_rows[..] else {
        panic!("one slider row: {slider_rows:?}");
    };
    assert!(
        slider_row.1 > slider_row.0,
        "short title without subtitle keeps slider trailing at 460 px: {slider_row:?}"
    );

    let switch_page = || {
        sections([section("Glass").rows([switch_row("App Glass", true, ())
            .subtitle("Apply frosted glass to floating app toolbars and controls")])])
    };
    for width in [340.0, 360.0] {
        let mut switch_rows = Vec::new();
        rows(&drawn(switch_page(), width, 400.0), 0.0, &mut switch_rows);
        let [switch_row] = switch_rows[..] else {
            panic!("one switch row at {width}: {switch_rows:?}");
        };
        assert!(
            switch_row.1 > switch_row.0,
            "switch row with subtitle stays trailing at {width} px: {switch_row:?}"
        );
    }
}

#[test]
fn non_expanding_wide_suffix_and_combo_row_with_subtitle_stack_below_subtitle_min() {
    use crate::rows::combo_row;

    let make = || {
        sections([section("Appearance").rows([
            list_row("Theme")
                .subtitle(
                    "Choose whether windows follow light mode, dark mode, or the system schedule",
                )
                .in_form()
                .suffix(empty().min_size(220.0, 32.0))
                .into(),
            View::from(
                combo_row("Schedule", ["Follow System Schedule", "Custom"], 0, |_| ()).subtitle(
                    "Switch automatically between light and dark styles throughout the day",
                ),
            ),
        ])])
    };

    // At 460 px (inner room ~384 px), both rows need 220 + 12 + control > 384 -> stacked.
    let mut medium = Vec::new();
    rows(&drawn(make(), 460.0, 400.0), 0.0, &mut medium);
    let [suffix_medium, combo_medium] = medium[..] else {
        panic!("two rows at 460: {medium:?}");
    };
    assert_eq!(
        suffix_medium.1, suffix_medium.0,
        "at 460 px wide suffix with long subtitle must stack: {suffix_medium:?}"
    );
    assert_eq!(
        combo_medium.1, combo_medium.0,
        "at 460 px wide combo_row with long subtitle must stack: {combo_medium:?}"
    );

    // At 650 px (inner room ~574 px), both rows fit side-by-side -> trailing.
    let mut wide = Vec::new();
    rows(&drawn(make(), 650.0, 400.0), 0.0, &mut wide);
    let [suffix_wide, combo_wide] = wide[..] else {
        panic!("two rows at 650: {wide:?}");
    };
    assert!(
        suffix_wide.1 > suffix_wide.0,
        "at 650 px wide suffix with long subtitle stays trailing: {suffix_wide:?}"
    );
    assert!(
        combo_wide.1 > combo_wide.0,
        "at 650 px wide combo_row with long subtitle stays trailing: {combo_wide:?}"
    );
}
