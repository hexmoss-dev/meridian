use super::*;

#[test]
fn a_view_that_sinks_glides_smaller_while_pressed_and_moves_elsewhere_at_once() {
    let button = |x: f32| -> View<()> {
        crate::overlay![
            empty()
                .min_size(20.0, 20.0)
                .press_scale()
                .margin(Insets {
                    left: x,
                    ..Insets::default()
                })
                .align(Align::Start, Align::Start)
        ]
        .into()
    };
    let mut canvas = Canvas::new(button(0.0));
    canvas.draw(None);
    canvas.root.children[0].touched.pressed = true;
    canvas.root.sent.subtree_clean = false;
    let edits = canvas.draw(Some(button(0.0)));
    let sunk = animations(&edits);
    assert!(
        sunk.iter()
            .any(|animation| animation.channel == Channel::Scale && animation.target[0] == 0.95),
        "{edits:?}"
    );
    // A tenth of the width shrunk away, half of it on each side.
    assert!(
        sunk.iter()
            .any(|animation| animation.channel == Channel::Translation
                && (animation.target[0] - 0.5).abs() < 1e-4),
        "{edits:?}"
    );
    canvas.root.children[0].touched.pressed = false;
    canvas.root.sent.subtree_clean = false;
    assert!(
        !animations(&canvas.draw(Some(button(0.0)))).is_empty(),
        "back up"
    );
    let edits = canvas.draw(Some(button(30.0)));
    assert_eq!(animations(&edits), [], "moved at once");
}

#[test]
fn a_view_drawn_at_a_point_stays_there_laid_out_elsewhere_and_glides_back_from_there() {
    let tile = |left: f32, at: Option<(f32, f32)>| -> View<()> {
        let tile = empty()
            .min_size(20.0, 20.0)
            .margin(Insets {
                left,
                ..Insets::default()
            })
            .align(Align::Start, Align::Start);
        crate::overlay![match at {
            Some((x, y)) => tile.position(x, y),
            None => tile.animate(Spring::QUICK),
        }]
        .into()
    };
    let translation = |canvas: &Canvas| {
        canvas.root.children[0]
            .sent
            .group
            .as_ref()
            .and_then(|(_, group)| group.channel(Channel::Translation))
    };
    let mut canvas = Canvas::new(tile(0.0, Some((30.0, 40.0))));
    canvas.draw(None);
    assert_eq!(translation(&canvas), Some([30.0, 40.0, 0.0, 0.0]));
    canvas.draw(Some(tile(50.0, Some((35.0, 40.0)))));
    assert_eq!(translation(&canvas), Some([35.0, 40.0, 0.0, 0.0]));
    let edits = canvas.draw(Some(tile(50.0, None)));
    assert!(
        animations(&edits)
            .iter()
            .any(|animation| animation.channel == Channel::Translation
                && animation.target == [50.0, 0.0, 0.0, 0.0]),
        "{edits:?}"
    );
}

#[test]
fn a_pulsing_view_fades_down_and_up_on_and_on_and_back_once_it_stops() {
    let symbol = |pulsing| empty().min_size(10.0, 10.0).opacity(0.5).pulses(pulsing);
    let mut canvas = Canvas::new(symbol(true));
    let edits = animations(&canvas.draw(None));
    assert!(
        matches!(
            &edits[..],
            [Animation {
                channel: Channel::Opacity,
                target: [0.5, 0.0, 0.0, 0.0],
                curve: Curve::Sweep { span, .. },
                ..
            }] if (span[0] + 0.35).abs() < 1e-6
        ),
        "{edits:?}"
    );
    assert_eq!(canvas.draw(Some(symbol(true))), []);
    let edits = animations(&canvas.draw(Some(symbol(false))));
    assert!(
        matches!(
            &edits[..],
            [Animation {
                channel: Channel::Opacity,
                curve: Curve::Spring { .. },
                ..
            }]
        ),
        "{edits:?}"
    );
}

#[test]
fn an_animated_view_glides_to_its_new_fill() {
    let tinted = |color| empty().animate(Spring::QUICK).background(color);
    let mut canvas = Canvas::new(tinted([1.0, 0.0, 0.0, 1.0]));
    assert_eq!(animations(&canvas.draw(None)), []);
    let edits = canvas.draw(Some(tinted([0.0, 1.0, 0.0, 1.0])));
    assert!(
        matches!(
            &edits[..],
            [Edit::Animate(Animation {
                channel: Channel::Color,
                target: [0.0, 1.0, 0.0, 1.0],
                cookie: 0,
                ..
            })]
        ),
        "{edits:?}"
    );
    assert_eq!(canvas.draw(None), []);
}

#[test]
fn a_fill_recoloured_glides_to_its_colour_and_takes_its_size_at_once() {
    let tint = |width, color| {
        empty()
            .min_size(width, 10.0)
            .background(color)
            .color_transition(Spring::SMOOTH)
            .align(Align::Start, Align::Start)
    };
    let mut canvas = Canvas::new(tint(20.0, [1.0, 0.0, 0.0, 1.0]));
    canvas.draw(None);
    let edits = canvas.draw(Some(tint(30.0, [0.0, 0.0, 1.0, 1.0])));
    assert!(
        matches!(
            &animations(&edits)[..],
            [Animation {
                channel: Channel::Color,
                target: [0.0, 0.0, 1.0, 1.0],
                curve: Curve::Spring { .. },
                ..
            }]
        ),
        "{edits:?}"
    );
    assert!(
        edits.iter().any(|edit| matches!(
            edit,
            Edit::Node { node: NodeData::Rectangle(rectangle), .. }
                if rectangle.rect.width == 30.0
        )),
        "{edits:?}"
    );
}

#[test]
fn a_waving_fill_goes_about_its_middle_until_it_stops_and_glides_back() {
    let sines = [Sine {
        frequency: 7.0,
        amplitude: 0.25,
        phase: 1.0,
    }; 3];
    let bar = |height, waving| {
        let bar = empty()
            .min_size(4.0, height)
            .background([1.0; 4])
            .align(Align::Start, Align::Start);
        if waving { bar.waving(6.0, sines) } else { bar }
    };
    let waved = |edits: &[Edit]| {
        matches!(
            &animations(edits)[..],
            [Animation {
                channel: Channel::Bounds,
                curve: Curve::Wave {
                    swing: [0.0, -3.0, 0.0, 6.0],
                    ..
                },
                ..
            }]
        )
    };
    let mut canvas = Canvas::new(bar(14.0, true));
    let edits = canvas.draw(None);
    assert!(waved(&edits), "{edits:?}");
    assert_eq!(animations(&canvas.draw(Some(bar(14.0, true)))), []);
    // Laid out anew, it waves about where it is now.
    let taller = canvas.draw(Some(bar(18.0, true)));
    assert!(waved(&taller), "{taller:?}");
    let back = animations(&canvas.draw(Some(bar(18.0, false))));
    assert!(
        matches!(
            &back[..],
            [Animation {
                channel: Channel::Bounds,
                target: [0.0, 0.0, 4.0, 18.0],
                curve: Curve::Spring { .. },
                ..
            }]
        ),
        "{back:?}"
    );
}

#[test]
fn a_view_leaps_from_where_it_rests_until_it_lands_or_comes_down() {
    let icon = |leaps: Option<u32>| {
        let view = empty().min_size(10.0, 10.0).offset(3.0, 4.0);
        match leaps {
            Some(leaps) => view.bounce(19.0, 0.7, leaps),
            None => view,
        }
    };
    let leap = |leaps| Curve::Leap {
        height: [0.0, -19.0, 0.0, 0.0],
        period: 0.7,
        leaps,
    };
    let mut canvas = Canvas::new(icon(Some(0)));
    let edits = animations(&canvas.draw(None));
    let leaping = group_of(&canvas.root);
    assert!(
        matches!(
            &edits[..],
            [Animation {
                node,
                channel: Channel::Translation,
                target: [3.0, 4.0, 0.0, 0.0],
                curve,
                ..
            }] if *node == leaping && *curve == leap(0)
        ),
        "{edits:?}"
    );
    assert_eq!(canvas.draw(Some(icon(Some(0)))), []);
    let landing = animations(&canvas.draw(Some(icon(Some(3)))));
    assert!(
        matches!(&landing[..], [Animation { curve, .. }] if *curve == leap(3)),
        "{landing:?}"
    );
    // Landing on its own, it is let finish.
    assert_eq!(canvas.draw(Some(icon(None))), []);
    canvas.draw(Some(icon(Some(0))));
    let down = animations(&canvas.draw(Some(icon(None))));
    assert!(
        matches!(
            &down[..],
            [Animation {
                target: [3.0, 4.0, 0.0, 0.0],
                curve: Curve::Spring { .. },
                ..
            }]
        ),
        "{down:?}"
    );
}

