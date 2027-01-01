use meridian_motion::Spring;
use meridian_style::{Choices, Style};
use meridian_text::Typesetter;

use super::Shown;
use crate::{
    Axis, View, WidgetLayout, WidgetMotion, draw::drawn, entry, input::id_of, label, lazy_list,
    scroll,
};

fn entry_list(count: usize) -> View<()> {
    scroll(
        Axis::Down,
        lazy_list(count, 40.0, |at| {
            entry(&format!("Row {at}")).min_size(0.0, 40.0)
        }),
    )
    .into()
}

#[test]
fn lazy_list_update_reuses_live_rows_and_preserves_state() {
    let style = Style::new(Choices::default());
    let mut root = drawn(entry_list(20), 200.0, 120.0);
    let row_id = id_of(&root.children[0].children[0]).expect("first row is drawn");
    root.children[0].children[0].touched.focused = true;
    root.children[0].children[0].touched.hovered = true;
    if let Shown::Entry(field) = &mut root.children[0].children[0].shown {
        field.select_all();
    } else {
        unreachable!("first row is an entry");
    }

    let mut gone = Vec::new();
    root.update(entry_list(21).styled_in(&style), &mut gone);
    assert!(
        gone.is_empty(),
        "updating a lazy list must not move live rows into gone"
    );
    assert!(
        !root.children[0].children.is_empty(),
        "live rows must remain until layout reconciles them"
    );

    let mut typesetter = Typesetter::default();
    root.allocate_root(root.place, &mut typesetter);
    let row0 = &root.children[0].children[0];
    assert_eq!(
        id_of(row0),
        Some(row_id),
        "live row node must be reused across update"
    );
    assert!(row0.touched.focused, "reused row must keep focus state");
    assert!(row0.touched.hovered, "reused row must keep hover state");
    let Shown::Entry(field) = &row0.shown else {
        unreachable!("first row is an entry");
    };
    assert_eq!(
        field.selection(),
        0..5,
        "reused entry row must keep selection"
    );
}

#[test]
fn replacing_container_with_lazy_list_moves_previous_children_to_gone() {
    let style = Style::new(Choices::default());
    let old: View<()> = crate::column![
        label("Old 1").fade_transition(Spring::SMOOTH),
        label("Old 2"),
    ]
    .into();
    let mut root = drawn(old, 200.0, 120.0);
    assert_eq!(root.children.len(), 2);

    let replacement: View<()> =
        lazy_list(4, 40.0, |at| label(format!("Row {at}")).min_size(0.0, 40.0)).into();
    let mut gone = Vec::new();
    root.update(replacement.styled_in(&style), &mut gone);
    assert_eq!(
        gone.len(),
        2,
        "previous container children must move directly to gone"
    );
    assert!(
        root.children.is_empty(),
        "previous container children must be cleared"
    );
    assert!(
        root.departing.is_empty(),
        "replaced container children must not linger in departing"
    );
    assert!(
        root.sent.drawn_from.is_none(),
        "replacing into a lazy list must invalidate draw cache"
    );
}

#[test]
fn rotated_live_frame_aspect_stays_stable_across_sync_and_update() {
    use meridian_canvas::Transform;

    use crate::{
        image::FrameSink,
        view::{FrameFit, Pictured, frame_sink_with},
    };

    let sink = FrameSink::headless();
    let initial = vec![0_u8; 40 * 20 * 4];
    assert!(sink.update_pixels(40, 20, 40 * 4, &initial));

    let make_view = || -> View<()> {
        frame_sink_with(&sink, FrameFit::Contain, Transform::_90).aspect_fit(200.0, 200.0)
    };

    let style = Style::new(Choices::default());
    let mut root = drawn(make_view().styled_in(&style), 200.0, 200.0);
    let mut gone = Vec::new();
    root.update(make_view().styled_in(&style), &mut gone);

    assert!(
        !root.sync_live_aspect(),
        "sync_live_aspect must not flip measured size on a 90-degree rotated FrameSink"
    );
    assert!(
        !root.update(make_view().styled_in(&style), &mut gone),
        "subsequent update must not invalidate layout after sync_live_aspect"
    );

    let resized = vec![0_u8; 60 * 30 * 4];
    assert!(sink.update_pixels(60, 30, 60 * 4, &resized));
    assert!(
        root.sync_live_aspect(),
        "sync_live_aspect must detect genuine FrameSink size changes"
    );
    assert!(
        matches!(
            root.shown,
            Shown::Picture(Pictured::Live {
                measured: Some((30, 60)),
                ..
            })
        ),
        "sync_live_aspect must store axis-swapped dimensions for 90-degree transform"
    );
    assert!(
        !root.update(make_view().styled_in(&style), &mut gone),
        "update after resized sync_live_aspect must see matching swapped dimensions"
    );
}

