use super::*;

#[test]
fn lingers_and_settles_return_zero_when_animations_are_disabled() {
    let off = Motion {
        animations: false,
        ..Motion::default()
    };
    assert_eq!(lingers_for(&off, Spring::QUICK), Duration::ZERO);
    assert_eq!(lingers_for(&off, Spring::SWIFT), Duration::ZERO);
    assert_eq!(settles_for(&off, Spring::QUICK), Duration::ZERO);
    assert_eq!(settles_for(&off, Spring::SWIFT), Duration::ZERO);
}

#[test]
fn settles_exceeds_lingers_and_scales_with_speed() {
    let normal = Motion::default();
    let fast = Motion {
        speed: 2.0,
        ..Motion::default()
    };
    let linger = lingers_for(&normal, Spring::SWIFT);
    let settle = settles_for(&normal, Spring::SWIFT);
    assert!(settle > linger);
    assert!(lingers_for(&fast, Spring::SWIFT) < linger);
    assert!(settles_for(&fast, Spring::SWIFT) < settle);
}

#[test]
fn spatial_enabled_requires_animations_and_no_reduced_motion() {
    assert!(spatial_enabled_for(&Motion::default()));
    assert!(!spatial_enabled_for(&Motion {
        animations: false,
        reduced_motion: false,
        ..Motion::default()
    }));
    assert!(!spatial_enabled_for(&Motion {
        animations: true,
        reduced_motion: true,
        ..Motion::default()
    }));
    assert!(!spatial_enabled_for(&Motion {
        animations: false,
        reduced_motion: true,
        ..Motion::default()
    }));
}

#[test]
fn preset_styles_adjust_timings_and_reduced_motion_falls_back_to_depth_peel() {
    let peel = Motion {
        style: ConfigMotionStyle::DepthPeel,
        ..Motion::default()
    };
    let fan = Motion {
        style: ConfigMotionStyle::MagneticFan,
        ..Motion::default()
    };
    let lift = Motion {
        style: ConfigMotionStyle::StackLift,
        ..Motion::default()
    };
    assert!(lingers_for(&lift, Spring::SWIFT) < lingers_for(&peel, Spring::SWIFT));
    assert!(lingers_for(&fan, Spring::SWIFT) < lingers_for(&peel, Spring::SWIFT));
    for style in [
        ConfigMotionStyle::DepthPeel,
        ConfigMotionStyle::MagneticFan,
        ConfigMotionStyle::StackLift,
    ] {
        assert_eq!(
            effective_style(&Motion {
                style,
                reduced_motion: true,
                ..Motion::default()
            }),
            MotionStyle::DepthPeel
        );
    }
}

#[test]
fn surface_anchor_maps_opposite_of_popover_side() {
    assert_eq!(SurfaceAnchor::from_side(Side::Bottom), SurfaceAnchor::Top);
    assert_eq!(SurfaceAnchor::from_side(Side::Top), SurfaceAnchor::Bottom);
    assert_eq!(SurfaceAnchor::from_side(Side::Right), SurfaceAnchor::Left);
    assert_eq!(SurfaceAnchor::from_side(Side::Left), SurfaceAnchor::Right);
}

#[test]
fn card_and_pill_poses_distinguish_all_presets_and_anchors() {
    for anchor in [
        SurfaceAnchor::Top,
        SurfaceAnchor::Bottom,
        SurfaceAnchor::Left,
        SurfaceAnchor::Right,
        SurfaceAnchor::Center,
    ] {
        let peel = card_pose(MotionStyle::DepthPeel, anchor);
        let fan = card_pose(MotionStyle::MagneticFan, anchor);
        let lift = card_pose(MotionStyle::StackLift, anchor);

        assert_eq!(peel.turn, 0.0);
        assert_eq!(peel.lift, 0.0);
        assert!(peel.scale < 1.0);

        assert!(fan.scale < peel.scale, "fan opens with deeper scale");
        assert!(fan.turn.abs() > 0.0, "fan banks from its anchor");
        assert_eq!(fan.lift, 0.0);

        assert_eq!(lift.turn, 0.0);
        assert!(lift.lift > 0.0, "stack-lift triggers shadow bloom");
        assert!(lift.scale < 1.0);

        let pill = pill_pose(MotionStyle::StackLift, anchor);
        assert!(pill.lift > 0.0 && pill.lift < lift.lift);
    }

    assert_eq!(
        card_pose(MotionStyle::DepthPeel, SurfaceAnchor::Center).offset,
        (0.0, 0.0)
    );
    let top_fan = card_pose(MotionStyle::MagneticFan, SurfaceAnchor::Top);
    let bottom_fan = card_pose(MotionStyle::MagneticFan, SurfaceAnchor::Bottom);
    assert!(top_fan.offset.1 < 0.0 && bottom_fan.offset.1 > 0.0);
    assert_eq!(top_fan.turn, -bottom_fan.turn);

    let left_fan = card_pose(MotionStyle::MagneticFan, SurfaceAnchor::Left);
    let right_fan = card_pose(MotionStyle::MagneticFan, SurfaceAnchor::Right);
    assert!(left_fan.offset.0 < 0.0 && right_fan.offset.0 > 0.0);
    assert_eq!(left_fan.turn, -right_fan.turn);
}

