use std::cell::Cell;
use std::rc::Rc;

use meridian_canvas::{Channel, Curve, Edit};
use meridian_motion::Spring;
use meridian_text::Typesetter;

use super::{Reorder, ReorderEvent, ReorderItem, ReorderTarget, drag};
use crate::{
    App, Body, Context, Page, Widget, WidgetInput, WidgetLayout, button,
    controls::LIST_RADIUS,
    drag_handle,
    draw::{Ids, drawn_with},
    input::{Frame, keyed_center},
    preferences::{section, sections},
    testing::AppDriver,
    tree::{Node, Place},
    view::{Align, Axis, DragPhase, Insets, Key, View, empty, label, scroll},
};

#[derive(Clone)]
enum LazyPlaylistMsg {
    Reorder(ReorderEvent<u64>),
    Select,
    MoveRowToTop(u64),
}

struct LazyPlaylistApp {
    items: Rc<Vec<u64>>,
    selected: Vec<u64>,
    row_height: f32,
    reorder: Reorder<u64>,
    built: Rc<Cell<usize>>,
    in_sections: bool,
}

impl LazyPlaylistApp {
    fn new(count: u64, row_height: f32, selected: Vec<u64>, in_sections: bool) -> Self {
        Self {
            items: Rc::new((1..=count).collect()),
            selected,
            row_height,
            reorder: Reorder::new(),
            built: Rc::new(Cell::new(0)),
            in_sections,
        }
    }

    fn row_view(id: u64, row_height: f32) -> View<LazyPlaylistMsg> {
        let handle = drag_handle().key(("lazy-handle", id));
        let action = button(format!("Track {id}"))
            .on_press(LazyPlaylistMsg::Select)
            .expand_width();
        crate::row![handle, action]
            .spacing(4.0)
            .align(Align::Fill, Align::Center)
            .min_size(0.0, row_height - 12.0)
            .margin(Insets::xy(6.0, 6.0))
            .into()
    }
}

impl App for LazyPlaylistApp {
    type Message = LazyPlaylistMsg;

    fn update(&mut self, msg: LazyPlaylistMsg) {
        match msg {
            LazyPlaylistMsg::Reorder(event) => {
                if let Some(drop) =
                    self.reorder
                        .update_list_with_selection(&event, &self.items, &self.selected)
                    && let ReorderTarget::Slot { index, .. } = drop.target
                {
                    let mut next = (*self.items).clone();
                    let moved = drop.items;
                    next.retain(|id| !moved.contains(id));
                    let at = index.min(next.len());
                    next.splice(at..at, moved);
                    self.items = Rc::new(next);
                }
            }
            LazyPlaylistMsg::MoveRowToTop(target) => {
                let mut next = (*self.items).clone();
                if let Some(pos) = next.iter().position(|&id| id == target) {
                    let id = next.remove(pos);
                    next.insert(0, id);
                    self.items = Rc::new(next);
                }
            }
            LazyPlaylistMsg::Select => {}
        }
    }

    fn body(&self, _cx: &Context) -> Body<LazyPlaylistMsg> {
        let built = Rc::clone(&self.built);
        let row_h = self.row_height;
        let card = self
            .reorder
            .lazy_card(
                0,
                self.items.len(),
                row_h,
                |idx| self.items[idx],
                move |_idx, &id| {
                    built.set(built.get() + 1);
                    Self::row_view(id, row_h)
                },
                LazyPlaylistMsg::Reorder,
            )
            .margin(Insets::x(12.0));
        let lifted = self.reorder.lifted(|&id| Self::row_view(id, row_h));
        let page = if self.in_sections {
            Page::scrolled(sections([section("Queue").content(card)]))
        } else {
            Page::new(scroll(Axis::Down, card).expand())
        };
        Body::page(page).over(lifted)
    }
}

