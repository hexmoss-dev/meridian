use meridian_text::Typesetter;

use super::*;
use crate::label;

#[test]
fn measure_cache_evicts_oldest_entry_in_fifo_order_at_cap() {
    let mut typesetter = Typesetter::default();
    let mut node = Node::<()>::new(
        label("one two three four five six seven eight nine ten")
            .wrap()
            .into(),
    );
    let widths = [80.0_f32, 120.0, 160.0, 200.0];
    let mut cached_160 = (0.0, 0.0);
    for width in widths {
        let got = node.measure(Axis::Down, Some(width), &mut typesetter);
        if (width - 160.0).abs() < f32::EPSILON {
            cached_160 = got;
        }
    }
    assert_eq!(node.measured.len(), MEASURES);
    let stored = |node: &Node<()>| -> Vec<Option<f32>> {
        node.measured
            .iter()
            .filter_map(|entry| match *entry {
                Measured::Size { for_size, .. } => Some(for_size),
                Measured::Baseline { .. } => None,
            })
            .collect()
    };
    assert_eq!(
        stored(&node),
        vec![Some(80.0), Some(120.0), Some(160.0), Some(200.0)]
    );

    let _ = node.measure(Axis::Down, Some(240.0), &mut typesetter);
    assert_eq!(node.measured.len(), MEASURES);
    assert_eq!(
        stored(&node),
        vec![Some(120.0), Some(160.0), Some(200.0), Some(240.0)]
    );

    let hit = node.measure(Axis::Down, Some(160.0), &mut typesetter);
    assert_eq!(hit, cached_160);
    assert_eq!(
        stored(&node),
        vec![Some(120.0), Some(160.0), Some(200.0), Some(240.0)]
    );
}

#[test]
fn expands_respects_holds_and_explicit_false_blocking_per_axis() {
    use crate::{WidgetLayout, view::empty};

    let plain = Node::<()>::new(crate::column![label("a"), empty()].into());
    assert!(!plain.expands(Axis::Across));
    assert!(!plain.expands(Axis::Down));

    let nested = Node::<()>::new(crate::column![crate::row![empty().expand_width()]].into());
    assert!(nested.expands(Axis::Across));
    assert!(!nested.expands(Axis::Down));

    let width_blocks_height =
        Node::<()>::new(crate::column![empty().expand()].expand_width().into());
    assert!(width_blocks_height.expands(Axis::Across));
    assert!(!width_blocks_height.expands(Axis::Down));

    let height_blocks_width =
        Node::<()>::new(crate::column![empty().expand()].expand_height().into());
    assert!(!height_blocks_width.expands(Axis::Across));
    assert!(height_blocks_width.expands(Axis::Down));

    let blocked = Node::<()>::new(crate::column![empty().expand()].no_expand().into());
    assert!(!blocked.expands(Axis::Across));
    assert!(!blocked.expands(Axis::Down));
}

fn assert_measure(got: (f32, f32), expected: (f32, f32)) {
    assert!(
        (got.0 - expected.0).abs() < f32::EPSILON && (got.1 - expected.1).abs() < f32::EPSILON,
        "got {got:?}, expected {expected:?}"
    );
}

#[test]
fn leave_out_overflow_omits_giving_way_from_least() {
    use crate::{WidgetLayout, view::empty};

    let mut typesetter = Typesetter::default();
    let mut measure_row =
        |view: crate::View<()>| Node::new(view).measure(Axis::Across, None, &mut typesetter);

    assert_measure(
        measure_row(
            crate::row![
                empty().min_size(100.0, 10.0),
                empty().min_size(50.0, 10.0).overflow_priority(1),
                empty().min_size(60.0, 10.0).overflow_priority(0),
            ]
            .spacing(8.0)
            .leave_out_overflow()
            .into(),
        ),
        (100.0, 226.0),
    );
    assert_measure(
        measure_row(
            crate::row![
                empty().min_size(100.0, 10.0),
                empty().min_size(40.0, 10.0),
                empty().min_size(60.0, 10.0).overflow_priority(0),
            ]
            .spacing(8.0)
            .leave_out_overflow()
            .into(),
        ),
        (148.0, 216.0),
    );
    assert_measure(
        measure_row(
            crate::row![
                empty().min_size(50.0, 10.0).overflow_priority(1),
                empty().min_size(60.0, 10.0).overflow_priority(0),
            ]
            .spacing(8.0)
            .leave_out_overflow()
            .into(),
        ),
        (0.0, 118.0),
    );
    assert_measure(
        measure_row(
            crate::row![
                empty().min_size(100.0, 10.0),
                empty().min_size(50.0, 10.0).overflow_priority(0),
            ]
            .spacing(8.0)
            .into(),
        ),
        (158.0, 158.0),
    );
}

#[test]
fn leave_out_overflow_homogeneous_omits_giving_way_from_least() {
    use crate::{WidgetLayout, view::empty};

    let mut typesetter = Typesetter::default();
    let mut measure_row =
        |view: crate::View<()>| Node::new(view).measure(Axis::Across, None, &mut typesetter);

    assert_measure(
        measure_row(
            crate::row![
                empty().min_size(40.0, 10.0),
                empty().min_size(60.0, 10.0),
                empty().min_size(80.0, 10.0).overflow_priority(0),
            ]
            .spacing(6.0)
            .homogeneous()
            .leave_out_overflow()
            .into(),
        ),
        (126.0, 252.0),
    );
    assert_measure(
        measure_row(
            crate::row![
                empty().min_size(40.0, 10.0).overflow_priority(1),
                empty().min_size(80.0, 10.0).overflow_priority(0),
            ]
            .spacing(6.0)
            .homogeneous()
            .leave_out_overflow()
            .into(),
        ),
        (0.0, 166.0),
    );
}

#[test]
fn leave_out_overflow_expanding_row_shrinks_beside_sibling() {
    use crate::{WidgetLayout, tree::Place, view::empty};

    let inner = crate::row![
        empty::<()>().min_size(100.0, 20.0).expand_width(),
        empty().min_size(50.0, 20.0).overflow_priority(1),
        empty().min_size(50.0, 20.0).overflow_priority(1),
    ]
    .spacing(2.0)
    .leave_out_overflow()
    .expand_width();
    let mut outer = Node::new(crate::row![inner, empty().min_size(200.0, 20.0)].into());
    let mut typesetter = Typesetter::default();
    let mut layout_at = |width: f32| {
        outer.allocate(
            Place {
                x: 0.0,
                y: 0.0,
                width,
                height: 20.0,
            },
            &mut typesetter,
        );
        let shown: Vec<bool> = outer.children[0]
            .children
            .iter()
            .map(|child| !child.left_out)
            .collect();
        (
            outer.children[0].place.width,
            outer.children[1].place.width,
            shown,
        )
    };

    let (pane, sibling, shown) = layout_at(450.0);
    assert_measure((pane, sibling), (250.0, 200.0));
    assert_eq!(shown, [true, true, true]);

    let (pane, sibling, shown) = layout_at(360.0);
    assert_measure((pane, sibling), (160.0, 200.0));
    assert_eq!(shown, [true, true, false]);

    let (pane, sibling, shown) = layout_at(320.0);
    assert_measure((pane, sibling), (120.0, 200.0));
    assert_eq!(shown, [true, false, false]);

    let (pane, sibling, shown) = layout_at(450.0);
    assert_measure((pane, sibling), (250.0, 200.0));
    assert_eq!(shown, [true, true, true]);
}
