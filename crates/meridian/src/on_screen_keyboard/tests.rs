use super::*;
use crate::outputs::{Mode, PhysicalProperties, Subpixel};

fn test_output(width: i32, height: i32) -> Output {
    let output = Output::new(
        "DSI-1".to_owned(),
        PhysicalProperties {
            size: Size::from((0, 0)),
            subpixel: Subpixel::Unknown,
            make: String::new(),
            model: String::new(),
            serial_number: String::new(),
        },
    );
    let mode = Mode {
        size: Size::from((width, height)),
        refresh: 60_000,
    };
    output.change_current_state(Some(mode), None, None, Some(Point::from((0, 0))));
    output
}

fn settling_keyboard(
    output: &Output,
    origin: Point<i32, Logical>,
    size: Size<i32, Logical>,
) -> OnScreenKeyboard {
    let area = output_area(output).size;
    let mut pull = Pull {
        output: output.clone(),
        from_left: true,
        phase: PullPhase::Held {
            at: Point::from((500.0, 260.0)),
            last: None,
            velocity: Point::from((0.0, 0.0)),
        },
        floated: true,
        placed: None,
        committed_placed: false,
    };
    let place = Rectangle::new(origin, size);
    pull.release(place, area, false, Spring::QUICK, Spring::SWIFT);
    assert!(matches!(pull.phase, PullPhase::Settling { .. }));
    OnScreenKeyboard {
        shown: Animated::at(1.0),
        pull: Some(pull),
        ..OnScreenKeyboard::default()
    }
}

#[test]
fn pull_settling_completes_when_client_commits_slightly_clamped_position() {
    let output = test_output(1200, 800);
    let size = Size::from((300, 160));
    let origin = Point::from((450, 580));
    let mut osk = settling_keyboard(&output, origin, size);
    let (target_left, target_bottom) = osk.pull.as_ref().and_then(|p| p.placed).expect("placed");
    let target_top = 800 - target_bottom - size.h;

    // Client clamps position by 1 px differently than target (e.g. extra row / edge clamp).
    let clamped = Rectangle::new(Point::from((target_left + 1, target_top)), size);
    let after_spring = Instant::now() + Duration::from_secs(5);
    osk.reconcile_pull(false, Some(clamped), after_spring);
    osk.finish(after_spring);

    assert!(
        matches!(osk.pull.as_ref().map(|p| &p.phase), Some(PullPhase::Placed)),
        "clamped commit must leave PullPhase::Settling so subsequent drags work"
    );
}

#[test]
fn pull_settling_unwedges_via_timeout_when_client_skips_apply_placed() {
    let output = test_output(1200, 800);
    let size = Size::from((300, 160));
    let origin = Point::from((450, 580));
    let mut osk = settling_keyboard(&output, origin, size);

    // First finish after spring ends (client never applied placement).
    let spring_done = Instant::now() + Duration::from_secs(5);
    // A stale commit at the pre-release origin must not prematurely clear Settling.
    osk.reconcile_pull(false, Some(Rectangle::new(origin, size)), spring_done);
    osk.finish(spring_done);
    assert!(
        matches!(
            osk.pull.as_ref().map(|p| &p.phase),
            Some(PullPhase::Settling { .. })
        ),
        "stale origin commit must hold Settling during grace window"
    );
    // After the settle grace window, Settling must transition to Placed without wedging.
    let past_timeout = spring_done + Duration::from_millis(600);
    osk.finish(past_timeout);

    assert!(
        matches!(osk.pull.as_ref().map(|p| &p.phase), Some(PullPhase::Placed)),
        "skipped apply_placed must not wedge PullPhase::Settling indefinitely"
    );
}

