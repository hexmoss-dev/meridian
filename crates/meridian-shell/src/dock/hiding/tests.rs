use super::*;

#[test]
fn plate_footprint_covers_plate_and_edge_gap_across_edges_and_fractional_height() {
    // Fractional height 92.5 -> surface_deep 93.0; plate 60.0 + edge gap 8.0.
    let bottom = plate_footprint(
        Edge::Bottom,
        (1440.0, 900.0),
        1440.0,
        92.5,
        (500.0, 940.0),
        60.0,
        8.0,
    );
    assert_eq!(
        bottom,
        Rect {
            x: 500,
            y: 831,
            width: 440,
            height: 69,
        }
    );
    assert_eq!(bottom.y + bottom.height, 900);

    // Edge::Right must align to display_width - height.ceil() with zero 1 px mismatch.
    let right = plate_footprint(
        Edge::Right,
        (1440.0, 900.0),
        868.0,
        92.5,
        (200.0, 668.0),
        60.0,
        8.0,
    );
    assert_eq!(
        right,
        Rect {
            x: 1371,
            y: 232,
            width: 69,
            height: 468,
        }
    );
    assert_eq!(right.x + right.width, 1440);

    // Edge::Left starts flush at x = 0 covering the edge gap and plate.
    let left = plate_footprint(
        Edge::Left,
        (1440.0, 900.0),
        868.0,
        92.5,
        (200.0, 668.0),
        60.0,
        8.0,
    );
    assert_eq!(
        left,
        Rect {
            x: 0,
            y: 232,
            width: 68,
            height: 468,
        }
    );
}

#[test]
fn restore_after_popup_matches_visibility_and_cover_state() {
    // Always restores even if covered; Dodge restores only when uncovered; Autohide stays hidden.
    assert!(should_restore_after_popup(
        Visibility::Always,
        false,
        false,
        true
    ));
    assert!(should_restore_after_popup(
        Visibility::Dodge,
        false,
        false,
        false
    ));
    assert!(!should_restore_after_popup(
        Visibility::Dodge,
        false,
        false,
        true
    ));
    assert!(!should_restore_after_popup(
        Visibility::Autohide,
        false,
        false,
        false
    ));
    assert!(should_restore_after_popup(
        Visibility::Autohide,
        true,
        false,
        true
    ));
    assert!(should_restore_after_popup(
        Visibility::Autohide,
        false,
        true,
        true
    ));
}
