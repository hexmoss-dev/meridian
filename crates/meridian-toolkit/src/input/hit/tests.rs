use super::*;
use crate::{
    Widget, WidgetInput, WidgetLayout,
    draw::drawn,
    view::{View, empty, label},
};

#[test]
fn solid_skips_non_solid_subtrees_and_finds_nested_solid_nodes() {
    let plain: Node<()> = drawn(crate::column![label("a"), empty()], 200.0, 100.0);
    assert!(!plain.holds.solid);
    let mut found = Vec::new();
    solid(&plain, Frame::SURFACE, &mut found);
    assert_eq!(found, []);

    let nested: View<()> = crate::column![
        empty().min_size(200.0, 20.0),
        crate::row![
            empty().min_size(30.0, 40.0),
            empty().min_size(50.0, 40.0).input_region(),
        ],
    ]
    .into();
    let root = drawn(nested, 200.0, 100.0);
    assert!(root.holds.solid);
    assert!(!root.children[0].holds.solid);
    assert!(root.children[1].holds.solid);
    solid(&root, Frame::SURFACE, &mut found);
    assert_eq!(found, vec![(30, 20, 50, 40)]);
}

#[test]
fn node_index_accelerates_lookups_and_handles_mutations_scrollbars_and_hidden_stacks() {
    use meridian_style::{Choices, Style};

    use crate::view::{scroll, stack};

    let make_view = |page: usize, reversed: bool| -> View<()> {
        let items: Vec<View<()>> = if reversed {
            vec![
                empty().min_size(180.0, 120.0).key("b").on_long_press(()),
                empty().min_size(180.0, 120.0).key("a"),
            ]
        } else {
            vec![
                empty().min_size(180.0, 120.0).key("a"),
                empty().min_size(180.0, 120.0).key("b").on_long_press(()),
            ]
        };
        let scroller_view = scroll(Axis::Down, crate::column![..items])
            .min_size(200.0, 100.0)
            .key(0_usize);
        stack(
            page,
            crate::views![scroller_view, label("Hidden").key(1_usize)],
        )
        .into()
    };

    let mut root = drawn(make_view(0, false), 200.0, 100.0);
    assert!(root.sent.index.as_ref().is_some_and(|idx| idx.valid));

    let scroll_node = &root.children[0];
    let scroll_id = id_of(scroll_node).expect("scroll id");
    let item_a_id = id_of(&scroll_node.children[0].children[0]).expect("item a id");
    let item_b_id = id_of(&scroll_node.children[0].children[1]).expect("item b id");

    assert_eq!(
        find(&root, item_b_id, Frame::SURFACE).map(|(n, _)| id_of(n)),
        Some(Some(item_b_id))
    );
    assert_eq!(
        find_mut(&mut root, item_b_id, Frame::SURFACE).map(|(n, _)| id_of(n)),
        Some(Some(item_b_id))
    );
    assert_eq!(scroller(&root, item_b_id), Some((scroll_id, Axis::Down)));
    assert_eq!(holder(&root, item_b_id), Some(item_b_id));

    // Scrollbar short-circuit: point away from bar returns None, point on bar finds scroll_id.
    assert_eq!(bar_at(&root, (40.0, 40.0), false), None);
    assert_eq!(bar_at(&root, (196.0, 20.0), false), Some(scroll_id));

    // Focus path lookup respects shown stack branch.
    {
        let mut path = Vec::new();
        assert_eq!(holding_indexed(&root, item_a_id, &mut path), Some(true));
        assert_eq!(path.last().and_then(|n| id_of(n)), Some(item_a_id));
    }

    // Switching stack page hides item_a without losing index consistency.
    root.update(
        make_view(1, false).styled_in(&Style::new(Choices::default())),
        &mut Vec::new(),
    );
    let mut path = Vec::new();
    assert_eq!(holding_indexed(&root, item_a_id, &mut path), Some(false));
    assert!(path.is_empty());
    drop(path);

    // Reordering children invalidates index and keeps lookups exact before next draw.
    root.update(
        make_view(0, true).styled_in(&Style::new(Choices::default())),
        &mut Vec::new(),
    );
    assert!(!root.sent.index.as_ref().is_some_and(|idx| idx.valid));
    assert_eq!(
        find(&root, item_b_id, Frame::SURFACE).map(|(n, _)| id_of(n)),
        Some(Some(item_b_id))
    );
    assert_eq!(
        find_mut(&mut root, item_a_id, Frame::SURFACE).map(|(n, _)| id_of(n)),
        Some(Some(item_a_id))
    );

    // Self-verification fallback catches unnotified child swaps safely.
    root.rebuild_index();
    root.children[0].children[0].children.swap(0, 1);
    assert_eq!(
        find(&root, item_b_id, Frame::SURFACE).map(|(n, _)| id_of(n)),
        Some(Some(item_b_id))
    );
    assert_eq!(
        find_mut(&mut root, item_a_id, Frame::SURFACE).map(|(n, _)| id_of(n)),
        Some(Some(item_a_id))
    );
}

