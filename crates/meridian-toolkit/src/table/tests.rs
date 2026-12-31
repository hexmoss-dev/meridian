use std::time::Instant;

use super::{ColumnResize, Sorted, TableColumn, TreeRow, table};
use crate::{
    Selection, WidgetLook,
    draw::drawn,
    focus::Focus,
    input::Fingers,
    seat::Input,
    tree::Node,
    view::{Align, Finger, Keystroke, Keysym, Modifiers, empty, label},
};
use meridian_text::Typesetter;

fn shown(node: &Node<()>) -> (Vec<bool>, Vec<bool>) {
    let showing = |row: &Node<()>| row.children.iter().map(|cell| !cell.left_out).collect();
    let body = &node.children[0];
    let header = &body.children[0];
    let first_row = &body.children[1].children[0].children[0].children[0];
    (showing(header), showing(first_row))
}

#[test]
fn an_edge_of_a_column_s_title_is_dragged_to_resize_it() {
    let columns = [
        TableColumn::new("Name"),
        TableColumn::new("Size")
            .width(80.0)
            .align(Align::End)
            .resizable(),
    ];
    let view = table(columns, 3, |_, _| empty()).on_resize(Some);
    let mut root = drawn(view, 300.0, 200.0);
    let mut fingers = Fingers::default();
    let now = Instant::now();
    let mut drag = |from: f32, to: f32| {
        let mut told = Vec::new();
        let by = Finger::Pointer;
        let (x, y) = (from, 18.0);
        let keys = Modifiers::default();
        for input in [
            Input::Down { by, x, y, keys },
            Input::Moved { by, x: to, y },
            Input::Up { by },
        ] {
            fingers.take(&mut root, &input, now, now, &mut told, &mut Vec::new());
        }
        told.into_iter().flatten().collect::<Vec<_>>()
    };
    let resize = |wider, ended| ColumnResize {
        column: 1,
        wider,
        ended,
    };
    assert_eq!(
        drag(218.0, 188.0),
        [resize(30.0, false), resize(30.0, true)],
        "by its start, after the column taking what is left"
    );
    assert_eq!(drag(250.0, 220.0), [], "only by the edge");
    assert_eq!(drag(210.0, 180.0), [], "only of a resizable column");
}

#[test]
fn columns_leave_from_the_end_while_the_one_taking_what_is_left_is_short() {
    let laid = |width| {
        let columns = [
            TableColumn::new("Name"),
            TableColumn::new("Size").width(80.0),
            TableColumn::new("Type").width(100.0),
        ];
        let view = table(columns, 3, |_, _| empty()).fill_min_width(220.0);
        shown(&drawn(view, width, 300.0))
    };
    let all = vec![true, true, true];
    assert_eq!(laid(412.0), (all.clone(), all));
    let two = vec![true, true, false];
    assert_eq!(laid(411.0), (two.clone(), two), "the last first");
    let one = vec![true, false, false];
    assert_eq!(laid(311.0), (one.clone(), one));
}

#[test]
fn sort_desc_first_end_header_and_full_bleed_cells() {
    let columns = [
        TableColumn::new("Name"),
        TableColumn::new("CPU")
            .width(100.0)
            .align(Align::End)
            .sort_desc_first()
            .full_bleed(),
    ];
    let mut selection = Selection::default();
    selection.press(1, Modifiers::default());
    let view = table(columns, 2, |row, col| {
        if col == 1 {
            empty().background([1.0, 0.0, 0.0, 0.2])
        } else {
            label(format!("proc-{row}")).into()
        }
    })
    .sorted(None, Some)
    .selection(&selection);
    let mut root = drawn(view, 300.0, 200.0);

    // Full-bleed cell fills the entire 100x36 cell with zero horizontal margin.
    let first_row = &root.children[0].children[1].children[0].children[0].children[0];
    let cpu_cell = &first_row.children[1];
    let heat = &cpu_cell.children[0];
    assert!(heat.place.x.abs() < 0.01);
    assert!(heat.place.y.abs() < 0.01);
    assert!((heat.place.width - 100.0).abs() < 0.01);
    assert!((heat.place.height - 36.0).abs() < 0.01);

    // Clicking CPU header first sorts descending.
    let mut fingers = Fingers::default();
    let now = Instant::now();
    let mut told = Vec::new();
    for input in [
        Input::Down {
            by: Finger::Pointer,
            x: 250.0,
            y: 18.0,
            keys: Modifiers::default(),
        },
        Input::Up {
            by: Finger::Pointer,
        },
    ] {
        fingers.take(&mut root, &input, now, now, &mut told, &mut Vec::new());
    }
    assert_eq!(
        told.into_iter().flatten().collect::<Vec<_>>(),
        [Sorted {
            column: 1,
            ascending: false,
        }]
    );
}

