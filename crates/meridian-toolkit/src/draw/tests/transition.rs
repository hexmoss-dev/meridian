use super::*;

#[test]
fn a_stack_draws_only_the_view_it_shows_and_keeps_the_others() {
    let pages = |shown| {
        stack(
            shown,
            [
                empty().key(1).background([1.0, 0.0, 0.0, 1.0]),
                empty().key(2).background([0.0, 0.0, 1.0, 1.0]),
            ],
        )
    };
    let mut canvas = Canvas::new(pages(2).into());
    let edits = canvas.draw(None);
    assert_eq!(root_children(&canvas, &edits), ["group"]);
    let second = canvas.root.children[1].sent.group.as_ref().unwrap().0;
    assert!(canvas.root.children[0].sent.group.is_none());
    let edits = canvas.draw(Some(pages(1).into()));
    assert!(
        !edits.iter().any(|edit| matches!(edit, Edit::Destroy(_))),
        "{edits:?}"
    );
    let first = canvas.root.children[0].sent.group.as_ref().unwrap().0;
    assert!(
        edits.iter().any(|edit| matches!(edit,
            Edit::Children { children, .. } if *children == [first])),
        "{edits:?}"
    );
    let edits = canvas.draw(Some(pages(2).into()));
    assert!(
        edits.iter().any(|edit| matches!(edit,
            Edit::Children { children, .. } if *children == [second])),
        "{edits:?}"
    );
    assert_eq!(edits.len(), 1, "{edits:?}");
}

#[test]
fn an_animated_view_taken_away_fades_out_before_it_goes() {
    let both = || {
        crate::column![
            empty()
                .key(1)
                .min_size(10.0, 10.0)
                .animate(Spring::SWIFT)
                .background([1.0; 4]),
            empty().key(2).min_size(10.0, 10.0).background([1.0; 4]),
        ]
    };
    let mut canvas = Canvas::new(both().into());
    canvas.draw(None);
    let (leaving, staying) = (
        group_of(&canvas.root.children[0]),
        group_of(&canvas.root.children[1]),
    );
    let edits = canvas.draw(Some(
        crate::column![empty().key(2).min_size(10.0, 10.0).background([1.0; 4])].into(),
    ));
    let faded = animations(&edits);
    assert!(
        matches!(&faded[..], [Animation { node, channel: Channel::Opacity, target: [0.0, ..], cookie, .. }]
            if *node == leaving && *cookie != 0),
        "{edits:?}"
    );
    assert!(
        !edits.iter().any(|edit| matches!(edit, Edit::Destroy(_))),
        "{edits:?}"
    );
    assert_eq!(canvas.root.sent.children, [leaving, staying]);
    assert_eq!(canvas.draw(None), []);
    canvas.settle(faded[0].cookie);
    let edits = canvas.draw(None);
    assert_eq!(
        edits
            .iter()
            .filter(|edit| matches!(edit, Edit::Destroy(_)))
            .count(),
        2
    );
    assert_eq!(canvas.root.sent.children, [staying]);
}

#[test]
fn what_is_in_a_transition_glides_to_its_new_place_each_time_it_is_another() {
    let laid = |transition: u32, left: f32| -> View<()> {
        View::from(crate::overlay![
            empty()
                .key(1)
                .background([1.0, 0.0, 0.0, 1.0])
                .margin(crate::view::Insets {
                    left,
                    ..crate::view::Insets::default()
                })
        ])
        .transition(Spring::QUICK, transition)
    };
    let mut canvas = Canvas::new(laid(0, 0.0));
    canvas.draw(None);
    let moved = group_of(&canvas.root.children[0]);
    let edits = canvas.draw(Some(laid(1, 50.0)));
    let glided: Vec<_> = animations(&edits)
        .into_iter()
        .filter(|animation| animation.node == moved)
        .map(|animation| (animation.channel, animation.target[0], animation.curve))
        .collect();
    assert_eq!(
        glided,
        [(Channel::Translation, 50.0, super::curve(Spring::QUICK))],
        "{edits:?}"
    );
    let edits = canvas.draw(Some(laid(1, 80.0)));
    let glided: Vec<_> = animations(&edits)
        .into_iter()
        .filter(|animation| animation.node == moved)
        .map(|animation| (animation.channel, animation.target[0]))
        .collect();
    assert_eq!(
        glided,
        [(Channel::Translation, 80.0)],
        "jumped while the transition still glides"
    );
    if let Some((_, began)) = &mut canvas.root.sent.transition {
        *began = began.and_then(|began| began.checked_sub(std::time::Duration::from_secs(1)));
    }
    let edits = canvas.draw(Some(laid(1, 100.0)));
    assert_eq!(
        animations(&edits),
        [],
        "glided in a transition that had settled"
    );
}

#[test]
fn a_crossfading_stack_fades_out_a_view_taken_off_it_as_another_fades_in() {
    let shown = |key: u32| stack(key, [empty().key(key)]).crossfade(Spring::SWIFT);
    let mut canvas = Canvas::new(shown(1).into());
    canvas.draw(None);
    let first = group_of(&canvas.root.children[0]);
    let edits = canvas.draw(Some(shown(2).into()));
    let second = group_of(&canvas.root.children[0]);
    let faded = animations(&edits);
    let out = faded
        .iter()
        .find(|fade| fade.node == first)
        .expect("the first fading out");
    assert!(
        faded
            .iter()
            .any(|fade| fade.node == second && fade.target[0] == 1.0),
        "{faded:?}"
    );
    assert_eq!(out.target[0], 0.0);
    assert_eq!(canvas.root.sent.children, [first, second]);
    canvas.settle(out.cookie);
    canvas.draw(None);
    assert_eq!(canvas.root.sent.children, [second]);
}

