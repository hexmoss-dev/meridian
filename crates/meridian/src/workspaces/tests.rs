use super::*;

fn row(workspaces: &Workspaces) -> &Row {
    &workspaces.rows[0]
}

fn tidy(workspaces: &mut Workspaces, occupied: &[usize]) {
    let ids: Vec<WorkspaceId> = occupied
        .iter()
        .map(|&index| row(workspaces).order[index])
        .collect();
    workspaces.tidy(WorkspaceCount::Dynamic, |id| ids.contains(&id));
}

fn activate(workspaces: &mut Workspaces, index: usize, going: Option<Going>) {
    let id = row(workspaces).order[index];
    workspaces.activate(id, going);
}

fn going(now: Instant, reduced: bool) -> Going {
    Going {
        spring: Spring::SMOOTH,
        style: crate::animation::MotionStyle::DepthPeel,
        speed: 1.0,
        reduced,
        now,
    }
}

fn after(start: Instant, msec: u64) -> Instant {
    start + std::time::Duration::from_millis(msec)
}

fn three(workspaces: &mut Workspaces) -> (WorkspaceId, WorkspaceId, WorkspaceId) {
    workspaces.grow_to("", 3);
    let ids = &workspaces.rows[0].order;
    (ids[0], ids[1], ids[2])
}

#[test]
fn a_row_held_by_fingers_shows_the_two_workspaces_it_is_between() {
    let mut workspaces = Workspaces::default();
    let (first, second, third) = three(&mut workspaces);
    let now = Instant::now();
    workspaces.rows[0].hold(0.25, false);
    let row = row(&workspaces);
    assert_eq!(row.offset(first, now, 1000.0), Some(-250.0));
    assert_eq!(row.offset(second, now, 1000.0), Some(750.0));
    assert_eq!(row.offset(third, now, 1000.0), None);
    assert!((row.opacity(first, now) - 1.0).abs() < 1e-6);
}

#[test]
fn a_row_held_under_reduced_motion_fades_over_where_it_is() {
    let mut workspaces = Workspaces::default();
    let (first, second, third) = three(&mut workspaces);
    let now = Instant::now();
    workspaces.rows[0].hold(0.25, true);
    let row = row(&workspaces);
    assert_eq!(row.offset(first, now, 1000.0), Some(0.0));
    assert_eq!(row.offset(second, now, 1000.0), Some(0.0));
    assert!((row.opacity(first, now) - 0.75).abs() < 1e-6);
    assert!((row.opacity(second, now) - 0.25).abs() < 1e-6);
    assert!(row.opacity(third, now).abs() < 1e-6);
}

#[test]
fn a_row_let_go_makes_the_workspace_it_settles_on_the_one_shown() {
    let mut workspaces = Workspaces::default();
    let (_, second, _) = three(&mut workspaces);
    let now = Instant::now();
    workspaces.rows[0].hold(0.6, false);
    workspaces.rows[0].let_go(1, 0.0, Spring::SMOOTH.at_speed(f64::INFINITY), now);
    assert_eq!(workspaces.rows[0].active, second);
    assert_eq!(workspaces.rows[0].position(now), Some(1.0));
    assert!(workspaces.sliding());
    assert!(workspaces.finish_slides(now));
    assert!(!workspaces.sliding());
}

#[test]
fn a_row_let_go_carries_on_from_where_the_fingers_left_it_at_their_speed() {
    let mut workspaces = Workspaces::default();
    let (first, second, _) = three(&mut workspaces);
    let now = Instant::now();
    workspaces.rows[0].hold(0.4, false);
    workspaces.rows[0].let_go(1, 3.0, Spring::SMOOTH, now);
    let row = &workspaces.rows[0];
    assert!((row.position(now).unwrap() - 0.4).abs() < 1e-9);
    let soon = row.position(after(now, 10)).unwrap();
    assert!((soon - 0.43).abs() < 0.01, "{soon}");
    assert_eq!(row.offset(first, after(now, 3000), 1000.0), None);
    assert_eq!(row.offset(second, after(now, 3000), 1000.0), Some(0.0));
}