#[test]
fn tree_rows_indent_toggle_via_chevron_and_arrow_keys() {
    #[derive(Debug, Clone, PartialEq, Eq)]
    enum Msg {
        Step(usize),
        Press(usize),
        Toggle(usize),
    }
    let make = |expanded: bool| {
        table([TableColumn::new("Process")], 2, |row, _| {
            label(if row == 0 { "systemd" } else { "child" })
        })
        .on_press(|row, _| Msg::Press(row))
        .on_step(Some(0), |row, _| Msg::Step(row))
        .tree(move |row| {
            if row == 0 {
                TreeRow::branch(0, expanded, Msg::Toggle(0))
            } else {
                TreeRow::leaf(1)
            }
        })
        .autofocus()
    };

    // Clicking the chevron toggles the branch without firing row Press.
    let mut root = drawn(make(false), 300.0, 200.0);
    let mut fingers = Fingers::default();
    let now = Instant::now();
    let mut told = Vec::new();
    for input in [
        Input::Down {
            by: Finger::Pointer,
            x: 16.0,
            y: 56.0,
            keys: Modifiers::default(),
        },
        Input::Up {
            by: Finger::Pointer,
        },
    ] {
        fingers.take(&mut root, &input, now, now, &mut told, &mut Vec::new());
    }
    assert_eq!(told, [Msg::Toggle(0)]);

    // Right expands a collapsed focused row; Left does nothing while collapsed.
    let mut typesetter = Typesetter::default();
    let mut focus = Focus::default();
    root.arrived();
    let mut press_key = |focus: &mut Focus, root: &mut Node<Msg>, keysym| {
        let mut out = Vec::new();
        focus.key(
            root,
            &Keystroke {
                keysym,
                plain: keysym,
                text: String::new(),
                modifiers: Modifiers::default(),
                pressed: true,
                repeat: false,
                keycode: 0,
                latin_keysym: None,
            },
            &mut typesetter,
            &mut out,
        );
        out
    };
    assert_eq!(press_key(&mut focus, &mut root, Keysym::Left), []);
    assert_eq!(
        press_key(&mut focus, &mut root, Keysym::Right),
        [Msg::Toggle(0)]
    );
    assert_eq!(
        press_key(&mut focus, &mut root, Keysym::Down),
        [Msg::Step(1)]
    );

    // When expanded, Left collapses and Right does nothing.
    let mut open_root = drawn(make(true), 300.0, 200.0);
    let mut open_focus = Focus::default();
    open_root.arrived();
    assert_eq!(
        press_key(&mut open_focus, &mut open_root, Keysym::Right),
        []
    );
    assert_eq!(
        press_key(&mut open_focus, &mut open_root, Keysym::Left),
        [Msg::Toggle(0)]
    );
}

fn send_key<M: Clone>(focus: &mut Focus, root: &mut Node<M>, keysym: Keysym) -> Vec<M> {
    let mut typesetter = Typesetter::default();
    let mut out = Vec::new();
    focus.key(
        root,
        &Keystroke {
            keysym,
            plain: keysym,
            text: String::new(),
            modifiers: Modifiers::default(),
            pressed: true,
            repeat: false,
            keycode: 0,
            latin_keysym: None,
        },
        &mut typesetter,
        &mut out,
    );
    out
}