#[test]
fn update_lazy_list_preserves_known_average_without_rescan() {
    let style = Style::new(Choices::default());
    let make_view = |count: usize| -> View<()> {
        lazy_list(count, 40.0, |at| {
            label(format!("Row {at}")).min_size(0.0, 40.0)
        })
        .into()
    };
    let mut root = crate::tree::Node::new(make_view(10).styled_in(&style));
    let Shown::LazyList(ref mut lazy) = root.shown else {
        panic!("expected lazy list");
    };
    lazy.set_height(0, 50.0);
    lazy.set_height(1, 70.0);
    assert_eq!(lazy.known_count, 2);
    assert!((lazy.known_sum - 120.0).abs() < 1e-3);
    let calls_before = lazy.recompute_calls;

    let mut gone = Vec::new();
    root.update(make_view(10).styled_in(&style), &mut gone);
    let Shown::LazyList(ref lazy) = root.shown else {
        panic!("expected lazy list");
    };
    assert_eq!(lazy.known_count, 2);
    assert!((lazy.known_sum - 120.0).abs() < 1e-3);
    assert_eq!(
        lazy.recompute_calls, calls_before,
        "unchanged or grown lazy list must preserve known_sum/known_count without rescanning"
    );

    root.update(make_view(12).styled_in(&style), &mut gone);
    let Shown::LazyList(ref lazy) = root.shown else {
        panic!("expected lazy list");
    };
    assert_eq!(lazy.known_count, 2);
    assert!((lazy.known_sum - 120.0).abs() < 1e-3);
    assert_eq!(
        lazy.recompute_calls, calls_before,
        "growing lazy list must not rescan known heights"
    );

    root.update(make_view(1).styled_in(&style), &mut gone);
    let Shown::LazyList(ref lazy) = root.shown else {
        panic!("expected lazy list");
    };
    assert_eq!(lazy.known_count, 1);
    assert!((lazy.known_sum - 50.0).abs() < 1e-3);
    assert_eq!(
        lazy.recompute_calls,
        calls_before + 1,
        "shrinking lazy list past measured rows must recompute known heights"
    );
}

#[test]
fn remounting_keyed_fade_child_prunes_departing_entry_and_avoids_duplicate_group() {
    use crate::{
        Widget,
        draw::{Ids, redraw_in_style},
        tree::{Node, Place},
        view::Key,
    };

    let style = Style::new(Choices::default());
    let place = Place {
        x: 0.0,
        y: 0.0,
        width: 240.0,
        height: 40.0,
    };
    let make_row = |show_clear: bool, show_other: bool| -> View<()> {
        let clear = show_clear.then(|| label("x").fade_transition(Spring::QUICK).key("clear"));
        let other = show_other.then(|| label("o").fade_transition(Spring::QUICK).key("other"));
        crate::row![label("field").key("field"), ..clear, ..other].into()
    };

    let mut typesetter = Typesetter::default();
    let mut ids = Ids::default();
    let mut root = Node::new(make_row(true, true).styled_in(&style));
    root.allocate(place, &mut typesetter);
    redraw_in_style(&mut root, &style, &mut typesetter, &mut ids);
    assert_eq!(root.children.len(), 3);
    assert!(root.departing.is_empty());
    assert_eq!(root.sent.children.len(), 3);

    // Unmount both keyed fade children so both enter `departing`.
    let mut gone = Vec::new();
    root.update(make_row(false, false).styled_in(&style), &mut gone);
    assert!(gone.is_empty());
    assert_eq!(root.children.len(), 1);
    assert_eq!(root.departing.len(), 2);

    // Remount "clear" before Spring::QUICK finishes; only "clear" is pruned to `gone`.
    root.update(make_row(true, false).styled_in(&style), &mut gone);
    assert_eq!(root.children.len(), 2);
    assert!(
        !root
            .departing
            .iter()
            .any(|dep| dep.node.key == Some(Key::of("clear"))),
        "remounting keyed child must prune matching departing entry"
    );
    assert_eq!(
        root.departing.len(),
        1,
        "unrelated departing sibling must continue fading out"
    );
    assert_eq!(root.departing[0].node.key, Some(Key::of("other")));
    assert_eq!(gone.len(), 1);
    assert_eq!(gone[0].key, Some(Key::of("clear")));

    // Canvas must emit only the 2 live children + 1 unrelated departing sibling (no duplicate "clear").
    root.allocate(place, &mut typesetter);
    redraw_in_style(&mut root, &style, &mut typesetter, &mut ids);
    assert_eq!(
        root.sent.children.len(),
        3,
        "canvas must not emit a duplicate group for remounted keyed child"
    );
}

