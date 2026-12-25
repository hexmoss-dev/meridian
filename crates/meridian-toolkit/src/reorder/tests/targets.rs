use super::*;
use crate::{
    WidgetLayout,
    draw::{Ids, drawn_with},
    input::{Frame, keyed_center},
    tree::{Node, Place},
    view::{Key, label},
};
use meridian_text::Typesetter;

fn place_flat_list(reorder: &mut Reorder<u64>, items: &[u64], y0: f32, row_h: f32) {
    let total = items.len() as f32 * row_h + items.len().saturating_sub(1) as f32;
    reorder.update_list(&ReorderEvent::GroupPlaced(0, placed(0.0, y0, total)), items);
    for (idx, &id) in items.iter().enumerate() {
        reorder.update_list(
            &ReorderEvent::RowPlaced(id, placed(0.0, y0 + idx as f32 * (row_h + 1.0), row_h)),
            items,
        );
    }
}

#[test]
fn multi_select_grabbing_non_first_contiguous_item_stays_at_initial_slot_and_drops_noop() {
    let items = [0_u64, 1, 2, 3, 4];
    let selected = [1_u64, 2, 3];
    let mut reorder = Reorder::new();
    place_flat_list(&mut reorder, &items, 0.0, 50.0);

    // Grab item 3 (bottom of contiguous block [1, 2, 3]) at its vertical center y = 178.
    reorder.update_list_with_selection(
        &ReorderEvent::Dragged(drag(DragPhase::Began, 16.0, 178.0, 0.0, 0.0)),
        &items,
        &selected,
    );
    assert_eq!(reorder.dragging(), Some(&3));
    assert_eq!(reorder.dragging_items(), &[1, 2, 3]);
    assert_eq!(
        reorder.target(),
        Some(&ReorderTarget::Slot { group: 0, index: 1 }),
        "grabbing the last row of a contiguous selection must stay on its initial slot"
    );

    // Releasing without moving is a no-op drop.
    assert_eq!(
        reorder.update_list_with_selection(
            &ReorderEvent::Dragged(drag(DragPhase::Ended, 16.0, 178.0, 0.0, 0.0)),
            &items,
            &selected,
        ),
        None
    );

    // Dragging down one row crosses item 4 to slot 2; dragging up to the top reaches slot 0.
    reorder.update_list_with_selection(
        &ReorderEvent::Dragged(drag(DragPhase::Began, 16.0, 178.0, 0.0, 0.0)),
        &items,
        &selected,
    );
    reorder.update_list_with_selection(
        &ReorderEvent::Dragged(drag(DragPhase::Moved, 16.0, 229.0, 0.0, 51.0)),
        &items,
        &selected,
    );
    assert_eq!(
        reorder.target(),
        Some(&ReorderTarget::Slot { group: 0, index: 2 })
    );
    reorder.update_list_with_selection(
        &ReorderEvent::Dragged(drag(DragPhase::Moved, 16.0, 25.0, 0.0, -153.0)),
        &items,
        &selected,
    );
    assert_eq!(
        reorder.target(),
        Some(&ReorderTarget::Slot { group: 0, index: 0 })
    );
}

#[test]
fn multi_select_grabbing_last_non_contiguous_item_stays_at_grabbed_slot() {
    let items: Vec<u64> = (0..10).collect();
    let selected = [0_u64, 3, 7];
    let mut reorder = Reorder::new();
    place_flat_list(&mut reorder, &items, 0.0, 50.0);

    // Grab item 7 (5 non-dragged rows sit above it: 1, 2, 4, 5, 6) at y = 7 * 51 + 25 = 382.
    reorder.update_list_with_selection(
        &ReorderEvent::Dragged(drag(DragPhase::Began, 16.0, 382.0, 0.0, 0.0)),
        &items,
        &selected,
    );
    assert_eq!(
        reorder.target(),
        Some(&ReorderTarget::Slot { group: 0, index: 5 }),
        "grabbing non-contiguous item 7 must target slot 5, not jump past rows 8 and 9"
    );
    let dropped = reorder
        .update_list_with_selection(
            &ReorderEvent::Dragged(drag(DragPhase::Ended, 16.0, 382.0, 0.0, 0.0)),
            &items,
            &selected,
        )
        .expect("non-contiguous release gathers the selection at the grabbed slot");
    assert_eq!(
        dropped,
        ReorderDrop {
            item: 7,
            items: vec![0, 3, 7],
            from_group: 0,
            target: ReorderTarget::Slot { group: 0, index: 5 },
        }
    );
}

