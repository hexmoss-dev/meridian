use std::time::Duration;

use super::*;

fn pose(x: i32, y: i32, w: i32, h: i32) -> Pose {
    Pose::at(Rectangle::new((x, y).into(), (w, h).into()), true)
}

fn after(start: Instant, msec: u64) -> Instant {
    start + Duration::from_millis(msec)
}

#[test]
fn a_motion_starts_where_it_was_and_ends_where_the_window_is() {
    let start = Instant::now();
    let here = pose(100, 100, 400, 300);
    let small = pose(120, 115, 360, 270);
    let motion = Motion::new(Kind::Restore, small, None, start, 1.0);
    assert_eq!(motion.pose(start, here), small);
    assert!(!motion.done(after(start, 100)));
    let end = after(start, 2000);
    assert!(motion.done(end));
    assert_eq!(motion.pose(end, here), here);
}

#[test]
fn speed_shortens_a_motion() {
    let start = Instant::now();
    let here = pose(0, 0, 100, 100);
    let gone = Pose { alpha: 0.0, ..here };
    let fast = Motion::new(Kind::Close, here, Some(gone), start, 4.0);
    assert!(fast.done(after(start, 200)));
    let slow = Motion::new(Kind::Close, here, Some(gone), start, 0.25);
    assert!(!slow.done(after(start, 750)));
}

#[test]
fn a_menu_fades_away_before_a_window_closing_with_it() {
    let start = Instant::now();
    let here = pose(0, 0, 100, 100);
    let gone = Pose { alpha: 0.0, ..here };
    let menu = Motion::new(Kind::Fade, here, Some(gone), start, 1.0);
    let window = Motion::new(Kind::Close, here, Some(gone), start, 1.0);
    let midway = after(start, 150);
    assert!(menu.pose(midway, here).alpha < window.pose(midway, here).alpha);
    let end = (1..=1000)
        .map(|msec| after(start, msec * 10))
        .find(|&now| menu.done(now))
        .expect("the menu's fade ends");
    assert!(!window.done(end));
}

#[test]
fn a_minimizing_window_fades_only_once_it_is_small() {
    let start = Instant::now();
    let here = pose(0, 0, 400, 300);
    let docked = here.docked(Rectangle::from_size((1000, 800).into()));
    let motion = Motion::new(Kind::Minimize, here, Some(docked), start, 1.0);
    let early = motion.pose(after(start, 100), here);
    assert!((early.alpha - 1.0).abs() < 1e-6);
    assert!(early.frame.size.w < 300.0);
}

#[test]
fn a_bend_turned_back_comes_out_from_as_far_as_it_got() {
    let start = Instant::now();
    let here = pose(0, 0, 400, 300);
    let icon = here.iconified(Rectangle::new((500, 760).into(), (40, 40).into()));
    let mut motion = Motion::new(Kind::Bend, here, Some(icon), start, 1.0);
    let turned = after(start, 150);
    let bent = motion.bent(turned).expect("bending");
    let shown = motion.pose(turned, here);
    assert!(motion.turn_back(here, turned));
    assert_eq!(motion.kind, Kind::Unbend);
    assert!((motion.bent(turned).expect("unbending") - bent).abs() < 1e-9);
    // Not stopped where it turned: it goes on down a moment first.
    assert!(motion.pose(after(turned, 10), here).frame.loc.y > shown.frame.loc.y);
    assert!(motion.bent(after(turned, 10)).expect("unbending") > bent);
    assert!(motion.done(after(turned, 3000)));
    assert_eq!(motion.pose(after(turned, 3000), here), here);

    assert!(motion.turn_back(here, turned));
    assert_eq!(motion.kind, Kind::Bend);
    assert!((motion.bent(turned).expect("bending again") - bent).abs() < 1e-9);
    let mut minimizing = Motion::new(Kind::Minimize, here, Some(icon), start, 1.0);
    assert!(!minimizing.turn_back(here, turned));
}