#[test]
fn minimum_touch_target_expands_small_primitives_without_changing_pointer_bounds() {
    use crate::{
        Align,
        button::icon_button,
        controls::{check, radio, switch},
        reorder::drag_handle,
        view::Insets,
    };

    let view: View<&'static str> = crate::column![
        icon_button("list-add-symbolic", "Add")
            .small()
            .on_press("btn")
            .key("btn"),
        radio(false).on_press("radio").key("radio"),
        check(false).on_press("check").key("check"),
        switch(false).on_press("switch").key("switch"),
        drag_handle().key("handle"),
    ]
    .spacing(30.0)
    .margin(Insets::all(24.0))
    .align(Align::Start, Align::Start)
    .into();
    let root = drawn(view, 240.0, 360.0);

    for key_name in ["btn", "radio", "check", "switch"] {
        let center =
            keyed_center(&root, Frame::SURFACE, crate::view::Key::of(key_name)).expect(key_name);
        let id = pressable_for(&root, center, false).expect(key_name);
        let (node, frame) = find(&root, id, Frame::SURFACE).expect(key_name);
        // Point 18 px above center (inside 44 px touch target, outside <= 28 px visual box).
        let slop_pt = (center.0, center.1 - 18.0);
        assert!(
            slop_pt.1 < frame.y,
            "{key_name}: expected slop point above visual top {}",
            frame.y
        );
        assert_eq!(
            pressable_for(&root, slop_pt, false),
            None,
            "{key_name}: pointer hit-testing must keep visual height {}",
            node.place.height
        );
        assert_eq!(
            pressable_for(&root, slop_pt, true),
            Some(id),
            "{key_name}: touch hit-testing must enforce 44x44 minimum target"
        );
    }

    let handle_center =
        keyed_center(&root, Frame::SURFACE, crate::view::Key::of("handle")).expect("handle");
    let handle_id = handle_under(&root, handle_center, false).expect("handle id");
    let handle_slop = (handle_center.0, handle_center.1 - 18.0);
    assert_eq!(handle_under(&root, handle_slop, false), None);
    assert_eq!(handle_under(&root, handle_slop, true), Some(handle_id));
}

#[test]
fn adjacent_sibling_touch_slop_splits_gap_at_midpoint() {
    use crate::{Align, button::icon_button, view::Insets};

    // Two 28x28 small buttons separated by an 8 px gap (0..28 and 36..64).
    // Each expands to 44x44 on touch (+8 px per side), overlapping across the 8 px gap.
    let view: View<&'static str> = crate::row![
        icon_button("go-previous-symbolic", "Prev")
            .small()
            .on_press("left")
            .key("left"),
        icon_button("go-next-symbolic", "Next")
            .small()
            .on_press("right")
            .key("right"),
    ]
    .spacing(8.0)
    .margin(Insets::all(24.0))
    .align(Align::Start, Align::Start)
    .into();
    let root = drawn(view, 200.0, 100.0);

    let left_center =
        keyed_center(&root, Frame::SURFACE, crate::view::Key::of("left")).expect("left");
    let right_center =
        keyed_center(&root, Frame::SURFACE, crate::view::Key::of("right")).expect("right");
    let left_id = pressable_for(&root, left_center, true).expect("left id");
    let right_id = pressable_for(&root, right_center, true).expect("right id");
    let (_, left_frame) = find(&root, left_id, Frame::SURFACE).expect("left frame");
    let (_, right_frame) = find(&root, right_id, Frame::SURFACE).expect("right frame");

    // 2 px right of left button (6 px left of right button): must hit left, never stolen by right.
    let nearer_left = (left_frame.x + 28.0 + 2.0, left_center.1);
    assert_eq!(pressable_for(&root, nearer_left, true), Some(left_id));

    // 2 px left of right button (6 px right of left button): must hit right.
    let nearer_right = (right_frame.x - 2.0, right_center.1);
    assert_eq!(pressable_for(&root, nearer_right, true), Some(right_id));

    // Direct touch on left button's right edge must never be stolen by right button's slop.
    let inside_left = (left_frame.x + 27.0, left_center.1);
    assert_eq!(pressable_for(&root, inside_left, true), Some(left_id));
}