#[test]
fn a_crossfading_stack_fades_one_view_in_as_the_other_fades_out() {
    let pages = |shown| {
        stack(
            shown,
            [
                empty().key(1).background([1.0, 0.0, 0.0, 1.0]),
                empty().key(2).background([0.0, 0.0, 1.0, 1.0]).opacity(0.5),
            ],
        )
        .crossfade(Spring::SWIFT)
    };
    let mut canvas = Canvas::new(pages(1).into());
    assert_eq!(animations(&canvas.draw(None)), []);
    let edits = canvas.draw(Some(pages(2).into()));
    let (first, second) = (
        group_of(&canvas.root.children[0]),
        group_of(&canvas.root.children[1]),
    );
    let created = edits.iter().find_map(|edit| match edit {
        Edit::Node {
            id,
            node: NodeData::Group(group),
        } if *id == second => Some(group.opacity),
        _ => None,
    });
    assert_eq!(created, Some(0.0));
    let faded = animations(&edits);
    let out = faded
        .iter()
        .find(|fade| fade.node == first)
        .expect("the first fading out");
    let into = faded
        .iter()
        .find(|fade| fade.node == second)
        .expect("the second fading in");
    assert_eq!((out.target[0], into.target[0], into.cookie), (0.0, 0.5, 0));
    assert_eq!(canvas.root.sent.children, [first, second]);
    canvas.settle(out.cookie);
    let edits = canvas.draw(None);
    assert!(
        !edits.iter().any(|edit| matches!(edit, Edit::Destroy(_))),
        "{edits:?}"
    );
    assert_eq!(canvas.root.sent.children, [second]);
    let edits = canvas.draw(Some(pages(1).into()));
    let back = animations(&edits);
    assert!(
        back.iter()
            .any(|fade| fade.node == first && fade.target[0] == 1.0),
        "{edits:?}"
    );
}

