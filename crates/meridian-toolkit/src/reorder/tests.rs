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
            items: vec!["a"],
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
            items: vec!["clock"],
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

#[derive(Clone)]
enum PlaylistMsg {
    Reorder(ReorderEvent<u64>),
    Select,
}

struct PlaylistApp {
    items: Vec<u64>,
    selected: Vec<u64>,
    reorder: Reorder<u64>,
}

impl PlaylistApp {
    fn new(count: u64, selected: Vec<u64>) -> Self {
        Self {
            items: (1..=count).collect(),
            selected,
            reorder: Reorder::new(),
        }
    }

    fn row_view(id: u64) -> crate::view::View<PlaylistMsg> {
        use crate::{
            Widget, WidgetInput, WidgetLayout,
            view::{Align, Insets, label},
        };
        let handle = super::drag_handle().key(("handle", id));
        let select_area = crate::row![label(format!("Track {id}"))]
            .expand_width()
            .on_press(PlaylistMsg::Select);
        crate::row![handle, select_area]
            .spacing(4.0)
            .align(Align::Fill, Align::Center)
            .min_size(0.0, 36.0)
            .margin(Insets::xy(6.0, 6.0))
            .into()
    }
}

impl crate::App for PlaylistApp {
    type Message = PlaylistMsg;

    fn update(&mut self, msg: PlaylistMsg) {
        if let PlaylistMsg::Reorder(event) = msg
            && let Some(drop) =
                self.reorder
                    .update_list_with_selection(&event, &self.items, &self.selected)
            && let ReorderTarget::Slot { index, .. } = drop.target
        {
            let moved: Vec<u64> = drop.items;
            self.items.retain(|id| !moved.contains(id));
            let at = index.min(self.items.len());
            self.items.splice(at..at, moved);
        }
    }

    fn body(&self, _cx: &crate::Context) -> crate::Body<PlaylistMsg> {
        use crate::{
            Body, Page, WidgetLayout,
            view::{Axis, Insets, empty, label, scroll},
        };
        let rows = self.items.iter().map(|&id| (id, Self::row_view(id)));
        let card = self
            .reorder
            .card(0, rows, PlaylistMsg::Reorder)
            .margin(Insets::x(14.0));
        let panel = crate::column![
            label("Up Next").min_size(0.0, 40.0),
            scroll(Axis::Down, card).expand(),
        ]
        .expand();
        let lifted = self.reorder.lifted(|&id| Self::row_view(id));
        Body::page(Page::new(empty().expand()))
            .info(panel)
            .info_width(280.0, 380.0)
            .info_open(true, PlaylistMsg::Select)
            .over(lifted)
    }
}

fn handle_center(app: &crate::testing::AppDriver<PlaylistApp>, id: u64) -> (f32, f32) {
    use crate::{
        input::{Frame, keyed_center},
        view::Key,
    };
    keyed_center(app.primary_root(), Frame::SURFACE, Key::of(("handle", id)))
        .expect("handle placed")
}

#[test]
fn pointer_drag_reorders_margined_rows_inside_scrolled_info_sidebar() {
    use crate::testing::AppDriver;

    let mut app = AppDriver::with_size(900.0, 360.0, |_| PlaylistApp::new(10, Vec::new()));

    let h1 = handle_center(&app, 1);
    let h3 = handle_center(&app, 3);
    app.pointer_move(h1.0, h1.1);
    app.pointer_down(h1.0, h1.1);
    app.pointer_move(h1.0, h1.1 + 12.0);
    assert_eq!(app.with(|p| p.reorder.dragging().copied()), Some(1));
    app.pointer_move(h1.0, h3.1 + 10.0);
    app.pointer_up();
    assert_eq!(
        app.with(|p| p.items[..4].to_vec()),
        vec![2, 3, 1, 4],
        "Track 1 should drop after Track 3"
    );

    app.scroll_in("Track 2", 180.0);
    let h7 = handle_center(&app, 7);
    let h5 = handle_center(&app, 5);
    app.pointer_move(h7.0, h7.1);
    app.pointer_down(h7.0, h7.1);
    app.pointer_move(h7.0, h7.1 - 12.0);
    assert_eq!(app.with(|p| p.reorder.dragging().copied()), Some(7));
    app.pointer_move(h7.0, h5.1 - 10.0);
    app.pointer_up();
    let pos_7 = app
        .with(|p| p.items.iter().position(|&id| id == 7))
        .expect("7");
    let pos_5 = app
        .with(|p| p.items.iter().position(|&id| id == 5))
        .expect("5");
    assert!(
        pos_7 < pos_5,
        "Track 7 should move above Track 5 after scrolled drag, got order: {:?}",
        app.with(|p| p.items.clone())
    );
}