#[test]
fn single_item_group_with_narrow_gap_stays_in_own_group_on_began() {
    let mut reorder = Reorder::new();
    let groups = vec![
        vec![ReorderItem::movable("a")],
        vec![ReorderItem::movable("b")],
    ];
    reorder.update(
        &ReorderEvent::GroupPlaced(0, placed(0.0, 100.0, 50.0)),
        &groups,
    );
    reorder.update(
        &ReorderEvent::RowPlaced("a", placed(0.0, 100.0, 50.0)),
        &groups,
    );
    reorder.update(
        &ReorderEvent::GroupPlaced(1, placed(0.0, 174.0, 50.0)),
        &groups,
    );
    reorder.update(
        &ReorderEvent::RowPlaced("b", placed(0.0, 174.0, 50.0)),
        &groups,
    );

    reorder.update(
        &ReorderEvent::Dragged(drag(DragPhase::Began, 16.0, 125.0, 0.0, 0.0)),
        &groups,
    );
    assert_eq!(
        reorder.target(),
        Some(&ReorderTarget::Slot { group: 0, index: 0 }),
        "grabbing the sole row of group 0 with a 24px gap to group 1 must stay in group 0"
    );
}

#[test]
fn cross_group_multi_select_normalizes_all_shrinking_groups_above() {
    let mut reorder = Reorder::new();
    let groups = vec![
        vec![ReorderItem::movable("a"), ReorderItem::movable("b")],
        vec![ReorderItem::movable("c"), ReorderItem::movable("d")],
        vec![ReorderItem::movable("e"), ReorderItem::movable("f")],
    ];
    reorder.update(
        &ReorderEvent::GroupPlaced(0, placed(0.0, 100.0, 101.0)),
        &groups,
    );
    reorder.update(
        &ReorderEvent::RowPlaced("a", placed(0.0, 100.0, 50.0)),
        &groups,
    );
    reorder.update(
        &ReorderEvent::RowPlaced("b", placed(0.0, 151.0, 50.0)),
        &groups,
    );
    reorder.update(
        &ReorderEvent::GroupPlaced(1, placed(0.0, 241.0, 101.0)),
        &groups,
    );
    reorder.update(
        &ReorderEvent::RowPlaced("c", placed(0.0, 241.0, 50.0)),
        &groups,
    );
    reorder.update(
        &ReorderEvent::RowPlaced("d", placed(0.0, 292.0, 50.0)),
        &groups,
    );
    reorder.update(
        &ReorderEvent::GroupPlaced(2, placed(0.0, 382.0, 101.0)),
        &groups,
    );
    reorder.update(
        &ReorderEvent::RowPlaced("e", placed(0.0, 382.0, 50.0)),
        &groups,
    );
    reorder.update(
        &ReorderEvent::RowPlaced("f", placed(0.0, 433.0, 50.0)),
        &groups,
    );

    let selected = ["a", "c"];
    reorder.update_with_selection(
        &ReorderEvent::Dragged(drag(DragPhase::Began, 16.0, 125.0, 0.0, 0.0)),
        &groups,
        &selected,
    );
    // Both group 0 and group 1 shrink by 51px (102px total), placing group 2's
    // normalized top at 280 so crossing row "e" happens at y = 330 instead of 381.
    reorder.update_with_selection(
        &ReorderEvent::Dragged(drag(DragPhase::Moved, 16.0, 340.0, 0.0, 215.0)),
        &groups,
        &selected,
    );
    assert_eq!(
        reorder.target(),
        Some(&ReorderTarget::Slot { group: 2, index: 1 })
    );
}

