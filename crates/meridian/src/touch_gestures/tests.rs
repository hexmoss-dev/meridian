use super::*;

#[test]
fn a_finger_is_on_the_top_edge_within_its_band() {
    let area = Rectangle::new((0.0, 100.0).into(), (800.0, 600.0).into());
    assert!(on_edge(area, Edge::Top, (400.0, 105.0).into()));
    assert!(!on_edge(area, Edge::Top, (400.0, 140.0).into()));
    assert!(!on_edge(area, Edge::Top, (400.0, 95.0).into()));
}

#[test]
fn a_finger_is_on_the_bottom_edge_within_its_band() {
    let area = Rectangle::new((0.0, 0.0).into(), (800.0, 600.0).into());
    assert!(on_edge(area, Edge::Bottom, (400.0, 595.0).into()));
    assert!(!on_edge(area, Edge::Bottom, (400.0, 560.0).into()));
    assert!(!on_edge(area, Edge::Bottom, (400.0, 5.0).into()));
}

#[test]
fn a_finger_on_a_side_goes_away_from_it_across() {
    let area = Rectangle::new((100.0, 0.0).into(), (800.0, 600.0).into());
    assert!(on_edge(area, Edge::Left, (105.0, 300.0).into()));
    assert!(on_edge(area, Edge::Right, (895.0, 300.0).into()));
    assert!(!on_edge(area, Edge::Right, (105.0, 300.0).into()));
    let start = (895.0, 300.0).into();
    assert_eq!(
        away_from(Edge::Right, start, (855.0, 310.0).into()),
        (40.0, 10.0)
    );
    assert_eq!(
        away_from(Edge::Left, (105.0, 300.0).into(), (145.0, 290.0).into()),
        (40.0, -10.0)
    );
}

#[test]
fn classify_fingers_blocks_pinch_when_disallowed_and_ignores_settling_spread() {
    assert_eq!(classify_fingers(4.0, 40.0, 1.30, 0.1, false), None);
    assert_eq!(
        classify_fingers(18.0, 40.0, 1.30, 0.1, false),
        Some(Doing::Swipe)
    );
    assert_eq!(classify_fingers(8.0, 18.0, 1.12, 0.9, true), None);
    assert_eq!(
        classify_fingers(24.0, 18.0, 1.12, 0.95, true),
        Some(Doing::Swipe)
    );
    assert_eq!(
        classify_fingers(0.0, 26.0, 1.35, 0.0, true),
        Some(Doing::Pinch)
    );
    assert_eq!(
        classify_fingers(18.0, 30.0, 0.65, 0.75, true),
        Some(Doing::Pinch)
    );
}
