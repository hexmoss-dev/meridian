use meridian_applets::Lane;

use super::*;
use crate::dock::layout::{Piece, Sizing, Span, lay_out};

fn test_entry(id: &str) -> meridian_desktop::DesktopEntry {
    let keyfile = meridian_desktop::KeyFile::parse(&format!(
        "[Desktop Entry]\nType=Application\nName={id}\nExec=true\n"
    ));
    meridian_desktop::DesktopEntry::of(id, std::path::Path::new(id), keyfile)
        .expect("desktop entry")
}

fn app_item(key: &str, pinned: bool, lane: Lane) -> Item {
    let mut item = Item::new(Kind::App, key.to_owned());
    item.pinned = pinned;
    item.lane = lane;
    item.coming = false;
    item.app = Some(test_entry(key));
    item
}

fn trash_item(lane: Lane) -> Item {
    let mut item = Item::new(Kind::Trash, super::super::TRASH_KEY.to_owned());
    item.lane = lane;
    item.coming = false;
    item
}

fn separator_item(lane: Lane) -> Item {
    let mut item = Item::new(Kind::Line, format!("{}sep-1", super::super::LINE_KEY));
    item.lane = lane;
    item.coming = false;
    item
}

fn layout_row(row: &[Item], gap: Option<&Gap>, whole: bool) -> Laid {
    let pieces: Vec<Piece> = row
        .iter()
        .map(|item| {
            let (width, height) = item.size(48.0, 1.0);
            Piece {
                width,
                height,
                fixed: matches!(item.kind, Kind::Line | Kind::Space),
                room: 1.0,
                gap: if matches!(gap, Some(Gap::Before(k)) if *k == item.key) {
                    1.0
                } else {
                    0.0
                },
                after: if matches!(gap, Some(Gap::After(k)) if *k == item.key) {
                    1.0
                } else {
                    0.0
                },
                lane: item.lane,
            }
        })
        .collect();
    let sizing = Sizing {
        icon: 48.0,
        image: 48.0,
        fit: 1.0,
        grown: 1.0,
        pointer: None,
        bounce: 20.0,
        trailing: if matches!(gap, Some(Gap::End)) {
            1.0
        } else {
            0.0
        },
    };
    lay_out(
        &pieces,
        &sizing,
        Span {
            start: 0.0,
            end: 1000.0,
            whole,
        },
    )
}

#[test]
fn drop_place_stays_stable_without_oscillation_when_gap_opens() {
    let row = vec![
        app_item("a.desktop", true, Lane::Center),
        app_item("b.desktop", true, Lane::Center),
        app_item("c.desktop", true, Lane::Center),
    ];
    let placed = vec!["apps".to_owned()];
    let resting = layout_row(&row, None, false);
    let b_left_half = resting.slots[1].x + 12.0;

    let first = resolve_drop_place(
        &row,
        &resting.slots,
        (48.0, 1.0),
        &placed,
        b_left_half,
        "new.desktop",
    );
    assert_eq!(first, Some((1, Gap::Before("b.desktop".to_owned()))));

    // Re-evaluating against resting slots after the gap opens keeps the
    // exact same target instead of shifting midpoints left by gap_width/2.
    let again = resolve_drop_place(
        &row,
        &resting.slots,
        (48.0, 1.0),
        &placed,
        b_left_half,
        "new.desktop",
    );
    assert_eq!(again, first);
}