#[test]
fn a_window_going_into_its_icon_does_not_jump_as_the_icon_moves() {
    let start = Instant::now();
    let here = pose(0, 0, 400, 300);
    let icon = here.iconified(Rectangle::new((500, 760).into(), (40, 40).into()));
    let moved = here.iconified(Rectangle::new((620, 760).into(), (40, 40).into()));
    for kind in [Kind::Minimize, Kind::Bend] {
        let mut motion = Motion::new(kind, here, Some(icon), start, 1.0);
        let now = after(start, 200);
        let before = motion.pose(now, here);
        motion.retarget(moved, Spring::QUICK, now);
        assert_eq!(motion.pose(now, here), before);
        let end = after(start, 3000);
        assert!(motion.done(end));
        assert_eq!(motion.pose(end, here).frame, moved.frame);
    }
}

#[test]
fn a_window_going_into_its_icon_keeps_up_with_one_that_goes_on_moving() {
    let start = Instant::now();
    let here = pose(0, 0, 400, 300);
    let icon = |x: i32| here.iconified(Rectangle::new((x, 760).into(), (40, 40).into()));
    let mut motion = Motion::new(Kind::Minimize, here, Some(icon(500)), start, 1.0);
    // A frame at a time, as a dock making room for it tells of it.
    for frame in 1..=60 {
        motion.retarget(
            icon(500 + 2 * frame),
            Spring::QUICK,
            after(start, 16 * frame as u64),
        );
    }
    let now = after(start, 16 * 60);
    let behind = icon(620).frame.loc.x - motion.end(now, here).frame.loc.x;
    assert!((0.0..20.0).contains(&behind), "{behind} behind");
}

#[test]
fn a_window_sent_back_on_its_way_is_not_stopped_first() {
    let start = Instant::now();
    let (small, large) = (pose(0, 0, 400, 300), pose(0, 0, 1000, 800));
    let growing = Motion::new(Kind::Spread, small, Some(large), start, 1.0);
    let turned = after(start, 80);
    let shown = growing.pose(turned, large);
    let rate = growing.rate(turned, large);
    assert!(rate[2] > 100.0, "{rate:?}");
    let back = Motion::new(Kind::Spread, shown, Some(small), turned, 1.0).carrying(rate, turned);
    assert_eq!(back.pose(turned, small).frame, shown.frame);
    let width = |motion: &Motion, msec| motion.pose(after(turned, msec), small).frame.size.w;
    assert!(
        width(&back, 10) > shown.frame.size.w,
        "it grows on a moment"
    );
    let stopped = Motion::new(Kind::Spread, shown, Some(small), turned, 1.0);
    assert!(width(&stopped, 10) < shown.frame.size.w);
    assert!(back.done(after(turned, 3000)));
    assert_eq!(back.pose(after(turned, 3000), small).frame, small.frame);
}

#[test]
fn a_calm_motion_keeps_the_window_where_it_is_and_only_fades_it() {
    let start = Instant::now();
    let here = pose(100, 100, 400, 300);
    let docked = here.docked(Rectangle::from_size((1000, 800).into()));
    let halfway = after(start, 100);
    let leaving = Motion::new(Kind::Minimize, here, Some(docked), start, 1.0).calmed(true);
    let pose = leaving.pose(halfway, here);
    assert_eq!(pose.frame, here.frame);
    assert!(pose.alpha > 0.1 && pose.alpha < 0.9, "{}", pose.alpha);
    assert!(leaving.bent(halfway).is_none());
    let end = after(start, 3000);
    assert!(leaving.pose(end, here).alpha <= 0.0);
    assert!(
        leaving
            .rate(halfway, here)
            .iter()
            .all(|side| side.abs() < 1e-9)
    );

    let coming = Motion::new(Kind::Restore, docked, None, start, 1.0).calmed(true);
    let pose = coming.pose(halfway, here);
    assert_eq!(pose.frame, here.frame);
    assert!(pose.alpha > 0.1 && pose.alpha < 0.9, "{}", pose.alpha);
    assert_eq!(coming.pose(end, here), here);
}