#[test]
fn a_view_refused_again_shakes_about_where_it_is_and_not_as_it_first_shows() {
    let field = |refusals| {
        empty()
            .min_size(10.0, 10.0)
            .offset(3.0, 4.0)
            .refused(refusals)
    };
    let mut canvas = Canvas::new(field(2));
    assert_eq!(animations(&canvas.draw(None)), []);
    let edits = canvas.draw(Some(field(3)));
    let shaken = group_of(&canvas.root);
    assert!(
        matches!(
            &edits[..],
            [Edit::Animate(Animation {
                node,
                channel: Channel::Translation,
                target: [3.0, 4.0, 0.0, 0.0],
                curve: Curve::Shake { swing: [-12.0, 0.0, 0.0, 0.0] },
                ..
            })] if *node == shaken
        ),
        "{edits:?}"
    );
    assert_eq!(canvas.draw(Some(field(3))), []);
    // Fading in as it first shows, it does not shake.
    let pages =
        |shown| stack(shown, [empty().key(1), empty().key(2).refused(1)]).crossfade(Spring::SWIFT);
    let mut canvas = Canvas::new(pages(1).into());
    canvas.draw(None);
    let faded = animations(&canvas.draw(Some(pages(2).into())));
    assert!(
        faded
            .iter()
            .all(|animation| animation.channel == Channel::Opacity),
        "{faded:?}"
    );
}

#[test]
fn a_view_arriving_scaled_shrinks_about_its_middle_to_its_size() {
    let icon = |arrival| empty().min_size(10.0, 10.0).enter_scaled(2.0, arrival);
    let mut canvas = Canvas::new(icon(1));
    let edits = canvas.draw(None);
    let grown = edits.iter().find_map(|edit| match edit {
        Edit::Node {
            node: NodeData::Group(group),
            ..
        } => Some((group.translation, group.scale)),
        _ => None,
    });
    assert_eq!(
        grown,
        // Twice the canvas's 200 by 100 about its middle.
        Some((
            Point {
                x: -100.0,
                y: -50.0
            },
            Point { x: 2.0, y: 2.0 }
        )),
        "{edits:?}"
    );
    let channels: Vec<_> = animations(&edits)
        .into_iter()
        .map(|animation| (animation.channel, animation.target))
        .collect();
    assert_eq!(
        channels,
        [
            (Channel::Translation, [0.0; 4]),
            (Channel::Scale, [1.0, 1.0, 0.0, 0.0])
        ]
    );
    assert_eq!(animations(&canvas.draw(Some(icon(1)))), []);
}

#[test]
fn a_view_arrives_from_a_point_each_time_its_arrival_changes() {
    let tile = |arrival| {
        empty()
            .min_size(10.0, 10.0)
            .offset(3.0, 4.0)
            .animate(Spring::SWIFT)
            .enter_from(40.0, -20.0, arrival)
    };
    let moved_from = |edits: &[Edit], node| {
        edits.iter().find_map(|edit| match edit {
            Edit::Node {
                id,
                node: NodeData::Group(group),
            } if *id == node => Some((group.translation.x, group.translation.y)),
            _ => None,
        })
    };
    let gliding = |edits: &[Edit]| {
        animations(edits)
            .iter()
            .filter(|animation| animation.channel == Channel::Translation)
            .map(|animation| animation.target)
            .collect::<Vec<_>>()
    };
    let mut canvas = Canvas::new(tile(1));
    let edits = canvas.draw(None);
    let group = group_of(&canvas.root);
    assert_eq!(moved_from(&edits, group), Some((43.0, -16.0)));
    assert_eq!(gliding(&edits), [[3.0, 4.0, 0.0, 0.0]]);
    assert_eq!(canvas.draw(Some(tile(1))), []);
    let edits = canvas.draw(Some(tile(2)));
    assert_eq!(moved_from(&edits, group), Some((43.0, -16.0)));
    assert_eq!(gliding(&edits), [[3.0, 4.0, 0.0, 0.0]]);
}

#[test]
fn a_turned_view_turns_about_its_middle_and_arrives_unturned() {
    let tile = |turn: f32, arrival| {
        empty()
            .min_size(40.0, 20.0)
            .turn(turn)
            .animate(Spring::SWIFT)
            .enter_from(30.0, 0.0, arrival)
    };
    let sent = |edits: &[Edit], node| {
        edits.iter().find_map(|edit| match edit {
            Edit::Node {
                id,
                node: NodeData::Group(group),
            } if *id == node => Some((group.turn, group.pivot.x, group.pivot.y)),
            _ => None,
        })
    };
    let turning = |edits: &[Edit]| {
        animations(edits)
            .iter()
            .filter(|animation| animation.channel == Channel::Turn)
            .map(|animation| animation.target[0])
            .collect::<Vec<_>>()
    };
    let mut canvas = Canvas::new(tile(6.0, 1));
    let edits = canvas.draw(None);
    let (group, place) = (group_of(&canvas.root), canvas.root.place);
    let middle = (place.width / 2.0, place.height / 2.0);
    assert_eq!(
        sent(&edits, group),
        Some((0.0, middle.0, middle.1)),
        "unturned"
    );
    assert_eq!(turning(&edits), [6.0]);
    let edits = canvas.draw(Some(tile(-3.0, 1)));
    assert_eq!(turning(&edits), [-3.0], "glides to another turn");
}

#[test]
fn enter_opacity_fades_in_on_first_draw_and_combines_with_arrival_cookies() {
    let badge = |arrival| {
        empty()
            .min_size(24.0, 20.0)
            .opacity(0.9)
            .turn(5.0)
            .animate(Spring::SWIFT)
            .enter_from(30.0, -10.0, arrival)
            .enter_opacity(-0.25, arrival)
            .on_settled(())
    };
    let mut canvas = Canvas::new(badge(1));
    let edits = canvas.draw(None);
    let group = group_of(&canvas.root);
    let initial_opacity = edits.iter().find_map(|edit| match edit {
        Edit::Node {
            id,
            node: NodeData::Group(g),
        } if *id == group => Some(g.opacity),
        _ => None,
    });
    assert_eq!(
        initial_opacity,
        Some(0.0),
        "clamped enter_opacity starts at 0.0 on first draw"
    );
    let anims = animations(&edits);
    let opacity_anim = anims
        .iter()
        .find(|a| a.node == group && a.channel == Channel::Opacity)
        .expect("opacity arrival animation");
    assert_eq!(opacity_anim.target[0], 0.9);
    assert_ne!(opacity_anim.cookie, 0);

    let cookies: Vec<u32> = anims
        .iter()
        .filter(|a| a.node == group)
        .map(|a| a.cookie)
        .collect();
    assert_eq!(
        cookies.len(),
        3,
        "translation, turn, and opacity all animate with cookies: {anims:?}"
    );
    assert!(cookies.iter().all(|&c| c != 0));
    assert_eq!(canvas.settle(cookies[0]), []);
    assert_eq!(canvas.settle(cookies[1]), []);
    assert_eq!(canvas.settle(cookies[2]), [()]);
    assert_eq!(canvas.draw(Some(badge(1))), []);
}

