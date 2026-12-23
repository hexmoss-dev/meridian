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
