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
    let mut view = View::new(output(), ids.clone(), ids[1], card);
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
