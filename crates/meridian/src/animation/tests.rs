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