#[test]
fn edge_pull_leads_ahead_of_finger_and_centers_drag_handle_c1_smoothly() {
    let output = test_output(1440, 900);
    let area = output_area(&output).size;
    let size = Size::from((600, 300));
    let lead = f64::from(size.w) / 2.0;
    let handle_y = 34.0;

    for from_left in [true, false] {
        let pull = Pull {
            output: output.clone(),
            from_left,
            phase: PullPhase::Placed,
            floated: true,
            placed: None,
            committed_placed: false,
        };
        let at = |came_in: f64, y: f64| {
            let x = if from_left {
                came_in
            } else {
                f64::from(area.w) - came_in
            };
            Point::from((x, y))
        };

        let start = pull.held_pos(at(0.0, 260.0), size, area);
        let expected_start_x = if from_left {
            -f64::from(size.w)
        } else {
            f64::from(area.w)
        };
        assert!((start.x - expected_start_x).abs() < 1e-6, "{start:?}");
        assert!((start.y - (260.0 - handle_y)).abs() < 1e-6, "{start:?}");

        // Quarter width inward: keyboard leads ahead of finger (62.5% revealed).
        let mid = pull.held_pos(at(lead / 2.0, 260.0), size, area);
        let revealed = if from_left {
            mid.x + f64::from(size.w)
        } else {
            f64::from(area.w) - mid.x
        };
        assert!(
            (revealed - 0.625 * f64::from(size.w)).abs() < 1e-6,
            "from_left={from_left}: revealed={revealed}"
        );

        // At lead = width/2 and beyond, horizontal center and drag handle track finger 1:1.
        let joined = pull.held_pos(at(lead, 260.0), size, area);
        let finger_at_lead = at(lead, 260.0);
        assert!(
            ((joined.x + f64::from(size.w) / 2.0) - finger_at_lead.x).abs() < 1e-6,
            "from_left={from_left}: {joined:?}"
        );
        assert!(
            ((joined.y + handle_y) - finger_at_lead.y).abs() < 1e-6,
            "from_left={from_left}: {joined:?}"
        );

        // C1 continuity across came_in == lead: derivative matches 1.0 on both sides.
        let eps = 1e-3;
        let before = pull.held_pos(at(lead - eps, 260.0), size, area);
        let after = pull.held_pos(at(lead + eps, 260.0), size, area);
        let sign = if from_left { 1.0 } else { -1.0 };
        let slope_before = sign * (joined.x - before.x) / eps;
        let slope_after = sign * (after.x - joined.x) / eps;
        assert!(
            (slope_before - 1.0).abs() < 1e-3 && (slope_after - 1.0).abs() < 1e-6,
            "from_left={from_left}: slopes=({slope_before}, {slope_after})"
        );
    }
}

#[test]
fn edge_pull_release_uses_drawn_velocity_and_quarter_width_threshold() {
    let output = test_output(1200, 800);
    let area = output_area(&output).size;
    let size = Size::from((300, 160));
    let place = Rectangle::new(Point::from((450, 580)), size);

    // Quarter width inward stays and clamps left margin to 0.
    let mut stay = Pull {
        output: output.clone(),
        from_left: true,
        phase: PullPhase::Held {
            at: Point::from((75.0, 220.0)),
            last: None,
            velocity: Point::from((400.0, 0.0)),
        },
        floated: true,
        placed: None,
        committed_placed: false,
    };
    stay.release(place, area, false, Spring::QUICK, Spring::SWIFT);
    assert!(
        matches!(stay.phase, PullPhase::Settling { .. }),
        "quarter-width pull should stay"
    );
    assert_eq!(stay.placed, Some((0, 800 - (220 - 34) - size.h)));

    // Below quarter width dismisses with drawn velocity scaled by lead gain (2.2x at u = 0.4).
    let mut dismiss = Pull {
        output,
        from_left: true,
        phase: PullPhase::Held {
            at: Point::from((60.0, 220.0)),
            last: None,
            velocity: Point::from((-400.0, 0.0)),
        },
        floated: true,
        placed: None,
        committed_placed: false,
    };
    let draw_start = dismiss.held_pos(Point::from((60.0, 220.0)), size, area);
    dismiss.release(place, area, false, Spring::QUICK, Spring::SWIFT);
    let PullPhase::SlidingOut { x, .. } = &dismiss.phase else {
        panic!("expected SlidingOut below quarter-width threshold");
    };
    let now = Instant::now();
    let sample_at = now + Duration::from_millis(16);
    let actual_step = draw_start.x - x.value(sample_at);
    let raw_vel_step = draw_start.x
        - Animated::landing(draw_start.x, -400.0, -f64::from(size.w), Spring::SWIFT, now)
            .value(sample_at);
    assert!(
        actual_step > raw_vel_step + 4.0,
        "dismiss spring should carry drawn velocity, not raw finger velocity: actual={actual_step}, raw={raw_vel_step}"
    );
}

