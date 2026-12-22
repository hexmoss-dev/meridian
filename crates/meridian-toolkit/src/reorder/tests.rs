use super::{Reorder, ReorderDrop, ReorderEvent, ReorderItem, ReorderTarget};
use crate::view::{Drag, DragPhase, Finger, Modifiers, Placed};

fn placed(x: f32, y: f32, h: f32) -> Placed {
    Placed {
        x,
        y,
        width: 300.0,
        height: h,
    }
}

fn drag(phase: DragPhase, x: f32, y: f32, dx: f32, dy: f32) -> Drag {
    Drag {
        finger: Finger::Pointer,
        phase,
        dx,
        dy,
        x,
        y,
        vx: 0.0,
        vy: 0.0,
        keys: Modifiers::default(),
    }
}

#[test]
fn dragging_a_row_past_neighbours_updates_slot_and_emits_drop() {
    let mut reorder = Reorder::new();
    let groups = vec![vec![
        ReorderItem::movable("a"),
        ReorderItem::movable("b"),
        ReorderItem::movable("c"),
    ]];
    reorder.update(
        &ReorderEvent::GroupPlaced(0, placed(100.0, 50.0, 152.0)),
        &groups,
    );
    reorder.update(
        &ReorderEvent::RowPlaced("a", placed(100.0, 50.0, 50.0)),
        &groups,
    );
    reorder.update(
        &ReorderEvent::RowPlaced("b", placed(100.0, 101.0, 50.0)),
        &groups,
    );
    reorder.update(
        &ReorderEvent::RowPlaced("c", placed(100.0, 152.0, 50.0)),
        &groups,
    );

    assert_eq!(
        reorder.update(
            &ReorderEvent::Dragged(drag(DragPhase::Began, 116.0, 75.0, 0.0, 0.0)),
            &groups
        ),
        None
    );
    assert_eq!(reorder.dragging(), Some(&"a"));
    assert_eq!(
        reorder.target(),
        Some(&ReorderTarget::Slot { group: 0, index: 0 })
    );

    // Move past "b"'s swap threshold (50 + 50 = 100) and "c"'s (101 + 50 = 151).
    reorder.update(
        &ReorderEvent::Dragged(drag(DragPhase::Moved, 116.0, 160.0, 0.0, 85.0)),
        &groups,
    );
    assert_eq!(
        reorder.target(),
        Some(&ReorderTarget::Slot { group: 0, index: 2 })
    );

    let dropped = reorder.update(
        &ReorderEvent::Dragged(drag(DragPhase::Ended, 116.0, 160.0, 0.0, 85.0)),
        &groups,
    );
    assert_eq!(
        dropped,
        Some(ReorderDrop {
            item: "a",
            from_group: 0,
            target: ReorderTarget::Slot { group: 0, index: 2 },
        })
    );
    assert!(reorder.dragging().is_none());
}

#[test]
fn pinned_prefix_prevents_dropping_above_locked_rows() {
    let mut reorder = Reorder::new();
    let groups = vec![vec![
        ReorderItem::pinned("master"),
        ReorderItem::movable("mod-a"),
        ReorderItem::movable("mod-b"),
    ]];
    reorder.update(
        &ReorderEvent::GroupPlaced(0, placed(0.0, 0.0, 152.0)),
        &groups,
    );
    reorder.update(
        &ReorderEvent::RowPlaced("master", placed(0.0, 0.0, 50.0)),
        &groups,
    );
    reorder.update(
        &ReorderEvent::RowPlaced("mod-a", placed(0.0, 51.0, 50.0)),
        &groups,
    );
    reorder.update(
        &ReorderEvent::RowPlaced("mod-b", placed(0.0, 102.0, 50.0)),
        &groups,
    );

    // Grabbing a pinned row starts nothing.
    reorder.update(
        &ReorderEvent::Dragged(drag(DragPhase::Began, 16.0, 20.0, 0.0, 0.0)),
        &groups,
    );
    assert!(reorder.dragging().is_none());

    // Dragging "mod-b" all the way to the top clamps to index 1 (after "master").
    reorder.update(
        &ReorderEvent::Dragged(drag(DragPhase::Began, 16.0, 125.0, 0.0, 0.0)),
        &groups,
    );
    reorder.update(
        &ReorderEvent::Dragged(drag(DragPhase::Moved, 16.0, 5.0, 0.0, -120.0)),
        &groups,
    );
    assert_eq!(
        reorder.target(),
        Some(&ReorderTarget::Slot { group: 0, index: 1 })
    );
}