#[test]
fn a_docked_window_sits_at_the_bottom_middle() {
    let docked = pose(0, 0, 500, 300).docked(Rectangle::from_size((1000, 800).into()));
    assert_eq!(
        docked.frame,
        Rectangle::new((450.0, 740.0).into(), (100.0, 60.0).into())
    );
}

#[test]
fn an_iconified_window_keeps_its_shape_in_the_middle_of_the_icon() {
    let icon = Rectangle::new((100, 600).into(), (40, 40).into());
    let iconified = pose(0, 0, 400, 200).iconified(icon);
    assert_eq!(
        iconified.frame,
        Rectangle::new((100.0, 610.0).into(), (40.0, 20.0).into())
    );
}

#[test]
fn a_rectangle_sent_elsewhere_goes_there_from_where_it_is() {
    let start = Instant::now();
    let rect = |x: f64, w: f64| Rectangle::new((x, 10.0).into(), (w, 50.0).into());
    let sent = AnimatedRect::at(rect(0.0, 100.0)).toward(rect(200.0, 60.0), Spring::QUICK, start);
    let part_way = sent.value(after(start, 60));
    assert!(
        part_way.loc.x > 0.0 && part_way.loc.x < 200.0,
        "{part_way:?}"
    );
    assert!(
        part_way.size.w < 100.0 && part_way.size.w > 60.0,
        "{part_way:?}"
    );
    assert!(!sent.done(after(start, 60)));
    let back = sent.toward(rect(0.0, 100.0), Spring::QUICK, after(start, 60));
    let turned = back.value(after(start, 60));
    assert!((turned.loc.x - part_way.loc.x).abs() < 1e-9, "{turned:?}");
    assert!(back.done(after(start, 2000)));
    assert_eq!(back.value(after(start, 2000)), rect(0.0, 100.0));
}

#[test]
fn a_reshaped_window_grows_into_its_new_shape_as_its_old_picture_fades() {
    let start = Instant::now();
    let (was, here) = (pose(0, 0, 100, 100), pose(0, 0, 800, 600));
    let motion = Motion::new(Kind::Reshape, was, None, start, 1.0);
    let halfway = after(start, 100);
    let width = motion.pose(halfway, here).frame.size.w;
    assert!(width > 100.0 && width < 800.0, "{width}");
    let share = motion.reshaping(halfway).expect("reshaping");
    assert!(share > 0.1 && share < 0.9, "{share}");
}

#[test]
fn shifting_a_retargeted_motion_shifts_its_destination_too() {
    let start = Instant::now();
    let from = pose(0, 0, 200, 100);
    let first_to = pose(100, 0, 200, 100);
    let second_to = pose(300, 0, 200, 100);
    let mut motion = Motion::new(Kind::Spread, from, Some(first_to), start, 1.0);
    let mid = after(start, 60);
    motion.retarget(second_to, Spring::SMOOTH, mid);
    let before = motion.pose(after(mid, 40), from).frame.loc;
    motion.shift(Point::from((50.0, 25.0)));
    let shifted = motion.pose(after(mid, 40), from).frame.loc;
    assert!(
        (shifted.x - (before.x + 50.0)).abs() < 1e-6,
        "{before:?} -> {shifted:?}"
    );
    assert!(
        (shifted.y - (before.y + 25.0)).abs() < 1e-6,
        "{before:?} -> {shifted:?}"
    );
}

#[test]
fn rate_of_a_retargeted_motion_matches_its_pose_derivative() {
    let start = Instant::now();
    let from = pose(0, 0, 200, 100);
    let first_to = pose(100, 0, 200, 100);
    let second_to = pose(400, 0, 200, 100);
    let mut motion = Motion::new(Kind::Spread, from, Some(first_to), start, 1.0);
    let mid = after(start, 80);
    motion.retarget(second_to, Spring::SMOOTH, mid);
    let sample = after(mid, 40);
    let dt = Duration::from_micros(100);
    let x0 = motion.pose(sample, from).frame.loc.x;
    let x1 = motion.pose(sample + dt, from).frame.loc.x;
    let numeric = (x1 - x0) / dt.as_secs_f64();
    let analytic = motion.rate(sample, from)[0];
    assert!(
        (analytic - numeric).abs() < 5.0,
        "analytic={analytic} numeric={numeric}"
    );
}