#[test]
fn a_row_let_go_never_goes_past_the_workspace_it_settles_on() {
    let mut workspaces = Workspaces::default();
    three(&mut workspaces);
    let now = Instant::now();
    workspaces.rows[0].hold(0.8, false);
    workspaces.rows[0].let_go(1, 12.0, Spring::SMOOTH, now);
    let row = &workspaces.rows[0];
    let furthest = (0..400)
        .map(|step| row.position(after(now, step * 5)).unwrap_or(1.0))
        .fold(0.0, f64::max);
    assert!(furthest <= 1.0, "{furthest}");
}

#[test]
fn a_row_sent_on_again_goes_past_the_workspaces_between_without_a_jump() {
    let mut workspaces = Workspaces::default();
    let (first, second, third) = three(&mut workspaces);
    let now = Instant::now();
    activate(&mut workspaces, 1, Some(going(now, false)));
    let turned = after(now, 80);
    let before = row(&workspaces).position(turned).unwrap();
    assert!(before > 0.1 && before < 0.9, "{before}");
    activate(&mut workspaces, 2, Some(going(turned, false)));
    let row = row(&workspaces);
    assert!((row.position(turned).unwrap() - before).abs() < 1e-9);
    assert!(row.offset(first, turned, 1000.0).is_some_and(|at| at < 0.0));
    assert!(
        row.offset(second, turned, 1000.0)
            .is_some_and(|at| at > 0.0)
    );
    assert_eq!(row.offset(third, turned, 1000.0), None);
    let later = after(turned, 3000);
    assert_eq!(row.offset(third, later, 1000.0), Some(0.0));
    assert_eq!(row.offset(second, later, 1000.0), None);
}

#[test]
fn a_row_asked_for_less_motion_fades_from_the_one_left_to_the_one_shown() {
    let mut workspaces = Workspaces::default();
    let (first, second, third) = three(&mut workspaces);
    let now = Instant::now();
    activate(&mut workspaces, 2, Some(going(now, true)));
    let row = row(&workspaces);
    let halfway = after(now, 100);
    assert_eq!(row.offset(first, halfway, 1000.0), Some(0.0));
    assert_eq!(row.offset(third, halfway, 1000.0), Some(0.0));
    assert_eq!(row.offset(second, halfway, 1000.0), None);
    let (leaving, coming) = (row.opacity(first, halfway), row.opacity(third, halfway));
    assert!((leaving + coming - 1.0).abs() < 1e-6);
    assert!(leaving > 0.1 && coming > 0.1, "{leaving} {coming}");
}

#[test]
fn an_empty_one_waits_after_those_with_windows() {
    let mut workspaces = Workspaces::default();
    tidy(&mut workspaces, &[]);
    assert_eq!(row(&workspaces).count(), 1);
    tidy(&mut workspaces, &[0]);
    assert_eq!(row(&workspaces).count(), 2);
}

#[test]
fn a_stream_stays_after_the_last_as_the_others_come_and_go() {
    let mut workspaces = Workspaces::default();
    let stream = workspaces.add_stream("").unwrap();
    // The stream's window keeps its workspace occupied.
    let occupied = |stream: WorkspaceId, others: &[usize], row: &Row| {
        let mut ids: Vec<WorkspaceId> = others.iter().map(|&at| row.order[at]).collect();
        ids.push(stream);
        ids
    };
    let ids = occupied(stream, &[0], row(&workspaces));
    workspaces.tidy(WorkspaceCount::Dynamic, |id| ids.contains(&id));
    let row_now = row(&workspaces);
    assert_eq!((row_now.count(), row_now.ordinary()), (3, 2));
    assert_eq!(row_now.ids().last(), Some(&stream));
    let ids = occupied(stream, &[], row(&workspaces));
    workspaces.tidy(WorkspaceCount::Dynamic, |id| ids.contains(&id));
    assert_eq!(row(&workspaces).ids(), [row(&workspaces).order[0], stream]);
    workspaces.tidy(WorkspaceCount::Fixed(3), |id| id == stream);
    let row_now = row(&workspaces);
    assert_eq!((row_now.count(), row_now.ids()[3]), (4, stream));
}