#[test]
fn downward_drag_into_container_with_card_relayout_stays_stable_without_jumping() {
    let mut reorder = Reorder::new();
    let groups = vec![vec![
        ReorderItem::movable("a"),
        ReorderItem::container("folder", true),
        ReorderItem::movable("c"),
    ]];
    let build = |r: &Reorder<&'static str>| {
        r.card(
            0,
            groups[0]
                .iter()
                .map(|item| (item.id, label(item.id).min_size(0.0, 50.0))),
            |_| (),
        )
    };
    let area = Place {
        x: 0.0,
        y: 0.0,
        width: 300.0,
        height: 300.0,
    };
    let mut typesetter = Typesetter::default();
    let mut told = Vec::new();
    let mut gone = Vec::new();
    let mut root: Node<()> = Node::new(build(&reorder));
    root.allocate(area, &mut typesetter);
    root.tell_laid_out(&mut told);

    reorder.update(
        &ReorderEvent::Dragged(drag(DragPhase::Began, 16.0, 25.0, 0.0, 0.0)),
        &groups,
    );
    root.update(build(&reorder), &mut gone);
    root.allocate(area, &mut typesetter);
    root.tell_laid_out(&mut told);

    let mut entered_into_downward = false;
    let mut held_into_after_relayout = false;
    let mut crossed_to_slot_1 = false;
    for step in 1..=28 {
        let y = 25.0 + step as f32 * 5.0;
        reorder.update(
            &ReorderEvent::Dragged(drag(DragPhase::Moved, 16.0, y, 0.0, y - 25.0)),
            &groups,
        );
        gone.clear();
        root.update(build(&reorder), &mut gone);
        root.allocate(area, &mut typesetter);
        root.tell_laid_out(&mut told);

        match reorder.target() {
            Some(ReorderTarget::Into("folder")) => {
                if entered_into_downward {
                    held_into_after_relayout = true;
                }
                entered_into_downward = true;
            }
            Some(ReorderTarget::Slot { group: 0, index: 1 }) if entered_into_downward => {
                crossed_to_slot_1 = true;
            }
            _ => {}
        }
    }
    assert!(
        entered_into_downward,
        "downward drag onto container must reach ReorderTarget::Into"
    );
    assert!(
        held_into_after_relayout,
        "container must stay under pointer across card relayout instead of jumping away"
    );
    assert!(
        crossed_to_slot_1,
        "continuing past container middle band must exit cleanly to slot 1"
    );

    let mut entered_into_upward = false;
    let mut returned_to_slot_0 = false;
    for step in (0..=28).rev() {
        let y = 10.0 + step as f32 * 5.0;
        reorder.update(
            &ReorderEvent::Dragged(drag(DragPhase::Moved, 16.0, y, 0.0, y - 25.0)),
            &groups,
        );
        gone.clear();
        root.update(build(&reorder), &mut gone);
        root.allocate(area, &mut typesetter);
        root.tell_laid_out(&mut told);

        match reorder.target() {
            Some(ReorderTarget::Into("folder")) => entered_into_upward = true,
            Some(ReorderTarget::Slot { group: 0, index: 0 }) if entered_into_upward => {
                returned_to_slot_0 = true;
            }
            _ => {}
        }
    }
    assert!(
        entered_into_upward,
        "upward drag onto container must reach ReorderTarget::Into"
    );
    assert!(
        returned_to_slot_0,
        "continuing above container middle band must return cleanly to slot 0"
    );
}

