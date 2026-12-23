use super::*;
use crate::{
    geometry::Transform,
    outputs::{Mode, PhysicalProperties, Subpixel},
    workspaces::Workspaces,
};

fn output() -> Output {
    let output = Output::new(
        "ROW-1".to_owned(),
        PhysicalProperties {
            size: (0, 0).into(),
            subpixel: Subpixel::Unknown,
            make: String::new(),
            model: String::new(),
            serial_number: String::new(),
        },
    );
    let mode = Mode {
        size: (1000, 600).into(),
        refresh: 60_000,
    };
    output.change_current_state(Some(mode), Some(Transform::Normal), None, None);
    output
}

#[test]
fn every_card_shrinks_back_into_its_workspace_as_the_overview_closes() {
    let mut workspaces = Workspaces::default();
    workspaces.grow_to("", 2);
    let ids = workspaces.rows()[0].ids().to_vec();
    let card = Rectangle::new((150.0, 100.0).into(), (700.0, 420.0).into());
    // Switched to the second as the overview closes: the row is half
    // way there.
    let mut view = View::new(output(), ids.clone(), ids.len(), ids[1], card);
    view.offset = Animated::at(0.5);
    let now = Instant::now();
    let cards = view.cards(0.0, false, now);
    let frames: Vec<_> = cards.iter().map(|card| card.frame).collect();
    assert_eq!(
        frames,
        [
            Rectangle::new((-500.0, 0.0).into(), (1000.0, 600.0).into()),
            Rectangle::new((500.0, 0.0).into(), (1000.0, 600.0).into()),
        ],
        "closed, the workspaces are side by side as they slide"
    );
    let cards = view.cards(0.25, false, now);
    let (left, right) = (cards[0].frame, cards[1].frame);
    assert_eq!(
        left.size, right.size,
        "the card left grows as the one shown"
    );
    assert!((left.size.w - 925.0).abs() < 1e-9, "{left:?}");
    assert!((right.loc.x - left.loc.x - (925.0 + CARD_GAP * 0.25)).abs() < 1e-9);
}

#[test]
fn view_follows_anchors_on_a_surviving_workspace_when_old_active_is_pruned() {
    let mut workspaces = Workspaces::default();
    workspaces.grow_to("", 3);
    let ids = workspaces.rows()[0].ids().to_vec();
    let card = Rectangle::new((150.0, 100.0).into(), (700.0, 420.0).into());
    let now = Instant::now();

    // Old active was ids[1] (index 1); ids[1] is pruned while switching right to ids[2].
    let old = View::new(output(), ids.clone(), 3, ids[1], card);
    let mut next_right = View::new(output(), vec![ids[0], ids[2]], 2, ids[2], card);
    let shift_right = next_right.follows(&old, now, 1.0);
    assert!((shift_right - -1.0).abs() < 1e-9, "{shift_right}");
    // ids[2] was at +1.0 relative to old.offset(1.0); with next_right.offset starting at 0.0,
    // ids[2] (now index 1) stays at +1.0 without jumping.
    assert!((next_right.offset_at(now) - 0.0).abs() < 1e-9);

    // Same prune while switching left to ids[0]: ids[0] keeps index 0 -> shift is 0.0,
    // starting offset stays 1.0 so ids[0] remains at -1.0 and glides into view.
    let mut next_left = View::new(output(), vec![ids[0], ids[2]], 2, ids[0], card);
    let shift_left = next_left.follows(&old, now, 1.0);
    assert!((shift_left - 0.0).abs() < 1e-9, "{shift_left}");
    assert!((next_left.offset_at(now) - 1.0).abs() < 1e-9);

    // Stream stays stationary when an ordinary workspace before it is pruned.
    let stream = workspaces.add_stream("").unwrap();
    let with_stream = View::new(output(), vec![ids[0], ids[1], stream], 2, stream, card);
    let mut pruned_before_stream = View::new(output(), vec![ids[0], stream], 1, stream, card);
    let shift_stream = pruned_before_stream.follows(&with_stream, now, 1.0);
    assert!((shift_stream - -1.0).abs() < 1e-9, "{shift_stream}");
    assert!((pruned_before_stream.offset_at(now) - 1.0).abs() < 1e-9);
}