#[test]
fn matched_handles_empty_and_single_child_cases() {
    use super::matching::matched;
    use crate::{Widget, empty, tree::Node};

    let node_unkeyed_a: Node<()> = Node::new(label("a").into());
    let node_keyed_a: Node<()> = Node::new(label("a").key("k1").into());

    assert_eq!(matched::<()>(&[], &[]), Vec::<Option<usize>>::new());
    assert_eq!(
        matched::<()>(&[Node::new(label("old").into())], &[]),
        Vec::<Option<usize>>::new()
    );
    assert_eq!(
        matched::<()>(&[], &[label("v1").into(), label("v2").into()]),
        [None, None]
    );

    // Single unkeyed child matches same sort regardless of call site.
    assert_eq!(
        matched::<()>(&[node_unkeyed_a], &[label("b").into()]),
        [Some(0)]
    );
    // Single unkeyed child does not match a different sort or a keyed view.
    assert_eq!(
        matched::<()>(&[Node::new(label("a").into())], &[empty()]),
        [None]
    );
    assert_eq!(
        matched::<()>(
            &[Node::new(label("a").into())],
            &[label("b").key("k1").into()]
        ),
        [None]
    );

    // Single keyed child matches only equal key and equal sort.
    assert_eq!(
        matched::<()>(&[node_keyed_a], &[label("b").key("k1").into()]),
        [Some(0)]
    );
    assert_eq!(
        matched::<()>(
            &[Node::new(label("a").key("k1").into())],
            &[label("b").key("k2").into()]
        ),
        [None]
    );
    assert_eq!(
        matched::<()>(
            &[Node::new(label("a").key("k1").into())],
            &[empty().key("k1")]
        ),
        [None]
    );
    assert_eq!(
        matched::<()>(
            &[Node::new(label("a").key("k1").into())],
            &[label("b").into()]
        ),
        [None]
    );
}

