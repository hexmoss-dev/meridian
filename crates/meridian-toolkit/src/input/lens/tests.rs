use std::time::Instant;

use crate::{
    DragPhase, Finger, Modifiers, TabItem,
    draw::{Ids, drawn, unseen},
    input::{Fingers, Frame},
    seat::Input,
    tab_bar_items, toggle_group,
    tree::{Node, Place},
};

#[test]
fn toggle_group_scrub_release_resolves_by_pill_center_not_pointer_x() {
    let mut root = drawn(
        toggle_group(
            [
                crate::Toggle::text("Left", 0_usize),
                crate::Toggle::text("Right", 1_usize),
            ],
            Some(0),
        ),
        240.0,
        48.0,
    );
    let buttons = &root.children[1];
    let buttons_frame = Frame::SURFACE.of(&root).within_child(&root, 1).of(buttons);
    let seg0 = &buttons.children[0];
    let seg0_frame = buttons_frame.of(seg0);
    let boundary_x = seg0_frame.x + seg0.place.width;
    let mid_y = seg0_frame.y + seg0.place.height / 2.0;

    // Grab near the right edge of segment 0 and drag slightly across the
    // boundary so pointer local_x crosses into segment 1 while the lens
    // pill center stays inside segment 0.
    let from_x = boundary_x - 4.0;
    let to_x = boundary_x + 6.0;
    let mut fingers = Fingers::default();
    let now = Instant::now();
    let mut told = Vec::new();
    let mut lifts = Vec::new();

    let _ = fingers.take(
        &mut root,
        &Input::Down {
            by: Finger::Pointer,
            x: from_x,
            y: mid_y,
            keys: Modifiers::default(),
        },
        now,
        now,
        &mut told,
        &mut lifts,
    );
    let _ = fingers.take(
        &mut root,
        &Input::Moved {
            by: Finger::Pointer,
            x: to_x,
            y: mid_y,
        },
        now,
        now,
        &mut told,
        &mut lifts,
    );
    assert_eq!(
        told,
        [] as [usize; 0],
        "pill center is still in segment 0 during drag"
    );

    let _ = fingers.take(
        &mut root,
        &Input::Up {
            by: Finger::Pointer,
        },
        now,
        now,
        &mut told,
        &mut lifts,
    );
    assert_eq!(
        told,
        [] as [usize; 0],
        "scrub release must resolve by clamped pill center, not raw pointer local_x"
    );
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum TabMsg {
    Show(usize),
    Close(usize),
    Drag(usize, DragPhase),
    Over(usize),
    Detach(usize),
}

fn build_tabs(order: &[(&str, &str)]) -> crate::View<TabMsg> {
    let items = order
        .iter()
        .map(|&(key, title)| TabItem::new(title).key(key));
    tab_bar_items(items, 0, TabMsg::Show, TabMsg::Close)
        .on_move(TabMsg::Drag, TabMsg::Over)
        .on_detach(TabMsg::Detach)
        .into()
}

fn tab_row_slots<M>(root: &Node<M>) -> (&Node<M>, Frame) {
    let f0 = Frame::SURFACE.of(root);
    let c0 = &root.children[0];
    let f1 = f0.within_child(root, 0).of(c0);
    let c1 = &c0.children[0];
    let f2 = f1.within_child(c0, 0).of(c1);
    let row = &c1.children[0];
    (row, f2.within_child(c1, 0).of(row))
}

#[test]
fn in_bar_tab_tear_off_uses_reordered_detach_index() {
    let mut root = drawn(
        build_tabs(&[("alpha", "Alpha"), ("beta", "Beta")]),
        500.0,
        50.0,
    );
    let (alpha_pt, beta_right_pt, bar_y) = {
        let (row, row_frame) = tab_row_slots(&root);
        let alpha = row_frame.of(&row.children[0]);
        let beta = row_frame.of(&row.children[1]);
        (
            (
                alpha.x + row.children[0].place.width / 2.0,
                alpha.y + row.children[0].place.height / 2.0,
            ),
            (
                beta.x + row.children[1].place.width * 0.75,
                beta.y + row.children[1].place.height / 2.0,
            ),
            alpha.y + row.children[0].place.height,
        )
    };

    let mut fingers = Fingers::default();
    let now = Instant::now();
    let mut told = Vec::new();
    let mut lifts = Vec::new();

    let _ = fingers.take(
        &mut root,
        &Input::Down {
            by: Finger::Pointer,
            x: alpha_pt.0,
            y: alpha_pt.1,
            keys: Modifiers::default(),
        },
        now,
        now,
        &mut told,
        &mut lifts,
    );
    let _ = fingers.take(
        &mut root,
        &Input::Moved {
            by: Finger::Pointer,
            x: beta_right_pt.0,
            y: beta_right_pt.1,
        },
        now,
        now,
        &mut told,
        &mut lifts,
    );
    assert!(told.contains(&TabMsg::Over(2)));

    // Apply the live reorder so Alpha moves from index 0 to index 1.
    let mut typesetter = meridian_text::Typesetter::default();
    let mut ids = Ids::default();
    root.update(
        build_tabs(&[("beta", "Beta"), ("alpha", "Alpha")]),
        &mut Vec::new(),
    );
    root.allocate(
        Place {
            x: 0.0,
            y: 0.0,
            width: 500.0,
            height: 50.0,
        },
        &mut typesetter,
    );
    unseen(&mut root, &mut typesetter, &mut ids);

    // Tear Alpha off vertically past TAB_TEAR_OFF_Y.
    let _ = fingers.take(
        &mut root,
        &Input::Moved {
            by: Finger::Pointer,
            x: beta_right_pt.0,
            y: bar_y + crate::lens::TAB_TEAR_OFF_Y + 20.0,
        },
        now,
        now,
        &mut told,
        &mut lifts,
    );
    assert_eq!(lifts.len(), 1, "crossing tear-off threshold must lift tab");
    assert_eq!(
        lifts[0].detach,
        Some(TabMsg::Detach(1)),
        "tear-off after live reorder must emit the updated index 1, not stale drag-start index 0"
    );
}
