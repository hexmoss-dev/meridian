use meridian_text::Typesetter;

use crate::{
    WidgetLayout,
    tree::{Node, Place, Shown},
    view::{Align, Insets, centered_row, empty, row},
};

fn allocate_at<M>(node: &mut Node<M>, width: f32, height: f32) {
    let mut typesetter = Typesetter::default();
    node.allocate(
        Place {
            x: 0.0,
            y: 0.0,
            width,
            height,
        },
        &mut typesetter,
    );
}

fn lane_geometry<M>(node: &Node<M>) -> [(f32, f32, bool); 3] {
    [0, 1, 2].map(|idx| {
        let child = &node.children[idx];
        (child.place.x, child.place.width, child.left_out)
    })
}

#[test]
fn dense_narrow_and_overflowing_three_lane_bars_produce_exact_geometry() {
    let pill = |ranks: &[u32]| {
        let items: Vec<_> = ranks
            .iter()
            .map(|&rank| {
                empty::<()>()
                    .min_size(30.0, 24.0)
                    .align(Align::Start, Align::Center)
                    .overflow_priority(rank)
            })
            .collect();
        crate::overlay![row(items).spacing(4.0).margin(Insets::x(4.0))].collapse_when_empty()
    };

    let start = crate::row![
        empty::<()>()
            .min_size(36.0, 24.0)
            .align(Align::Start, Align::Center),
        pill(&[0, 2]),
    ]
    .spacing(6.0)
    .align(Align::Start, Align::Center);
    let middle = empty::<()>()
        .min_size(90.0, 24.0)
        .align(Align::Center, Align::Center)
        .margin(Insets::x(8.0));
    let end = crate::row![
        pill(&[1]),
        empty::<()>()
            .min_size(36.0, 24.0)
            .align(Align::End, Align::Center),
    ]
    .spacing(6.0)
    .align(Align::End, Align::Center);

    // Start natural: 36 + 6 + (30 + 4 + 30 + 8) = 114; min after overflow: 36.
    // Middle natural: 90 + 16 = 106; min pill: 106.
    // End natural: (30 + 8) + 6 + 36 = 80; min after overflow: 36.
    let mut node = Node::new(centered_row(start, middle, end));

    // Wide bar: all items stay visible, middle centered at (400 - 106)/2 = 147.
    allocate_at(&mut node, 400.0, 32.0);
    assert_eq!(
        lane_geometry(&node),
        [
            (0.0, 114.0, false),
            (155.0, 90.0, false),
            (320.0, 80.0, false)
        ]
    );
    let Shown::Centred(fit) = &node.shown else {
        panic!("expected centred row");
    };
    assert_eq!(fit.middle_available, 400.0 - 36.0 - 36.0);
    assert_eq!(fit.middle_natural, 106.0);

    // Dense bar (260 px < 114 + 106 + 80 = 300): drops rank 0 (start: 34) -> 266 > 260,
    // then rank 1 (end pill collapses: -44) -> 222 <= 260; rank 2 stays visible.
    allocate_at(&mut node, 260.0, 32.0);
    assert!(node.children[2].children[0].left_out, "end pill collapsed");
    assert!(
        !node.children[0].children[1].left_out,
        "start pill retains rank 2 item"
    );
    assert_eq!(
        lane_geometry(&node),
        [
            (0.0, 80.0, false),
            (88.0, 90.0, false),
            (224.0, 36.0, false)
        ]
    );

    // Very narrow bar (140 px): all giving items drop, leaving 140 - 36 - 36 = 68 < 106 -> middle hides.
    allocate_at(&mut node, 140.0, 32.0);
    assert!(
        node.children[0].children[1].left_out,
        "start pill collapsed"
    );
    assert!(node.children[2].children[0].left_out, "end pill collapsed");
    assert_eq!(
        lane_geometry(&node),
        [(0.0, 36.0, false), (70.0, 0.0, true), (104.0, 36.0, false)]
    );

    // Re-expanding restores middle and all giving pills cleanly.
    allocate_at(&mut node, 400.0, 32.0);
    assert!(!node.children[0].children[1].left_out);
    assert!(!node.children[2].children[0].left_out);
    assert_eq!(
        lane_geometry(&node),
        [
            (0.0, 114.0, false),
            (155.0, 90.0, false),
            (320.0, 80.0, false)
        ]
    );
}

#[test]
fn centred_row_with_many_giving_children_preserves_overflow_order_across_resizes() {
    let start_items: Vec<_> = (0_u32..20)
        .map(|rank| {
            empty::<()>()
                .min_size(10.0, 20.0)
                .align(Align::Start, Align::Center)
                .overflow_priority(rank * 2)
        })
        .collect();
    let end_items: Vec<_> = (0_u32..20)
        .map(|rank| {
            empty::<()>()
                .min_size(10.0, 20.0)
                .align(Align::End, Align::Center)
                .overflow_priority(rank * 2 + 1)
        })
        .collect();
    let mut node = Node::new(centered_row(
        row(start_items).align(Align::Start, Align::Center),
        empty::<()>()
            .min_size(40.0, 20.0)
            .align(Align::Center, Align::Center),
        row(end_items).align(Align::End, Align::Center),
    ));

    allocate_at(&mut node, 500.0, 20.0);
    assert_eq!(
        lane_geometry(&node),
        [
            (0.0, 200.0, false),
            (230.0, 40.0, false),
            (300.0, 200.0, false)
        ]
    );

    // Shrinking to 140 px drops 30 of the 40 giving items (15 start, 15 end).
    allocate_at(&mut node, 140.0, 20.0);
    let visible_start = node.children[0]
        .children
        .iter()
        .filter(|child| !child.left_out)
        .count();
    let visible_end = node.children[2]
        .children
        .iter()
        .filter(|child| !child.left_out)
        .count();
    assert_eq!((visible_start, visible_end), (5, 5));
    assert_eq!(
        lane_geometry(&node),
        [(0.0, 50.0, false), (50.0, 40.0, false), (90.0, 50.0, false)]
    );

    // Expanding back restores all 40 giving items.
    allocate_at(&mut node, 500.0, 20.0);
    assert!(
        node.children[0]
            .children
            .iter()
            .all(|child| !child.left_out)
    );
    assert!(
        node.children[2]
            .children
            .iter()
            .all(|child| !child.left_out)
    );
}
