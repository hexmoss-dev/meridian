use super::{drag_lead_left, should_dismiss_floating};

#[test]
fn drag_lead_tracks_one_to_one_inside_display_bounds() {
    let display_w = 1440;
    let shown_w = 616;
    let start_left = 400;
    let from_x = 400.0 + 352.0;

    for dx in [-400.0, -150.0, 0.0, 200.0, 424.0] {
        assert_eq!(
            drag_lead_left(start_left, from_x, from_x + dx, shown_w, display_w),
            start_left + dx as i32
        );
    }
}

#[test]
fn drag_lead_reaches_full_offscreen_at_both_bezels_with_c1_handoff() {
    let display_w = 1440;
    let shown_w = 616;
    let max_x = display_w - shown_w;
    let start_left = 400;

    for grip in [153.0_f32, 308.0, 352.0, 500.0] {
        let from_x = start_left as f32 + grip;
        let grip_right = shown_w as f32 - grip;

        // Exact handoff and unit slope across left edge (raw_left == 0).
        assert_eq!(
            drag_lead_left(start_left, from_x, grip, shown_w, display_w),
            0
        );
        let just_inside_left = drag_lead_left(start_left, from_x, grip + 2.0, shown_w, display_w);
        let just_past_left = drag_lead_left(start_left, from_x, grip - 2.0, shown_w, display_w);
        assert_eq!(just_inside_left, 2);
        assert_eq!(
            just_past_left, -2,
            "left handoff must have unit slope at raw_left=0 for grip {grip}"
        );

        // Full off-screen at left bezel (and clamped beyond it).
        assert_eq!(
            drag_lead_left(start_left, from_x, 0.0, shown_w, display_w),
            -shown_w
        );
        assert_eq!(
            drag_lead_left(start_left, from_x, -25.0, shown_w, display_w),
            -shown_w
        );

        // Exact handoff and unit slope across right edge (raw_left == max_x).
        let right_edge_x = display_w as f32 - grip_right;
        assert_eq!(
            drag_lead_left(start_left, from_x, right_edge_x, shown_w, display_w),
            max_x
        );
        let just_inside_right =
            drag_lead_left(start_left, from_x, right_edge_x - 2.0, shown_w, display_w);
        let just_past_right =
            drag_lead_left(start_left, from_x, right_edge_x + 2.0, shown_w, display_w);
        assert_eq!(just_inside_right, max_x - 2);
        assert_eq!(
            just_past_right,
            max_x + 2,
            "right handoff must have unit slope at raw_left=max_x for grip {grip}"
        );

        // Full off-screen at right bezel (and clamped beyond it).
        assert_eq!(
            drag_lead_left(start_left, from_x, display_w as f32, shown_w, display_w),
            display_w
        );
        assert_eq!(
            drag_lead_left(
                start_left,
                from_x,
                display_w as f32 + 25.0,
                shown_w,
                display_w
            ),
            display_w
        );
    }
}

#[test]
fn center_grip_matches_compositor_pull_lead_curve() {
    let display_w = 1440;
    let shown_w = 600;
    let lead = shown_w as f32 / 2.0;
    let start_left = 420;
    let from_x = start_left as f32 + lead;

    for came_in in [0.0_f32, 30.0, 100.0, 150.0, 240.0, 300.0] {
        let u = came_in / lead;
        let expected_left = (-shown_w as f32 + came_in + lead * u * (2.0 - u)).round() as i32;
        assert_eq!(
            drag_lead_left(start_left, from_x, came_in, shown_w, display_w),
            expected_left
        );

        let right_to = display_w as f32 - came_in;
        let expected_right = (display_w as f32 - (came_in + lead * u * (2.0 - u))).round() as i32;
        assert_eq!(
            drag_lead_left(start_left, from_x, right_to, shown_w, display_w),
            expected_right
        );
    }
}

#[test]
fn mid_drag_reversal_returns_smoothly_to_one_to_one() {
    let display_w = 1440;
    let shown_w = 616;
    let start_left = 400;
    let from_x = start_left as f32 + 352.0;

    let near_bezel = drag_lead_left(start_left, from_x, 40.0, shown_w, display_w);
    assert!(near_bezel < -400);
    let pulling_back = drag_lead_left(start_left, from_x, 200.0, shown_w, display_w);
    assert!(pulling_back > near_bezel && pulling_back < 0);
    let back_inside = drag_lead_left(start_left, from_x, 500.0, shown_w, display_w);
    assert_eq!(back_inside, start_left + (500.0 - from_x) as i32);
}

#[test]
fn dismiss_threshold_holds_for_partial_and_full_bezel_overhang() {
    let display_w = 1440;
    let shown_w = 616;
    let third = shown_w / 3;

    assert!(!should_dismiss_floating(0, shown_w, display_w));
    assert!(!should_dismiss_floating(-third, shown_w, display_w));
    assert!(should_dismiss_floating(-(third + 1), shown_w, display_w));
    assert!(should_dismiss_floating(-shown_w, shown_w, display_w));

    let max_x = display_w - shown_w;
    assert!(!should_dismiss_floating(max_x, shown_w, display_w));
    assert!(!should_dismiss_floating(max_x + third, shown_w, display_w));
    assert!(should_dismiss_floating(
        max_x + third + 1,
        shown_w,
        display_w
    ));
    assert!(should_dismiss_floating(display_w, shown_w, display_w));
}