#[test]
fn unpinned_running_app_keeps_place_over_own_slot_and_pins_when_dragged_into_pinned() {
    let row = vec![
        app_item("a.desktop", true, Lane::Center),
        app_item("b.desktop", true, Lane::Center),
        app_item("u.desktop", false, Lane::Center),
        separator_item(Lane::Center),
        trash_item(Lane::Center),
    ];
    let placed = vec!["apps".to_owned(), "sep-1".to_owned(), "trash".to_owned()];
    let resting = layout_row(&row, None, false);

    // Hovering unpinned app U over its own slot keeps place and does not pin.
    let own_center = resting.slots[2].x + 28.0;
    let over_self = resolve_drop_place(
        &row,
        &resting.slots,
        (48.0, 1.0),
        &placed,
        own_center,
        "u.desktop",
    );
    assert_eq!(over_self, None);
    assert!(is_at_home(&row, "u.desktop", &placed, None));

    // Same holds when Apps is the last applet on the dock (no trailing separator).
    let bare_row = vec![
        app_item("a.desktop", true, Lane::Center),
        app_item("b.desktop", true, Lane::Center),
        app_item("u.desktop", false, Lane::Center),
    ];
    let bare_placed = vec!["apps".to_owned()];
    let bare_resting = layout_row(&bare_row, None, false);
    assert_eq!(
        resolve_drop_place(
            &bare_row,
            &bare_resting.slots,
            (48.0, 1.0),
            &bare_placed,
            bare_resting.slots[2].x + 28.0,
            "u.desktop",
        ),
        None
    );

    // Dragging U left over A's left half pins it at index 0 before A.
    let before_a = resolve_drop_place(
        &row,
        &resting.slots,
        (48.0, 1.0),
        &placed,
        resting.slots[0].x + 4.0,
        "u.desktop",
    );
    assert_eq!(before_a, Some((0, Gap::Before("a.desktop".to_owned()))));
    assert!(!is_at_home(
        &row,
        "u.desktop",
        &placed,
        before_a.as_ref().map(|(_, gap)| gap)
    ));
}

#[test]
fn trailing_app_drop_opens_after_last_app_inside_its_lane_and_island() {
    let mut row = vec![
        app_item("a.desktop", true, Lane::Center),
        app_item("b.desktop", true, Lane::Center),
        separator_item(Lane::Center),
        trash_item(Lane::End),
    ];
    let placed = vec!["apps".to_owned(), "sep-1".to_owned(), "trash".to_owned()];
    let resting = layout_row(&row, None, true);

    let b_right_half = resting.slots[1].x + 48.0;
    let place = resolve_drop_place(
        &row,
        &resting.slots,
        (48.0, 1.0),
        &placed,
        b_right_half,
        "a.desktop",
    );
    assert_eq!(place, Some((1, Gap::After("b.desktop".to_owned()))));
    assert!(!is_at_home(
        &row,
        "a.desktop",
        &placed,
        place.as_ref().map(|(_, gap)| gap)
    ));
    // Hovering B over its own slot recognizes Gap::After(A) as home.
    let b_home = resolve_drop_place(
        &row,
        &resting.slots,
        (48.0, 1.0),
        &placed,
        resting.slots[1].x + 28.0,
        "b.desktop",
    );
    assert_eq!(b_home, Some((1, Gap::After("a.desktop".to_owned()))));
    assert!(is_at_home(
        &row,
        "b.desktop",
        &placed,
        b_home.as_ref().map(|(_, gap)| gap)
    ));

    // Moving A into Gap::After(B) places A right after B (before separator/trash).
    move_item_into_gap(&mut row, "a.desktop", &Gap::After("b.desktop".to_owned()));
    let keys: Vec<&str> = row.iter().map(|item| item.key.as_str()).collect();
    assert_eq!(keys, ["b.desktop", "a.desktop", "line:sep-1", "trash:"]);
}