#[test]
fn external_removal_of_dragged_item_cancels_drag_and_prunes_removed_selection_members() {
    let mut items = vec![1_u64, 2, 3, 4];
    let mut reorder = Reorder::new();
    place_flat_list(&mut reorder, &items, 0.0, 50.0);

    reorder.update_list(
        &ReorderEvent::Dragged(drag(DragPhase::Began, 16.0, 76.0, 0.0, 0.0)),
        &items,
    );
    assert_eq!(reorder.dragging(), Some(&2));

    items.retain(|&id| id != 2);
    reorder.update_list(
        &ReorderEvent::Dragged(drag(DragPhase::Moved, 16.0, 140.0, 0.0, 64.0)),
        &items,
    );
    assert!(
        reorder.dragging().is_none(),
        "removing the grabbed item externally must cancel the active drag"
    );
    assert!(reorder.target().is_none());
    assert_eq!(
        reorder.update_list(
            &ReorderEvent::Dragged(drag(DragPhase::Ended, 16.0, 140.0, 0.0, 64.0)),
            &items,
        ),
        None
    );

    // Removing a non-grabbed member of a multi-selection prunes it from the drop payload.
    let mut items = vec![1_u64, 2, 3, 4];
    let mut reorder = Reorder::new();
    place_flat_list(&mut reorder, &items, 0.0, 50.0);
    reorder.update_list_with_selection(
        &ReorderEvent::Dragged(drag(DragPhase::Began, 16.0, 76.0, 0.0, 0.0)),
        &items,
        &[2, 3],
    );
    assert_eq!(reorder.dragging_items(), &[2, 3]);
    items.retain(|&id| id != 3);
    reorder.update_list_with_selection(
        &ReorderEvent::Dragged(drag(DragPhase::Moved, 16.0, 160.0, 0.0, 84.0)),
        &items,
        &[2],
    );
    assert_eq!(reorder.dragging_items(), &[2]);
    let drop = reorder
        .update_list_with_selection(
            &ReorderEvent::Dragged(drag(DragPhase::Ended, 16.0, 160.0, 0.0, 84.0)),
            &items,
            &[2],
        )
        .expect("remaining grabbed item still drops");
    assert_eq!(drop.items, vec![2]);
}

#[test]
fn card_lift_suppresses_departing_ghost_on_column_while_neighbors_glide() {
    let mut reorder = Reorder::new();
    let list = [1_u64, 2, 3, 4];
    let style = meridian_style::Style::new(meridian_style::Choices::default());
    let make_card = |r: &Reorder<u64>| {
        r.card(
            0,
            list.iter()
                .map(|&id| (id, label(format!("Row {id}")).min_size(0.0, 40.0))),
            |_| (),
        )
        .styled_in(&style)
    };
    let area = Place {
        x: 0.0,
        y: 0.0,
        width: 280.0,
        height: 300.0,
    };
    let mut typesetter = Typesetter::default();
    let mut ids = Ids::default();
    let mut edits = Vec::new();
    let mut told = Vec::new();
    let mut root: Node<()> = Node::new(make_card(&reorder));
    root.allocate(area, &mut typesetter);
    root.tell_laid_out(&mut told);
    drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);

    reorder.update_list(
        &ReorderEvent::Dragged(drag(DragPhase::Began, 10.0, 20.0, 0.0, 0.0)),
        &list,
    );
    let mut gone = Vec::new();
    root.update(make_card(&reorder), &mut gone);
    assert!(
        root.departing.is_empty(),
        "lifting a row out of a reorder card must not leave a fading departing ghost"
    );
    assert!(
        !gone.is_empty(),
        "lifted row node must be retired immediately via gone"
    );
}

#[test]
fn handle_slop_starts_drag_just_outside_row_edge_without_stealing_from_pinned_row() {
    let mut reorder = Reorder::new();
    let groups = vec![vec![
        ReorderItem::pinned("locked"),
        ReorderItem::movable("first"),
        ReorderItem::movable("second"),
    ]];
    reorder.update(
        &ReorderEvent::GroupPlaced(0, placed(20.0, 0.0, 152.0)),
        &groups,
    );
    reorder.update(
        &ReorderEvent::RowPlaced("locked", placed(20.0, 0.0, 50.0)),
        &groups,
    );
    reorder.update(
        &ReorderEvent::RowPlaced("first", placed(20.0, 51.0, 50.0)),
        &groups,
    );
    reorder.update(
        &ReorderEvent::RowPlaced("second", placed(20.0, 102.0, 50.0)),
        &groups,
    );

    // 5px left of row edge is within HANDLE_SLOP = 8px.
    reorder.update(
        &ReorderEvent::Dragged(drag(DragPhase::Began, 15.0, 75.0, 0.0, 0.0)),
        &groups,
    );
    assert_eq!(reorder.dragging(), Some(&"first"));
    reorder.cancel();

    // Clicking inside the pinned row near its bottom edge must not steal the movable row below.
    reorder.update(
        &ReorderEvent::Dragged(drag(DragPhase::Began, 30.0, 49.0, 0.0, 0.0)),
        &groups,
    );
    assert!(reorder.dragging().is_none());
}