fn placed_six_row_fixture() -> (Reorder<u64>, [Vec<ReorderItem<u64>>; 1]) {
    let mut reorder = Reorder::new();
    let groups = [vec![
        ReorderItem::pinned(0_u64),
        ReorderItem::movable(1),
        ReorderItem::movable(2),
        ReorderItem::movable(3),
        ReorderItem::movable(4),
        ReorderItem::container(5, true),
    ]];
    reorder.update(
        &ReorderEvent::GroupPlaced(0, placed(0.0, 0.0, 6.0 * 50.0 + 5.0)),
        &groups,
    );
    for idx in 0..6_u64 {
        let y = (idx as f32) * 51.0;
        reorder.update(&ReorderEvent::RowPlaced(idx, placed(0.0, y, 50.0)), &groups);
    }
    (reorder, groups)
}

#[test]
fn multi_item_block_drag_handles_contiguous_non_contiguous_and_unselected() {
    let (mut reorder, groups) = placed_six_row_fixture();

    let selected = [0_u64, 3, 2];
    reorder.update_with_selection(
        &ReorderEvent::Dragged(drag(DragPhase::Began, 16.0, 125.0, 0.0, 0.0)),
        &groups,
        &selected,
    );
    assert_eq!(reorder.dragging(), Some(&2));
    assert_eq!(reorder.dragging_items(), &[2, 3]);
    assert!(reorder.is_dragging(&2) && reorder.is_dragging(&3) && !reorder.is_dragging(&0));
    assert_eq!(
        reorder.update_with_selection(
            &ReorderEvent::Dragged(drag(DragPhase::Ended, 16.0, 125.0, 0.0, 0.0)),
            &groups,
            &selected,
        ),
        None
    );

    reorder.update_with_selection(
        &ReorderEvent::Dragged(drag(DragPhase::Began, 16.0, 125.0, 0.0, 0.0)),
        &groups,
        &selected,
    );
    reorder.update_with_selection(
        &ReorderEvent::Dragged(drag(DragPhase::Moved, 16.0, 160.0, 0.0, 35.0)),
        &groups,
        &selected,
    );
    let drop = reorder
        .update_with_selection(
            &ReorderEvent::Dragged(drag(DragPhase::Ended, 16.0, 160.0, 0.0, 35.0)),
            &groups,
            &selected,
        )
        .expect("block drop after item 4");
    assert_eq!(
        drop,
        ReorderDrop {
            item: 2,
            items: vec![2, 3],
            from_group: 0,
            target: ReorderTarget::Slot { group: 0, index: 3 },
        }
    );

    let scattered = [3_u64, 1];
    reorder.update_with_selection(
        &ReorderEvent::Dragged(drag(DragPhase::Began, 16.0, 75.0, 0.0, 0.0)),
        &groups,
        &scattered,
    );
    assert_eq!(reorder.dragging_items(), &[1, 3]);
    assert_eq!(
        reorder.update_with_selection(
            &ReorderEvent::Dragged(drag(DragPhase::Ended, 16.0, 75.0, 0.0, 0.0)),
            &groups,
            &scattered,
        ),
        Some(ReorderDrop {
            item: 1,
            items: vec![1, 3],
            from_group: 0,
            target: ReorderTarget::Slot { group: 0, index: 1 },
        })
    );

    reorder.update_with_selection(
        &ReorderEvent::Dragged(drag(DragPhase::Began, 16.0, 225.0, 0.0, 0.0)),
        &groups,
        &scattered,
    );
    assert_eq!(reorder.dragging_items(), &[4]);
}

