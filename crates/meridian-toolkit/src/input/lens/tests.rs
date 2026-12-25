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

#[test]
fn unmounting_tab_during_in_bar_drag_still_emits_refused_on_release() {
    let mut root = drawn(
        build_tabs(&[("alpha", "Alpha"), ("beta", "Beta")]),
        500.0,
        50.0,
    );
    let alpha_pt = {
        let (row, row_frame) = tab_row_slots(&root);
        let alpha = row_frame.of(&row.children[0]);
        (
            alpha.x + row.children[0].place.width / 2.0,
            alpha.y + row.children[0].place.height / 2.0,
        )
    };

    let mut fingers = Fingers::default();
    let now = Instant::now();
    let (mut told, mut lifts) = (Vec::new(), Vec::new());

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
            x: alpha_pt.0 + 24.0,
            y: alpha_pt.1,
        },
        now,
        now,
        &mut told,
        &mut lifts,
    );
    assert!(told.contains(&TabMsg::Drag(0, DragPhase::Began)));
    told.clear();

    // Unmount the entire tab bar while the drag is active.
    root.update(crate::empty(), &mut Vec::new());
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
    assert!(
        told.contains(&TabMsg::Drag(0, DragPhase::Refused)),
        "releasing an in-bar drag after unmount must still emit Refused: {told:?}"
    );
}

#[test]
fn torn_off_tab_stays_hidden_across_pointer_leave_until_carry_ends() {
    let mut root = drawn(
        build_tabs(&[("alpha", "Alpha"), ("beta", "Beta")]),
        500.0,
        50.0,
    );
    let (alpha_pt, bar_bottom) = {
        let (row, row_frame) = tab_row_slots(&root);
        let alpha = row_frame.of(&row.children[0]);
        (
            (
                alpha.x + row.children[0].place.width / 2.0,
                alpha.y + row.children[0].place.height / 2.0,
            ),
            alpha.y + row.children[0].place.height,
        )
    };

    let mut fingers = Fingers::default();
    let now = Instant::now();
    let (mut told, mut lifts) = (Vec::new(), Vec::new());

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
            x: alpha_pt.0 + 20.0,
            y: alpha_pt.1,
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
            x: alpha_pt.0 + 20.0,
            y: bar_bottom + crate::lens::TAB_TEAR_OFF_Y + 20.0,
        },
        now,
        now,
        &mut told,
        &mut lifts,
    );
    assert_eq!(lifts.len(), 1, "crossing tear-off threshold must lift tab");

    // wl_data_device::start_drag immediately delivers wl_pointer::leave while Carry stays active.
    let _ = fingers.take(&mut root, &Input::Left, now, now, &mut told, &mut lifts);
    fingers.mark(&mut root);
    let (row, _) = tab_row_slots(&root);
    assert!(
        row.children[0].touched.torn_off,
        "torn-off tab slot must stay hidden across Input::Left while carry is active"
    );

    // Once the Wayland carry finishes (Lift/Carrying dropped), torn_off clears.
    lifts.clear();
    fingers.mark(&mut root);
    let (row, _) = tab_row_slots(&root);
    assert!(
        !row.children[0].touched.torn_off,
        "torn-off tab slot must clear once the carry finishes"
    );
}

fn build_spaced_tabs(spacer_h: f32) -> crate::View<TabMsg> {
    use crate::WidgetLayout;

    let items = [
        TabItem::new("Very Long Document Title For Width").key("wide"),
        TabItem::new("B").key("narrow"),
    ];
    let bar = tab_bar_items(items, 0, TabMsg::Show, TabMsg::Close)
        .on_move(TabMsg::Drag, TabMsg::Over)
        .on_detach(TabMsg::Detach);
    crate::column![crate::empty().min_size(500.0, spacer_h), bar].into()
}

fn spaced_bar_row(root: &Node<TabMsg>) -> (&Node<TabMsg>, Frame) {
    let col_frame = Frame::SURFACE.of(root);
    let bar = &root.children[1];
    let bar_frame = col_frame.within_child(root, 1).of(bar);
    let scroll = &bar.children[0];
    let scroll_frame = bar_frame.within_child(bar, 0).of(scroll);
    let overlay = &scroll.children[0];
    let overlay_frame = scroll_frame.within_child(scroll, 0).of(overlay);
    let row = &overlay.children[0];
    (row, overlay_frame.within_child(overlay, 0).of(row))
}