#[test]
fn matched_preserves_unique_keys_duplicate_fifo_and_unkeyed_sites() {
    use super::matching::matched;
    use crate::{Widget, empty, tree::Node};

    fn make_site_a(text: &str) -> View<()> {
        label(text).into()
    }
    fn make_site_b(text: &str) -> View<()> {
        label(text).into()
    }
    fn make_site_c(text: &str) -> View<()> {
        label(text).into()
    }

    // Both <= 16 (linear keyed scan), 17..=64 (inline bitset + HashMap), and > 64 (Vec claimed + HashMap).
    for count in [6_usize, 24_usize, 80_usize] {
        // Unique keys reversed.
        let nodes: Vec<Node<()>> = (0..count)
            .map(|i| Node::new(label(format!("n{i}")).key(i).into()))
            .collect();
        let views: Vec<View<()>> = (0..count)
            .rev()
            .map(|i| label(format!("v{i}")).key(i).into())
            .collect();
        let expected: Vec<Option<usize>> = (0..count).rev().map(Some).collect();
        assert_eq!(
            matched(&nodes, &views),
            expected,
            "reversed unique keys ({count})"
        );

        // Duplicate keys pop strictly FIFO, and same key with a different sort stays distinct.
        let mut dup_nodes: Vec<Node<()>> = Vec::with_capacity(count);
        dup_nodes.push(Node::new(label("dup0").key("dup").into()));
        dup_nodes.push(Node::new(empty().key("dup")));
        dup_nodes.push(Node::new(label("dup2").key("dup").into()));
        dup_nodes.push(Node::new(label("dup3").key("dup").into()));
        for i in 4..count {
            dup_nodes.push(Node::new(label(format!("pad{i}")).key(i).into()));
        }
        let dup_views = vec![
            label("first").key("dup").into(),
            empty().key("dup"),
            label("second").key("dup").into(),
            label("third").key("dup").into(),
            label("fourth").key("dup").into(),
        ];
        assert_eq!(
            matched(&dup_nodes, &dup_views),
            vec![Some(0), Some(1), Some(2), Some(3), None],
            "duplicate key FIFO and sort separation ({count})"
        );
    }

    // Unkeyed views match FIFO by call site, with positional fallback only for unclaimed unkeyed nodes.
    let nodes = vec![
        Node::new(make_site_a("a0")),
        Node::new(make_site_b("b0")),
        Node::new(make_site_a("a1")),
        Node::new(make_site_b("b1")),
    ];
    let views = vec![
        make_site_c("fallback_for_0_not_taken_because_site_a_claims_0"),
        make_site_a("claims_0"),
        make_site_a("claims_2"),
        make_site_c("fallback_for_3_unclaimed"),
        make_site_b("claims_1"),
    ];
    assert_eq!(
        matched(&nodes, &views),
        vec![None, Some(0), Some(2), Some(3), Some(1)]
    );
}

#[test]
fn non_aspect_fit_live_picture_dirties_on_image_id_replacement_without_rebuild() {
    use meridian_canvas::{Edit, ImageId, NodeData, Transform};

    use crate::{
        draw::{Ids, redraw_in_style},
        image::FrameSink,
        tree::{Node, Place},
    };

    let sink = FrameSink::headless();
    sink.set_test_frame(ImageId(1), (64, 32), Transform::Normal);

    let make_view = || -> View<()> {
        crate::column![
            label("Header"),
            crate::frame_sink(&sink).min_size(100.0, 100.0),
        ]
        .into()
    };

    let style = Style::new(Choices::default());
    let mut typesetter = Typesetter::default();
    let mut ids = Ids::default();
    let place = Place {
        x: 0.0,
        y: 0.0,
        width: 200.0,
        height: 200.0,
    };

    let mut root = Node::new(make_view().styled_in(&style));
    assert!(
        root.holds.live_aspect,
        "non-aspect_fit Pictured::Live must propagate live sync flag to root"
    );
    root.allocate_root(place, &mut typesetter);
    redraw_in_style(&mut root, &style, &mut typesetter, &mut ids);

    let sent_id = |node: &Node<()>| -> Option<ImageId> {
        node.sent.content.first().and_then(|(_, data)| match data {
            NodeData::Image(img) => Some(img.image),
            _ => None,
        })
    };
    assert_eq!(sent_id(&root.children[1]), Some(ImageId(1)));
    assert!(
        !root.sync_live_aspect(),
        "unchanged live picture must not spuriously dirty"
    );

    // Simulate a clean subtree before an out-of-band ImageId replacement (no App::body rebuild).
    root.sent.subtree_clean = true;
    root.children[1].sent.subtree_clean = true;
    sink.set_test_frame(ImageId(2), (64, 32), Transform::Normal);

    assert!(
        root.sync_live_aspect(),
        "sync_live_aspect must detect ImageId replacement on non-aspect_fit Pictured::Live"
    );
    assert!(
        !root.sent.subtree_clean && !root.children[1].sent.subtree_clean,
        "ImageId replacement must clear subtree_clean on the live node and its ancestors"
    );

    let edits = redraw_in_style(&mut root, &style, &mut typesetter, &mut ids);
    assert!(
        edits.iter().any(|edit| matches!(
            edit,
            Edit::Node {
                node: NodeData::Image(img),
                ..
            } if img.image == ImageId(2)
        )),
        "redraw must describe replacement ImageId(2) to the canvas: {edits:?}"
    );
    assert_eq!(sent_id(&root.children[1]), Some(ImageId(2)));
    assert!(
        !root.sync_live_aspect(),
        "synced replacement ImageId must settle cleanly"
    );

    // Also verify update_live_picture dirties when App::body() rebuilds with the same Rc<FrameSink>.
    root.sent.subtree_clean = true;
    root.children[1].sent.subtree_clean = true;
    sink.set_test_frame(ImageId(3), (64, 32), Transform::Normal);
    let mut gone = Vec::new();
    root.update(make_view().styled_in(&style), &mut gone);
    assert!(
        !root.sent.subtree_clean && !root.children[1].sent.subtree_clean,
        "update_live_picture must clear subtree_clean when ImageId changed on the same FrameSink"
    );
}