fn lazy_handle_center(app: &AppDriver<LazyPlaylistApp>, id: u64) -> (f32, f32) {
    keyed_center(
        app.primary_root(),
        Frame::SURFACE,
        Key::of(("lazy-handle", id)),
    )
    .expect("lazy handle placed")
}

#[test]
fn lazy_card_virtualizes_large_list_inside_scroll_and_sections() {
    let app = AppDriver::with_size(600.0, 320.0, |_| {
        LazyPlaylistApp::new(5_000, 44.0, Vec::new(), false)
    });
    let built_scroll = app.with(|p| p.built.get());
    assert!(
        built_scroll > 0 && built_scroll < 30,
        "lazy_card inside scroll must materialize only visible rows, got {built_scroll}"
    );

    let sections_app = AppDriver::with_size(600.0, 320.0, |_| {
        LazyPlaylistApp::new(5_000, 44.0, Vec::new(), true)
    });
    let built_sections = sections_app.with(|p| p.built.get());
    assert!(
        built_sections > 0 && built_sections < 30,
        "lazy_card inside Page::scrolled(sections(...)) must materialize only visible rows, got {built_sections}"
    );
}

#[test]
fn lazy_card_pointer_drag_reorders_at_top_and_after_deep_scroll_with_custom_height() {
    let mut app = AppDriver::with_size(600.0, 360.0, |_| {
        LazyPlaylistApp::new(500, 64.0, Vec::new(), false)
    });
    assert!(app.with(|p| p.built.get()) < 25);

    let h1 = lazy_handle_center(&app, 1);
    let h3 = lazy_handle_center(&app, 3);
    app.pointer_move(h1.0, h1.1);
    app.pointer_down(h1.0, h1.1);
    app.pointer_move(h1.0, h1.1 + 12.0);
    assert_eq!(app.with(|p| p.reorder.dragging().copied()), Some(1));
    app.pointer_move(h1.0, h3.1 + 12.0);
    app.pointer_up();
    assert_eq!(
        app.with(|p| p.items[..4].to_vec()),
        vec![2, 3, 1, 4],
        "Track 1 should land after Track 3"
    );

    // Scroll deep into the 500-row list (custom 64px rows -> ~65px step).
    app.scroll_in("Track 2", 6_500.0);
    let visible_id = app.with(|p| {
        p.items
            .iter()
            .copied()
            .find(|&id| {
                keyed_center(
                    app.primary_root(),
                    Frame::SURFACE,
                    Key::of(("lazy-handle", id)),
                )
                .is_some_and(|(_, y)| (40.0..200.0).contains(&y))
            })
            .expect("visible row after deep scroll")
    });
    let target_id = visible_id + 2;
    let from = lazy_handle_center(&app, visible_id);
    let to = lazy_handle_center(&app, target_id);
    app.pointer_move(from.0, from.1);
    app.pointer_down(from.0, from.1);
    app.pointer_move(from.0, from.1 + 12.0);
    assert_eq!(
        app.with(|p| p.reorder.dragging().copied()),
        Some(visible_id),
        "grabbing row {visible_id} after deep scroll with 64px rows must hit the exact row"
    );
    app.pointer_move(from.0, to.1 + 12.0);
    app.pointer_up();
    let pos_from = app
        .with(|p| p.items.iter().position(|&id| id == visible_id))
        .expect("from");
    let pos_to = app
        .with(|p| p.items.iter().position(|&id| id == target_id))
        .expect("to");
    assert!(
        pos_from > pos_to,
        "Track {visible_id} should move below Track {target_id} after deep-scroll drag"
    );
}

fn build_two_group_lazy_card(reorder: &Reorder<u64>, groups: &[Vec<ReorderItem<u64>>]) -> View<()> {
    let g0 = reorder.lazy_card(
        0,
        groups[0].len(),
        50.0,
        |i| groups[0][i].id,
        |_i, &id| label(format!("Item {id}")).min_size(0.0, 50.0),
        |_| (),
    );
    let g1 = reorder.lazy_card(
        1,
        groups[1].len(),
        50.0,
        |i| groups[1][i].id,
        |_i, &id| label(format!("Item {id}")).min_size(0.0, 50.0),
        |_| (),
    );
    View::from(scroll(
        Axis::Down,
        crate::column![g0, g1.min_size(0.0, 48.0)].spacing(24.0),
    ))
}