#[test]
fn reduced_motion_snaps_spatial_arrivals_while_preserving_enter_opacity() {
    let card = || {
        empty()
            .min_size(48.0, 48.0)
            .opacity(0.85)
            .turn(-6.0)
            .animate(Spring::SWIFT)
            .enter_from(80.0, 40.0, 1)
            .enter_scaled(0.75, 1)
            .enter_opacity(0.0, 1)
            .on_settled(())
    };
    // Reduced motion with animations on snaps spatial channels immediately
    // while keeping the enter_opacity fade.
    let mut reduced = Canvas::new(card());
    reduced.mode.pace = crate::draw::Pace {
        speed: 1.0,
        reduced: true,
        ..crate::draw::Pace::default()
    };
    let edits = reduced.draw(None);
    let group = group_of(&reduced.root);
    let initial = edits.iter().find_map(|edit| match edit {
        Edit::Node {
            id,
            node: NodeData::Group(g),
        } if *id == group => Some((g.translation, g.scale, g.turn, g.opacity)),
        _ => None,
    });
    assert_eq!(
        initial,
        Some((
            Point { x: 0.0, y: 0.0 },
            Point { x: 1.0, y: 1.0 },
            -6.0,
            0.0
        ))
    );
    let anims = animations(&edits);
    assert_eq!(
        anims.len(),
        1,
        "reduced motion keeps only enter_opacity animation: {anims:?}"
    );
    assert_eq!(anims[0].node, group);
    assert_eq!(anims[0].channel, Channel::Opacity);
    assert_eq!(anims[0].target[0], 0.85);
    assert_ne!(anims[0].cookie, 0);
    assert_eq!(reduced.settle(anims[0].cookie), [()]);

    #[cfg(feature = "own-drawing")]
    {
        let mut wire = Vec::new();
        for edit in &edits {
            edit.write_within_limits(&mut wire);
        }
        let mut model = meridian_renderer::canvas::model::Model::default();
        let pace = meridian_renderer::canvas::model::Pace {
            speed: 1.0,
            reduced: true,
            ..meridian_renderer::canvas::model::Pace::default()
        };
        let (started, refused) = model.apply(&wire, Instant::now(), pace);
        assert!(started);
        assert!(refused.is_none());
        assert!(model.animating());
    }

    // Spatial-only arrival (no enter_opacity) emits no animations under reduced motion.
    let mut spatial_only = Canvas::new(
        empty::<()>()
            .min_size(48.0, 48.0)
            .turn(-6.0)
            .animate(Spring::SWIFT)
            .enter_from(80.0, 40.0, 1)
            .enter_scaled(0.75, 1),
    );
    spatial_only.mode.pace = crate::draw::Pace {
        speed: 1.0,
        reduced: true,
        ..crate::draw::Pace::default()
    };
    assert_eq!(animations(&spatial_only.draw(None)), []);
}

#[test]
fn disabled_animations_snap_all_arrivals_including_enter_opacity() {
    let card = empty::<()>()
        .min_size(48.0, 48.0)
        .opacity(0.85)
        .turn(-6.0)
        .animate(Spring::SWIFT)
        .enter_from(80.0, 40.0, 1)
        .enter_scaled(0.75, 1)
        .enter_opacity(0.0, 1)
        .on_settled(());
    let mut disabled = Canvas::new(card);
    disabled.mode.pace = crate::draw::Pace {
        speed: f64::INFINITY,
        reduced: false,
        ..crate::draw::Pace::default()
    };
    let disabled_edits = disabled.draw(None);
    assert_eq!(
        animations(&disabled_edits),
        [],
        "disabled animations snap all arrival channels immediately"
    );
    let disabled_group = group_of(&disabled.root);
    let settled = disabled_edits.iter().find_map(|edit| match edit {
        Edit::Node {
            id,
            node: NodeData::Group(g),
        } if *id == disabled_group => Some((g.translation, g.scale, g.turn, g.opacity)),
        _ => None,
    });
    assert_eq!(
        settled,
        Some((
            Point { x: 0.0, y: 0.0 },
            Point { x: 1.0, y: 1.0 },
            -6.0,
            0.85
        ))
    );

    #[cfg(feature = "own-drawing")]
    {
        let mut wire = Vec::new();
        for edit in &disabled_edits {
            edit.write_within_limits(&mut wire);
        }
        let mut model = meridian_renderer::canvas::model::Model::default();
        let pace = meridian_renderer::canvas::model::Pace {
            speed: f64::INFINITY,
            reduced: false,
            ..meridian_renderer::canvas::model::Pace::default()
        };
        let (started, refused) = model.apply(&wire, Instant::now(), pace);
        assert!(!started);
        assert!(refused.is_none());
        assert!(!model.animating());
    }
}

#[test]
fn track_arrivals_collects_cookies_and_snap_layout_snaps_translation_without_stopping_scale() {
    let scene = |left: f32, top: f32, scale: f32| -> View<()> {
        crate::overlay![
            empty()
                .min_size(40.0, 40.0)
                .margin(Insets {
                    top,
                    left,
                    ..Insets::default()
                })
                .align(Align::Start, Align::Start)
                .scale(scale)
                .animate(Spring::SWIFT)
                .enter_from(90.0, 60.0, 1)
                .key(1)
        ]
        .into()
    };
    let mut canvas = Canvas::new(scene(140.0, 100.0, 1.0));
    canvas.mode.track_arrivals = true;
    let first_edits = canvas.draw(None);
    let cookies = canvas.ids.arrival_cookies();
    assert_eq!(
        cookies.len(),
        1,
        "tracked arrival must record its translation cookie: {first_edits:?}"
    );
    assert!(
        animations(&first_edits)
            .iter()
            .any(|a| a.channel == Channel::Translation && a.cookie == cookies[0])
    );

    canvas.mode.track_arrivals = false;
    canvas.mode.snap_layout = true;
    let shrunk_edits = canvas.draw(Some(scene(20.0, 20.0, 0.94)));
    assert!(
        canvas.ids.arrival_cookies().is_empty(),
        "snapping translation via Edit::Node must clear the canceled arrival cookie"
    );
    let anims = animations(&shrunk_edits);
    assert!(
        !anims.iter().any(|a| a.channel == Channel::Translation),
        "snap_layout must not spring-animate translation across a surface shift: {anims:?}"
    );
    assert!(
        anims.iter().any(|a| a.channel == Channel::Scale),
        "snap_layout keeps scale transitions smooth: {anims:?}"
    );
}

#[test]
fn tracked_arrivals_clear_when_replaced_snapped_or_unmounted() {
    let card = |left: f32, opacity: f32| -> View<()> {
        crate::overlay![
            empty()
                .min_size(40.0, 40.0)
                .margin(Insets {
                    left,
                    ..Insets::default()
                })
                .align(Align::Start, Align::Start)
                .opacity(opacity)
                .animate(Spring::SWIFT)
                .enter_from(90.0, 0.0, 1)
                .enter_opacity(0.0, 1)
                .key(1)
        ]
        .into()
    };
    let mut canvas = Canvas::new(card(140.0, 1.0));
    canvas.mode.track_arrivals = true;
    let _ = canvas.draw(None);
    assert_eq!(canvas.ids.arrival_cookies().len(), 2);

    // Replacing Opacity with a new spring drops only the Opacity cookie.
    let _ = canvas.draw(Some(card(140.0, 0.6)));
    assert_eq!(canvas.ids.arrival_cookies().len(), 1);

    // Snapping Translation via Edit::Node drops the remaining Translation cookie.
    canvas.mode.snap_layout = true;
    let _ = canvas.draw(Some(card(40.0, 0.6)));
    assert_eq!(canvas.ids.arrival_cookies(), [] as [u32; 0]);

    // Unmounting an arriving node drops its pending cookie via Edit::Destroy.
    let unmounted_card =
        crate::overlay![empty().min_size(40.0, 40.0).enter_from(90.0, 0.0, 1).key(1)].into();
    let mut unmount_canvas = Canvas::new(unmounted_card);
    unmount_canvas.mode.track_arrivals = true;
    let _ = unmount_canvas.draw(None);
    assert_eq!(unmount_canvas.ids.arrival_cookies().len(), 1);
    let _ = unmount_canvas.draw(Some(empty()));
    assert_eq!(unmount_canvas.ids.arrival_cookies(), [] as [u32; 0]);

    // Changing scale about center replaces both Scale and Translation.
    let scaled = |scale: f32| -> View<()> {
        crate::overlay![
            empty()
                .min_size(40.0, 40.0)
                .scale(scale)
                .animate(Spring::SWIFT)
                .enter_from(90.0, 0.0, 2)
                .enter_scaled(0.8, 2)
                .key(2)
        ]
        .into()
    };
    let mut scaled_canvas = Canvas::new(scaled(1.0));
    scaled_canvas.mode.track_arrivals = true;
    let _ = scaled_canvas.draw(None);
    assert_eq!(scaled_canvas.ids.arrival_cookies().len(), 2);
    let _ = scaled_canvas.draw(Some(scaled(0.94)));
    assert_eq!(scaled_canvas.ids.arrival_cookies(), [] as [u32; 0]);
}