#[test]
fn stale_step_index_does_not_call_tree_callback_on_arrow_keys() {
    #[derive(Debug, Clone, PartialEq, Eq)]
    enum Msg {
        Step(usize),
        Toggle(usize),
    }
    let check = |count: usize, step_at: usize| {
        let items: Vec<&str> = vec!["row"; count];
        let items_for_tree = items.clone();
        let view = table([TableColumn::new("Process")], count, move |row, _| {
            label(items[row])
        })
        .on_step(Some(step_at), |row, _| Msg::Step(row))
        .tree(move |row| {
            let len = items_for_tree[row].len();
            TreeRow::branch(0, false, Msg::Toggle(len))
        })
        .autofocus();
        let mut root = drawn(view, 300.0, 200.0);
        let mut focus = Focus::default();
        root.arrived();
        for keysym in [
            Keysym::Right,
            Keysym::Left,
            Keysym::KP_Right,
            Keysym::KP_Left,
        ] {
            assert_eq!(send_key(&mut focus, &mut root, keysym), []);
        }
    };

    check(1, 3);
    check(0, 0);
}

fn run_finger_inputs<M: Clone + 'static>(
    fingers: &mut Fingers,
    root: &mut crate::tree::Node<M>,
    now: Instant,
    inputs: &[Input],
) -> Vec<M> {
    let mut told = Vec::new();
    for input in inputs {
        fingers.take(root, input, now, now, &mut told, &mut Vec::new());
    }
    told
}

#[test]
fn table_rows_scale_by_density_while_touch_hit_slop_keeps_visual_geometry_fixed() {
    for tier in meridian_style::Density::ALL {
        let expected = tier.metrics();
        crate::density::with_density(tier, || {
            let view = table([TableColumn::<()>::new("Name")], 1, |_, _| empty());
            let root = drawn(view, 320.0, 200.0);
            let row = &root.children[0].children[1].children[0].children[0].children[0];
            assert!((row.place.height - expected.table_row).abs() < 0.01);
        });
    }

    let columns = [
        TableColumn::new("Name"),
        TableColumn::new("Size").width(100.0).resizable(),
    ];
    let view = table(columns, 1, |_, _| empty().background([1.0, 0.0, 0.0, 1.0]))
        .tree(|_| TreeRow::branch(0, false, Some(99)))
        .on_resize(|r| Some(r.column));
    let mut root = drawn(view, 320.0, 200.0);

    let row_y = {
        let first_row = &root.children[0].children[1].children[0].children[0].children[0];
        let chevron = &first_row.children[0].children[0].children[0];
        assert!((chevron.layout.least[0] - super::TREE_CHEVRON).abs() < 0.01);
        assert!((chevron.layout.least[1] - super::TREE_CHEVRON).abs() < 0.01);
        first_row.place.y + root.children[0].children[1].place.y + first_row.place.height / 2.0
    };

    // Column 1 resize edge is visually 8 px from x = 214.0, with touch slop expanding to 16 px.
    let mut fingers = Fingers::default();
    let now = Instant::now();
    let keys = Modifiers::default();

    // Pointer drag at x = 226.0 (12 px in, outside visual 8 px edge) does not resize column 1.
    let pointer_told = run_finger_inputs(
        &mut fingers,
        &mut root,
        now,
        &[
            Input::Down {
                by: Finger::Pointer,
                x: 226.0,
                y: 20.0,
                keys,
            },
            Input::Moved {
                by: Finger::Pointer,
                x: 200.0,
                y: 20.0,
            },
            Input::Up {
                by: Finger::Pointer,
            },
        ],
    );
    assert!(
        !pointer_told.into_iter().flatten().any(|col| col == 1),
        "pointer drag outside visual 8 px edge must not hit touch-only slop"
    );

    // Touch drag at the same x = 226.0 hits the invisible 16 px touch slop.
    let by = Finger::Touch(0);
    let touch_told = run_finger_inputs(
        &mut fingers,
        &mut root,
        now,
        &[
            Input::Down {
                by,
                x: 226.0,
                y: 20.0,
                keys,
            },
            Input::Moved {
                by,
                x: 200.0,
                y: 20.0,
            },
            Input::Up { by },
        ],
    );
    assert!(
        touch_told.into_iter().flatten().any(|col| col == 1),
        "touch drag inside the 16 px touch slop should resize column 1"
    );

    // Tree chevron visually spans x = [14, 34] (row inset 6 + cell padding 8);
    // touch tap at x = 9 (5 px left of visual chevron, inside 8 px touch slop) activates toggle.
    let chevron_told = run_finger_inputs(
        &mut fingers,
        &mut root,
        now,
        &[
            Input::Down {
                by,
                x: 9.0,
                y: row_y,
                keys,
            },
            Input::Up { by },
        ],
    );
    assert!(
        chevron_told.into_iter().flatten().any(|msg| msg == 99),
        "touch tap inside chevron touch slop should toggle tree branch"
    );
}