#[test]
fn unbend_completes_at_handoff_and_turn_back_reverses_mid_flight() {
    let start = Instant::now();
    let here = pose(100, 100, 500, 360);
    let icon = here.iconified(Rectangle::new((500, 760).into(), (40, 40).into()));
    let mut motion = Motion::new(Kind::Unbend, icon, None, start, 1.0);
    let handoff = motion.along.ends();

    assert!(motion.bent(start).is_some());
    assert!(!motion.done(start));
    assert!(motion.bent(handoff).is_none());
    assert_eq!(motion.pose(handoff, here), here);
    assert!(motion.done(handoff));
    assert!(!motion.turn_back(here, handoff));

    let mut bend = Motion::new(Kind::Bend, here, Some(icon), start, 1.0);
    let turned = after(start, 120);
    assert!(bend.turn_back(here, turned));
    assert_eq!(bend.kind, Kind::Unbend);
    assert!(bend.turn_back(here, after(turned, 20)));
    assert_eq!(bend.kind, Kind::Bend);
}

#[test]
fn self_resize_glides_without_overshoot_reverses_with_velocity_and_snaps_when_calm() {
    let start = Instant::now();
    let compact = pose(480, 246, 360, 307);
    let expanded = pose(480, 39, 360, 720);

    let growing = Motion::new(Kind::Resize, compact, None, start, 1.0);
    assert!(growing.is_resize());
    assert!(growing.reshaping(start).is_none());
    assert_eq!(growing.pose(start, expanded), compact);
    for msec in (10..=600).step_by(10) {
        let mid = growing.pose(after(start, msec), expanded);
        assert!(
            mid.frame.size.h >= compact.frame.size.h - 1e-6
                && mid.frame.size.h <= expanded.frame.size.h + 1e-6,
            "overshoot at {msec}ms: {}",
            mid.frame.size.h
        );
    }
    let turned = after(start, 90);
    let shown = growing.pose(turned, expanded);
    let rate = growing.rate(turned, expanded);
    assert!(
        rate[3] > 100.0,
        "expected positive growth velocity: {rate:?}"
    );
    let back = Motion::new(Kind::Resize, shown, None, turned, 1.0).carrying(rate, turned);
    assert_eq!(back.pose(turned, compact).frame, shown.frame);
    assert!(
        back.pose(after(turned, 10), compact).frame.size.h > shown.frame.size.h,
        "velocity handoff should avoid an abrupt stop on reversal"
    );
    let settled = after(turned, 2000);
    assert!(back.done(settled));
    assert_eq!(back.pose(settled, compact).frame, compact.frame);

    let calm = Motion::new(Kind::Resize, compact, None, start, 1.0).calmed(true);
    assert!(!calm.is_resize());
    assert_eq!(calm.pose(after(start, 50), expanded), expanded);
    assert!(
        calm.rate(after(start, 50), expanded)
            .iter()
            .all(|side| side.abs() < 1e-9)
    );
}