#[test]
fn turn_keeps_centre_pivot_when_returning_to_zero() {
    let chevron = |angle: f32| -> View<()> {
        empty()
            .min_size(16.0, 16.0)
            .turn(angle)
            .animate(Spring::QUICK)
    };
    let mut canvas = Canvas::new(chevron(90.0));
    let _ = canvas.draw(None);
    let edits = canvas.draw(Some(chevron(0.0)));
    assert!(
        edits.iter().any(
            |e| matches!(e, Edit::Animate(a) if a.channel == Channel::Turn && a.target[0] == 0.0)
        ),
        "turn animates back to 0 degrees"
    );
    let snapped_pivot = edits.iter().any(|e| {
        matches!(
            e,
            Edit::Node {
                node: NodeData::Group(group),
                ..
            } if group.pivot == Point::default()
        )
    });
    assert!(
        !snapped_pivot,
        "pivot must stay at centre while rotating back to 0"
    );
}

#[test]
fn held_scale_glides_on_quick_spring() {
    let view: View<()> = empty().min_size(20.0, 20.0).held_scale(1.3);
    let mut canvas = Canvas::new(view);
    let _ = canvas.draw(None);

    canvas.root.touched.held = true;
    let grown = canvas.draw(None);
    assert!(
        grown.iter().any(|e| matches!(e, Edit::Animate(a) if a.channel == Channel::Scale && (a.target[0] - 1.3).abs() < 1e-4)),
        "held_scale animates scale up to 1.3"
    );

    canvas.root.touched.held = false;
    let shrunk = canvas.draw(None);
    assert!(
        shrunk.iter().any(|e| matches!(e, Edit::Animate(a) if a.channel == Channel::Scale && (a.target[0] - 1.0).abs() < 1e-4)),
        "held_scale animates scale back to 1.0"
    );
}

#[test]
fn phased_pulse_uses_sine_wave_and_springs_back_when_stopped() {
    let dot = |on: bool| -> View<()> { empty().min_size(6.0, 6.0).pulses_phased(on, 2.0) };
    let mut canvas = Canvas::new(dot(true));
    let edits = animations(&canvas.draw(None));
    assert!(
        matches!(
            &edits[..],
            [Animation {
                channel: Channel::Opacity,
                curve: Curve::Wave { sines, .. },
                ..
            }] if (sines[0].phase - 2.0).abs() < 1e-6
        ),
        "{edits:?}"
    );
    assert_eq!(canvas.draw(Some(dot(true))), []);

    let stopped = animations(&canvas.draw(Some(dot(false))));
    assert!(
        matches!(
            &stopped[..],
            [Animation {
                channel: Channel::Opacity,
                target,
                curve: Curve::Spring { .. },
                ..
            }] if (target[0] - 1.0).abs() < 1e-6
        ),
        "{stopped:?}"
    );
}

#[test]
fn attention_pulses_accent_overlay_on_counter_change_and_cleans_up_on_settle() {
    let view = |count: u32| -> View<()> { empty().min_size(40.0, 20.0).attention(count) };
    let mut canvas = Canvas::new(view(1));
    assert!(
        animations(&canvas.draw(None)).is_empty(),
        "first draw does not fire attention pulse"
    );

    let pulsed = canvas.draw(Some(view(2)));
    let cookie = animations(&pulsed)
        .into_iter()
        .find_map(|a| {
            (a.channel == Channel::Color && matches!(a.curve, Curve::Leap { leaps: 1, .. }))
                .then_some(a.cookie)
        })
        .expect("attention emits one-shot Color leap animation");
    assert!(cookie != 0);
    let overlay_id = canvas
        .root
        .sent
        .attention_node
        .as_ref()
        .expect("attention overlay node created")
        .0;

    canvas.settle(cookie);
    let settled = canvas.draw(None);
    assert!(
        settled.contains(&Edit::Destroy(overlay_id)),
        "settled attention overlay is destroyed"
    );
    assert!(canvas.root.sent.attention_node.is_none());

    // Resetting attention back to 0 must not trigger a second pulse.
    let cleared = canvas.draw(Some(view(0)));
    assert!(
        animations(&cleared).is_empty(),
        "resetting attention to 0 must not pulse: {cleared:?}"
    );
    assert!(canvas.root.sent.attention_node.is_none());

    // Setting a fresh non-zero counter after 0 triggers again.
    let retriggered = canvas.draw(Some(view(3)));
    assert!(
        animations(&retriggered)
            .iter()
            .any(|a| a.channel == Channel::Color
                && matches!(a.curve, Curve::Leap { leaps: 1, .. })),
        "re-triggering attention after reset pulses again: {retriggered:?}"
    );
}

#[test]
fn refused_reset_to_zero_does_not_shake() {
    let view = |count: u32| -> View<()> { empty().min_size(80.0, 32.0).refused(count) };
    let mut canvas = Canvas::new(view(0));
    assert_eq!(animations(&canvas.draw(None)), []);

    let first = animations(&canvas.draw(Some(view(1))));
    assert!(
        first
            .iter()
            .any(|a| a.channel == Channel::Translation && matches!(a.curve, Curve::Shake { .. })),
        "incrementing refused shakes: {first:?}"
    );

    let cleared = animations(&canvas.draw(Some(view(0))));
    assert!(
        cleared.is_empty(),
        "resetting refused back to 0 must not shake: {cleared:?}"
    );

    let second = animations(&canvas.draw(Some(view(2))));
    assert!(
        second
            .iter()
            .any(|a| a.channel == Channel::Translation && matches!(a.curve, Curve::Shake { .. })),
        "subsequent non-zero refusal shakes again: {second:?}"
    );
}

#[test]
fn enabled_toggle_glides_opacity_on_quick_spring() {
    use crate::view::WidgetInput;

    let view = |enabled: bool| -> View<()> {
        empty()
            .min_size(60.0, 24.0)
            .background([0.2, 0.4, 0.8, 1.0])
            .enabled(enabled)
    };
    let mut canvas = Canvas::new(view(true));
    let _ = canvas.draw(None);

    let disabled = animations(&canvas.draw(Some(view(false))));
    assert!(
        disabled.iter().any(|a| {
            a.channel == Channel::Opacity
                && matches!(a.curve, Curve::Spring { .. })
                && (a.target[0] - meridian_style::DISABLED).abs() < 1e-4
        }),
        "disabling glides opacity to DISABLED: {disabled:?}"
    );

    let reenabled = animations(&canvas.draw(Some(view(true))));
    assert!(
        reenabled.iter().any(|a| {
            a.channel == Channel::Opacity
                && matches!(a.curve, Curve::Spring { .. })
                && (a.target[0] - 1.0).abs() < 1e-4
        }),
        "re-enabling glides opacity back to 1.0: {reenabled:?}"
    );
}