#[test]
fn container_middle_band_targets_into_and_scroll_updates_slots() {
    let mut reorder = Reorder::new();
    let groups = vec![vec![
        ReorderItem::container("group-1", true),
        ReorderItem::movable("mod-1"),
    ]];
    reorder.update(
        &ReorderEvent::GroupPlaced(0, placed(0.0, 100.0, 101.0)),
        &groups,
    );
    reorder.update(
        &ReorderEvent::RowPlaced("group-1", placed(0.0, 100.0, 50.0)),
        &groups,
    );
    reorder.update(
        &ReorderEvent::RowPlaced("mod-1", placed(0.0, 151.0, 50.0)),
        &groups,
    );

    reorder.update(
        &ReorderEvent::Dragged(drag(DragPhase::Began, 16.0, 176.0, 0.0, 0.0)),
        &groups,
    );
    // Middle of group-1 is at y = 125 (band 112.5..137.5).
    reorder.update(
        &ReorderEvent::Dragged(drag(DragPhase::Moved, 16.0, 125.0, 0.0, -51.0)),
        &groups,
    );
    assert_eq!(reorder.target(), Some(&ReorderTarget::Into("group-1")));

    // After the page scrolls down 50 px, group-1 shifts to y = 50 (band 62.5..87.5),
    // so the same pointer y = 125 is now past group-1 (slot 1).
    reorder.update(
        &ReorderEvent::GroupPlaced(0, placed(0.0, 50.0, 101.0)),
        &groups,
    );
    reorder.update(
        &ReorderEvent::RowPlaced("group-1", placed(0.0, 50.0, 50.0)),
        &groups,
    );
    assert_eq!(
        reorder.target(),
        Some(&ReorderTarget::Slot { group: 0, index: 1 })
    );
}

#[test]
fn cross_group_drag_lands_in_empty_target_group() {
    let mut reorder = Reorder::new();
    let groups = vec![vec![ReorderItem::movable("clock")], vec![]];
    reorder.update(
        &ReorderEvent::GroupPlaced(0, placed(0.0, 50.0, 50.0)),
        &groups,
    );
    reorder.update(
        &ReorderEvent::RowPlaced("clock", placed(0.0, 50.0, 50.0)),
        &groups,
    );
    reorder.update(
        &ReorderEvent::GroupPlaced(1, placed(0.0, 180.0, 50.0)),
        &groups,
    );

    reorder.update(
        &ReorderEvent::Dragged(drag(DragPhase::Began, 16.0, 75.0, 0.0, 0.0)),
        &groups,
    );
    reorder.update(
        &ReorderEvent::Dragged(drag(DragPhase::Moved, 16.0, 200.0, 0.0, 125.0)),
        &groups,
    );
    let dropped = reorder.update(
        &ReorderEvent::Dragged(drag(DragPhase::Ended, 16.0, 200.0, 0.0, 125.0)),
        &groups,
    );
    assert_eq!(
        dropped,
        Some(ReorderDrop {
            item: "clock",
            from_group: 0,
            target: ReorderTarget::Slot { group: 1, index: 0 },
        })
    );
}

#[test]
fn stacked_groups_normalize_vertical_shift_when_dragging_across_middle_group() {
    let mut reorder = Reorder::new();
    let groups = vec![
        vec![ReorderItem::movable("search"), ReorderItem::movable("ws")],
        vec![ReorderItem::movable("clock")],
        vec![ReorderItem::movable("tray")],
    ];
    // Group 0: y=100..201 (2 rows), gap 40, Group 1: y=241..291, gap 40, Group 2: y=331..381.
    reorder.update(
        &ReorderEvent::GroupPlaced(0, placed(0.0, 100.0, 101.0)),
        &groups,
    );
    reorder.update(
        &ReorderEvent::RowPlaced("search", placed(0.0, 100.0, 50.0)),
        &groups,
    );
    reorder.update(
        &ReorderEvent::RowPlaced("ws", placed(0.0, 151.0, 50.0)),
        &groups,
    );
    reorder.update(
        &ReorderEvent::GroupPlaced(1, placed(0.0, 241.0, 50.0)),
        &groups,
    );
    reorder.update(
        &ReorderEvent::RowPlaced("clock", placed(0.0, 241.0, 50.0)),
        &groups,
    );
    reorder.update(
        &ReorderEvent::GroupPlaced(2, placed(0.0, 331.0, 50.0)),
        &groups,
    );
    reorder.update(
        &ReorderEvent::RowPlaced("tray", placed(0.0, 331.0, 50.0)),
        &groups,
    );

    // Grab "search" at its vertical center (y = 125) and move directly to
    // tray.y - row_step + 8 = 331 - 51 + 8 = 288 (top of group 2 once group 0 shrinks).
    reorder.update(
        &ReorderEvent::Dragged(drag(DragPhase::Began, 16.0, 125.0, 0.0, 0.0)),
        &groups,
    );
    reorder.update(
        &ReorderEvent::Dragged(drag(DragPhase::Moved, 16.0, 288.0, 0.0, 163.0)),
        &groups,
    );
    assert_eq!(
        reorder.target(),
        Some(&ReorderTarget::Slot { group: 2, index: 0 })
    );
}

#[test]
fn card_records_layout_without_emitting_messages() {
    use crate::WidgetLayout;
    use crate::tree::{Node, Place};
    use meridian_text::Typesetter;

    let mut reorder = Reorder::new();
    let view = reorder.card(
        0,
        [
            ("a", crate::empty().min_size(200.0, 44.0)),
            ("b", crate::empty().min_size(200.0, 44.0)),
        ],
        |event| event,
    );
    let mut node = Node::new(view);
    node.allocate(
        Place {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 200.0,
        },
        &mut Typesetter::default(),
    );
    let mut told = Vec::new();
    node.tell_laid_out(&mut told);
    assert!(
        told.is_empty(),
        "card layout should not emit component messages, got {}",
        told.len()
    );

    let groups = vec![vec![ReorderItem::movable("a"), ReorderItem::movable("b")]];
    reorder.update(
        &ReorderEvent::Dragged(drag(DragPhase::Began, 16.0, 20.0, 0.0, 0.0)),
        &groups,
    );
    assert_eq!(reorder.dragging(), Some(&"a"));
}