#[test]
fn multi_item_block_drag_targets_into_container_and_blocks_self_drop() {
    let (mut reorder, groups) = placed_six_row_fixture();

    reorder.update_with_selection(
        &ReorderEvent::Dragged(drag(DragPhase::Began, 16.0, 75.0, 0.0, 0.0)),
        &groups,
        &[1, 2],
    );
    reorder.update_with_selection(
        &ReorderEvent::Dragged(drag(DragPhase::Moved, 16.0, 280.0, 0.0, 205.0)),
        &groups,
        &[1, 2],
    );
    assert_eq!(
        reorder.update_with_selection(
            &ReorderEvent::Dragged(drag(DragPhase::Ended, 16.0, 280.0, 0.0, 205.0)),
            &groups,
            &[1, 2],
        ),
        Some(ReorderDrop {
            item: 1,
            items: vec![1, 2],
            from_group: 0,
            target: ReorderTarget::Into(5),
        })
    );

    reorder.update_with_selection(
        &ReorderEvent::Dragged(drag(DragPhase::Began, 16.0, 75.0, 0.0, 0.0)),
        &groups,
        &[1, 5],
    );
    reorder.update_with_selection(
        &ReorderEvent::Dragged(drag(DragPhase::Moved, 16.0, 280.0, 0.0, 205.0)),
        &groups,
        &[1, 5],
    );
    assert!(
        !matches!(reorder.target(), Some(ReorderTarget::Into(5))),
        "selected container item must not accept a drop of itself"
    );
}

#[test]
fn lifted_preview_shows_count_badge_custom_items_and_compensates_for_non_zero_root_origin() {
    use meridian_text::Typesetter;

    use crate::{
        WidgetLayout,
        input::{Frame, keyed_center},
        tree::{Node, Place},
        view::{Key, View, label},
    };

    let mut reorder = Reorder::new();
    let items = [1_u64, 2, 3, 4];

    let build_card = |r: &Reorder<u64>| {
        r.card(
            0,
            items
                .iter()
                .map(|&id| (id, label(format!("Item {id}")).min_size(0.0, 44.0))),
            |_| (),
        )
    };

    // Lay out under a non-zero root origin (simulating own-drawing FRAME_ROOM = 24).
    let area = Place {
        x: 24.0,
        y: 24.0,
        width: 300.0,
        height: 400.0,
    };
    let mut typesetter = Typesetter::default();
    let mut told = Vec::new();
    let mut root: Node<()> = Node::new(build_card(&reorder));
    root.allocate(area, &mut typesetter);
    root.tell_laid_out(&mut told);
    let row2 = reorder
        .layout
        .borrow()
        .row_placed(&2)
        .expect("row 2 placed");
    assert!(
        (row2.x - 24.0).abs() < 1e-3,
        "row2.x should include root_origin=24, got {}",
        row2.x
    );

    let selected = [2_u64, 3, 4];
    reorder.update_list_with_selection(
        &ReorderEvent::Dragged(drag(
            DragPhase::Began,
            row2.x + 12.0,
            row2.y + row2.height * 0.5,
            0.0,
            0.0,
        )),
        &items,
        &selected,
    );

    let lifted: View<()> = reorder
        .lifted(|&id| label(format!("Item {id}")).min_size(0.0, 44.0).into())
        .expect("lifted preview");
    let mut overlay_root: Node<()> = Node::new(lifted);
    overlay_root.allocate(area, &mut typesetter);
    overlay_root.tell_laid_out(&mut told);
    let lifted_center = keyed_center(&overlay_root, Frame::SURFACE, Key::of("reorder-lifted"))
        .expect("reorder-lifted node");
    let expected_x = row2.x + row2.width * 0.5;
    // Stacked multi-item preview adds a 5px peek card below the front card,
    // keeping the front card's top edge at row2.y and shifting center by +2.5px.
    let expected_y = row2.y + f32::midpoint(row2.height, 5.0);
    assert!(
        (lifted_center.0 - expected_x).abs() < 1.0 && (lifted_center.1 - expected_y).abs() < 1.0,
        "lifted preview under root_origin=24 must not double-offset: got {lifted_center:?}, expected ({expected_x}, {expected_y})"
    );
    let mut texts = Vec::new();
    collect_texts(&overlay_root, &mut texts);
    assert!(
        texts.iter().any(|t| t == "3"),
        "stacked multi-item preview must show count badge '3', got {texts:?}"
    );

    let mut seen_items = Vec::new();
    let custom: Option<View<()>> = reorder.lifted_items(|dragged| {
        seen_items = dragged.to_vec();
        label("Custom stack").into()
    });
    assert!(custom.is_some());
    assert_eq!(seen_items, vec![2, 3, 4]);
}