#[test]
fn toggle_group_slides_thumb_between_selected_choices() {
    let group = |chosen: usize| -> View<()> {
        crate::toggle_group(
            [
                crate::Toggle::text("Create", ()),
                crate::Toggle::text("Restore", ()),
            ],
            Some(chosen),
        )
    };
    // Verify toggle_group does not claim spare space in an expanding column or row.
    let mut boxed = Canvas::new(
        crate::column![group(0).key("tg"), empty().expand()]
            .expand()
            .into(),
    );
    boxed.width = 400.0;
    let _ = boxed.draw(None);
    let tg = &boxed.root.children[0];
    assert!(
        tg.place.height < 48.0,
        "toggle_group keeps compact natural height in expanding column, got {}",
        tg.place.height
    );

    let mut canvas = Canvas::new(group(0));
    canvas.width = 240.0;
    let _ = canvas.draw(None);
    let track = &canvas.root.children[0];
    let thumb_h = track.children[0].place.height;
    assert!(
        thumb_h >= 24.0,
        "toggle_group thumb fills segment height without expand(), got {thumb_h}"
    );

    let switched = canvas.draw(Some(group(1)));
    assert!(
        animations(&switched)
            .iter()
            .any(|a| a.channel == Channel::Translation && a.target[0] > 10.0),
        "switching toggle_group slides thumb horizontally: {:?}",
        animations(&switched)
    );
}

#[test]
fn offset_velocity_and_on_settled_carry_velocity_and_deliver_cookie_message() {
    let mut canvas = Canvas::new(empty().min_size(100.0, 40.0).key(1).animate(Spring::SWIFT));
    let _ = canvas.draw(None);

    let dismissed = empty()
        .min_size(100.0, 40.0)
        .key(1)
        .animate(Spring::SWIFT)
        .offset(392.0, 0.0)
        .offset_velocity(850.0, 0.0)
        .opacity(0.0)
        .on_settled(());
    let edits = canvas.draw(Some(dismissed));
    let mut cookies = Vec::new();
    let mut trans_vel = None;
    for edit in &edits {
        if let Edit::Animate(anim) = edit {
            if anim.channel == Channel::Translation {
                trans_vel = anim.velocity;
            }
            cookies.push((anim.channel, anim.cookie));
        }
    }
    assert_eq!(trans_vel, Some([850.0, 0.0, 0.0, 0.0]));
    assert_eq!(cookies.len(), 2, "both translation and opacity animate");
    let trans_cookie = cookies
        .iter()
        .find_map(|&(ch, c)| (ch == Channel::Translation).then_some(c))
        .expect("translation cookie");
    let opacity_cookie = cookies
        .iter()
        .find_map(|&(ch, c)| (ch == Channel::Opacity).then_some(c))
        .expect("opacity cookie");
    assert_ne!(trans_cookie, 0);
    assert_ne!(opacity_cookie, 0);
    assert_ne!(trans_cookie, opacity_cookie);

    // Settling translation alone (e.g. under reduced motion) must not fire
    // on_settled while opacity is still fading.
    assert_eq!(canvas.settle(trans_cookie), []);
    assert_eq!(canvas.settle(opacity_cookie), [()]);
    // Settling again with the same cookies does not fire a second time.
    assert_eq!(canvas.settle(opacity_cookie), []);
    assert_eq!(canvas.tell_settled(), []);

    // Arming on_settled on a node drawn for the first time (no transition
    // starts) must report settled once without leaking the callback.
    let mut never_drawn = Canvas::new(
        empty()
            .min_size(100.0, 40.0)
            .key(2)
            .animate(Spring::SWIFT)
            .offset(392.0, 0.0)
            .opacity(0.0)
            .on_settled(()),
    );
    let _ = never_drawn.draw(None);
    assert_eq!(never_drawn.tell_settled(), [()]);
    // Subsequent redraws with on_settled still attached do not re-fire.
    let _ = never_drawn.draw(None);
    assert_eq!(never_drawn.tell_settled(), []);
}

#[test]
fn tell_settled_skips_clean_trees_and_preserves_preorder_and_deferred_delivery() {
    let mut plain = Canvas::new(
        crate::column![
            empty().min_size(40.0, 20.0).key(1),
            empty().min_size(40.0, 20.0).key(2),
        ]
        .into(),
    );
    let _ = plain.draw(None);
    assert!(
        !plain.root.sent.subtree_settled_now,
        "views without on_settled leave subtree_settled_now clear"
    );
    assert_eq!(plain.tell_settled(), []);

    let tree: View<u8> = crate::column![
        crate::column![empty().min_size(20.0, 20.0).key(10).on_settled(2_u8)]
            .key(1)
            .on_settled(1_u8),
        empty().min_size(20.0, 20.0).key(20).on_settled(3_u8),
    ]
    .into();
    let mut root = crate::draw::drawn(tree, 200.0, 100.0);
    assert!(root.sent.subtree_settled_now);
    let mut told = Vec::new();
    root.tell_settled(&mut told);
    assert_eq!(told, [1, 2, 3]);
    assert!(!root.sent.subtree_settled_now);
    assert!(!root.children[0].sent.subtree_settled_now);
    assert!(!root.children[1].sent.subtree_settled_now);

    // Drawing again before tell_settled runs (e.g. hidden surface) preserves
    // pending delivery even when the second draw hits the subtree_clean path.
    let mut deferred =
        Canvas::new(crate::column![empty().min_size(20.0, 20.0).key(30).on_settled(())].into());
    let _ = deferred.draw(None);
    let _ = deferred.draw(None);
    assert!(deferred.root.sent.subtree_settled_now);
    assert_eq!(deferred.tell_settled(), [()]);
    assert!(!deferred.root.sent.subtree_settled_now);
    let _ = deferred.draw(None);
    assert!(!deferred.root.sent.subtree_settled_now);
    assert_eq!(deferred.tell_settled(), []);
}

#[test]
fn snap_layout_suppresses_layout_transitions_entering_fades_arrivals_and_sinking_translation() {
    let scene = |wide: bool, show_bar: bool, left: f32, show_card: bool| -> View<()> {
        let panel = empty()
            .min_size(80.0, 40.0)
            .margin(Insets {
                left,
                ..Insets::default()
            })
            .align(Align::Start, Align::Start)
            .press_scale()
            .key("panel");
        let bar = show_bar.then(|| {
            empty()
                .min_size(120.0, 32.0)
                .align(Align::Center, Align::End)
                .slide_fade_transition(Spring::SWIFT, 0.0, 16.0)
                .key("bar")
        });
        let card = show_card.then(|| {
            empty()
                .min_size(60.0, 40.0)
                .align(Align::End, Align::Start)
                .enter_from(80.0, 0.0, 1)
                .key("card")
        });
        crate::overlay![panel, ..bar, ..card]
            .transition(Spring::SMOOTH, wide)
            .into()
    };

    let mut canvas = Canvas::new(scene(true, false, 0.0, false));
    let _ = canvas.draw(None);

    // Resize frame crossing breakpoint while panel is pressed: transition key
    // changes, slide_fade bar mounts, arrival card mounts, and panel shifts.
    canvas.root.children[0].touched.pressed = true;
    canvas.root.sent.subtree_clean = false;
    canvas.mode.snap_layout = true;
    let resize_edits = canvas.draw(Some(scene(false, true, 40.0, true)));
    let layout_anims: Vec<_> = animations(&resize_edits)
        .into_iter()
        .filter(|a| matches!(a.channel, Channel::Translation | Channel::Bounds))
        .collect();
    assert!(
        layout_anims.is_empty(),
        "snap_layout must not emit Translation or Bounds animations: {layout_anims:?}"
    );
    assert!(
        animations(&resize_edits)
            .iter()
            .any(|a| a.channel == Channel::Scale),
        "pressed scale animation remains active while translation snaps"
    );

    // Next frame at fixed size (same pressed state, layout shifts) must NOT fire
    // a delayed transition from the resize breakpoint change.
    canvas.mode.snap_layout = false;
    let settled_edits = canvas.draw(Some(scene(false, true, 60.0, true)));
    let delayed_anims: Vec<_> = animations(&settled_edits)
        .into_iter()
        .filter(|a| a.channel == Channel::Translation)
        .collect();
    assert!(
        delayed_anims.is_empty(),
        "breakpoint transition consumed during snap_layout must not fire on the next frame: {delayed_anims:?}"
    );

    // Releasing press at fixed size still animates, and a non-resize transition
    // key change afterwards still animates smoothly.
    canvas.root.children[0].touched.pressed = false;
    canvas.root.sent.subtree_clean = false;
    let _ = canvas.draw(Some(scene(false, true, 60.0, true)));
    let toggled_edits = canvas.draw(Some(scene(true, true, 0.0, true)));
    assert!(
        animations(&toggled_edits)
            .iter()
            .any(|a| a.channel == Channel::Translation),
        "non-resize transition must still animate Translation"
    );
}