#[test]
fn a_stream_taken_away_shows_the_workspace_shown_before() {
    let mut workspaces = Workspaces::default();
    let (_, second, _) = three(&mut workspaces);
    activate(&mut workspaces, 1, None);
    let stream = workspaces.add_stream("").unwrap();
    workspaces.activate(stream, None);
    assert_eq!(row(&workspaces).ordinary_active(), second);
    assert_eq!(workspaces.remove_stream(stream), Some(second));
    assert_eq!(row(&workspaces).active(), second);
    assert!(!row(&workspaces).ids().contains(&stream));
}

#[test]
fn an_empty_one_goes_once_it_is_left_not_before() {
    let mut workspaces = Workspaces::default();
    tidy(&mut workspaces, &[0]);
    tidy(&mut workspaces, &[0]);
    activate(&mut workspaces, 1, None);
    tidy(&mut workspaces, &[0, 1]);
    assert_eq!(row(&workspaces).count(), 3);
    // Its window gone, the shown one stays.
    tidy(&mut workspaces, &[0]);
    assert_eq!(
        (row(&workspaces).count(), row(&workspaces).active_index()),
        (2, 1)
    );
    activate(&mut workspaces, 0, None);
    tidy(&mut workspaces, &[0]);
    assert_eq!(
        (row(&workspaces).count(), row(&workspaces).active_index()),
        (2, 0)
    );
}

#[test]
fn fixed_ones_take_the_windows_of_those_taken_away() {
    let mut workspaces = Workspaces::default();
    workspaces.tidy(WorkspaceCount::Fixed(3), |_| false);
    assert_eq!(row(&workspaces).count(), 3);
    activate(&mut workspaces, 2, None);
    let removed = workspaces.tidy(WorkspaceCount::Fixed(2), |_| true);
    assert_eq!(removed.len(), 1);
    assert_eq!(removed[0].1, row(&workspaces).order[1]);
    assert_eq!(row(&workspaces).active_index(), 1);
}

#[test]
fn only_the_shown_one_and_the_one_leaving_are_drawn() {
    let mut workspaces = Workspaces::default();
    workspaces.tidy(WorkspaceCount::Fixed(3), |_| false);
    let now = Instant::now();
    activate(&mut workspaces, 1, Some(going(now, false)));
    let now = after(now, 50);
    let [first, second, third] = row(&workspaces).order[..] else {
        unreachable!()
    };
    let row = row(&workspaces);
    let (leaving, coming) = (
        row.offset(first, now, 100.0).expect("the one leaving"),
        row.offset(second, now, 100.0).expect("the one coming"),
    );
    assert!(leaving < 0.0 && leaving > -100.0, "{leaving}");
    assert!((coming - leaving - 100.0).abs() < 1e-9, "{coming}");
    assert_eq!(row.offset(third, now, 100.0), None);
}

#[test]
fn each_display_shows_its_own() {
    let mut workspaces = Workspaces::default();
    let outputs = ["left".to_owned(), "right".to_owned()];
    workspaces.attach("left", &[]);
    workspaces.attach("right", &outputs[..1]);
    workspaces.tidy(WorkspaceCount::Fixed(2), |_| false);
    let right = workspaces.row("right").unwrap().order[1];
    workspaces.activate(right, None);
    assert_eq!(workspaces.row("left").unwrap().active_index(), 0);
    assert_eq!(workspaces.row("right").unwrap().active_index(), 1);
}