fn collect_texts<M>(node: &crate::tree::Node<M>, out: &mut Vec<String>) {
    if let crate::tree::Shown::Label(text) = &node.shown {
        out.push(text.label.text.clone());
    }
    for child in &node.children {
        collect_texts(child, out);
    }
}

#[test]
fn pointer_multi_select_margin_hit_slop_floating_info_and_edge_auto_scroll() {
    use std::time::{Duration, Instant};

    use crate::{
        input::{Frame, keyed_center},
        testing::AppDriver,
        view::Key,
    };

    let mut app = AppDriver::with_size(640.0, 320.0, |_| PlaylistApp::new(12, vec![2, 4]));
    let h2 = handle_center(&app, 2);
    let h5 = handle_center(&app, 5);
    let grab_x = h2.0 - 11.0;
    app.pointer_move(grab_x, h2.1);
    app.pointer_down(grab_x, h2.1);
    app.pointer_move(grab_x, h2.1 + 12.0);
    assert_eq!(
        app.with(|p| p.reorder.dragging_items().to_vec()),
        vec![2, 4],
        "grabbing inside left margin hit_slop must start multi-item drag"
    );
    assert!(
        keyed_center(
            app.primary_root(),
            Frame::SURFACE,
            Key::of("reorder-lifted")
        )
        .is_some(),
        "lifted multi-item preview must be mounted in the overlay layer"
    );
    let mut lifted_texts = Vec::new();
    collect_texts(app.primary_root(), &mut lifted_texts);
    assert!(
        lifted_texts.iter().any(|t| t == "2"),
        "lifted multi-item preview must render count badge '2', got {lifted_texts:?}"
    );
    app.pointer_move(grab_x, h5.1 + 10.0);
    app.pointer_up();
    let order = app.with(|p| p.items[..6].to_vec());
    let pos_2 = order.iter().position(|&id| id == 2).expect("2");
    let pos_4 = order.iter().position(|&id| id == 4).expect("4");
    assert_eq!(pos_4, pos_2 + 1, "block must land contiguously: {order:?}");
    assert!(pos_2 >= 2, "block must move past Track 3: {order:?}");

    let h1 = handle_center(&app, 1);
    let before_h12 = handle_center(&app, 12);
    app.pointer_move(h1.0, h1.1);
    app.pointer_down(h1.0, h1.1);
    app.pointer_move(h1.0, h1.1 + 12.0);
    app.pointer_move(h1.0, 310.0);
    let mut now = Instant::now();
    for _ in 0..10 {
        now += Duration::from_millis(20);
        app.tick_at(now);
    }
    let after_h12 = handle_center(&app, 12);
    assert!(
        after_h12.1 < before_h12.1 - 10.0,
        "holding dragged row near scroll bottom edge must auto-scroll: before={}, after={}",
        before_h12.1,
        after_h12.1
    );
    app.pointer_up();
}