#[test]
fn edge_pull_release_snaps_under_reduced_motion() {
    let reduced = crate::settings::Animations {
        reduced: true,
        ..crate::settings::Animations::default()
    };
    let output = test_output(1200, 800);
    let area = output_area(&output).size;
    let size = Size::from((300, 160));
    let place = Rectangle::new(Point::from((450, 580)), size);
    let mut pull = Pull {
        output,
        from_left: true,
        phase: PullPhase::Held {
            at: Point::from((60.0, 220.0)),
            last: None,
            velocity: Point::from((-400.0, 0.0)),
        },
        floated: true,
        placed: None,
        committed_placed: false,
    };
    pull.release(
        place,
        area,
        false,
        reduced.travel(Spring::QUICK),
        reduced.travel(Spring::SWIFT),
    );
    let PullPhase::SlidingOut { x, .. } = &pull.phase else {
        panic!("expected SlidingOut");
    };
    assert!(x.done(Instant::now()));
}

#[test]
fn awaiting_probe_holds_alpha_zero_until_deadline_or_commit() {
    let now = Instant::now();
    let deadline = now + PROBE_REVEAL_TIMEOUT;
    let mut keyboard = OnScreenKeyboard {
        shown: Animated::at(1.0),
        awaiting_probe: Some(deadline),
        ..OnScreenKeyboard::default()
    };
    assert!(keyboard.up());
    assert_eq!(keyboard.alpha(now), 0.0);
    assert_eq!(keyboard.probe_due(now), Some(deadline));

    keyboard.finish(now + Duration::from_millis(10));
    assert_eq!(keyboard.alpha(now + Duration::from_millis(10)), 0.0);

    keyboard.finish(deadline);
    assert_eq!(keyboard.probe_due(deadline), None);
    assert_eq!(keyboard.alpha(deadline), 1.0);
}

#[test]
fn floating_nudge_clears_cursor_above_or_below_without_moving_when_unoccluded() {
    let usable = Rectangle::new(Point::from((0, 32)), Size::from((1440, 868)));
    let plate = Rectangle::new(Point::from((430, 560)), Size::from((580, 300)));

    // Cursor well above the floating plate needs no nudge.
    let above_cursor = Rectangle::new(Point::from((500, 180)), Size::from((2, 24)));
    assert_eq!(avoidance::floating_nudge_y(plate, above_cursor, usable), 0);

    // Cursor in the lower half overlapped by the bottom plate nudges plate above cursor.
    let lower_cursor = Rectangle::new(Point::from((600, 680)), Size::from((2, 24)));
    let dy_above = avoidance::floating_nudge_y(plate, lower_cursor, usable);
    let nudged_top = plate.loc.y + dy_above;
    assert!(
        nudged_top >= usable.loc.y
            && nudged_top + plate.size.h <= lower_cursor.loc.y - ABOVE_CURSOR,
        "plate should nudge above lower cursor: top={nudged_top} bottom={}",
        nudged_top + plate.size.h
    );

    // Cursor near the top overlapped by a high plate nudges plate below cursor.
    let high_plate = Rectangle::new(Point::from((430, 60)), Size::from((580, 300)));
    let upper_cursor = Rectangle::new(Point::from((600, 120)), Size::from((2, 24)));
    let dy_below = avoidance::floating_nudge_y(high_plate, upper_cursor, usable);
    let nudged_below = high_plate.loc.y + dy_below;
    assert!(
        nudged_below >= upper_cursor.loc.y + upper_cursor.size.h + ABOVE_CURSOR
            && nudged_below + high_plate.size.h <= usable.loc.y + usable.size.h,
        "plate should nudge below upper cursor: top={nudged_below}"
    );
}