#[test]
fn table_rows_and_header_keep_horizontal_clearance_and_stay_aligned() {
    let columns = [
        TableColumn::new("Name"),
        TableColumn::new("Size").width(80.0).align(Align::End),
        TableColumn::new("Kind").width(100.0),
    ];
    let view = table(columns, 2, |_, _| empty::<()>());
    let width = 360.0;
    let root = drawn(view, width, 200.0);
    let inset = crate::preferences::SIDEBAR_SIDES;

    let body = &root.children[0];
    let header = &body.children[0];
    let scroller = &body.children[1];
    let rows = &scroller.children[0];
    let first_row = &rows.children[0];
    let row_cells = &first_row.children[0];

    assert!((scroller.place.x).abs() < 0.01);
    assert!((scroller.place.width - width).abs() < 0.01);

    let row_x = scroller.place.x + rows.place.x + first_row.place.x;
    assert!(
        (row_x - inset).abs() < 0.01,
        "row must start at horizontal inset {inset}, got {row_x}"
    );
    assert!(
        (first_row.place.width - (width - 2.0 * inset)).abs() < 0.01,
        "row width must leave {inset} px clearance on both sides, got {}",
        first_row.place.width
    );
    assert!((header.place.x - row_x).abs() < 0.01);
    assert!((header.place.width - first_row.place.width).abs() < 0.01);

    for col in 0..3 {
        let header_col = &header.children[col];
        let cell_col = &row_cells.children[col];
        let header_x = header.place.x + header_col.place.x;
        let cell_x = row_x + row_cells.place.x + cell_col.place.x;
        assert!((header_x - cell_x).abs() < 0.01);
        assert!((header_col.place.width - cell_col.place.width).abs() < 0.01);
    }
}

#[test]
fn tree_table_chevrons_expose_accessible_name_and_expanded_state() {
    use crate::access::{self, Role};

    let view = table([TableColumn::new("Name")], 2, |row, _| {
        crate::view::label(format!("Row {row}"))
    })
    .tree(|row| TreeRow {
        depth: 0,
        expanded: Some(row == 1),
        on_toggle: Some(row),
    });
    let root = drawn(view, 320.0, 200.0);
    let tree = access::tree(&root, (Role::Window, ""), None, &[]);
    let chevrons: Vec<_> = tree
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == accesskit::Role::Button)
        .map(|(_, node)| node)
        .collect();
    assert_eq!(chevrons.len(), 2, "two tree disclosure chevrons");
    assert!(
        chevrons[0].label().is_some_and(|s| !s.is_empty()),
        "collapsed chevron must expose an accessible name"
    );
    assert!(
        chevrons[1].label().is_some_and(|s| !s.is_empty()),
        "expanded chevron must expose an accessible name"
    );
    assert_ne!(
        chevrons[0].label(),
        chevrons[1].label(),
        "collapsed and expanded chevrons should use distinct names"
    );
    assert_eq!(chevrons[0].is_expanded(), Some(false));
    assert_eq!(chevrons[1].is_expanded(), Some(true));
}