#[test]
fn motion_styles_differentiate_window_flights_and_keep_resize_critically_damped() {
    let start = Instant::now();
    let here = pose(100, 100, 400, 300);
    let docked = here.docked(Rectangle::from_size((1000, 800).into()));

    let peel = Motion::new_styled(
        Kind::Minimize,
        here,
        Some(docked),
        MotionStyle::DepthPeel,
        start,
        1.0,
    );
    let fan = Motion::new_styled(
        Kind::Minimize,
        here,
        Some(docked),
        MotionStyle::MagneticFan,
        start,
        1.0,
    );
    let lift = Motion::new_styled(
        Kind::Minimize,
        here,
        Some(docked),
        MotionStyle::StackLift,
        start,
        1.0,
    );

    let mid = after(start, 100);
    assert_eq!(peel.pose(mid, here).rotation, 0.0);
    assert!(
        fan.pose(mid, here).rotation.abs() > 0.01,
        "magnetic-fan minimize should bank mid-flight"
    );
    assert_eq!(fan.pose(start, here).rotation, 0.0);
    assert_eq!(fan.pose(after(start, 2000), here).rotation, 0.0);
    let lift_beat1 = lift.pose(after(start, 40), here);
    assert!(
        lift_beat1.frame.loc.y < here.frame.loc.y - 4.0
            && lift_beat1.frame.size.w > here.frame.size.w + 4.0,
        "stack-lift minimize should elevate with a brief scale pop before gliding"
    );
    assert_eq!(lift.pose(after(start, 2000), here).frame, docked.frame);

    let expanded = pose(100, 100, 500, 620);
    for style in [
        MotionStyle::DepthPeel,
        MotionStyle::MagneticFan,
        MotionStyle::StackLift,
    ] {
        let resize = Motion::new_styled(Kind::Resize, here, None, style, start, 1.0);
        for msec in (10..=600).step_by(10) {
            let p = resize.pose(after(start, msec), expanded);
            assert_eq!(p.rotation, 0.0, "resize must never rotate for {style:?}");
            assert!(
                (p.frame.loc.y - here.frame.loc.y).abs() < 1e-6,
                "resize must never vertically lift for {style:?} at {msec}ms: {}",
                p.frame.loc.y
            );
            assert!(
                p.frame.size.h >= here.frame.size.h - 1e-6
                    && p.frame.size.h <= expanded.frame.size.h + 1e-6,
                "resize must not overshoot for {style:?} at {msec}ms: {}",
                p.frame.size.h
            );
        }
    }
}

#[test]
fn magnetic_fan_overshoot_clamps_minimized_size_and_corner_rounding() {
    let start = Instant::now();
    let large = pose(80, 60, 1400, 900);
    let tiny_icon = large.iconified(Rectangle::new((600, 940).into(), (32, 32).into()));
    let minimize = Motion::new_styled(
        Kind::Minimize,
        large,
        Some(tiny_icon),
        MotionStyle::MagneticFan,
        start,
        1.0,
    );
    let maximized = Pose::at(Rectangle::new((0, 0).into(), (1920, 1080).into()), false);
    let maximize = Motion::new_styled(
        Kind::Reshape,
        large,
        Some(maximized),
        MotionStyle::MagneticFan,
        start,
        1.0,
    );
    let unmaximize = Motion::new_styled(
        Kind::Reshape,
        maximized,
        Some(large),
        MotionStyle::MagneticFan,
        start,
        1.0,
    );

    for msec in (0..=1000).step_by(5) {
        let now = after(start, msec);
        let min_pose = minimize.pose(now, large);
        assert!(
            min_pose.frame.size.w >= 1.0 && min_pose.frame.size.h >= 1.0,
            "minimized frame collapsed at {msec}ms: {:?}",
            min_pose.frame.size
        );
        for (label, m, here) in [
            ("maximize", maximize, maximized),
            ("unmaximize", unmaximize, large),
        ] {
            let p = m.pose(now, here);
            assert!(
                (0.0..=1.0).contains(&p.round),
                "{label} round out of [0, 1] at {msec}ms: {}",
                p.round
            );
        }
    }
}