#[test]
fn per_frame_transform_axis_swap_relayouts_and_composes_without_rebuild() {
    use meridian_canvas::{ImageId, NodeData, Transform};

    use crate::{
        draw::{Ids, redraw_in_style},
        image::FrameSink,
        tree::{Node, Place},
        view::{FrameFit, frame_sink_with},
    };

    let sink = FrameSink::headless();
    sink.set_test_frame(ImageId(10), (400, 200), Transform::Normal);

    let style = Style::new(Choices::default());
    let mut typesetter = Typesetter::default();
    let mut ids = Ids::default();
    let bounds = Place {
        x: 0.0,
        y: 0.0,
        width: 200.0,
        height: 200.0,
    };

    // View-level Flipped composed with per-frame rotation: Normal -> Flipped, _90 -> Flipped90, _270 -> Flipped270.
    let view: View<()> = frame_sink_with(&sink, FrameFit::Contain, Transform::Flipped)
        .aspect_fit(200.0, 200.0)
        .align(crate::Align::Start, crate::Align::Start)
        .styled_in(&style);
    let mut root = Node::new(view);
    root.allocate_root(bounds, &mut typesetter);
    redraw_in_style(&mut root, &style, &mut typesetter, &mut ids);

    let sent_transform = |node: &Node<()>| -> Option<Transform> {
        node.sent.content.first().and_then(|(_, data)| match data {
            NodeData::Image(img) => Some(img.transform),
            _ => None,
        })
    };
    assert!((root.place.width - 200.0).abs() <= 0.5);
    assert!((root.place.height - 100.0).abs() <= 0.5);
    assert_eq!(sent_transform(&root), Some(Transform::Flipped));

    // Rotate per-frame to _90 without rebuilding App::body(): aspect swaps to portrait 100x200.
    root.sent.subtree_clean = true;
    sink.set_test_frame(ImageId(10), (400, 200), Transform::_90);
    root.allocate_root(bounds, &mut typesetter);
    assert!(!root.sent.subtree_clean);
    assert!(
        (root.place.width - 100.0).abs() <= 0.5 && (root.place.height - 200.0).abs() <= 0.5,
        "90-degree per-frame rotation must relayout to portrait: {:?}",
        root.place
    );
    redraw_in_style(&mut root, &style, &mut typesetter, &mut ids);
    assert_eq!(sent_transform(&root), Some(Transform::Flipped90));

    // Rotate per-frame to _270 (same portrait aspect, different orientation): keeps layout, dirties draw.
    root.sent.subtree_clean = true;
    let laid_before = root.laid_in;
    sink.set_test_frame(ImageId(10), (400, 200), Transform::_270);
    assert!(root.sync_live_aspect());
    assert_eq!(
        root.laid_in, laid_before,
        "same oriented aspect ratio must keep cached layout"
    );
    assert!(
        !root.sent.subtree_clean,
        "non-axis-swapping transform change must still dirty draw"
    );
    redraw_in_style(&mut root, &style, &mut typesetter, &mut ids);
    assert_eq!(sent_transform(&root), Some(Transform::Flipped270));

    // Return to Transform::Normal: relayouts back to landscape 200x100.
    sink.set_test_frame(ImageId(10), (400, 200), Transform::Normal);
    root.allocate_root(bounds, &mut typesetter);
    assert!(
        (root.place.width - 200.0).abs() <= 0.5 && (root.place.height - 100.0).abs() <= 0.5,
        "resetting per-frame transform must relayout back to landscape: {:?}",
        root.place
    );
    redraw_in_style(&mut root, &style, &mut typesetter, &mut ids);
    assert_eq!(sent_transform(&root), Some(Transform::Flipped));
}