#[test]
fn in_bar_drag_resolves_slots_by_tab_center() {
    let mut root = drawn(build_spaced_tabs(0.0), 500.0, 200.0);
    let (grab_pt, second_mid_x, first_w) = {
        let (row, row_frame) = spaced_bar_row(&root);
        let first = &row.children[0];
        let second = &row.children[1];
        let first_f = row_frame.of(first);
        let second_f = row_frame.of(second);
        (
            (
                first_f.x + first.place.width - 10.0,
                first_f.y + first.place.height / 2.0,
            ),
            second_f.x + second.place.width / 2.0,
            first.place.width,
        )
    };

    let mut fingers = Fingers::default();
    let now = Instant::now();
    let (mut told, mut lifts) = (Vec::new(), Vec::new());
    let _ = fingers.take(
        &mut root,
        &Input::Down {
            by: Finger::Pointer,
            x: grab_pt.0,
            y: grab_pt.1,
            keys: Modifiers::default(),
        },
        now,
        now,
        &mut told,
        &mut lifts,
    );
    // Grabbed near the first tab's right edge: raw pointer X crosses the second
    // tab's midpoint while the dragged tab's center is still far left of it.
    let _ = fingers.take(
        &mut root,
        &Input::Moved {
            by: Finger::Pointer,
            x: second_mid_x + 10.0,
            y: grab_pt.1,
        },
        now,
        now,
        &mut told,
        &mut lifts,
    );
    assert!(
        !told.contains(&TabMsg::Over(2)),
        "slot swap must follow dragged tab center, not raw pointer x: {told:?}"
    );

    let _ = fingers.take(
        &mut root,
        &Input::Moved {
            by: Finger::Pointer,
            x: second_mid_x + first_w / 2.0,
            y: grab_pt.1,
        },
        now,
        now,
        &mut told,
        &mut lifts,
    );
    assert!(
        told.contains(&TabMsg::Over(2)),
        "once dragged tab center crosses second tab midpoint, Over(2) must fire: {told:?}"
    );
}

#[test]
fn in_bar_drag_tear_off_reads_live_bar_y() {
    let mut root = drawn(build_spaced_tabs(0.0), 500.0, 200.0);
    let grab_pt = {
        let (row, row_frame) = spaced_bar_row(&root);
        let wide = &row.children[0];
        let wide_f = row_frame.of(wide);
        (
            wide_f.x + wide.place.width / 2.0,
            wide_f.y + wide.place.height / 2.0,
        )
    };

    let mut fingers = Fingers::default();
    let now = Instant::now();
    let (mut told, mut lifts) = (Vec::new(), Vec::new());
    let _ = fingers.take(
        &mut root,
        &Input::Down {
            by: Finger::Pointer,
            x: grab_pt.0,
            y: grab_pt.1,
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
            x: grab_pt.0 + 20.0,
            y: grab_pt.1,
        },
        now,
        now,
        &mut told,
        &mut lifts,
    );

    // Shift the tab bar down by 90 px mid-drag and move pointer inside the live bar Y.
    let mut typesetter = meridian_text::Typesetter::default();
    let mut ids = Ids::default();
    root.update(build_spaced_tabs(90.0), &mut Vec::new());
    root.allocate(
        Place {
            x: 0.0,
            y: 0.0,
            width: 500.0,
            height: 200.0,
        },
        &mut typesetter,
    );
    unseen(&mut root, &mut typesetter, &mut ids);
    let new_bar_mid_y = {
        let (row, row_frame) = spaced_bar_row(&root);
        row_frame.y + row.place.height / 2.0
    };
    let _ = fingers.take(
        &mut root,
        &Input::Moved {
            by: Finger::Pointer,
            x: grab_pt.0 + 20.0,
            y: new_bar_mid_y,
        },
        now,
        now,
        &mut told,
        &mut lifts,
    );
    assert!(
        lifts.is_empty(),
        "live bar_y from scroll_frame must prevent spurious tear-off when bar shifts down"
    );
}