#[test]
fn switch_lens_flight_under_reduced_motion_keeps_subtree_clean_consistent() {
    use meridian_style::{Choices, Style};

    let glass_style = Style::new(Choices {
        app: true,
        glass: true,
        glass_apps: true,
        ..Choices::default()
    });
    let build = |on: bool| -> View<()> { crate::switch(on).key("toggle").styled_in(&glass_style) };

    // Flipping a Switch while animations are disabled (`reduced_motion = true`)
    // must disarm `lens_flight` before group pose is computed so the afresh
    // debug check never sees stray Translation/Scale edits.
    let mut canvas = Canvas::new(build(false));
    canvas.mode.pace.reduced = true;
    let _ = canvas.draw(None);
    let flipped = canvas.draw(Some(build(true)));
    assert!(
        !flipped.iter().any(|e| matches!(
            e,
            Edit::Node {
                node: NodeData::Glass(_),
                ..
            }
        )),
        "reduced motion switch flip must not leave an optical flight lens active"
    );

    // Turning animations off mid-flight while a Switch lens flight is active
    // must clear the active flight cleanly without panicking or leaving a lens.
    let mut live = Canvas::new(build(false));
    let _ = live.draw(None);
    let _ = live.draw(Some(build(true)));
    live.mode.pace.reduced = true;
    live.root.sent.subtree_clean = false;
    let _ = live.draw(Some(build(true)));
}

#[test]
fn press_scale_button_with_owned_popover_unsinks_without_debug_mismatch() {
    let mut canvas = Canvas::new(empty::<()>().min_size(60.0, 32.0).press_scale());
    canvas.root.touched.pressed = true;
    let _ = canvas.draw(None);
    assert!(canvas.root.sent.subtree_clean);

    // Release press while an owned popover is open: effective touched.pressed
    // stays true for highlight paint, while raw press state must still trigger
    // redraw so press_scale returns cleanly to 1.0 without hitting passed_over.
    canvas.root.popover = Some(crate::tree::Popover::context_menu(
        empty(),
        (0.0, 0.0),
        false,
        None,
        false,
    ));
    canvas.root.touched.pressed = false;
    let edits = canvas.draw(None);
    let scale_anim = animations(&edits)
        .into_iter()
        .find(|anim| anim.channel == Channel::Scale)
        .expect("releasing press with owned popover must emit unsink Scale animation");
    assert_eq!(scale_anim.target, [1.0, 1.0, 0.0, 0.0]);
    assert_eq!(canvas.draw(None), []);
}

#[test]
fn held_optical_drag_lens_does_not_lift_or_stretch_under_reduced_motion() {
    use meridian_style::{Choices, Style};

    let glass_style = Style::new(Choices {
        app: true,
        glass: true,
        glass_apps: true,
        ..Choices::default()
    });
    let build = || crate::slider(0.5, |_, _| ()).styled_in(&glass_style);

    let mut live = Canvas::new(build());
    let _ = live.draw(None);
    live.root.children[1].touched.held = true;
    live.root.children[1].touched.lens_stretch = crate::lens::quantize_stretch(0.8);
    live.root.sent.subtree_clean = false;
    let lifted = live.draw(None);
    let knob = group_of(&live.root.children[1]);
    let lift_scale = animations(&lifted)
        .into_iter()
        .find(|anim| anim.node == knob && anim.channel == Channel::Scale)
        .expect("normal motion lifts and stretches held lens");
    assert!(lift_scale.target[0] > 1.0 && lift_scale.target[0] > lift_scale.target[1]);

    // Switching reduced_motion or disabling animations without clearing
    // subtree_clean must snap the held lens back to 1.0x via DrawnFrom.
    for pace in [
        crate::draw::Pace {
            speed: 1.0,
            reduced: true,
            ..crate::draw::Pace::default()
        },
        crate::draw::Pace {
            speed: f64::INFINITY,
            reduced: false,
            ..crate::draw::Pace::default()
        },
    ] {
        let mut switched = Canvas::new(build());
        let _ = switched.draw(None);
        switched.root.children[1].touched.held = true;
        switched.root.children[1].touched.lens_stretch = crate::lens::quantize_stretch(0.8);
        switched.root.sent.subtree_clean = false;
        let _ = switched.draw(None);
        let switched_knob = group_of(&switched.root.children[1]);
        switched.mode.pace = pace;
        let snapped = switched.draw(None);
        let group_scale = snapped.iter().find_map(|edit| match edit {
            Edit::Node {
                id,
                node: NodeData::Group(group),
            } if *id == switched_knob => Some(group.scale),
            _ => None,
        });
        assert_eq!(group_scale, Some(Point { x: 1.0, y: 1.0 }));

        let mut fresh = Canvas::new(build());
        fresh.mode.pace = pace;
        fresh.root.children[1].touched.held = true;
        fresh.root.children[1].touched.lens_stretch = crate::lens::quantize_stretch(0.8);
        let edits = fresh.draw(None);
        let fresh_knob = group_of(&fresh.root.children[1]);
        let initial_scale = edits.iter().find_map(|edit| match edit {
            Edit::Node {
                id,
                node: NodeData::Group(group),
            } if *id == fresh_knob => Some(group.scale),
            _ => None,
        });
        assert_eq!(initial_scale, Some(Point { x: 1.0, y: 1.0 }));
        assert!(
            !animations(&edits)
                .iter()
                .any(|anim| anim.node == fresh_knob && anim.channel == Channel::Scale)
        );
    }
}

#[test]
fn enter_turned_and_enter_lift_animate_turn_and_lift_impulse_and_respect_reduced_motion() {
    let shadow = BoxShadow {
        offset: Point { x: 0.0, y: 6.0 },
        blur: 18.0,
        spread: 0.0,
        color: [0.0, 0.0, 0.0, 0.25],
        inset: false,
    };
    let tile = |arrival: u32| -> View<()> {
        empty()
            .min_size(80.0, 60.0)
            .box_shadow(shadow)
            .animate(Spring::SWIFT)
            .enter_turned(4.2, arrival)
            .enter_lift(10.0, arrival)
    };
    let mut canvas = Canvas::new(tile(1));
    let edits = canvas.draw(None);
    let group = group_of(&canvas.root);
    let initial = edits.iter().find_map(|edit| match edit {
        Edit::Node {
            id,
            node: NodeData::Group(g),
        } if *id == group => Some((g.turn, g.pivot)),
        _ => None,
    });
    assert_eq!(
        initial,
        Some((
            4.2,
            Point {
                x: canvas.root.place.width / 2.0,
                y: canvas.root.place.height / 2.0,
            }
        ))
    );
    let anims = animations(&edits);
    assert!(
        anims
            .iter()
            .any(|a| a.node == group && a.channel == Channel::Turn && a.target[0] == 0.0),
        "enter_turned animates Turn back to resting 0: {anims:?}"
    );
    assert!(
        anims.iter().any(|a| a.node == group
            && a.channel == Channel::Translation
            && a.velocity.is_some_and(|v| v[1] < 0.0)),
        "enter_lift carries upward velocity impulse on Translation: {anims:?}"
    );
    assert!(
        anims.iter().any(|a| a.node == group
            && a.channel == Channel::Scale
            && a.velocity.is_some_and(|v| v[0] > 0.0)),
        "enter_lift carries centered outward scale pop velocity: {anims:?}"
    );
    assert!(
        !anims
            .iter()
            .any(|a| a.channel == Channel::Color && matches!(a.curve, Curve::Leap { .. })),
        "enter_lift keeps the normal resting shadow with no extra shadow bloom: {anims:?}"
    );
    assert_eq!(canvas.draw(Some(tile(1))), []);

    // Under reduced motion, enter_turned and enter_lift emit zero spatial animations.
    let mut reduced = Canvas::new(tile(1));
    reduced.mode.pace.reduced = true;
    let reduced_edits = reduced.draw(None);
    assert_eq!(animations(&reduced_edits), []);
}