#[test]
fn mid_drag_group_resize_updates_lifted_preview_width() {
    let mut reorder = Reorder::new();
    let items = [1_u64, 2, 3];
    let make_card = |r: &Reorder<u64>| {
        r.card(
            0,
            items
                .iter()
                .map(|&id| (id, label(format!("Row {id}")).min_size(0.0, 44.0))),
            |_| (),
        )
    };
    let mut typesetter = Typesetter::default();
    let mut told = Vec::new();
    let mut root: Node<()> = Node::new(make_card(&reorder));
    root.allocate(
        Place {
            x: 0.0,
            y: 0.0,
            width: 300.0,
            height: 200.0,
        },
        &mut typesetter,
    );
    root.tell_laid_out(&mut told);

    reorder.update_list(
        &ReorderEvent::Dragged(drag(DragPhase::Began, 16.0, 22.0, 0.0, 0.0)),
        &items,
    );

    // Resize and shift the card inside the same window root while the drag is active.
    let mut gone = Vec::new();
    let shifted: crate::View<()> = crate::overlay![make_card(&reorder).margin(crate::Insets {
        left: 10.0,
        right: 30.0,
        ..crate::Insets::default()
    })]
    .into();
    root.update(shifted, &mut gone);
    root.allocate(
        Place {
            x: 0.0,
            y: 0.0,
            width: 500.0,
            height: 200.0,
        },
        &mut typesetter,
    );
    root.tell_laid_out(&mut told);

    let lifted = reorder
        .lifted(|&id| label(format!("Row {id}")).min_size(0.0, 44.0).into())
        .expect("lifted preview");
    let mut overlay_root: Node<()> = Node::new(lifted);
    overlay_root.allocate(
        Place {
            x: 0.0,
            y: 0.0,
            width: 500.0,
            height: 300.0,
        },
        &mut typesetter,
    );
    overlay_root.tell_laid_out(&mut told);
    let center = keyed_center(&overlay_root, Frame::SURFACE, Key::of("reorder-lifted"))
        .expect("reorder-lifted");
    let expected_center_x = 10.0 + 460.0 * 0.5;
    assert!(
        (center.0 - expected_center_x).abs() < 1.0,
        "lifted preview must follow mid-drag group resize: got x center {}, expected {expected_center_x}",
        center.0
    );
}

#[test]
fn idle_scroll_uses_relative_row_sizes_without_per_row_placed_callbacks() {
    let mut reorder = Reorder::new();
    let items: Vec<u64> = (1..=40).collect();
    let make_card = |r: &Reorder<u64>| {
        r.card(
            0,
            items
                .iter()
                .map(|&id| (id, label(format!("Track {id}")).min_size(0.0, 40.0))),
            |_| (),
        )
    };
    let mut typesetter = Typesetter::default();
    let mut told = Vec::new();
    let mut root: Node<()> = Node::new(make_card(&reorder));
    root.allocate(
        Place {
            x: 0.0,
            y: 0.0,
            width: 300.0,
            height: 2000.0,
        },
        &mut typesetter,
    );
    root.tell_laid_out(&mut told);

    // Individual rows must not register per-row placed callbacks that fire on every scroll frame.
    let rows_with_placed = root
        .children
        .iter()
        .filter(|child| {
            child
                .handlers
                .get()
                .and_then(|h| h.run.as_deref())
                .and_then(|r| r.placed.as_ref())
                .is_some()
        })
        .count();
    assert_eq!(
        rows_with_placed, 0,
        "card rows must use size callbacks instead of per-row placed callbacks"
    );

    // Scrolling the card up by 205px shifts row 10 (index 9, y = 9 * 41 = 369) to y = 164..204.
    root.allocate(
        Place {
            x: 0.0,
            y: -205.0,
            width: 300.0,
            height: 2000.0,
        },
        &mut typesetter,
    );
    root.tell_laid_out(&mut told);

    reorder.update_list(
        &ReorderEvent::Dragged(drag(DragPhase::Began, 16.0, 184.0, 0.0, 0.0)),
        &items,
    );
    assert_eq!(
        reorder.dragging(),
        Some(&10),
        "grabbing row 10 after a 205px card scroll must hit row 10 via relative offsets"
    );
}