#[test]
fn a_display_leaving_takes_its_workspaces_into_another_in_order() {
    let mut workspaces = Workspaces::default();
    workspaces.attach("left", &[]);
    workspaces.attach("right", &["left".to_owned()]);
    workspaces.tidy(WorkspaceCount::Fixed(2), |_| false);
    workspaces.grow_to("right", 3);
    let gone = workspaces.row("right").unwrap().order.clone();
    let merged = workspaces.detach("right", Some("left"));
    let left = workspaces.row("left").unwrap().order.clone();
    assert_eq!(left.len(), 3);
    assert_eq!(merged, gone.into_iter().zip(left).collect::<Vec<_>>());
    assert!(workspaces.row("right").is_none());
}

#[test]
fn the_last_display_leaving_keeps_its_row_for_the_next() {
    let mut workspaces = Workspaces::default();
    workspaces.attach("only", &[]);
    let kept = workspaces.row("only").unwrap().order.clone();
    assert_eq!(workspaces.detach("only", None), []);
    workspaces.attach("next", &[]);
    assert_eq!(workspaces.row("next").unwrap().order, kept);
    assert_eq!(workspaces.rows().len(), 1);
}

#[test]
fn pruning_ordinary_workspaces_while_viewing_a_stream_never_migrates_onto_the_stream() {
    let mut workspaces = Workspaces::default();
    let (first, second, third) = three(&mut workspaces);
    activate(&mut workspaces, 1, None);
    let stream = workspaces.add_stream("").unwrap();
    workspaces.activate(stream, None);
    assert_eq!(row(&workspaces).active(), stream);
    assert_eq!(row(&workspaces).before, Some(second));

    // Only workspace 1 and the stream have windows: workspace 2 (referenced by
    // `before`) prunes directly onto workspace 1, never onto the stream or itself.
    let removed = workspaces.tidy(WorkspaceCount::Dynamic, |id| id == first || id == stream);
    assert_eq!(removed, [(second, first)]);
    let row_now = row(&workspaces);
    assert_eq!(row_now.active(), stream);
    assert_eq!(row_now.ordinary_active(), first);
    assert_eq!(row_now.before, None);

    // Pruning all remaining occupied ordinary workspaces chains every migration
    // onto the surviving ordinary workspace (`third`), never onto `stream`.
    let removed = workspaces.tidy(WorkspaceCount::Dynamic, |id| id == stream);
    assert_eq!(removed, [(first, third)]);
    let row_now = row(&workspaces);
    for (gone, into) in removed {
        assert_ne!(gone, into);
        assert_ne!(into, stream);
        assert!(!row_now.is_stream(into));
        assert!(row_now.ids().contains(&into));
    }
    assert_eq!(row_now.active(), stream);
    assert_eq!(row_now.ordinary_active(), third);
}

#[test]
fn removing_a_second_stream_falls_back_to_an_ordinary_workspace() {
    let mut workspaces = Workspaces::default();
    let first = row(&workspaces).ids()[0];
    let first_stream = workspaces.add_stream("").unwrap();
    let second_stream = workspaces.add_stream("").unwrap();
    workspaces.activate(first_stream, None);
    workspaces.activate(second_stream, None);
    assert_eq!(row(&workspaces).before, Some(first_stream));

    let into = workspaces.remove_stream(second_stream);
    assert_eq!(into, Some(first));
    assert_eq!(row(&workspaces).active(), first);
    assert!(!row(&workspaces).is_stream(row(&workspaces).active()));
}

#[test]
fn structural_row_removal_clears_before_and_travel() {
    let mut workspaces = Workspaces::default();
    workspaces.tidy(WorkspaceCount::Fixed(3), |_| false);
    activate(&mut workspaces, 2, None);
    activate(&mut workspaces, 0, None);
    assert_eq!(row(&workspaces).before_index(), Some(2));
    let now = Instant::now();
    workspaces.rows[0].hold(0.5, false);
    assert!(row(&workspaces).position(now).is_some());

    workspaces.tidy(WorkspaceCount::Fixed(2), |_| false);
    assert_eq!(row(&workspaces).before_index(), None);
    assert_eq!(row(&workspaces).position(now), None);

    let stream = workspaces.add_stream("").unwrap();
    workspaces.activate(stream, None);
    workspaces.rows[0].hold(1.5, false);
    assert!(row(&workspaces).position(now).is_some());
    workspaces.remove_stream(stream);
    assert_eq!(row(&workspaces).position(now), None);
}