#[test]
fn trash_and_file_drop_targets_cover_full_icon_bounds_including_minimized() {
    let mut minimized = Item::new(Kind::Minimized, "minimized:7".to_owned());
    minimized.app = Some(test_entry("min.desktop"));
    minimized.coming = false;
    let row = vec![
        app_item("a.desktop", true, Lane::Center),
        minimized,
        trash_item(Lane::Center),
    ];
    let resting = layout_row(&row, None, false);

    // Both halves of Trash match within its icon bounds.
    let trash_left_half = resting.slots[2].x + 4.0;
    assert_eq!(
        trash_target(&row, &resting.slots, (48.0, 1.0), trash_left_half),
        Some("trash:".to_owned())
    );
    assert_eq!(
        file_target(&row, &resting.slots, (48.0, 1.0), trash_left_half),
        Some("trash:".to_owned())
    );
    // Past the right edge of Trash must NOT match Trash.
    let past_trash = resting.slots[2].x + 80.0;
    assert_eq!(
        trash_target(&row, &resting.slots, (48.0, 1.0), past_trash),
        None
    );

    // Files dragged over a minimized window target its app icon.
    let min_center = resting.slots[1].x + 28.0;
    assert_eq!(
        file_target(&row, &resting.slots, (48.0, 1.0), min_center),
        Some("minimized:7".to_owned())
    );

    // Files dragged over an app target that app.
    let app_center = resting.slots[0].x + 28.0;
    assert_eq!(
        file_target(&row, &resting.slots, (48.0, 1.0), app_center),
        Some("a.desktop".to_owned())
    );
}

#[test]
fn drop_app_reorders_around_visible_pinned_icons_when_uninstalled_favorites_exist() {
    let row = vec![
        app_item("browser.desktop", true, Lane::Center),
        app_item("terminal.desktop", true, Lane::Center),
    ];
    let placed = vec!["apps".to_owned()];
    let resting = layout_row(&row, None, false);

    // Drag browser right past terminal while an uninstalled entry sits between them.
    let past_terminal = resting.slots[1].x + 48.0;
    let place = resolve_drop_place(
        &row,
        &resting.slots,
        (48.0, 1.0),
        &placed,
        past_terminal,
        "browser.desktop",
    );
    assert_eq!(place, Some((1, Gap::After("terminal.desktop".to_owned()))));

    let mut ids = vec![
        "browser.desktop".to_owned(),
        "missing.desktop".to_owned(),
        "terminal.desktop".to_owned(),
    ];
    reorder_pinned_ids(
        &mut ids,
        &row,
        "browser.desktop",
        place.map(|(before, _)| before),
    );
    assert_eq!(
        ids,
        vec!["missing.desktop", "terminal.desktop", "browser.desktop"]
    );

    // Dragging browser back left of terminal places it before terminal while keeping the uninstalled entry.
    let row_after = vec![
        app_item("terminal.desktop", true, Lane::Center),
        app_item("browser.desktop", true, Lane::Center),
    ];
    let resting_after = layout_row(&row_after, None, false);
    let left_of_terminal = resting_after.slots[0].x + 4.0;
    let place_back = resolve_drop_place(
        &row_after,
        &resting_after.slots,
        (48.0, 1.0),
        &placed,
        left_of_terminal,
        "browser.desktop",
    );
    assert_eq!(
        place_back,
        Some((0, Gap::Before("terminal.desktop".to_owned())))
    );
    reorder_pinned_ids(
        &mut ids,
        &row_after,
        "browser.desktop",
        place_back.map(|(before, _)| before),
    );
    assert_eq!(
        ids,
        vec!["missing.desktop", "browser.desktop", "terminal.desktop"]
    );

    // Dropping an unpinned app between visible icons with uninstalled entries around them.
    let row_three = vec![
        app_item("a.desktop", true, Lane::Center),
        app_item("b.desktop", true, Lane::Center),
        app_item("c.desktop", true, Lane::Center),
    ];
    let mut with_gaps = vec![
        "missing-1.desktop".to_owned(),
        "a.desktop".to_owned(),
        "missing-2.desktop".to_owned(),
        "b.desktop".to_owned(),
        "missing-3.desktop".to_owned(),
        "c.desktop".to_owned(),
        "missing-4.desktop".to_owned(),
    ];
    reorder_pinned_ids(&mut with_gaps, &row_three, "extra.desktop", Some(2));
    let visible_order: Vec<&str> = with_gaps
        .iter()
        .filter(|id| !id.starts_with("missing-"))
        .map(String::as_str)
        .collect();
    assert_eq!(
        visible_order,
        vec!["a.desktop", "b.desktop", "extra.desktop", "c.desktop"]
    );
    assert_eq!(with_gaps.len(), 8);
}