#[test]
fn reorder_neighbors_glide_on_spring_swift() {
    use meridian_canvas::{Channel, Curve, Edit};
    use meridian_motion::Spring;
    use meridian_text::Typesetter;

    use crate::{
        WidgetLayout,
        draw::{Ids, drawn_with},
        tree::{Node, Place},
        view::label,
    };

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
    let mut root: Node<()> = Node::new(make_card(&reorder));
    let mut told = Vec::new();
    root.allocate(area, &mut typesetter);
    root.tell_laid_out(&mut told);
    drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);

    let r1 = reorder.layout.borrow().row_placed(&1).expect("row 1");
    let r2 = reorder.layout.borrow().row_placed(&2).expect("row 2");
    reorder.update_list(
        &ReorderEvent::Dragged(drag(
            DragPhase::Began,
            r1.x + 10.0,
            r1.y + r1.height * 0.5,
            0.0,
            0.0,
        )),
        &list,
    );
    let mut gone = Vec::new();
    root.update(make_card(&reorder), &mut gone);
    edits.clear();
    root.allocate(area, &mut typesetter);
    root.tell_laid_out(&mut told);
    drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);

    reorder.update_list(
        &ReorderEvent::Dragged(drag(
            DragPhase::Moved,
            r1.x + 10.0,
            r2.y + r2.height * 0.75,
            0.0,
            r2.y + r2.height * 0.25 - r1.y,
        )),
        &list,
    );
    gone.clear();
    root.update(make_card(&reorder), &mut gone);
    edits.clear();
    root.allocate(area, &mut typesetter);
    root.tell_laid_out(&mut told);
    drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);

    let swift = Spring::SWIFT.response as f32;
    assert!(
        edits.iter().any(|edit| matches!(
            edit,
            Edit::Animate(anim)
                if anim.channel == Channel::Translation
                    && matches!(anim.curve, Curve::Spring { response } if (response - swift).abs() < 1e-4)
        )),
        "neighbor rows crossing the recessed slot must animate Translation on Spring::SWIFT"
    );
}

#[test]
fn flat_list_multi_item_drag_tracks_slots_across_large_list_and_horizontal_exit() {
    let items: Vec<u64> = (1..=200).collect();
    let selected: Vec<u64> = items.iter().step_by(4).copied().collect();
    let mut reorder = Reorder::new();
    let row_h = 44.0_f32;
    reorder.update_list(
        &ReorderEvent::GroupPlaced(0, placed(10.0, 20.0, 200.0 * (row_h + 1.0))),
        &items,
    );
    for (idx, &id) in items.iter().enumerate() {
        reorder.update_list(
            &ReorderEvent::RowPlaced(id, placed(10.0, 20.0 + idx as f32 * (row_h + 1.0), row_h)),
            &items,
        );
    }

    // Grabbing a selected item lifts all 50 selected items in visual order.
    reorder.update_list_with_selection(
        &ReorderEvent::Dragged(drag(DragPhase::Began, 24.0, 20.0 + 22.0, 0.0, 0.0)),
        &items,
        &selected,
    );
    assert_eq!(reorder.dragging(), Some(&1));
    assert_eq!(reorder.dragging_items(), selected.as_slice());
    assert_eq!(
        reorder.target(),
        Some(&ReorderTarget::Slot { group: 0, index: 0 })
    );

    // Move near the bottom of the 150 remaining items.
    let bottom_y = 20.0 + 160.0 * (row_h + 1.0);
    reorder.update_list_with_selection(
        &ReorderEvent::Dragged(drag(DragPhase::Moved, 24.0, bottom_y, 0.0, bottom_y - 42.0)),
        &items,
        &selected,
    );
    assert_eq!(
        reorder.target(),
        Some(&ReorderTarget::Slot {
            group: 0,
            index: 150
        })
    );

    // Leaving the horizontal slack band clears the live target; re-entering restores it.
    reorder.update_list_with_selection(
        &ReorderEvent::Dragged(drag(
            DragPhase::Moved,
            400.0,
            20.0 + 5.0 * (row_h + 1.0),
            376.0,
            5.0 * (row_h + 1.0),
        )),
        &items,
        &selected,
    );
    assert_eq!(reorder.target(), None);

    let mid_y = 20.0 + 10.0 * (row_h + 1.0);
    reorder.update_list_with_selection(
        &ReorderEvent::Dragged(drag(DragPhase::Moved, 24.0, mid_y, 0.0, mid_y - 42.0)),
        &items,
        &selected,
    );
    let dropped = reorder
        .update_list_with_selection(
            &ReorderEvent::Dragged(drag(DragPhase::Ended, 24.0, mid_y, 0.0, mid_y - 42.0)),
            &items,
            &selected,
        )
        .expect("drop emits after re-entering horizontal bounds");
    assert_eq!(dropped.item, 1);
    assert_eq!(dropped.items, selected);
    assert_eq!(
        dropped.target,
        ReorderTarget::Slot {
            group: 0,
            index: 10
        }
    );

    // Grabbing an unselected item lifts only that item.
    let row2_y = 20.0 + (row_h + 1.0) + 22.0;
    reorder.update_list_with_selection(
        &ReorderEvent::Dragged(drag(DragPhase::Began, 24.0, row2_y, 0.0, 0.0)),
        &items,
        &selected,
    );
    assert_eq!(reorder.dragging_items(), &[2]);
    reorder.cancel();
}