#[test]
fn sticky_windows_hide_on_streams_and_stay_pinned_across_ordinary_workspaces() {
    let mut workspaces = Workspaces::default();
    workspaces.grow_to("", 2);
    let now = Instant::now();

    // Without streams, sticky windows remain pinned even while rubber-banding.
    workspaces.rows[0].hold(-0.2, false);
    assert_eq!(row(&workspaces).sticky_offset(now, 1000.0), Some(0.0));
    assert_eq!(row(&workspaces).sticky_opacity(now), 1.0);
    workspaces.rows[0].hold(0.5, false);
    assert_eq!(row(&workspaces).sticky_offset(now, 1000.0), Some(0.0));
    assert_eq!(row(&workspaces).sticky_opacity(now), 1.0);

    let stream = workspaces.add_stream("").unwrap();
    activate(&mut workspaces, 1, None);
    assert_eq!(row(&workspaces).sticky_offset(now, 1000.0), Some(0.0));
    assert_eq!(row(&workspaces).sticky_opacity(now), 1.0);

    workspaces.activate(stream, None);
    assert_eq!(row(&workspaces).sticky_offset(now, 1000.0), None);
    assert_eq!(row(&workspaces).sticky_opacity(now), 0.0);

    // Mid-gesture between the last ordinary workspace (1) and the stream (2).
    workspaces.rows[0].hold(1.5, false);
    assert_eq!(row(&workspaces).sticky_offset(now, 1000.0), Some(-500.0));
    assert_eq!(row(&workspaces).sticky_opacity(now), 1.0);

    workspaces.rows[0].hold(1.5, true);
    assert_eq!(row(&workspaces).sticky_offset(now, 1000.0), Some(0.0));
    assert!((row(&workspaces).sticky_opacity(now) - 0.5).abs() < 1e-6);
}

#[test]
fn detaching_the_scratchpad_output_clears_scratchpad_state() {
    let mut workspaces = Workspaces::default();
    workspaces.attach("left", &[]);
    workspaces.attach("right", &["left".to_owned()]);
    workspaces.call_scratchpad_up("right".to_owned(), None);
    assert_eq!(workspaces.scratchpad(), Some("right"));
    assert!(workspaces.is_active(SCRATCHPAD));

    workspaces.detach("right", Some("left"));
    assert_eq!(workspaces.scratchpad(), None);
    assert!(!workspaces.is_active(SCRATCHPAD));
    assert_eq!(workspaces.scratchpad_shown("right", Instant::now()), None);

    let now = Instant::now();
    workspaces.call_scratchpad_up("left".to_owned(), None);
    workspaces.send_scratchpad_away(Some(Going {
        spring: Spring::SWIFT,
        style: crate::animation::MotionStyle::DepthPeel,
        speed: 1.0,
        reduced: true,
        now,
    }));
    assert!(workspaces.scratchpad_shown("left", now).is_some());
    workspaces.detach("left", None);
    assert_eq!(workspaces.scratchpad_shown("left", now), None);
}

#[test]
fn grow_to_and_fixed_tidy_are_capped_at_max_workspaces() {
    let mut workspaces = Workspaces::default();
    workspaces.grow_to("", 10_000);
    assert_eq!(row(&workspaces).ordinary(), MAX_WORKSPACES);
    workspaces.grow_to("", usize::MAX);
    assert_eq!(row(&workspaces).ordinary(), MAX_WORKSPACES);

    let mut fixed = Workspaces::default();
    fixed.tidy(WorkspaceCount::Fixed(10_000), |_| false);
    assert_eq!(row(&fixed).ordinary(), MAX_WORKSPACES);
    fixed.tidy(WorkspaceCount::Fixed(usize::MAX), |_| false);
    assert_eq!(row(&fixed).ordinary(), MAX_WORKSPACES);
}