#[test]
fn lazy_card_multi_select_container_pinned_and_empty_group_match_card() {
    let mut reorder = Reorder::new();
    let groups = vec![
        vec![
            ReorderItem::pinned(0_u64),
            ReorderItem::movable(1),
            ReorderItem::movable(2),
            ReorderItem::container(3, true),
        ],
        Vec::new(),
    ];

    let area = Place {
        x: 0.0,
        y: 0.0,
        width: 300.0,
        height: 400.0,
    };
    let mut typesetter = Typesetter::default();
    let mut told = Vec::new();
    let mut gone = Vec::new();
    let mut root: Node<()> = Node::new(build_two_group_lazy_card(&reorder, &groups));
    root.allocate(area, &mut typesetter);
    root.tell_laid_out(&mut told);

    // Grabbing pinned item 0 starts nothing.
    reorder.update(
        &ReorderEvent::Dragged(drag(DragPhase::Began, 16.0, 25.0, 0.0, 0.0)),
        &groups,
    );
    assert!(reorder.dragging().is_none());

    // Multi-select drag of [1, 2] over container 3 targets Into(3).
    reorder.update_with_selection(
        &ReorderEvent::Dragged(drag(DragPhase::Began, 16.0, 76.0, 0.0, 0.0)),
        &groups,
        &[1, 2],
    );
    assert_eq!(reorder.dragging_items(), &[1, 2]);
    assert!(reorder.needs_rebuild());
    root.update(build_two_group_lazy_card(&reorder, &groups), &mut gone);
    root.allocate(area, &mut typesetter);
    root.tell_laid_out(&mut told);

    // Same-slot tiny move skips rebuild.
    reorder.update_with_selection(
        &ReorderEvent::Dragged(drag(DragPhase::Moved, 16.0, 78.0, 0.0, 2.0)),
        &groups,
        &[1, 2],
    );
    assert!(!reorder.needs_rebuild());

    // Move onto container 3's middle band.
    let container_place = reorder
        .layout
        .borrow()
        .row_placed(&3)
        .expect("container 3 placed");
    let into_y = container_place.y + container_place.height * 0.5;
    reorder.update_with_selection(
        &ReorderEvent::Dragged(drag(DragPhase::Moved, 16.0, into_y, 0.0, into_y - 76.0)),
        &groups,
        &[1, 2],
    );
    assert_eq!(reorder.target(), Some(&ReorderTarget::Into(3)));

    // Move into empty group 1 and drop.
    let drop_y = reorder
        .layout
        .borrow()
        .group_place(1)
        .expect("empty group 1 placed")
        .y
        + 20.0;
    reorder.update_with_selection(
        &ReorderEvent::Dragged(drag(DragPhase::Moved, 16.0, drop_y, 0.0, drop_y - 76.0)),
        &groups,
        &[1, 2],
    );
    let drop = reorder
        .update_with_selection(
            &ReorderEvent::Dragged(drag(DragPhase::Ended, 16.0, drop_y, 0.0, drop_y - 76.0)),
            &groups,
            &[1, 2],
        )
        .expect("drop into empty group 1");
    assert_eq!(drop.items, vec![1, 2]);
    assert_eq!(drop.target, ReorderTarget::Slot { group: 1, index: 0 });
}