#[test]
fn card_single_pass_sets_end_radii_and_omits_separators_around_slot() {
    use crate::{controls::LIST_RADIUS, view::Kind};

    let mut reorder = Reorder::new();
    let list = [1_u64, 2, 3, 4];
    reorder.update_list(
        &ReorderEvent::GroupPlaced(0, placed(0.0, 0.0, 4.0 * 50.0 + 3.0)),
        &list,
    );
    for (idx, &id) in list.iter().enumerate() {
        reorder.update_list(
            &ReorderEvent::RowPlaced(id, placed(0.0, idx as f32 * 51.0, 50.0)),
            &list,
        );
    }

    let extract_children = |view: crate::View<()>| -> Vec<crate::View<()>> {
        match view.kind {
            Kind::Boxed(col) => col.children,
            _ => panic!("expected boxed column card"),
        }
    };

    // Idle 4-row card: 4 rows + 3 separators = 7 children; only first and last carry radii.
    let idle =
        extract_children(reorder.card(0, list.iter().map(|&id| (id, crate::empty())), |_| ()));
    assert_eq!(idle.len(), 7);
    assert_eq!(idle[0].look.radii, [LIST_RADIUS, LIST_RADIUS, 0.0, 0.0]);
    assert_eq!(idle[2].look.radii, [0.0; 4]);
    assert_eq!(idle[4].look.radii, [0.0; 4]);
    assert_eq!(idle[6].look.radii, [0.0, 0.0, LIST_RADIUS, LIST_RADIUS]);

    // Drag item 1 over slot 0 (top): [slot, row2, sep, row3, sep, row4] -> 6 children.
    reorder.update_list(
        &ReorderEvent::Dragged(drag(DragPhase::Began, 16.0, 25.0, 0.0, 0.0)),
        &list,
    );
    let top_slot =
        extract_children(reorder.card(0, list.iter().map(|&id| (id, crate::empty())), |_| ()));
    assert_eq!(top_slot.len(), 6);
    assert_eq!(top_slot[0].look.radii, [LIST_RADIUS, LIST_RADIUS, 0.0, 0.0]);
    assert_eq!(top_slot[5].look.radii, [0.0, 0.0, LIST_RADIUS, LIST_RADIUS]);

    // Drag item 1 to middle slot 1: [row2, slot, row3, sep, row4] -> 5 children.
    reorder.update_list(
        &ReorderEvent::Dragged(drag(DragPhase::Moved, 16.0, 75.0, 0.0, 50.0)),
        &list,
    );
    let mid_slot =
        extract_children(reorder.card(0, list.iter().map(|&id| (id, crate::empty())), |_| ()));
    assert_eq!(mid_slot.len(), 5);

    // Drag item 1 to bottom slot 3: [row2, sep, row3, sep, row4, slot] -> 6 children.
    reorder.update_list(
        &ReorderEvent::Dragged(drag(DragPhase::Moved, 16.0, 220.0, 0.0, 195.0)),
        &list,
    );
    let end_slot =
        extract_children(reorder.card(0, list.iter().map(|&id| (id, crate::empty())), |_| ()));
    assert_eq!(end_slot.len(), 6);
    assert_eq!(end_slot[5].look.radii, [0.0, 0.0, LIST_RADIUS, LIST_RADIUS]);
}

mod lazy;
mod targets;