#[test]
fn stack_lift_workspace_switch_emits_lift_impulse_and_settles_to_zero() {
    use crate::animation::MotionStyle;

    let mut workspaces = Workspaces::default();
    let (first, second, _) = three(&mut workspaces);
    let now = Instant::now();
    activate(
        &mut workspaces,
        1,
        Some(Going {
            spring: Spring::SMOOTH.for_style(MotionStyle::StackLift),
            style: MotionStyle::StackLift,
            speed: 1.0,
            reduced: false,
            now,
        }),
    );
    let early = after(now, 60);
    let travel = row(&workspaces)
        .travel_state(second, early, 1000.0)
        .expect("incoming workspace travel");
    assert!(
        travel.lift > 0.35,
        "StackLift workspace switch should fire lift impulse: {travel:?}"
    );
    let outgoing = row(&workspaces)
        .travel_state(first, early, 1000.0)
        .expect("outgoing workspace travel");
    assert!(outgoing.lift > 0.35);

    let settled = after(now, 3000);
    assert!(workspaces.finish_slides(settled));
    let at_rest = row(&workspaces)
        .travel_state(second, settled, 1000.0)
        .expect("at rest");
    assert_eq!(at_rest.lift, 0.0);
    assert_eq!(at_rest.travel_factor, 0.0);
}

#[test]
fn magnetic_fan_workspace_switch_never_overshoots_and_stack_lift_settles_with_slide() {
    use crate::animation::MotionStyle;

    // 1) Critically damped workspace travel under MagneticFan never overshoots
    // past the destination workspace or peeks workspace 3.
    let mut workspaces = Workspaces::default();
    let (_, second, third) = three(&mut workspaces);
    let now = Instant::now();
    let calm_smooth = Spring::SMOOTH
        .for_style(MotionStyle::MagneticFan)
        .critically_damped();
    activate(
        &mut workspaces,
        1,
        Some(Going {
            spring: calm_smooth,
            style: MotionStyle::MagneticFan,
            speed: 1.0,
            reduced: false,
            now,
        }),
    );
    for msec in (10..=900).step_by(10) {
        let t = after(now, msec);
        let travel = row(&workspaces)
            .travel_state(second, t, 1440.0)
            .expect("destination visible");
        assert!(
            travel.apart >= -1e-6,
            "workspace switch overshot at {msec}ms: apart={}",
            travel.apart
        );
        assert!(
            row(&workspaces).travel_state(third, t, 1440.0).is_none(),
            "workspace 3 must not peek during WS 0 -> WS 1 switch at {msec}ms"
        );
    }

    // 2) Smooth sine bell for travel_factor has zero derivative cusp at 0.5.
    workspaces.rows[0].hold(0.49, false);
    let f49 = row(&workspaces)
        .travel_state(second, now, 1000.0)
        .expect("0.49")
        .travel_factor;
    workspaces.rows[0].hold(0.50, false);
    let f50 = row(&workspaces)
        .travel_state(second, now, 1000.0)
        .expect("0.50")
        .travel_factor;
    assert!((f50 - 1.0).abs() < 1e-6);
    assert!(
        f50 - f49 < 0.002,
        "travel_factor near 0.5 must be smooth (sin bell), got delta={}",
        f50 - f49
    );

    // 3) StackLift wsLift impulse settles at or before primary workspace slide.
    let mut sl_ws = Workspaces::default();
    let _ = three(&mut sl_ws);
    let sl_spring = Spring::SMOOTH
        .for_style(MotionStyle::StackLift)
        .critically_damped();
    activate(
        &mut sl_ws,
        1,
        Some(Going {
            spring: sl_spring,
            style: MotionStyle::StackLift,
            speed: 1.0,
            reduced: false,
            now,
        }),
    );
    let travel = sl_ws.rows[0].travel.expect("travel");
    let settle_end = travel.settle.expect("settle").ends();
    assert!(
        travel.lift.expect("lift").done(settle_end),
        "StackLift wsLift must settle by workspace slide end"
    );
}