#[test]
fn lazy_card_preserves_keyboard_focus_and_glides_neighbors_on_spring_swift() {
    let mut app = AppDriver::with_size(400.0, 320.0, |_| {
        LazyPlaylistApp::new(20, 44.0, Vec::new(), false)
    });
    app.focus("Track 2");
    assert_eq!(app.focused().as_deref(), Some("Track 2"));
    app.send(LazyPlaylistMsg::MoveRowToTop(2));
    assert_eq!(
        app.focused().as_deref(),
        Some("Track 2"),
        "focus must remain on Track 2 when lazy_card reorders rows"
    );

    let mut reorder = Reorder::new();
    let list = [1_u64, 2, 3, 4];
    let style = meridian_style::Style::new(meridian_style::Choices::default());
    let make_card = |r: &Reorder<u64>| {
        View::from(scroll(
            Axis::Down,
            r.lazy_card(
                0,
                list.len(),
                40.0,
                |i| list[i],
                |_i, &id| label(format!("Row {id}")).min_size(0.0, 40.0),
                |_| (),
            ),
        ))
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
    let mut gone = Vec::new();
    let mut root: Node<()> = Node::new(make_card(&reorder));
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
        "lazy_card neighbors crossing the drop slot must glide on Spring::SWIFT"
    );
}

#[test]
fn lazy_card_omits_slot_separators_rounds_ends_and_resets_sizes_on_width_resize() {
    let mut reorder = Reorder::new();
    let items: Vec<u64> = (1..=4).collect();
    let make = |r: &Reorder<u64>| {
        View::from(scroll(
            Axis::Down,
            r.lazy_card(
                0,
                items.len(),
                50.0,
                |i| items[i],
                |_i, &id| empty().min_size(0.0, 50.0).key(("inner", id)),
                |_| (),
            ),
        ))
    };
    let mut typesetter = Typesetter::default();
    let mut told = Vec::new();
    let mut gone = Vec::new();
    let mut root: Node<()> = Node::new(make(&reorder));
    root.allocate(
        Place {
            x: 0.0,
            y: 0.0,
            width: 300.0,
            height: 300.0,
        },
        &mut typesetter,
    );
    root.tell_laid_out(&mut told);

    let lazy_node = &root.children[0];
    assert_eq!(lazy_node.children.len(), 4);
    assert_eq!(
        lazy_node.children[0].look.radii,
        [LIST_RADIUS, LIST_RADIUS, 0.0, 0.0]
    );
    assert_eq!(lazy_node.children[0].children.len(), 1);
    assert_eq!(lazy_node.children[1].children.len(), 2);
    assert_eq!(
        lazy_node.children[3].look.radii,
        [0.0, 0.0, LIST_RADIUS, LIST_RADIUS]
    );

    // Drag item 1 over middle slot 1: [row2 (no sep), slot, row3 (no sep), row4 (sep)].
    reorder.update_list(
        &ReorderEvent::Dragged(drag(DragPhase::Began, 16.0, 25.0, 0.0, 0.0)),
        &items,
    );
    reorder.update_list(
        &ReorderEvent::Dragged(drag(DragPhase::Moved, 16.0, 75.0, 0.0, 50.0)),
        &items,
    );
    root.update(make(&reorder), &mut gone);
    root.allocate(
        Place {
            x: 0.0,
            y: 0.0,
            width: 300.0,
            height: 300.0,
        },
        &mut typesetter,
    );
    root.tell_laid_out(&mut told);
    let lazy_node = &root.children[0];
    assert_eq!(lazy_node.children.len(), 4);
    assert_eq!(
        lazy_node.children[2].children.len(),
        1,
        "row immediately after recessed slot must omit its top separator"
    );
    assert_eq!(lazy_node.children[3].children.len(), 2);

    // Resizing the scroll viewport width updates lifted width and keeps row sizes at the new width.
    root.allocate(
        Place {
            x: 0.0,
            y: 0.0,
            width: 460.0,
            height: 300.0,
        },
        &mut typesetter,
    );
    root.tell_laid_out(&mut told);
    assert!(
        reorder.layout.borrow().groups[0]
            .row_sizes
            .values()
            .all(|&(w, _)| (w - 460.0).abs() < 1e-3),
        "width resize must refresh cached lazy row sizes to the new width"
    );
    reorder.cancel();
}