#[test]
fn fade_pose_and_fade_lift_animate_open_close_hidden_cycle_and_respect_reduced_motion() {
    use crate::draw::Fade;
    use crate::view::FadePose;

    let shadow = BoxShadow {
        offset: Point { x: 0.0, y: 8.0 },
        blur: 20.0,
        spread: 0.0,
        color: [0.0, 0.0, 0.0, 0.3],
        inset: false,
    };
    let card = || -> View<()> {
        crate::overlay![
            empty()
                .min_size(120.0, 80.0)
                .box_shadow(shadow)
                .fade_pose(Spring::SWIFT, Some(0.92), 0.0, -14.0, 1.6)
                .fade_lift(8.0)
                .key("card")
        ]
        .into()
    };

    // Start hidden (Surface::fading().hidden(true) -> Fade::Gone), then reveal (Fade::In),
    // then hide (Fade::Out).
    let mut canvas = Canvas::new(card());
    let _ = canvas.draw_fade(None, Some(Fade::Gone(FadePose::default())));
    assert!(canvas.root.children[0].sent.pose_hidden);

    let open = canvas.draw_fade(None, Some(Fade::In(Spring::SWIFT, FadePose::default())));
    let card_id = group_of(&canvas.root.children[0]);
    let open_anims = animations(&open);
    assert!(
        open_anims
            .iter()
            .any(|a| a.node == card_id && a.channel == Channel::Turn && a.target[0] == 0.0),
        "fade_pose Turn settles to 0 on reveal: {open_anims:?}"
    );
    assert!(
        open_anims.iter().any(|a| a.node == card_id
            && a.channel == Channel::Scale
            && a.velocity.is_some_and(|v| v[0] > 0.0)),
        "fade_lift carries scale pop velocity on reveal: {open_anims:?}"
    );
    assert!(
        open_anims.iter().any(|a| a.node == card_id
            && a.channel == Channel::Translation
            && a.velocity.is_some_and(|v| v[1] < 0.0)),
        "fade_lift carries upward velocity impulse on reveal: {open_anims:?}"
    );
    assert!(
        !open_anims
            .iter()
            .any(|a| a.channel == Channel::Color && matches!(a.curve, Curve::Leap { .. })),
        "fade_lift keeps resting shadow without extra shadow bloom: {open_anims:?}"
    );
    // Steady frame 2 emits zero duplicate edits or re-triggers.
    assert_eq!(
        canvas.draw_fade(None, Some(Fade::In(Spring::SWIFT, FadePose::default()))),
        []
    );

    let close = canvas.draw_fade(None, Some(Fade::Out(Spring::SWIFT, 7, FadePose::default())));
    let close_anims = animations(&close);
    assert!(
        close_anims.iter().any(|a| a.node == card_id
            && a.channel == Channel::Turn
            && (a.target[0] - 1.6).abs() < 1e-4),
        "fade_pose Turn animates out on close: {close_anims:?}"
    );
    assert!(
        close_anims.iter().any(|a| a.node == card_id
            && a.channel == Channel::Scale
            && (a.target[0] - 0.92).abs() < 1e-4),
        "fade_pose Scale animates out on close: {close_anims:?}"
    );

    // Reduced motion keeps opacity fade on root and skips spatial pose on card.
    let mut reduced = Canvas::new(card());
    reduced.mode.pace.reduced = true;
    let reduced_open = reduced.draw_fade(None, Some(Fade::In(Spring::SWIFT, FadePose::default())));
    let reduced_card = group_of(&reduced.root.children[0]);
    let reduced_anims = animations(&reduced_open);
    assert!(
        !reduced_anims.iter().any(|a| a.node == reduced_card),
        "reduced motion skips spatial fade_pose and fade_lift on child card: {reduced_anims:?}"
    );
    assert!(
        reduced_anims
            .iter()
            .any(|a| a.channel == Channel::Opacity && a.target[0] == 1.0),
        "reduced motion preserves calm opacity fade on root"
    );
}

#[test]
fn lift_impulse_velocity_scales_with_motion_speed_and_skips_when_animations_disabled() {
    use crate::draw::Fade;
    use crate::view::FadePose;

    let shadow = BoxShadow {
        offset: Point { x: 0.0, y: 8.0 },
        blur: 18.0,
        spread: 0.0,
        color: [0.0, 0.0, 0.0, 0.3],
        inset: false,
    };
    let lifted_vy = |speed: f64| -> f32 {
        let mut canvas = Canvas::new(
            empty()
                .min_size(120.0, 80.0)
                .box_shadow(shadow)
                .enter_lift(8.0, 1)
                .animate(Spring::SWIFT),
        );
        canvas.mode.pace = crate::draw::Pace {
            speed,
            reduced: false,
            style: meridian_motion::MotionStyle::StackLift,
        };
        let edits = canvas.draw(None);
        animations(&edits)
            .into_iter()
            .find(|a| a.channel == Channel::Translation)
            .and_then(|a| a.velocity)
            .expect("lift translation impulse")[1]
    };

    let base_vy = lifted_vy(1.0);
    let slow_vy = lifted_vy(0.25);
    let fast_vy = lifted_vy(2.0);
    assert!(base_vy < -10.0, "upward lift velocity must be negative");
    assert!(
        ((slow_vy / base_vy) - 0.25).abs() < 1e-3,
        "0.25x pace must scale lift impulse velocity to 0.25x: slow={slow_vy}, base={base_vy}"
    );
    assert!(
        ((fast_vy / base_vy) - 2.0).abs() < 1e-3,
        "2.0x pace must scale lift impulse velocity to 2.0x: fast={fast_vy}, base={base_vy}"
    );

    // animations = false (`speed = INFINITY, reduced = false`) skips spatial arrival & fade_pose.
    let mut off_arrival = Canvas::new(
        empty()
            .min_size(100.0, 60.0)
            .box_shadow(shadow)
            .enter_turned(2.0, 1)
            .enter_lift(8.0, 1),
    );
    off_arrival.mode.pace.speed = f64::INFINITY;
    assert_eq!(animations(&off_arrival.draw(None)), []);
    assert!(!off_arrival.root.sent.turned);

    let mut off_fade = Canvas::new(
        crate::overlay![
            empty()
                .min_size(100.0, 60.0)
                .box_shadow(shadow)
                .fade_pose(Spring::SWIFT, Some(0.90), 0.0, 12.0, 2.0)
                .fade_lift(8.0)
        ]
        .into(),
    );
    off_fade.mode.pace.speed = f64::INFINITY;
    let edits = off_fade.draw_fade(None, Some(Fade::In(Spring::SWIFT, FadePose::default())));
    let child_id = group_of(&off_fade.root.children[0]);
    assert!(
        !animations(&edits).iter().any(|a| a.node == child_id),
        "animations=false must skip spatial fade_pose on child: {edits:?}"
    );
    assert!(!off_fade.root.children[0].sent.turned);
}