#[test]
fn launcher_card_pose_animates_whole_container_for_each_preset() {
    assert_eq!(search_card_spring(true), Spring::SMOOTH);
    assert_eq!(search_card_spring(false), Spring::SWIFT);

    let peel = launcher_card_pose(MotionStyle::DepthPeel);
    let fan = launcher_card_pose(MotionStyle::MagneticFan);
    let lift = launcher_card_pose(MotionStyle::StackLift);

    assert!(peel.offset.1 < 0.0 && peel.scale < 1.0 && peel.turn == 0.0 && peel.lift == 0.0);
    assert!(fan.offset.1 > 0.0 && fan.scale < peel.scale && fan.turn > 0.0 && fan.lift == 0.0);
    assert!(lift.offset.1 > 0.0 && lift.scale < 1.0 && lift.turn == 0.0 && lift.lift > 0.0);
}

#[test]
fn launcher_tile_pose_uses_translation_only_without_per_tile_scale_turn_or_lift() {
    for style in [
        MotionStyle::DepthPeel,
        MotionStyle::MagneticFan,
        MotionStyle::StackLift,
    ] {
        for index in 0..28 {
            let pose = launcher_tile_pose(style, index, 28, 7);
            assert_eq!(
                pose.scale, 1.0,
                "{style:?} tile {index} must not allocate a per-tile scale layer"
            );
            assert_eq!(
                pose.turn, 0.0,
                "{style:?} tile {index} must stay upright inside the outer card"
            );
            assert_eq!(
                pose.lift, 0.0,
                "{style:?} tile {index} must not emit a scale-popping lift impulse"
            );
            assert!(pose.offset.0.is_finite() && pose.offset.1.is_finite());
        }
    }

    let peel_corner = launcher_tile_pose(MotionStyle::DepthPeel, 0, 12, 4);
    let peel_center = launcher_tile_pose(MotionStyle::DepthPeel, 5, 12, 4);
    assert_eq!(peel_corner.offset.0, 0.0);
    assert_eq!(peel_center.offset.0, 0.0);
    assert!(
        peel_corner.offset.1 < peel_center.offset.1 && peel_center.offset.1 < 0.0,
        "outer DepthPeel tiles settle downward from slightly higher than center"
    );

    let top_left = launcher_tile_pose(MotionStyle::MagneticFan, 0, 12, 4);
    let top_right = launcher_tile_pose(MotionStyle::MagneticFan, 3, 12, 4);
    let bottom_right = launcher_tile_pose(MotionStyle::MagneticFan, 11, 12, 4);
    assert!(top_left.offset.0 > 0.0 && top_left.offset.1 > 0.0);
    assert!(top_right.offset.0 < 0.0 && top_right.offset.1 > 0.0);
    assert!(bottom_right.offset.0 < 0.0 && bottom_right.offset.1 < 0.0);

    let lift_row0 = launcher_tile_pose(MotionStyle::StackLift, 0, 12, 4);
    let lift_row1 = launcher_tile_pose(MotionStyle::StackLift, 4, 12, 4);
    assert_eq!(lift_row0.offset.0, 0.0);
    assert!(lift_row0.offset.1 > 0.0 && lift_row1.offset.1 > lift_row0.offset.1);

    let single_col = launcher_tile_pose(MotionStyle::MagneticFan, 0, 3, 1);
    assert_eq!(single_col.scale, 1.0);
    assert_eq!(single_col.turn, 0.0);
    assert_eq!(single_col.lift, 0.0);
}

#[test]
fn folder_cell_pose_separates_presets_and_guards_single_column() {
    let peel = folder_cell_pose(MotionStyle::DepthPeel, 0, 6, 3);
    let fan_left = folder_cell_pose(MotionStyle::MagneticFan, 0, 6, 3);
    let fan_right = folder_cell_pose(MotionStyle::MagneticFan, 2, 6, 3);
    let lift = folder_cell_pose(MotionStyle::StackLift, 3, 6, 3);

    assert_eq!(peel.offset, (0.0, 0.0));
    assert_eq!(peel.turn, 0.0);
    assert_eq!(peel.lift, 0.0);

    assert!(fan_left.offset.0 > 0.0 && fan_right.offset.0 < 0.0);
    assert!(fan_left.turn < 0.0 && (fan_left.turn + fan_right.turn).abs() < 1e-5);
    assert_eq!(fan_left.lift, 0.0);

    assert!(lift.offset.1 > 0.0 && lift.lift > 0.0 && lift.turn == 0.0);
    assert_eq!(
        folder_cell_pose(MotionStyle::MagneticFan, 0, 2, 1).turn,
        0.0
    );
}

