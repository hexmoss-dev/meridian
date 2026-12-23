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