#[test]
fn press_scale_adapts_press_and_hover_choreography_per_preset_and_snaps_under_reduced_motion() {
    use meridian_motion::MotionStyle;

    let sample = |style: MotionStyle, reduced: bool, hovered: bool, pressed: bool| -> (f32, f32) {
        let styled = meridian_style::Style::new(meridian_style::Choices {
            motion_style: style,
            ..meridian_style::Choices::default()
        });
        let make = || -> View<()> {
            View::from(crate::overlay![
                crate::button("Save")
                    .min_size(80.0, 34.0)
                    .align(Align::Start, Align::Start)
            ])
            .styled_in(&styled)
        };
        let mut canvas = Canvas::new(make());
        canvas.mode.pace = crate::draw::Pace {
            speed: 1.0,
            reduced,
            style,
        };
        let _ = canvas.draw(None);
        canvas.root.children[0].touched.hovered = hovered;
        canvas.root.children[0].touched.pressed = pressed;
        canvas.root.sent.subtree_clean = false;
        let _ = canvas.draw(Some(make()));
        let (_, sent) = canvas.root.children[0]
            .sent
            .group
            .as_ref()
            .expect("button group");
        let scale = sent.channel(Channel::Scale).expect("scale")[0];
        let ty = sent.channel(Channel::Translation).expect("translation")[1];
        (scale, ty)
    };

    // DepthPeel: calm 0.95 press sink, zero hover lift.
    let (dp_hover_s, dp_hover_y) = sample(MotionStyle::DepthPeel, false, true, false);
    let (dp_press_s, dp_press_y) = sample(MotionStyle::DepthPeel, false, true, true);
    assert!((dp_hover_s - 1.0).abs() < 1e-4 && dp_hover_y.abs() < 1e-4);
    assert!((dp_press_s - 0.95).abs() < 1e-4);
    assert!((dp_press_y - (1.0 - 0.95) * 34.0 / 2.0).abs() < 1e-3);

    // MagneticFan: 1.015 hover swell, deeper 0.935 press sink.
    let (mf_hover_s, _) = sample(MotionStyle::MagneticFan, false, true, false);
    let (mf_press_s, _) = sample(MotionStyle::MagneticFan, false, true, true);
    assert!((mf_hover_s - 1.015).abs() < 1e-4);
    assert!((mf_press_s - 0.935).abs() < 1e-4);

    // StackLift: upward hover lift (-1.2px) and downward press depress (+1.5px).
    let (sl_hover_s, sl_hover_y) = sample(MotionStyle::StackLift, false, true, false);
    let (sl_press_s, sl_press_y) = sample(MotionStyle::StackLift, false, true, true);
    assert!((sl_hover_s - 1.01).abs() < 1e-4);
    assert!((sl_hover_y - ((1.0 - 1.01) * 34.0 / 2.0 - 1.2)).abs() < 1e-3);
    assert!((sl_press_s - 0.95).abs() < 1e-4);
    assert!((sl_press_y - ((1.0 - 0.95) * 34.0 / 2.0 + 1.5)).abs() < 1e-3);

    // Reduced motion snaps scale to 1.0 and translation to 0.0 across presets.
    for style in [
        MotionStyle::DepthPeel,
        MotionStyle::MagneticFan,
        MotionStyle::StackLift,
    ] {
        let (s, y) = sample(style, true, true, true);
        assert!((s - 1.0).abs() < 1e-4 && y.abs() < 1e-4);
    }
}

#[test]
fn controls_apply_preset_indicator_scales_held_scales_and_press_feedback() {
    use crate::draw::drawn_in_style;
    use meridian_motion::MotionStyle;

    let style_for = |motion_style: MotionStyle| {
        meridian_style::Style::new(meridian_style::Choices {
            motion_style,
            shadows: true,
            ..meridian_style::Choices::default()
        })
    };
    let dp = style_for(MotionStyle::DepthPeel);
    let mf = style_for(MotionStyle::MagneticFan);
    let sl = style_for(MotionStyle::StackLift);

    // Checkbox & radio unchecked indicator scale differs per preset with normal resting shadows.
    let unchecked_tick = |style: &meridian_style::Style| {
        let node = drawn_in_style(crate::check::<()>(false), style, 40.0, 40.0);
        assert!(node.look.sinks, "checkbox carries press_scale");
        node.children[0].look.scale
    };
    assert!((unchecked_tick(&dp) - 0.5).abs() < 1e-4);
    assert!((unchecked_tick(&mf) - 0.3).abs() < 1e-4);
    assert!((unchecked_tick(&sl) - 0.4).abs() < 1e-4);

    let checked_dp = drawn_in_style(crate::check::<()>(true), &dp, 40.0, 40.0);
    let checked_sl = drawn_in_style(crate::check::<()>(true), &sl, 40.0, 40.0);
    assert!(checked_dp.look.box_shadow.is_none());
    assert!(checked_sl.look.box_shadow.is_none());

    let radio_sl = drawn_in_style(crate::radio::<()>(true), &sl, 40.0, 40.0);
    assert!(radio_sl.look.sinks && radio_sl.look.box_shadow.is_none());

    // Switch carries press_scale and normal resting knob without extra shadow.
    let sw_dp = drawn_in_style(crate::switch::<()>(true), &dp, 60.0, 40.0);
    let sw_sl = drawn_in_style(crate::switch::<()>(true), &sl, 60.0, 40.0);
    assert!(sw_dp.look.sinks && sw_dp.children[0].look.box_shadow.is_none());
    assert!(sw_sl.look.sinks && sw_sl.children[0].look.box_shadow.is_none());

    // Slider knob held_scale differs across presets while keeping normal resting shadow.
    let slider_knob = |style: &meridian_style::Style| {
        let node = drawn_in_style(crate::slider(0.5, |_, _| ()), style, 200.0, 40.0);
        let knob = &node.children[1];
        (knob.look.held_scale, knob.look.box_shadow.map(|s| s.blur))
    };
    assert_eq!(slider_knob(&dp), (Some(1.3), Some(3.0)));
    assert_eq!(slider_knob(&mf), (Some(1.36), Some(3.0)));
    assert_eq!(slider_knob(&sl), (Some(1.26), Some(3.0)));

    // Segmented control thumb keeps normal resting shadow across all presets.
    let toggle_blur = |style: &meridian_style::Style| {
        let group = crate::toggle_group(
            [crate::Toggle::text("A", ()), crate::Toggle::text("B", ())],
            Some(0),
        );
        let node = drawn_in_style(group, style, 200.0, 40.0);
        node.children[0].children[0].look.box_shadow.map(|s| s.blur)
    };
    assert_eq!(toggle_blur(&dp), Some(3.0));
    assert_eq!(toggle_blur(&mf), Some(3.0));
    assert_eq!(toggle_blur(&sl), Some(3.0));
}

#[test]
fn turned_pivot_clears_after_settling_to_zero_so_resizes_keep_origin_pivot() {
    let view = |deg: f32| -> View<()> {
        empty()
            .min_size(80.0, 40.0)
            .animate(Spring::QUICK)
            .turn(deg)
            .key("chevron")
    };
    let mut canvas = Canvas::new(view(90.0));
    let _ = canvas.draw(None);
    assert!(canvas.root.sent.turned);

    // Turning back to 0 keeps the centered pivot while the return spring settles.
    let _ = canvas.draw(Some(view(0.0)));
    assert!(canvas.root.sent.turned);
    assert!(canvas.root.sent.turn_until.is_some());
    let pivot = |node: &Node<()>| match node.sent.group.as_ref() {
        Some((_, NodeData::Group(group))) => group.pivot,
        other => panic!("expected group, got {other:?}"),
    };
    assert!(pivot(&canvas.root).x > 0.0);

    // Once settled past turn_until, turned clears and pivot returns to (0, 0).
    canvas.now += Duration::from_secs(2);
    let _ = canvas.draw(None);
    assert!(!canvas.root.sent.turned);
    assert_eq!(canvas.root.sent.turn_until, None);
    assert_eq!(pivot(&canvas.root), meridian_canvas::Point::default());

    // Subsequent resizes keep pivot at (0, 0).
    canvas.width = 260.0;
    let _ = canvas.draw(None);
    assert!(!canvas.root.sent.turned);
    assert_eq!(pivot(&canvas.root), meridian_canvas::Point::default());

    // enter_turned arrival also clears turned once its settling window elapses.
    let mut arrived = Canvas::new(
        empty()
            .min_size(100.0, 50.0)
            .enter_turned(2.0, "card")
            .animate(Spring::QUICK),
    );
    let _ = arrived.draw(None);
    assert!(arrived.root.sent.turned);
    assert!(arrived.root.sent.turn_until.is_some());
    arrived.now += Duration::from_secs(2);
    let _ = arrived.draw(None);
    assert!(!arrived.root.sent.turned);
    assert_eq!(pivot(&arrived.root), meridian_canvas::Point::default());
}