#[test]
fn canceling_workspace_gesture_keeps_incoming_continuous_through_return_settle() {
    let mut workspaces = Workspaces::default();
    let (first, second, _) = three(&mut workspaces);
    let now = Instant::now();
    let travel =
        |ws: &Workspaces, id: WorkspaceId, at: Instant| row(ws).travel_state(id, at, 1280.0);

    for (start_idx, hold_pos, stayed, neighbor) in
        [(0, 0.35, first, second), (1, 0.65, second, first)]
    {
        activate(&mut workspaces, start_idx, None);
        workspaces.rows[0].hold(hold_pos, false);
        let held_stayed = travel(&workspaces, stayed, now).expect("stayed held");
        let held_neighbor = travel(&workspaces, neighbor, now).expect("neighbor held");
        assert!(!held_stayed.incoming && held_neighbor.incoming);

        workspaces.rows[0].let_go(start_idx, 0.0, Spring::SMOOTH, now);
        for msec in [0, 40, 120] {
            let t = after(now, msec);
            let back = travel(&workspaces, stayed, t).expect("stayed returning");
            assert_eq!(back.incoming, held_stayed.incoming);
            if msec == 0 {
                assert!((back.apart - held_stayed.apart).abs() < 1e-9);
            }
            if let Some(other) = travel(&workspaces, neighbor, t) {
                assert_eq!(other.incoming, held_neighbor.incoming);
            }
        }
        let settled = after(now, 3000);
        assert!(workspaces.finish_slides(settled));
        assert_eq!(travel(&workspaces, neighbor, settled), None);
        assert!(travel(&workspaces, stayed, settled).expect("rest").incoming);
    }

    // Committed gesture switch to WS1 keeps WS1 incoming and WS0 outgoing.
    activate(&mut workspaces, 0, None);
    workspaces.rows[0].hold(0.65, false);
    workspaces.rows[0].let_go(1, 0.0, Spring::SMOOTH, now);
    assert_eq!(row(&workspaces).active(), second);
    assert!(!travel(&workspaces, first, now).expect("leaving").incoming);
    assert!(travel(&workspaces, second, now).expect("landing").incoming);
}

#[test]
fn canceling_stream_boundary_gesture_keeps_sticky_incoming_continuous() {
    let mut workspaces = Workspaces::default();
    workspaces.grow_to("", 2);
    let stream = workspaces.add_stream("").expect("stream");
    let now = Instant::now();

    // Drag from last ordinary workspace toward stream, then cancel back to ordinary.
    activate(&mut workspaces, 1, None);
    workspaces.rows[0].hold(1.35, false);
    let sticky_hold = row(&workspaces)
        .sticky_travel_state(now, 1280.0)
        .expect("sticky held");
    assert!(!sticky_hold.incoming);
    workspaces.rows[0].let_go(1, 0.0, Spring::SMOOTH, now);
    for msec in [0, 60] {
        let t = after(now, msec);
        let sticky_back = row(&workspaces)
            .sticky_travel_state(t, 1280.0)
            .expect("sticky returning");
        assert_eq!(sticky_back.incoming, sticky_hold.incoming, "+{msec}ms");
    }

    // Drag from stream toward ordinary, then cancel back to stream.
    workspaces.activate(stream, None);
    workspaces.rows[0].hold(1.65, false);
    let sticky_from_stream = row(&workspaces)
        .sticky_travel_state(now, 1280.0)
        .expect("sticky from stream");
    assert!(sticky_from_stream.incoming);
    workspaces.rows[0].let_go(2, 0.0, Spring::SMOOTH, now);
    for msec in [0, 60] {
        let t = after(now, msec);
        if let Some(sticky_back) = row(&workspaces).sticky_travel_state(t, 1280.0) {
            assert_eq!(
                sticky_back.incoming, sticky_from_stream.incoming,
                "stream +{msec}ms"
            );
        }
    }
}