fn find_key_pos<M>(
    node: &Node<M>,
    target: crate::view::Key,
    ox: f32,
    oy: f32,
) -> Option<(&Node<M>, f32, f32)> {
    let x = ox + node.place.x;
    let y = oy + node.place.y;
    if node.key == Some(target) {
        return Some((node, x, y));
    }
    node.children
        .iter()
        .find_map(|child| find_key_pos(child, target, x, y))
}

fn find_scroll_node<M>(node: &Node<M>) -> Option<&Node<M>> {
    if matches!(node.shown, crate::tree::Shown::Scroll(_)) {
        return Some(node);
    }
    node.children.iter().find_map(find_scroll_node)
}

fn find_scroll_node_mut<M>(node: &mut Node<M>) -> Option<&mut Node<M>> {
    if matches!(node.shown, crate::tree::Shown::Scroll(_)) {
        return Some(node);
    }
    node.children.iter_mut().find_map(find_scroll_node_mut)
}

fn assert_top_clearance_band_geometry(
    root: &Node<Option<Sorted>>,
    style: &meridian_style::Style,
    clearance: f32,
    bottom_inset: f32,
) {
    let header_h = super::row_height();
    let expected_band_h = clearance + header_h;

    let (band, band_x, band_y) =
        find_key_pos(root, crate::view::Key::of("table-header-band"), 0.0, 0.0)
            .expect("table with top_clearance must mount table-header-band");
    assert!(band_x.abs() < 0.5 && band_y.abs() < 0.5);
    assert!((band.place.width - 360.0).abs() < 0.5);
    assert!(
        (band.place.height - expected_band_h).abs() < 0.5,
        "header band height must cover 0..clearance+header_h ({expected_band_h}), got {}",
        band.place.height
    );

    let (backdrop, _, backdrop_y) = find_key_pos(
        root,
        crate::view::Key::of("table-header-backdrop"),
        0.0,
        0.0,
    )
    .expect("table-header-backdrop covering 0..clearance+header_h");
    assert!(backdrop_y.abs() < 0.5);
    assert!((backdrop.place.height - expected_band_h).abs() < 0.5);
    assert!(backdrop.look.glass.is_some());
    assert_eq!(
        backdrop.look.fill,
        Some(style.app_header_glass().fill.into())
    );

    let (hairline, _, hairline_y) = find_key_pos(
        root,
        crate::view::Key::of("table-header-hairline"),
        0.0,
        0.0,
    )
    .expect("single bottom hairline under column headers");
    assert!((hairline.place.height - 1.0).abs() < 0.05);
    assert!(
        (hairline_y - (expected_band_h - 1.0)).abs() < 0.5,
        "hairline must sit at bottom of header band ({}), got {hairline_y}",
        expected_band_h - 1.0
    );

    let (col0_header, _, col0_y) =
        find_key_pos(root, crate::view::Key::of(0usize), 0.0, 0.0).expect("column 0 header");
    assert!(
        (col0_y - clearance).abs() < 0.5,
        "column header must sit at y={clearance}, got {col0_y}"
    );
    assert!((col0_header.place.height - header_h).abs() < 0.5);

    let scroll_node = find_scroll_node(root).expect("table scroll node");
    let crate::tree::Shown::Scroll(scrolled) = &scroll_node.shown else {
        unreachable!();
    };
    assert!((scrolled.covered - expected_band_h).abs() < 0.5);
    assert!((scrolled.covered_bottom - bottom_inset).abs() < 0.5);
    assert!((scrolled.bar_ends.0 - expected_band_h).abs() < 0.5);
    assert!(scrolled.bar_ends.1 >= bottom_inset - 0.5);
    assert!(
        !scrolled.clip_top,
        "under App Glass scrolled rows flow behind header band"
    );

    let first_row = &scroll_node.children[0].children[0];
    let row0_y = scroll_node.place.y + scroll_node.children[0].place.y + first_row.place.y;
    assert!(
        (row0_y - expected_band_h).abs() < 0.5,
        "row 0 must start at top_clearance + header_height ({expected_band_h}), got {row0_y}"
    );
}