#[test]
fn card_prunes_removed_rows_from_layout_sizes() {
    let reorder = Reorder::new();
    let mut items = vec![1_u64, 2, 3, 4];
    let make_card = |ids: &[u64]| {
        reorder.card(
            0,
            ids.iter()
                .map(|&id| (id, label(format!("Row {id}")).min_size(0.0, 40.0))),
            |_| (),
        )
    };
    let area = Place {
        x: 0.0,
        y: 0.0,
        width: 280.0,
        height: 300.0,
    };
    let mut typesetter = Typesetter::default();
    let mut told = Vec::new();
    let mut gone = Vec::new();
    let mut root: Node<()> = Node::new(make_card(&items));
    root.allocate(area, &mut typesetter);
    root.tell_laid_out(&mut told);
    assert_eq!(reorder.layout.borrow().groups[0].row_sizes.len(), 4);

    items.retain(|&id| id <= 2);
    root.update(make_card(&items), &mut gone);
    assert_eq!(
        reorder.layout.borrow().groups[0].row_sizes.len(),
        2,
        "rows removed from a card must be pruned from cached row sizes"
    );
}

#[test]
fn same_slot_move_skips_rebuild_and_moves_lifted_preview_via_single_canvas_edit() {
    use meridian_canvas::{Edit, NodeData};

    let mut reorder = Reorder::new();
    let items = [1_u64, 2, 3, 4];
    let style = meridian_style::Style::new(meridian_style::Choices::default());
    let build = |r: &Reorder<u64>| {
        let card = r.card(
            0,
            items
                .iter()
                .map(|&id| (id, label(format!("Row {id}")).min_size(0.0, 50.0))),
            |_| (),
        );
        let lifted = r.lifted(|&id| label(format!("Row {id}")).min_size(0.0, 50.0).into());
        crate::View::from(crate::overlay![card, ..lifted]).styled_in(&style)
    };
    let area = Place {
        x: 0.0,
        y: 0.0,
        width: 300.0,
        height: 300.0,
    };
    let mut typesetter = Typesetter::default();
    let mut ids = Ids::default();
    let mut edits = Vec::new();
    let mut told = Vec::new();
    let mut gone = Vec::new();
    let mut root: Node<()> = Node::new(build(&reorder));
    root.allocate(area, &mut typesetter);
    root.tell_laid_out(&mut told);
    drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);

    reorder.update_list(
        &ReorderEvent::Dragged(drag(DragPhase::Began, 16.0, 25.0, 0.0, 0.0)),
        &items,
    );
    assert!(reorder.needs_rebuild());
    root.update(build(&reorder), &mut gone);
    root.allocate(area, &mut typesetter);
    root.tell_laid_out(&mut told);
    edits.clear();
    drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);

    // A 10px move inside slot 0 keeps the same target: no rebuild needed, and
    // drawing without root.update moves the lifted overlay with one Edit::Node.
    reorder.update_list(
        &ReorderEvent::Dragged(drag(DragPhase::Moved, 16.0, 35.0, 0.0, 10.0)),
        &items,
    );
    assert!(
        !reorder.needs_rebuild(),
        "same-slot pointer motion must not require a view rebuild"
    );
    edits.clear();
    drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
    assert_eq!(
        edits.len(),
        1,
        "moving lifted preview without rebuilding must emit a single canvas edit, got {edits:?}"
    );
    assert!(matches!(
        edits[0],
        Edit::Node {
            node: NodeData::Group(ref group),
            ..
        } if (group.translation.y - 10.0).abs() < 1e-3
    ));

    // Crossing into slot 1 marks needs_rebuild so the card relayouts neighbors.
    reorder.update_list(
        &ReorderEvent::Dragged(drag(DragPhase::Moved, 16.0, 80.0, 0.0, 55.0)),
        &items,
    );
    assert!(
        reorder.needs_rebuild(),
        "crossing into another slot must require a view rebuild"
    );
    reorder.cancel();
}