#[test]
fn stack_lift_two_beat_delays_glide_while_popping_and_cancels_delay_on_carry_or_calm() {
    let start = Instant::now();
    let here = pose(100, 100, 400, 300);
    let docked = here.docked(Rectangle::from_size((1000, 800).into()));
    let tiled = Pose::at(Rectangle::new((0, 0).into(), (600, 800).into()), true);

    for (kind, to, target) in [
        (Kind::Minimize, Some(docked), here),
        (Kind::Reshape, None, tiled),
    ] {
        let motion = Motion::new_styled(kind, here, to, MotionStyle::StackLift, start, 1.0);
        // Beat 1 (40 ms, inside 80 ms glide delay): window pops upward with a
        // brief scale lift before lateral travel begins.
        let beat1 = motion.pose(after(start, 40), target);
        assert!(
            beat1.frame.size.w > here.frame.size.w + 5.0,
            "{kind:?} beat 1 should pop wider: {:?}",
            beat1.frame
        );
        assert!(
            beat1.frame.loc.y < here.frame.loc.y - 4.0,
            "{kind:?} beat 1 should elevate upward: {:?}",
            beat1.frame
        );
        // Beat 2 (200 ms, past 80 ms delay): lateral glide is underway.
        let beat2 = motion.pose(after(start, 200), target);
        assert!(
            (beat2.frame.loc.x - here.frame.loc.x).abs() > 10.0,
            "{kind:?} beat 2 should glide laterally: {:?}",
            beat2.frame
        );
        let settled = after(start, 2500);
        assert!(motion.done(settled));
        assert_eq!(
            motion.pose(settled, target).frame,
            to.unwrap_or(target).frame
        );

        // Carrying non-zero velocity removes the two-beat delay on mid-flight reversal.
        let reversed = motion.carrying([400.0, 0.0, 0.0, 0.0], start);
        assert_eq!(reversed.along.start(), start);
        assert!(reversed.lift.is_none());

        // Interrupting during Beat 1 (`rate == [0; 4]`) via `without_detach`
        // cancels both delay and double-pop.
        let interrupted = motion.without_detach(start);
        assert_eq!(interrupted.along.start(), start);
        assert!(interrupted.lift.is_none());

        // Reduced motion clears both the delay and elevation lift.
        let calm = motion.calmed(true);
        assert_eq!(calm.along.start(), start);
        assert!(calm.lift.is_none());
        let expected_calm = if kind == Kind::Minimize {
            here.frame
        } else {
            target.frame
        };
        assert_eq!(calm.pose(after(start, 40), target).frame, expected_calm);
    }

    // Maximizing/fullscreening (`round == 0.0`) must never overshoot past the
    // output top edge or width under StackLift.
    let maximized = Pose::at(Rectangle::new((0, 0).into(), (1000, 800).into()), false);
    let max_motion = Motion::new_styled(
        Kind::Reshape,
        here,
        Some(maximized),
        MotionStyle::StackLift,
        start,
        1.0,
    );
    assert_eq!(max_motion.along.start(), start);
    assert!(max_motion.lift.is_none());
    for msec in (0..=700).step_by(20) {
        let p = max_motion.pose(after(start, msec), maximized);
        assert!(
            p.frame.loc.y >= -1e-3 && p.frame.size.w <= maximized.frame.size.w + 1e-3,
            "StackLift maximize overshot screen bounds at {msec}ms: {:?}",
            p.frame
        );
    }
}

#[test]
fn window_appear_and_close_differentiate_all_three_presets_with_clamped_alpha() {
    let start = Instant::now();
    let here = pose(200, 140, 600, 420);

    for kind in [Kind::Appear, Kind::Close] {
        let make = |style| {
            let (from, to) = match kind {
                Kind::Appear => (here.closed(style), None),
                Kind::Close => (here, Some(here.closed(style))),
                _ => unreachable!(),
            };
            Motion::new_styled(kind, from, to, style, start, 1.0)
        };
        let peel = make(MotionStyle::DepthPeel);
        let fan = make(MotionStyle::MagneticFan);
        let lift = make(MotionStyle::StackLift);

        let mid = after(start, 70);
        let peel_p = peel.pose(mid, here);
        let fan_p = fan.pose(mid, here);
        let lift_p = lift.pose(mid, here);

        let center_y = |p: Pose| p.frame.loc.y + p.frame.size.h * 0.5;
        assert_eq!(peel_p.rotation, 0.0);
        assert!((center_y(peel_p) - center_y(here)).abs() < 1e-6);
        assert!(
            fan_p.rotation.abs() > 0.01,
            "{kind:?} magnetic-fan should bank mid-flight: {}",
            fan_p.rotation
        );
        assert!(
            center_y(lift_p) < center_y(here) - 6.0,
            "{kind:?} stack-lift should elevate upward mid-flight: {} vs {}",
            center_y(lift_p),
            center_y(here)
        );
        for style in [
            MotionStyle::DepthPeel,
            MotionStyle::MagneticFan,
            MotionStyle::StackLift,
        ] {
            let m = make(style);
            for msec in (0..=1200).step_by(10) {
                let p = m.pose(after(start, msec), here);
                assert!(
                    (0.0..=1.0).contains(&p.alpha),
                    "{kind:?} {style:?} alpha out of bounds at {msec}ms: {}",
                    p.alpha
                );
            }
            let settled = after(start, 2000);
            let final_pose = m.pose(settled, here);
            assert_eq!(final_pose.rotation, 0.0);
            if style == MotionStyle::StackLift {
                assert!((center_y(final_pose) - center_y(here)).abs() < 1e-3);
            }
        }
    }
}