fn assert_top_clearance_glass_off(
    root_off: &Node<Option<Sorted>>,
    glass_off: &meridian_style::Style,
) {
    let (backdrop_off, _, _) = find_key_pos(
        root_off,
        crate::view::Key::of("table-header-backdrop"),
        0.0,
        0.0,
    )
    .expect("solid backdrop");
    assert!(backdrop_off.look.glass.is_none());
    assert_eq!(
        backdrop_off.look.fill,
        Some(glass_off.dialog.background.into())
    );
    let scroll_off = find_scroll_node(root_off).expect("scroll off");
    let crate::tree::Shown::Scroll(scrolled_off) = &scroll_off.shown else {
        unreachable!();
    };
    assert!(
        scrolled_off.clip_top,
        "with App Glass off, scroll must clip at header bottom"
    );
}

#[test]
fn table_top_clearance_overlays_sticky_header_and_flows_scrolled_rows_under_backdrop() {
    use meridian_style::{Choices, Style};

    let (clearance, bottom_inset) = (44.0, 24.0);
    let header_h = super::row_height();
    let expected_band_h = clearance + header_h;
    let style_for = |glass_apps| {
        Style::new(Choices {
            app: true,
            glass: true,
            glass_apps,
            ..Choices::default()
        })
    };
    let (glass_on, glass_off) = (style_for(true), style_for(false));
    let make = || {
        table(
            [
                TableColumn::new("Name"),
                TableColumn::new("Size").width(100.0).align(Align::End),
            ],
            20,
            |row, col| {
                label(if col == 0 {
                    format!("row-{row}")
                } else {
                    format!("{row} KiB")
                })
            },
        )
        .sorted(None, Some)
        .top_clearance(clearance)
        .scroll_insets(0.0, bottom_inset)
    };

    let mut root = crate::draw::drawn_in_style(make(), &glass_on, 360.0, 260.0);
    assert_top_clearance_band_geometry(&root, &glass_on, clearance, bottom_inset);

    if let Some(scroll_mut) = find_scroll_node_mut(&mut root)
        && let crate::tree::Shown::Scroll(scrolled) = &mut scroll_mut.shown
    {
        scrolled.offset = 72.0;
    }
    let mut typesetter = Typesetter::default();
    root.allocate_root(
        crate::tree::Place {
            x: 0.0,
            y: 0.0,
            width: 360.0,
            height: 260.0,
        },
        &mut typesetter,
    );
    let scroll_after = find_scroll_node(&root).expect("scroll after");
    let row0_after = &scroll_after.children[0].children[0];
    let row0_after_y = scroll_after.place.y + scroll_after.children[0].place.y + row0_after.place.y;
    assert!(
        row0_after_y < expected_band_h - 60.0,
        "scrolled rows must flow upward behind 0..{expected_band_h}, got row0 y={row0_after_y}"
    );

    let mut fingers = Fingers::default();
    let now = Instant::now();
    let told = run_finger_inputs(
        &mut fingers,
        &mut root,
        now,
        &[
            Input::Down {
                by: Finger::Pointer,
                x: 300.0,
                y: clearance + header_h * 0.5,
                keys: Modifiers::default(),
            },
            Input::Up {
                by: Finger::Pointer,
            },
        ],
    );
    assert_eq!(
        told.into_iter().flatten().collect::<Vec<_>>(),
        [Sorted {
            column: 1,
            ascending: true,
        }],
        "sticky column header at y=clearance must remain clickable after scrolling"
    );

    let root_off = crate::draw::drawn_in_style(make(), &glass_off, 360.0, 260.0);
    assert_top_clearance_glass_off(&root_off, &glass_off);
}