#[test]
fn banner_poses_and_stack_scale_cover_presets_and_reduced_motion() {
    let width = 360.0;
    let peel_in = banner_enter_pose(MotionStyle::DepthPeel, width);
    let fan_in = banner_enter_pose(MotionStyle::MagneticFan, width);
    let lift_in = banner_enter_pose(MotionStyle::StackLift, width);

    assert!(peel_in.offset.0 > width && peel_in.offset.1 == 0.0 && peel_in.turn == 0.0);
    assert!(fan_in.offset.0 > peel_in.offset.0 && fan_in.offset.1 > 0.0 && fan_in.turn > 0.0);
    assert!(lift_in.offset.0 > width && lift_in.offset.1 < 0.0 && lift_in.lift > 0.0);

    let (fan_right, fan_turn_right) = banner_exit_pose(MotionStyle::MagneticFan, 1.0, width, true);
    let (fan_left, fan_turn_left) = banner_exit_pose(MotionStyle::MagneticFan, -1.0, width, true);
    assert!(fan_right.0 > width);
    assert!(
        fan_left.0 < -100.0 && fan_left.0 > -160.0,
        "left-swiped banner fades cleanly inside surface room without mid-screen clip"
    );
    assert_eq!(fan_turn_right, -fan_turn_left);
    assert!(fan_turn_right > 0.0);

    for style in [
        MotionStyle::DepthPeel,
        MotionStyle::MagneticFan,
        MotionStyle::StackLift,
    ] {
        assert_eq!(
            banner_exit_pose(style, 1.0, width, false),
            ((0.0, 0.0), 0.0),
            "reduced motion fades banner in place without spatial travel"
        );
    }

    assert_eq!(banner_stack_scale(MotionStyle::DepthPeel, 0, true), 1.0);
    assert!(banner_stack_scale(MotionStyle::DepthPeel, 1, true) < 1.0);
    assert!(
        banner_stack_scale(MotionStyle::DepthPeel, 2, true)
            < banner_stack_scale(MotionStyle::DepthPeel, 1, true)
    );
    assert_eq!(
        banner_stack_scale(MotionStyle::DepthPeel, 2, true),
        banner_stack_scale(MotionStyle::DepthPeel, 5, true)
    );
    assert_eq!(banner_stack_scale(MotionStyle::DepthPeel, 2, false), 1.0);
    assert_eq!(banner_stack_scale(MotionStyle::MagneticFan, 2, true), 1.0);
    assert_eq!(banner_stack_scale(MotionStyle::StackLift, 2, true), 1.0);
}

#[test]
fn osd_pose_and_notice_row_stagger_differ_across_presets() {
    let peel_osd = osd_pose(MotionStyle::DepthPeel);
    let fan_osd = osd_pose(MotionStyle::MagneticFan);
    let lift_osd = osd_pose(MotionStyle::StackLift);

    assert_eq!(peel_osd.offset, (0.0, 0.0));
    assert_eq!(peel_osd.lift, 0.0);
    assert!(fan_osd.offset.1 > 0.0 && fan_osd.scale < peel_osd.scale && fan_osd.lift == 0.0);
    assert!(lift_osd.offset.1 > 0.0 && lift_osd.lift > 0.0);

    for style in [
        MotionStyle::DepthPeel,
        MotionStyle::MagneticFan,
        MotionStyle::StackLift,
    ] {
        let first = notice_row_enter_y(style, 0);
        let third = notice_row_enter_y(style, 2);
        let capped = notice_row_enter_y(style, 5);
        let beyond = notice_row_enter_y(style, 9);
        assert!(first < 0.0 && third < first && capped < third);
        assert_eq!(capped, beyond);
    }
    assert!(
        notice_row_enter_y(MotionStyle::MagneticFan, 0)
            < notice_row_enter_y(MotionStyle::StackLift, 0)
            && notice_row_enter_y(MotionStyle::StackLift, 0)
                < notice_row_enter_y(MotionStyle::DepthPeel, 0)
    );
}

#[test]
fn subpage_and_sibling_menu_poses_cover_all_presets_and_picker_anchors() {
    for style in [
        MotionStyle::DepthPeel,
        MotionStyle::MagneticFan,
        MotionStyle::StackLift,
    ] {
        let forward = subpage_pose(style, true);
        let back = subpage_pose(style, false);
        assert!(forward.offset.0 > 0.0 && back.offset.0 < 0.0);
        assert_eq!(forward.offset.0, -back.offset.0);
        assert_eq!(forward.turn, -back.turn);
        assert_eq!(forward.lift > 0.0, style == MotionStyle::StackLift);

        let sibling = sibling_menu_pose(style);
        assert_eq!(sibling.offset, (0.0, 0.0));
        assert_eq!(sibling.turn, 0.0);
        assert_eq!(sibling.lift, 0.0);
        assert!(sibling.scale > 0.98 && sibling.scale < 1.0);
    }

    assert_eq!(
        crate::picker::picker_anchor(None, Some(1080)),
        SurfaceAnchor::Center
    );
    assert_eq!(
        crate::picker::picker_anchor(Some((400, 200)), Some(1080)),
        SurfaceAnchor::Top
    );
    assert_eq!(
        crate::picker::picker_anchor(Some((400, 900)), Some(1080)),
        SurfaceAnchor::Bottom
    );
}