#[test]
fn stack_lift_impulse_settles_within_primary_travel_across_all_kinds() {
    let start = Instant::now();
    let here = pose(160, 120, 500, 360);
    let closed = here.closed(MotionStyle::StackLift);
    let docked = here.docked(Rectangle::from_size((1280, 800).into()));
    let tiled = Pose::at(Rectangle::new((0, 0).into(), (640, 800).into()), true);

    for (kind, from, to) in [
        (Kind::Appear, closed, None),
        (Kind::Close, here, Some(closed)),
        (Kind::Minimize, here, Some(docked)),
        (Kind::Restore, docked, None),
        (Kind::Reshape, here, Some(tiled)),
    ] {
        let motion = Motion::new_styled(kind, from, to, MotionStyle::StackLift, start, 1.0);
        let travel_end = motion.along.ends();
        assert!(
            motion.done(travel_end),
            "StackLift {kind:?} must not spin on lingering lift after travel ends"
        );
    }
}

#[test]
fn magnetic_fan_close_and_minimize_short_circuit_at_zero_alpha_and_blend_reversal_rotation() {
    let start = Instant::now();
    let here = pose(160, 120, 500, 360);
    let closed = here.closed(MotionStyle::MagneticFan);
    let docked = here.docked(Rectangle::from_size((1280, 800).into()));

    for (kind, to, expected_cut_ms) in [(Kind::Close, closed, 210), (Kind::Minimize, docked, 230)] {
        let motion = Motion::new_styled(kind, here, Some(to), MotionStyle::MagneticFan, start, 1.0);
        let travel_end = motion.along.ends();
        let cut = after(start, expected_cut_ms);
        assert!(
            cut < travel_end,
            "{kind:?} short-circuit must finish well before underdamped tail"
        );
        assert!(
            motion.done(cut),
            "MagneticFan {kind:?} should complete once alpha crosses 0 at {expected_cut_ms}ms"
        );
        assert_eq!(motion.pose(cut, here).alpha, 0.0);
        // Remains monotonically done even during the underdamped rebound dip.
        assert!(motion.done(after(start, 350)));
        assert_eq!(motion.pose(after(start, 350), here).alpha, 0.0);
    }

    // Reversing a banked Minimize into Restore blends incoming rotation smoothly
    // on frame 1 instead of snapping to 0.
    let minimize = Motion::new_styled(
        Kind::Minimize,
        here,
        Some(docked),
        MotionStyle::MagneticFan,
        start,
        1.0,
    );
    let mid_time = after(start, 95);
    let mid_pose = minimize.pose(mid_time, here);
    assert!(
        mid_pose.rotation.abs() > 0.02,
        "expected banked mid-flight pose"
    );
    let restore = Motion::new_styled(
        Kind::Restore,
        mid_pose,
        None,
        MotionStyle::MagneticFan,
        mid_time,
        1.0,
    );
    let frame0 = restore.pose(mid_time, here);
    assert!(
        (frame0.rotation - mid_pose.rotation).abs() < 1e-4,
        "reversal frame 0 snapped rotation: got {} expected {}",
        frame0.rotation,
        mid_pose.rotation
    );
    assert_eq!(restore.pose(after(mid_time, 1500), here).rotation, 0.0);
}