#[test]
fn toggling_table_top_clearance_preserves_scroll_offset() {
    use crate::WidgetLayout as _;
    use meridian_style::{Choices, Style};

    let style = Style::new(Choices {
        app: true,
        glass: true,
        glass_apps: true,
        ..Choices::default()
    });
    let build = |clearance: f32| -> crate::View<()> {
        table([TableColumn::new("Name")], 60, |row, _| {
            label(format!("item-{row}"))
        })
        .top_clearance(clearance)
        .expand()
        .into()
    };

    let mut root = crate::draw::drawn_in_style(build(44.0), &style, 360.0, 260.0);
    let mut gone = Vec::new();
    let mut typesetter = Typesetter::default();
    let area = crate::tree::Place {
        x: 0.0,
        y: 0.0,
        width: 360.0,
        height: 260.0,
    };
    let scrolled_node = find_scroll_node_mut(&mut root).expect("scroll node");
    if let crate::tree::Shown::Scroll(scrolled) = &mut scrolled_node.shown {
        scrolled.offset = 180.0;
    }

    root.update(build(0.0), &mut gone);
    root.allocate_root(area, &mut typesetter);
    let after_zero = match &find_scroll_node(&root).expect("scroll after 0").shown {
        crate::tree::Shown::Scroll(scrolled) => scrolled.offset,
        _ => unreachable!(),
    };
    assert!(
        (after_zero - 180.0).abs() < 0.5,
        "clearing top_clearance must preserve scroll offset, got {after_zero}"
    );

    root.update(build(44.0), &mut gone);
    root.allocate_root(area, &mut typesetter);
    let after_restored = match &find_scroll_node(&root).expect("scroll restored").shown {
        crate::tree::Shown::Scroll(scrolled) => scrolled.offset,
        _ => unreachable!(),
    };
    assert!(
        (after_restored - 180.0).abs() < 0.5,
        "restoring top_clearance must preserve scroll offset, got {after_restored}"
    );
}

fn table_scrolled<M>(root: &Node<M>) -> &crate::tree::Scrolled {
    match &find_scroll_node(root).expect("table scroll").shown {
        crate::tree::Shown::Scroll(scrolled) => scrolled,
        _ => unreachable!(),
    }
}

#[test]
fn table_jump_to_snaps_offset_cancels_glide_and_wins_over_initial_scroll_into_view() {
    use crate::WidgetLayout as _;

    let build = |jump: (f32, u64), cursor: usize, stepped: u64| -> crate::View<()> {
        table([TableColumn::new("Name")], 80, |row, _| {
            label(format!("item-{row}"))
        })
        .scroll_into_view(cursor, cursor, stepped)
        .jump_to(jump.0, jump.1)
        .expand()
        .into()
    };

    let mut typesetter = Typesetter::default();
    let mut gone = Vec::new();
    let area = crate::tree::Place {
        x: 0.0,
        y: 0.0,
        width: 360.0,
        height: 240.0,
    };

    let mut root = Node::new(build((420.0, 1), 0, 3));
    root.allocate_root(area, &mut typesetter);
    assert!((table_scrolled(&root).offset - 420.0).abs() < 0.5);
    assert!(table_scrolled(&root).glide.is_none());

    if let Some(scroll_mut) = find_scroll_node_mut(&mut root)
        && let crate::tree::Shown::Scroll(scrolled) = &mut scroll_mut.shown
    {
        scrolled.glide_to(900.0, None, Instant::now());
    }
    root.update(build((180.0, 2), 0, 3), &mut gone);
    root.allocate_root(area, &mut typesetter);
    assert!((table_scrolled(&root).offset - 180.0).abs() < 0.5);
    assert!(table_scrolled(&root).glide.is_none());

    root.update(build((f32::INFINITY, 3), 0, 3), &mut gone);
    root.allocate_root(area, &mut typesetter);
    let at_end = table_scrolled(&root);
    assert!(at_end.most > 0.0 && (at_end.offset - at_end.most).abs() < 0.5);

    root.update(build((f32::INFINITY, 3), 1, 4), &mut gone);
    root.allocate_root(area, &mut typesetter);
    assert!(table_scrolled(&root).offset < 100.0);
}