#[test]
fn fade_scaled_and_slide_fade_animate_on_mount_and_unmount() {
    let with = |shown: bool| -> View<()> {
        let mut items: Vec<View<()>> = vec![label("Base").key("base").into()];
        if shown {
            items.push(
                empty()
                    .key("sheet")
                    .min_size(80.0, 40.0)
                    .background([1.0; 4])
                    .fade_scaled(Spring::SWIFT, 0.94),
            );
            items.push(
                empty()
                    .key("toast")
                    .min_size(80.0, 24.0)
                    .background([0.5; 4])
                    .slide_fade_transition(Spring::SWIFT, 0.0, 16.0),
            );
        }
        overlay(items).into()
    };
    let mut canvas = Canvas::new(with(false));
    let _ = canvas.draw(None);

    let mounted = canvas.draw(Some(with(true)));
    let opacity_in = mounted
        .iter()
        .filter(|e| matches!(e, Edit::Animate(a) if a.channel == Channel::Opacity && a.target[0] == 1.0))
        .count();
    let scale_in = mounted.iter().any(
        |e| matches!(e, Edit::Animate(a) if a.channel == Channel::Scale && a.target[0] == 1.0),
    );
    let slide_in = mounted
        .iter()
        .any(|e| matches!(e, Edit::Animate(a) if a.channel == Channel::Translation));
    assert_eq!(opacity_in, 2, "both sheet and toast fade in on mount");
    assert!(scale_in, "fade_scaled scales in to 1.0");
    assert!(slide_in, "slide_fade_transition slides in to place");

    let unmounted = canvas.draw(Some(with(false)));
    let cookies: Vec<u32> = unmounted
        .iter()
        .filter_map(|e| match e {
            Edit::Animate(a)
                if a.channel == Channel::Opacity && a.target[0] == 0.0 && a.cookie != 0 =>
            {
                Some(a.cookie)
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        cookies.len(),
        2,
        "both departing nodes fade out with cookies"
    );
    assert!(
        unmounted
            .iter()
            .any(|e| matches!(e, Edit::Animate(a) if a.channel == Channel::Scale && (a.target[0] - 0.94).abs() < 1e-4)),
        "fade_scaled shrinks back to 0.94 on unmount"
    );
    for cookie in cookies {
        canvas.settle(cookie);
    }
    let cleaned = canvas.draw(None);
    assert!(
        cleaned.iter().any(|e| matches!(e, Edit::Destroy(_))),
        "departing nodes are destroyed once settled"
    );
}

#[test]
fn dialog_with_scrim_fades_and_scales_on_mount_and_unmount() {
    let host = |open: bool| -> View<()> {
        let mut items: Vec<View<()>> = vec![label("Base").key("base").into()];
        if open {
            items.push(
                crate::dialog("Properties", (), label("Body"))
                    .key("dlg")
                    .into(),
            );
        }
        overlay(items).into()
    };
    let mut canvas = Canvas::new(host(false));
    canvas.width = 640.0;
    let _ = canvas.draw(None);

    let opened = canvas.draw(Some(host(true)));
    assert!(
        opened.iter().any(
            |e| matches!(e, Edit::Animate(a) if a.channel == Channel::Opacity && a.target[0] == 1.0)
        ),
        "dialog wrapper fades in on mount"
    );
    assert!(
        opened.iter().any(
            |e| matches!(e, Edit::Animate(a) if a.channel == Channel::Scale && a.target[0] == 1.0)
        ),
        "dialog sheet scales in from 0.94 to 1.0 on mount"
    );

    let closed = canvas.draw(Some(host(false)));
    let cookie = closed.iter().find_map(|e| match e {
        Edit::Animate(a)
            if a.channel == Channel::Opacity && a.target[0] == 0.0 && a.cookie != 0 =>
        {
            Some(a.cookie)
        }
        _ => None,
    });
    assert!(
        cookie.is_some(),
        "dialog wrapper fades out with settle cookie"
    );
    assert!(
        closed.iter().any(|e| matches!(
            e,
            Edit::Animate(a) if a.channel == Channel::Scale && (a.target[0] - 0.94).abs() < 1e-4
        )),
        "dialog sheet scales back to 0.94 on unmount"
    );

    let mut narrow = Canvas::new(host(false));
    narrow.width = 360.0;
    let _ = narrow.draw(None);
    let narrow_open = narrow.draw(Some(host(true)));
    assert!(
        narrow_open
            .iter()
            .any(|e| matches!(e, Edit::Animate(a) if a.channel == Channel::Translation)),
        "narrow bottom sheet slides up on mount"
    );
    let narrow_close = narrow.draw(Some(host(false)));
    assert!(
        narrow_close
            .iter()
            .any(|e| matches!(e, Edit::Animate(a) if a.channel == Channel::Translation)),
        "narrow bottom sheet slides down on unmount"
    );
}

#[test]
fn nested_fade_scaled_propagates_through_intermediate_wrappers() {
    let host = |open: bool| -> View<()> {
        let modal = open.then(|| {
            crate::overlay![crate::column![
                empty()
                    .min_size(80.0, 60.0)
                    .fade_scaled(Spring::SWIFT, 0.94)
                    .key("sheet"),
            ]]
            .fade_transition(Spring::SWIFT)
            .key("modal")
        });
        crate::overlay![empty().min_size(200.0, 100.0), ..modal].into()
    };
    let mut canvas = Canvas::new(host(false));
    let _ = canvas.draw(None);

    let open = canvas.draw(Some(host(true)));
    assert!(
        open.iter()
            .any(|e| matches!(e, Edit::Animate(a) if a.channel == Channel::Scale)),
        "nested fade_scaled animates scale on mount through wrapper column"
    );

    let close = canvas.draw(Some(host(false)));
    assert!(
        close
            .iter()
            .any(|e| matches!(e, Edit::Animate(a) if a.channel == Channel::Scale)),
        "nested fade_scaled animates scale on unmount through wrapper column"
    );
}

#[test]
fn dialog_scrim_and_sheet_fade_individually_without_outer_opacity_animation() {
    let host = |open: bool| -> View<()> {
        let dlg = open.then(|| View::from(crate::dialog("Info", (), label("Body"))).key("dlg"));
        crate::overlay![empty().min_size(600.0, 400.0), ..dlg].into()
    };
    let mut canvas = Canvas::new(host(false));
    canvas.width = 600.0;
    let _ = canvas.draw(None);

    let open = canvas.draw(Some(host(true)));
    let outer_id = canvas.root.children[1]
        .sent
        .group
        .as_ref()
        .expect("dialog wrapper drawn")
        .0;
    let scrim_id = canvas.root.children[1].children[0]
        .sent
        .group
        .as_ref()
        .expect("scrim drawn")
        .0;
    let sheet_id = canvas.root.children[1].children[1]
        .sent
        .group
        .as_ref()
        .expect("sheet drawn")
        .0;
    assert!(
        !open.iter().any(
            |e| matches!(e, Edit::Animate(a) if a.node == outer_id && a.channel == Channel::Opacity)
        ),
        "outer dialog wrapper stays at opacity 1.0 instead of allocating a full-window layer"
    );
    assert!(
        open.iter().any(
            |e| matches!(e, Edit::Animate(a) if a.node == scrim_id && a.channel == Channel::Opacity)
        ),
        "scrim fades directly"
    );
    assert!(
        open.iter().any(
            |e| matches!(e, Edit::Animate(a) if a.node == sheet_id && a.channel == Channel::Opacity)
        ),
        "sheet fades opacity"
    );
    assert!(
        open.iter().any(
            |e| matches!(e, Edit::Animate(a) if a.node == sheet_id && a.channel == Channel::Scale)
        ),
        "sheet animates scale"
    );

    let close = canvas.draw(Some(host(false)));
    assert!(
        !close.iter().any(
            |e| matches!(e, Edit::Animate(a) if a.node == outer_id && a.channel == Channel::Opacity)
        ),
        "closing dialog does not animate outer wrapper opacity"
    );
    let settle_cookie = close
        .iter()
        .find_map(|e| match e {
            Edit::Animate(a)
                if (a.node == scrim_id || a.node == sheet_id)
                    && a.channel == Channel::Opacity
                    && a.cookie != 0 =>
            {
                Some(a.cookie)
            }
            _ => None,
        })
        .expect("closing child carries settle cookie");
    assert!(
        close.iter().any(
            |e| matches!(e, Edit::Animate(a) if a.node == sheet_id && a.channel == Channel::Scale)
        ),
        "closing sheet animates scale"
    );

    canvas.settle(settle_cookie);
    let settled = canvas.draw(None);
    assert!(
        settled
            .iter()
            .any(|e| matches!(e, Edit::Destroy(id) if *id == outer_id)),
        "dialog wrapper is destroyed once its child fade settles"
    );
}

#[test]
fn settled_transition_marks_subtree_clean_and_skips_redraw() {
    let view = |key: u32| -> View<()> {
        View::from(crate::column![label("Alpha"), label("Beta")]).transition(Spring::QUICK, key)
    };
    let mut canvas = Canvas::new(view(1));
    let _ = canvas.draw(None);
    assert!(canvas.root.sent.subtree_clean);

    let _ = canvas.draw(Some(view(2)));
    assert!(
        !canvas.root.sent.subtree_clean,
        "active transition keeps subtree dirty until settled"
    );

    let quick = Spring::QUICK.for_style(meridian_motion::MotionStyle::DepthPeel);
    canvas.now += Duration::from_millis(quick.settled_millis() + 10);
    let edits = canvas.draw(None);
    assert_eq!(edits, []);
    assert!(
        canvas.root.sent.subtree_clean,
        "settled transition marks subtree clean"
    );
    assert_eq!(canvas.draw(None), []);
}

#[test]
fn stack_slide_glides_entering_and_leaving_children_in_index_direction() {
    let view = |shown: usize| -> View<()> {
        crate::stack(
            shown,
            [
                empty().min_size(80.0, 40.0).key(0_usize),
                empty().min_size(80.0, 40.0).key(1_usize),
            ],
        )
        .slide(Spring::SWIFT, crate::Axis::Across)
        .into()
    };
    let mut canvas = Canvas::new(view(0));
    let _ = canvas.draw(None);

    let forward = canvas.draw(Some(view(1)));
    let fwd_translations: Vec<_> = animations(&forward)
        .into_iter()
        .filter(|a| a.channel == Channel::Translation)
        .collect();
    assert!(
        fwd_translations.iter().any(|a| a.target[0] < -1.0),
        "leaving child slides left on forward switch: {fwd_translations:?}"
    );
    assert!(
        fwd_translations.iter().any(|a| a.target[0].abs() < 1e-4),
        "entering child slides into origin on forward switch: {fwd_translations:?}"
    );

    canvas.now += Duration::from_millis(Spring::SWIFT.settled_millis() + 10);
    let _ = canvas.draw(None);

    let backward = canvas.draw(Some(view(0)));
    let back_translations: Vec<_> = animations(&backward)
        .into_iter()
        .filter(|a| a.channel == Channel::Translation)
        .collect();
    assert!(
        back_translations.iter().any(|a| a.target[0] > 1.0),
        "leaving child slides right on backward switch: {back_translations:?}"
    );
    assert!(
        back_translations.iter().any(|a| a.target[0].abs() < 1e-4),
        "entering child slides into origin on backward switch: {back_translations:?}"
    );
}

#[test]
fn lightbox_fades_scrim_scales_stage_slides_chrome_and_dismisses_on_escape_and_scrim() {
    let with_lightbox = |open: bool| -> View<()> {
        let mut layers: Vec<View<()>> = vec![empty().expand()];
        if open {
            layers.push(
                crate::lightbox(empty().min_size(80.0, 60.0), ())
                    .top(empty().min_size(80.0, 32.0))
                    .bottom(empty().min_size(80.0, 32.0))
                    .into(),
            );
        }
        crate::overlay(layers).into()
    };
    let mut canvas = Canvas::new(with_lightbox(false));
    canvas.width = 400.0;
    let _ = canvas.draw(None);

    // Opening the lightbox runs coordinated opacity, scale, and chrome slide animations.
    let opening = animations(&canvas.draw(Some(with_lightbox(true))));
    assert!(opening.iter().any(|a| a.channel == Channel::Opacity));
    assert!(opening.iter().any(|a| a.channel == Channel::Scale));
    assert!(opening.iter().any(|a| a.channel == Channel::Translation));

    // Escape shortcut dismisses the lightbox.
    let mut focus = crate::focus::Focus::default();
    focus.keyboard(true);
    let escape = crate::Keystroke {
        keysym: crate::view::Keysym::Escape,
        plain: crate::view::Keysym::Escape,
        text: String::new(),
        modifiers: crate::view::Modifiers::default(),
        pressed: true,
        repeat: false,
        keycode: 0,
        latin_keysym: None,
    };
    let mut told = Vec::new();
    focus.key(&mut canvas.root, &escape, &mut canvas.typesetter, &mut told);
    assert_eq!(told, vec![()]);

    // Clicking empty scrim space also dismisses the lightbox.
    let mut fingers = crate::input::Fingers::default();
    let mut clicked = Vec::new();
    for input in [
        crate::seat::Input::Down {
            by: crate::Finger::Pointer,
            x: 5.0,
            y: 5.0,
            keys: crate::view::Modifiers::default(),
        },
        crate::seat::Input::Up {
            by: crate::Finger::Pointer,
        },
    ] {
        fingers.take(
            &mut canvas.root,
            &input,
            canvas.now,
            canvas.now,
            &mut clicked,
            &mut Vec::new(),
        );
    }
    assert_eq!(clicked, vec![()]);

    // Removing the lightbox runs coordinated opacity, scale, and translation departures.
    let closing = animations(&canvas.draw(Some(with_lightbox(false))));
    assert!(closing.iter().any(|a| a.channel == Channel::Opacity));
    assert!(closing.iter().any(|a| a.channel == Channel::Scale));
    assert!(closing.iter().any(|a| a.channel == Channel::Translation));
}

#[test]
fn cancel_transitions_detaches_leaving_stack_child_with_edit_children() {
    let view = |shown: usize| -> View<()> {
        crate::stack(
            shown,
            [
                empty().min_size(80.0, 40.0).key(0_usize),
                empty().min_size(80.0, 40.0).key(1_usize),
            ],
        )
        .crossfade(Spring::SWIFT)
        .into()
    };
    let mut canvas = Canvas::new(view(0));
    let _ = canvas.draw(None);
    let _ = canvas.draw(Some(view(1)));

    let root_group = group_of(&canvas.root);
    let leaving_id = group_of(&canvas.root.children[0]);
    let active_id = group_of(&canvas.root.children[1]);
    assert_eq!(canvas.root.sent.children, [leaving_id, active_id]);
    assert!(canvas.root.children[0].leaving.is_some());

    let edits = draw_scheme_switch(&mut canvas);
    let sent_children = edits.iter().rev().find_map(|edit| match edit {
        Edit::Children { group, children } if *group == root_group => Some(children.clone()),
        _ => None,
    });
    assert_eq!(
        sent_children,
        Some(vec![active_id]),
        "scheme switch must emit Edit::Children detaching the leaving stack child: {edits:?}"
    );
    assert_eq!(canvas.root.sent.children, [active_id]);
    assert!(canvas.root.children[0].leaving.is_none());
}

#[test]
fn cancel_transitions_detaches_leaving_child_of_clipped_stack() {
    let view = |shown: usize| -> View<()> {
        crate::stack(
            shown,
            [
                empty().min_size(80.0, 40.0).key(0_usize),
                empty().min_size(80.0, 40.0).key(1_usize),
            ],
        )
        .clip()
        .box_shadow(BoxShadow {
            offset: Point { x: 0.0, y: 2.0 },
            blur: 8.0,
            spread: 0.0,
            color: [0.0, 0.0, 0.0, 0.3],
            inset: false,
        })
        .slide(Spring::SWIFT, crate::Axis::Across)
        .into()
    };
    let mut canvas = Canvas::new(view(0));
    let _ = canvas.draw(None);
    let _ = canvas.draw(Some(view(1)));

    let cut_group = canvas.root.sent.cut.as_ref().expect("clipped cut group").0;
    let leaving_id = group_of(&canvas.root.children[0]);
    let active_id = group_of(&canvas.root.children[1]);
    assert_eq!(canvas.root.sent.cut_children, [leaving_id, active_id]);
    assert!(canvas.root.children[0].leaving.is_some());

    let edits = draw_scheme_switch(&mut canvas);
    let sent_children = edits.iter().rev().find_map(|edit| match edit {
        Edit::Children { group, children } if *group == cut_group => Some(children.clone()),
        _ => None,
    });
    assert_eq!(
        sent_children,
        Some(vec![active_id]),
        "scheme switch must emit Edit::Children on the clipped cut group: {edits:?}"
    );
    assert_eq!(canvas.root.sent.cut_children, [active_id]);
    assert!(canvas.root.children[0].leaving.is_none());
}

#[test]
fn lightbox_close_attaches_settle_cookie_to_slowest_fading_child() {
    let scene = |open: bool| -> View<()> {
        let mut layers: Vec<View<()>> = vec![empty().expand()];
        if open {
            layers.push(crate::lightbox(empty().min_size(80.0, 60.0), ()).into());
        }
        crate::overlay(layers).into()
    };
    let mut canvas = Canvas::new(scene(false));
    canvas.width = 400.0;
    let _ = canvas.draw(None);
    let _ = canvas.draw(Some(scene(true)));

    let outer = group_of(&canvas.root.children[1]);
    let backdrop = group_of(&canvas.root.children[1].children[0]);
    let stage = group_of(&canvas.root.children[1].children[1]);

    let closing = canvas.draw(Some(scene(false)));
    let opacity_anims: Vec<_> = animations(&closing)
        .into_iter()
        .filter(|anim| anim.channel == Channel::Opacity)
        .collect();
    let backdrop_anim = opacity_anims
        .iter()
        .find(|anim| anim.node == backdrop)
        .expect("backdrop fades on Spring::QUICK");
    let stage_anim = opacity_anims
        .iter()
        .find(|anim| anim.node == stage)
        .expect("stage fades on Spring::SWIFT");
    assert_eq!(
        backdrop_anim.cookie, 0,
        "faster Spring::QUICK backdrop must not carry the departure settle cookie"
    );
    assert_ne!(
        stage_anim.cookie, 0,
        "slower Spring::SWIFT stage must carry the departure settle cookie"
    );

    canvas.settle(stage_anim.cookie);
    let settled = canvas.draw(None);
    assert!(
        settled
            .iter()
            .any(|edit| matches!(edit, Edit::Destroy(id) if *id == outer)),
        "settling stage opacity destroys the departing lightbox wrapper"
    );
}

#[test]
fn transition_settling_window_scales_with_pace_and_skips_when_disabled() {
    let view = |key: u32| -> View<()> {
        View::from(crate::column![label("Alpha"), label("Beta")]).transition(Spring::QUICK, key)
    };
    let quick = Spring::QUICK.for_style(meridian_motion::MotionStyle::DepthPeel);
    let quick_1x = quick.settled_millis();
    let quick_half = quick.at_speed(0.5).settled_millis();
    let quick_double = quick.at_speed(2.0).settled_millis();
    assert!(quick_double < quick_1x && quick_1x < quick_half);

    // Slow pace (0.5x) keeps subtree dirty past 1.0x until the scaled window finishes.
    let mut slow = Canvas::new(view(1));
    slow.mode.pace.speed = 0.5;
    let _ = slow.draw(None);
    let _ = slow.draw(Some(view(2)));
    slow.now += Duration::from_millis(quick_1x + 10);
    let _ = slow.draw(None);
    assert!(
        !slow.root.sent.subtree_clean,
        "0.5x pace transition must stay active past 1x settled_millis"
    );
    slow.now += Duration::from_millis(quick_half - quick_1x + 10);
    let _ = slow.draw(None);
    assert!(slow.root.sent.subtree_clean);

    // Fast pace (2.0x) settles in half the time.
    let mut fast = Canvas::new(view(1));
    fast.mode.pace.speed = 2.0;
    let _ = fast.draw(None);
    let _ = fast.draw(Some(view(2)));
    fast.now += Duration::from_millis(quick_double + 10);
    let _ = fast.draw(None);
    assert!(
        fast.root.sent.subtree_clean,
        "2.0x pace transition must settle at scaled window"
    );

    // Infinite pace and reduced_motion skip arming the settling window for both
    // keyed transitions and fold transitions.
    for pace in [
        crate::draw::Pace {
            speed: f64::INFINITY,
            reduced: false,
            ..crate::draw::Pace::default()
        },
        crate::draw::Pace {
            speed: 1.0,
            reduced: true,
            ..crate::draw::Pace::default()
        },
    ] {
        let mut keyed = Canvas::new(view(1));
        keyed.mode.pace = pace;
        let _ = keyed.draw(None);
        let _ = keyed.draw(Some(view(2)));
        assert!(keyed.root.sent.subtree_clean);

        let mut folded = Canvas::new(crate::column![folding(1), folding(2)].into());
        folded.mode.pace = pace;
        let _ = folded.draw(None);
        let _ = folded.draw(Some(crate::column![folding(1)].into()));
        assert!(folded.root.sent.fold_transition.is_none());
    }

    // Fold transition window scales with pace too.
    let mut slow_fold = Canvas::new(crate::column![folding(1), folding(2)].into());
    slow_fold.mode.pace.speed = 0.5;
    let _ = slow_fold.draw(None);
    let _ = slow_fold.draw(Some(crate::column![folding(1)].into()));
    let swift = Spring::SWIFT.for_style(meridian_motion::MotionStyle::DepthPeel);
    let swift_1x = swift.settled_millis();
    let swift_half = swift.at_speed(0.5).settled_millis();
    slow_fold.now += Duration::from_millis(swift_1x + 10);
    let _ = slow_fold.draw(None);
    assert!(slow_fold.root.sent.fold_transition.is_some());
    slow_fold.now += Duration::from_millis(swift_half - swift_1x + 10);
    let _ = slow_fold.draw(None);
    assert!(slow_fold.root.sent.fold_transition.is_none());
}

#[test]
fn resolve_root_fade_honors_own_spring_when_root_supplies_active_fade_pose() {
    use crate::draw::Fade;
    use crate::view::FadePose;

    let mut canvas = Canvas::new(empty().min_size(120.0, 80.0).fade_pose(
        Spring::SMOOTH,
        Some(0.92),
        0.0,
        12.0,
        0.0,
    ));
    let open = canvas.draw_fade(None, Some(Fade::In(Spring::QUICK, FadePose::default())));
    let smooth = Spring::SMOOTH.response as f32;
    let open_anims = animations(&open);
    assert!(
        open_anims.iter().any(|a| a.channel == Channel::Opacity
            && matches!(a.curve, Curve::Spring { response } if (response - smooth).abs() < 1e-4)),
        "root Fade::In must use own.spring when own supplies active pose: {open_anims:?}"
    );
    let close = canvas.draw_fade(None, Some(Fade::Out(Spring::QUICK, 9, FadePose::default())));
    let close_anims = animations(&close);
    assert!(
        close_anims.iter().any(|a| a.channel == Channel::Opacity
            && a.cookie == 9
            && matches!(a.curve, Curve::Spring { response } if (response - smooth).abs() < 1e-4)),
        "root Fade::Out must use own.spring when own supplies active pose: {close_anims:?}"
    );
}

#[test]
fn stack_slide_follows_motion_presets_and_reduced_motion() {
    use meridian_motion::MotionStyle;

    let stack_switch = |style: MotionStyle, reduced: bool| -> Vec<Animation> {
        let view = |shown: usize| -> View<()> {
            crate::stack(
                shown,
                [
                    empty().min_size(80.0, 40.0).key(0_usize),
                    empty().min_size(80.0, 40.0).key(1_usize),
                ],
            )
            .slide(Spring::SWIFT, crate::Axis::Across)
            .into()
        };
        let mut canvas = Canvas::new(view(0));
        canvas.mode.pace = crate::draw::Pace {
            speed: 1.0,
            reduced,
            style,
        };
        let _ = canvas.draw(None);
        animations(&canvas.draw(Some(view(1))))
    };
    let dp_stack = stack_switch(MotionStyle::DepthPeel, false);
    assert!(
        dp_stack
            .iter()
            .any(|a| a.channel == Channel::Scale && (a.target[0] - 0.96).abs() < 1e-4),
        "DepthPeel Stack::slide recesses leaving child: {dp_stack:?}"
    );
    let mf_stack = stack_switch(MotionStyle::MagneticFan, false);
    assert!(
        mf_stack.iter().any(|a| a.channel == Channel::Turn),
        "MagneticFan Stack::slide tilts entering child: {mf_stack:?}"
    );
    let sl_stack = stack_switch(MotionStyle::StackLift, false);
    assert!(
        sl_stack
            .iter()
            .any(|a| a.channel == Channel::Translation && a.velocity.is_some_and(|v| v[1] < -1.0)),
        "StackLift Stack::slide applies lift impulse: {sl_stack:?}"
    );
    let rm_stack = stack_switch(MotionStyle::MagneticFan, true);
    assert!(
        rm_stack.iter().all(|a| a.channel == Channel::Opacity),
        "reduced_motion Stack::slide emits Opacity only: {rm_stack:?}"
    );
}

#[test]
fn dialogs_lightbox_and_toasts_follow_motion_presets_and_reduced_motion() {
    use crate::draw::drawn_in_style;
    use meridian_motion::MotionStyle;

    let styled = |motion_style: MotionStyle| {
        meridian_style::Style::new(meridian_style::Choices {
            motion_style,
            shadows: true,
            ..meridian_style::Choices::default()
        })
    };
    let modal_fade = |motion_style: MotionStyle| {
        let s = styled(motion_style);
        let dlg: View<()> = crate::dialog("Info", (), empty().min_size(200.0, 100.0)).into();
        let node = drawn_in_style(dlg, &s, 800.0, 600.0);
        node.children[1].look.fade.expect("dialog sheet fade")
    };
    let dp_dlg = modal_fade(MotionStyle::DepthPeel);
    let mf_dlg = modal_fade(MotionStyle::MagneticFan);
    let sl_dlg = modal_fade(MotionStyle::StackLift);
    assert_eq!(dp_dlg.scale, Some(0.94));
    assert_eq!(dp_dlg.turn, 0.0);
    assert_eq!(dp_dlg.lift, 0.0);
    assert_eq!(mf_dlg.scale, Some(0.91));
    assert!((mf_dlg.turn - 1.4).abs() < 1e-4 && (mf_dlg.offset.y - 14.0).abs() < 1e-4);
    assert_eq!(sl_dlg.scale, Some(0.95));
    assert!((sl_dlg.lift - 8.0).abs() < 1e-4 && (sl_dlg.offset.y + 10.0).abs() < 1e-4);

    // Lightbox stage & chrome per preset.
    let lightbox_open = |motion_style: MotionStyle, reduced: bool| -> Vec<Animation> {
        let s = styled(motion_style);
        let scene = |open: bool| -> View<()> {
            let mut layers: Vec<View<()>> = vec![empty().expand()];
            if open {
                layers.push(
                    crate::lightbox(empty().min_size(80.0, 60.0), ())
                        .top(empty().min_size(80.0, 32.0))
                        .into(),
                );
            }
            View::from(crate::overlay(layers)).styled_in(&s)
        };
        let mut canvas = Canvas::new(scene(false));
        canvas.width = 400.0;
        canvas.mode.pace = crate::draw::Pace {
            speed: 1.0,
            reduced,
            style: motion_style,
        };
        let _ = canvas.draw(None);
        animations(&canvas.draw(Some(scene(true))))
    };
    assert!(
        lightbox_open(MotionStyle::MagneticFan, false)
            .iter()
            .any(|a| a.channel == Channel::Turn),
        "MagneticFan lightbox tilts stage"
    );
    assert!(
        lightbox_open(MotionStyle::StackLift, false)
            .iter()
            .any(|a| a.channel == Channel::Translation && a.velocity.is_some_and(|v| v[1] < -1.0)),
        "StackLift lightbox launches vertical lift velocity"
    );
    assert!(
        lightbox_open(MotionStyle::MagneticFan, true)
            .iter()
            .all(|a| a.channel == Channel::Opacity),
        "reduced_motion lightbox emits Opacity only"
    );

    // Toast per preset.
    let toast_fade = |motion_style: MotionStyle| {
        let s = styled(motion_style);
        let view: View<()> = crate::toast("Saved", ()).into();
        let node = drawn_in_style(view, &s, 400.0, 200.0);
        node.look.fade.expect("toast fade")
    };
    assert_eq!(toast_fade(MotionStyle::DepthPeel).scale, Some(0.95));
    assert_eq!(toast_fade(MotionStyle::DepthPeel).offset.y, 0.0);
    assert_eq!(toast_fade(MotionStyle::MagneticFan).scale, Some(0.92));
    assert_eq!(toast_fade(MotionStyle::MagneticFan).offset.y, 20.0);
    assert_eq!(toast_fade(MotionStyle::StackLift).scale, None);
    assert_eq!(toast_fade(MotionStyle::StackLift).lift, 6.0);
}

#[test]
fn stacked_page_navigation_adapts_per_motion_preset() {
    use meridian_motion::MotionStyle;

    let style_for = |motion_style: MotionStyle| {
        meridian_style::Style::new(meridian_style::Choices {
            motion_style,
            shadows: true,
            ..meridian_style::Choices::default()
        })
    };

    let push_page =
        |motion_style: MotionStyle, pace: crate::draw::Pace| -> (f32, f32, Vec<Animation>, bool) {
            let s = style_for(motion_style);
            let nav = |count: usize| -> View<()> {
                let pages = (0..count)
                    .map(|i| empty().min_size(300.0, 200.0).key(("p", i)))
                    .collect::<Vec<_>>();
                crate::navigation(pages, |_| ()).styled_in(&s)
            };
            let mut canvas = Canvas::new(nav(1));
            canvas.width = 300.0;
            canvas.mode.pace = pace;
            let _ = canvas.draw(None);
            let edits = canvas.draw(Some(nav(2)));
            let row = &canvas.root.children[0];
            let buried = &row.children[0];
            let incoming = &row.children[1];
            let (_, sent) = buried.sent.group.as_ref().expect("buried page group");
            let scale = sent.channel(Channel::Scale).expect("scale")[0];
            let tx = sent.channel(Channel::Translation).expect("translation")[0];
            let centered = (1.0 - scale) * buried.place.width / 2.0;
            let offset_x = tx - buried.place.x - centered;
            (
                scale,
                offset_x,
                animations(&edits),
                incoming.look.box_shadow.is_some(),
            )
        };

    let normal = |style| crate::draw::Pace {
        speed: 1.0,
        reduced: false,
        style,
    };

    let (dp_scale, dp_off, dp_anims, dp_shadow) =
        push_page(MotionStyle::DepthPeel, normal(MotionStyle::DepthPeel));
    assert!((dp_scale - 0.94).abs() < 1e-4 && dp_off.abs() < 1e-4);
    assert!(!dp_anims.iter().any(|a| a.channel == Channel::Turn) && !dp_shadow);

    let (mf_scale, mf_off, mf_anims, mf_shadow) =
        push_page(MotionStyle::MagneticFan, normal(MotionStyle::MagneticFan));
    assert!((mf_scale - 1.0).abs() < 1e-4 && (mf_off - 24.0).abs() < 1e-4);
    assert!(
        !mf_anims.iter().any(|a| a.channel == Channel::Turn)
            && mf_anims.iter().any(|a| a.channel == Channel::Opacity)
            && !mf_shadow,
        "MagneticFan pushed page uses clip-safe lateral slide and opacity without corner-clipping turn"
    );

    let (sl_scale, sl_off, sl_anims, sl_shadow) =
        push_page(MotionStyle::StackLift, normal(MotionStyle::StackLift));
    assert!((sl_scale - 1.0).abs() < 1e-4 && (sl_off - 12.0).abs() < 1e-4);
    assert!(
        sl_anims.iter().any(|a| a.channel == Channel::Opacity)
            && !sl_anims.iter().any(|a| a.channel == Channel::Scale),
        "StackLift pushed page uses clip-safe vertical rise and opacity without full-window scale blur"
    );
    assert!(
        !sl_shadow,
        "StackLift pushed page lifts without adding an extra bold drop shadow"
    );

    // Reduced motion and animations=false both suppress buried spatial scale/offset and arrivals.
    for style in [
        MotionStyle::DepthPeel,
        MotionStyle::MagneticFan,
        MotionStyle::StackLift,
    ] {
        for pace in [
            crate::draw::Pace {
                speed: 1.0,
                reduced: true,
                style,
            },
            crate::draw::Pace {
                speed: f64::INFINITY,
                reduced: false,
                style,
            },
        ] {
            let (scale, off, anims, has_shadow) = push_page(style, pace);
            assert!(
                (scale - 1.0).abs() < 1e-4 && off.abs() < 1e-4,
                "buried page must stay at scale 1.0 and offset 0.0 when spatial motion snaps: {style:?} {pace:?} -> ({scale}, {off})"
            );
            assert!(!anims.iter().any(|a| a.channel == Channel::Turn) && !has_shadow);
        }
    }
}

fn drawer_pose_in_style(
    motion_style: meridian_motion::MotionStyle,
    open: bool,
    pace: crate::draw::Pace,
) -> (Option<f32>, f32, f32) {
    fn find_drawer<M>(node: &crate::tree::Node<M>) -> Option<&crate::tree::Node<M>> {
        if matches!(node.shown, crate::tree::Shown::SidePanel(_))
            && let Some(drawer) = node
                .children
                .iter()
                .find(|child| child.key == Some(crate::view::Key::of("sidebar")))
        {
            return Some(drawer);
        }
        node.children.iter().find_map(find_drawer)
    }
    let _loop = meridian_loop::Loop::new().expect("loop");
    let style = meridian_style::Style::new(meridian_style::Choices {
        motion_style,
        shadows: true,
        ..meridian_style::Choices::default()
    });
    let noop: std::rc::Rc<dyn Fn(crate::app_window::AppWindowMessage)> = std::rc::Rc::new(|_| {});
    let mut win = crate::app_window::AppWindow::on_run(None, crate::about::About::default(), &noop);
    win.update(crate::app_window::AppWindowMessage::Sized(500.0, 400.0));
    if open {
        win.update(crate::app_window::AppWindowMessage::Sidebar);
    }
    let body = crate::app_window::Body::sidebar(
        empty::<()>(),
        crate::app_window::Page::new(empty()).title("Main"),
    );
    let surface = win.managed_window(
        crate::view::Key::of("drawer-test"),
        crate::surface::WindowOptions::default(),
        body,
        noop,
        std::rc::Rc::new(|| {}),
        1.0,
    );
    let mut view = surface.into_root();
    view.in_style(&style);
    let mut canvas = Canvas::new(view);
    canvas.width = 500.0;
    canvas.mode.pace = pace;
    let _ = canvas.draw(None);
    let drawer = find_drawer(&canvas.root).expect("floating sidebar drawer");
    let (_, sent) = drawer.sent.group.as_ref().expect("drawer group");
    let scale = sent.channel(Channel::Scale).expect("scale")[0];
    let ty = sent.channel(Channel::Translation).expect("translation")[1];
    let centered_y = (1.0 - scale) * drawer.place.height / 2.0;
    (
        drawer.look.box_shadow.map(|b| b.blur),
        scale,
        ty - drawer.place.y - centered_y,
    )
}

#[test]
fn floating_drawer_uses_resting_shadow_and_adapts_hidden_pose_per_motion_preset() {
    use meridian_motion::MotionStyle;

    let normal = |style| crate::draw::Pace {
        speed: 1.0,
        reduced: false,
        style,
    };

    let (sl_blur, _, _) =
        drawer_pose_in_style(MotionStyle::StackLift, true, normal(MotionStyle::StackLift));
    let (dp_blur, _, _) =
        drawer_pose_in_style(MotionStyle::DepthPeel, true, normal(MotionStyle::DepthPeel));
    assert!(sl_blur.is_some());
    assert_eq!(sl_blur, dp_blur);

    let (_, dp_closed_scale, dp_closed_y) = drawer_pose_in_style(
        MotionStyle::DepthPeel,
        false,
        normal(MotionStyle::DepthPeel),
    );
    let (_, mf_closed_scale, mf_closed_y) = drawer_pose_in_style(
        MotionStyle::MagneticFan,
        false,
        normal(MotionStyle::MagneticFan),
    );
    let (_, sl_closed_scale, sl_closed_y) = drawer_pose_in_style(
        MotionStyle::StackLift,
        false,
        normal(MotionStyle::StackLift),
    );
    assert!((dp_closed_scale - 1.0).abs() < 1e-4 && dp_closed_y.abs() < 1e-4);
    assert!((mf_closed_scale - 0.96).abs() < 1e-4 && mf_closed_y.abs() < 1e-4);
    assert!((sl_closed_scale - 1.0).abs() < 1e-4 && (sl_closed_y + 6.0).abs() < 1e-4);

    // Reduced motion and animations=false keep closed drawers at neutral scale 1.0 and offset 0.0.
    for style in [
        MotionStyle::DepthPeel,
        MotionStyle::MagneticFan,
        MotionStyle::StackLift,
    ] {
        for pace in [
            crate::draw::Pace {
                speed: 1.0,
                reduced: true,
                style,
            },
            crate::draw::Pace {
                speed: f64::INFINITY,
                reduced: false,
                style,
            },
        ] {
            let (_, scale, off_y) = drawer_pose_in_style(style, false, pace);
            assert!(
                (scale - 1.0).abs() < 1e-4 && off_y.abs() < 1e-4,
                "closed drawer must stay at scale 1.0 and offset_y 0.0 under {pace:?}: ({scale}, {off_y})"
            );
        }
    }
}

#[test]
fn content_fitted_side_panel_reaches_subtree_clean_after_settling() {
    let view = || -> View<()> {
        crate::view::side_panel(
            crate::tree::SidePanel::new(0.25, (140.0, 280.0), 120.0, true, true, true)
                .fit_content(true),
            vec![
                empty().min_size(200.0, 100.0).key("main"),
                empty().min_size(160.0, 100.0).key("sidebar"),
            ],
        )
    };
    let mut canvas = Canvas::new(view());
    canvas.width = 600.0;
    let _ = canvas.draw(None);
    assert!(
        canvas.root.sent.subtree_clean,
        "content-fitted SidePanel must reach subtree_clean once settled"
    );
    assert_eq!(canvas.draw(None), []);
}

#[test]
fn navigation_buried_opacity_swipe_back_reveal_carousel_settle_and_same_depth_replacement() {
    use meridian_motion::MotionStyle;

    let style_for = |motion_style: MotionStyle| {
        meridian_style::Style::new(meridian_style::Choices {
            motion_style,
            ..meridian_style::Choices::default()
        })
    };
    let nav = |style: &meridian_style::Style, top_key: &'static str| -> View<()> {
        crate::navigation(
            [
                empty().min_size(200.0, 120.0).key("root"),
                empty().min_size(200.0, 120.0).key(top_key),
            ],
            |_| (),
        )
        .styled_in(style)
    };

    // DepthPeel: buried page keeps full 1.0 opacity (never 0.5 insensitive dim) and clears scale during swipe-back.
    let dp = style_for(MotionStyle::DepthPeel);
    let mut canvas = Canvas::new(nav(&dp, "detail-a"));
    canvas.width = 400.0;
    let _ = canvas.draw(None);

    let buried = &canvas.root.children[0].children[0];
    let (_, buried_sent) = buried.sent.group.as_ref().expect("buried group");
    let opacity = buried_sent.channel(Channel::Opacity).expect("opacity")[0];
    assert!(
        (opacity - 1.0).abs() < 1e-4,
        "buried navigation page must stay at full 1.0 opacity, got {opacity}"
    );
    let rest_scale = buried_sent.channel(Channel::Scale).expect("scale")[0];
    assert!((rest_scale - 0.94).abs() < 1e-4);

    // Mid-swipe back interpolates buried page spatial_pose smoothly halfway back to 1.0.
    if let Shown::Scroll(scrolled) = &mut canvas.root.shown {
        scrolled.offset = 200.0;
        if let Some(paged) = &mut scrolled.paged {
            paged.held = true;
        }
    }
    let _ = canvas.draw(None);
    let mid_scale = canvas.root.children[0].children[0]
        .sent
        .group
        .as_ref()
        .expect("buried group")
        .1
        .channel(Channel::Scale)
        .expect("scale")[0];
    assert!(
        (mid_scale - 0.97).abs() < 1e-3,
        "halfway swipe-back must interpolate buried scale halfway to 1.0, got {mid_scale}"
    );

    // Releasing onto page 0 clears buried spatial_pose to 1.0 immediately.
    if let Shown::Scroll(scrolled) = &mut canvas.root.shown {
        scrolled.offset = 0.0;
        if let Some(paged) = &mut scrolled.paged {
            paged.held = false;
            paged.page = 0;
        }
    }
    let _ = canvas.draw(None);
    let revealed_scale = canvas.root.children[0].children[0]
        .sent
        .group
        .as_ref()
        .expect("buried group")
        .1
        .channel(Channel::Scale)
        .expect("scale")[0];
    assert!(
        (revealed_scale - 1.0).abs() < 1e-4,
        "revealed page must clear buried scale to 1.0, got {revealed_scale}"
    );

    // MagneticFan: carousel settle uses monotonic Curve::Decay (zero void overshoot)
    // and replacing a page at the same depth with a new key animates arrival.
    let mf = style_for(MotionStyle::MagneticFan);
    let mut mf_canvas =
        Canvas::new(crate::navigation([empty().key("root")], |_| ()).styled_in(&mf));
    mf_canvas.width = 400.0;
    mf_canvas.mode.pace = crate::draw::Pace {
        speed: 1.0,
        reduced: false,
        style: MotionStyle::MagneticFan,
    };
    let _ = mf_canvas.draw(None);
    let pushed = mf_canvas.draw(Some(nav(&mf, "detail-a")));
    let content_id = group_of(&mf_canvas.root.children[0]);
    assert!(
        animations(&pushed).iter().any(|a| a.node == content_id
            && a.channel == Channel::Translation
            && matches!(a.curve, Curve::Decay { .. })),
        "MagneticFan carousel settle must use monotonic Decay with zero edge overshoot: {:?}",
        animations(&pushed)
    );

    let replaced = mf_canvas.draw(Some(nav(&mf, "detail-b")));
    let top_id = group_of(&mf_canvas.root.children[0].children[1]);
    assert!(
        animations(&replaced)
            .iter()
            .any(|a| a.node == top_id && a.channel == Channel::Opacity),
        "replacing keyed page at same depth must trigger arrival animation: {:?}",
        animations(&replaced)
    );
}

#[test]
fn hidden_stack_child_destroys_orphaned_attention_node() {
    let view = |shown: usize, attention: u32| -> View<()> {
        crate::stack(
            shown,
            [
                empty()
                    .min_size(80.0, 40.0)
                    .attention(attention)
                    .key(0_usize),
                empty().min_size(80.0, 40.0).key(1_usize),
            ],
        )
        .into()
    };
    let mut canvas = Canvas::new(view(0, 0));
    let _ = canvas.draw(None);
    let _ = canvas.draw(Some(view(0, 1)));
    let attention_id = canvas.root.children[0]
        .sent
        .attention_node
        .as_ref()
        .map(|(id, _)| *id)
        .expect("visible stack child created attention overlay");

    let switched = canvas.draw(Some(view(1, 1)));
    assert!(
        canvas.root.children[0].sent.attention_node.is_none(),
        "hiding stack child must clear orphaned attention_node"
    );
    assert!(
        switched
            .iter()
            .any(|edit| matches!(edit, Edit::Destroy(id) if *id == attention_id)),
        "hiding stack child must emit Edit::Destroy for orphaned attention_node: {switched:?}"
    );
}
