use super::*;

#[test]
fn a_gliding_scroll_view_glides_the_cut_of_what_it_scrolls() {
    let list = |keys: &[u32]| {
        crate::view::scroll(
            crate::view::Axis::Down,
            column(keys.iter().map(|&key| folding(key))),
        )
        .max_content_size(f32::INFINITY)
        .animate(Spring::SWIFT)
    };
    let mut canvas = Canvas::new(crate::column![list(&[1, 2, 3])].into());
    canvas.draw(None);
    let content = group_of(&canvas.root.children[0].children[0]);
    let edits = canvas.draw(Some(crate::column![list(&[1, 3])].into()));
    let cut: Vec<_> = animations(&edits)
        .into_iter()
        .filter(|animation| animation.node == content)
        .map(|animation| (animation.channel, animation.target))
        .collect();
    assert_eq!(
        cut,
        [(Channel::Bounds, [0.0, 0.0, 200.0, 20.0])],
        "{edits:?}"
    );
    assert_eq!(clip_and_opacity(&edits, content), None, "{edits:?}");
}

#[test]
fn a_scroll_view_a_finger_moves_is_sent_where_it_put_it_and_how_long_ago() {
    let mut canvas = Canvas::new(
        crate::view::scroll(
            crate::view::Axis::Down,
            column((0..50).map(|row: u32| empty().min_size(0.0, 20.0).key(row))),
        )
        .into(),
    );
    canvas.draw(None);
    let content = group_of(&canvas.root.children[0]);
    let bar = canvas.root.sent.bar.group.as_ref().map(|(id, _)| *id);
    let since = canvas.now;
    canvas.now += std::time::Duration::from_millis(5);
    if let Shown::Scroll(scrolled) = &mut canvas.root.shown {
        scrolled.glide = Some(crate::tree::Glide {
            from: 0.0,
            to: 40.0,
            velocity: None,
            carried: 0.0,
            pace: 1.0,
            style: meridian_motion::MotionStyle::DepthPeel,
            curve: Curve::Follow { ago: 0.0 },
            since,
            cookie: None,
        });
        scrolled.offset = 40.0;
    }
    let edits = canvas.draw(None);
    let followed: Vec<_> = animations(&edits)
        .into_iter()
        .filter(|animation| animation.channel == Channel::Translation)
        .map(|animation| (animation.node, animation.target[1], animation.curve))
        .collect();
    let told = Curve::Follow { ago: 0.005 };
    assert!(followed.contains(&(content, -40.0, told)), "{followed:?}");
    let bar = bar.expect("a bar for content longer than the view");
    assert!(
        followed
            .iter()
            .any(|&(node, _, curve)| node == bar && curve == told),
        "its thumb follows too: {followed:?}"
    );
}

#[test]
fn a_scroll_view_s_thumb_fades_in_while_it_shows_glides_with_its_content_and_widens() {
    let rows = || {
        crate::view::scroll(
            crate::view::Axis::Down,
            column((0..50).map(|row: u32| empty().min_size(0.0, 20.0).key(row))),
        )
        .into()
    };
    let mut canvas = Canvas::new(rows());
    canvas.draw(None);
    let bar = canvas.root.sent.bar.group.as_ref().map(|(id, _)| *id);
    let bar = bar.expect("a bar for content longer than the view");
    let opacity = |canvas: &Canvas| match &canvas.root.sent.bar.group {
        Some((_, NodeData::Group(group))) => group.opacity,
        _ => unreachable!("a group"),
    };
    assert_eq!(opacity(&canvas), 0.0, "hidden at rest");

    let curve = Curve::Spring { response: 0.5 };
    if let Shown::Scroll(scrolled) = &mut canvas.root.shown {
        scrolled.bar.until = Some(std::time::Instant::now());
        scrolled.glide = Some(crate::tree::Glide {
            from: 0.0,
            to: 500.0,
            velocity: Some(1000.0),
            carried: 0.0,
            pace: 1.0,
            style: meridian_motion::MotionStyle::DepthPeel,
            curve,
            since: std::time::Instant::now(),
            cookie: None,
        });
        scrolled.offset = 500.0;
    }
    let edits = canvas.draw(None);
    let moved: Vec<_> = animations(&edits)
        .into_iter()
        .filter(|animation| animation.node == bar)
        .collect();
    let fade = moved
        .iter()
        .find(|animation| animation.channel == Channel::Opacity)
        .expect("fades in");
    assert_eq!(fade.target[0], 1.0);
    // 50 rows of 20 in a view 100 tall: a thumb 32 long goes 26 for 900,
    // 21 in from the ends at the default 1.5x corner scale.
    let glide = moved
        .iter()
        .find(|animation| animation.channel == Channel::Translation)
        .expect("glides with the content");
    assert_eq!(glide.curve, curve);
    let inset = crate::tree::BAR_ROOM
        + crate::tree::BAR_ENDS * meridian_style::Choices::default().corner_scale;
    let travel = 100.0 - 2.0 * inset - 32.0;
    let start = inset + travel * 500.0 / 900.0;
    assert!((glide.target[1] - start).abs() < 0.01, "{glide:?}");
    assert_eq!(
        glide.target[0],
        200.0 - crate::tree::BAR_ROOM - crate::tree::BAR_WIDE
    );
    let speed = glide.velocity.expect("as fast as the content, scaled")[1];
    assert!((speed - 1000.0 * travel / 900.0).abs() < 0.01, "{speed}");

    let fill = canvas.root.sent.bar.fill.as_ref().map(|(id, _)| *id);
    let fill = fill.expect("a fill");
    if let Shown::Scroll(scrolled) = &mut canvas.root.shown {
        scrolled.bar.hovered = true;
    }
    let edits = canvas.draw(None);
    let widened = animations(&edits)
        .into_iter()
        .find(|animation| animation.node == fill && animation.channel == Channel::Bounds)
        .expect("widens under the pointer");
    assert_eq!(widened.target[2], crate::tree::BAR_WIDE);
}

#[test]
fn a_scroll_view_s_thumb_is_kept_short_and_clear_of_its_ends() {
    let mut canvas = Canvas::new(
        View::from(crate::view::scroll(
            crate::view::Axis::Across,
            empty().min_size(240.0, 0.0),
        ))
        .bar_ends(20.0, 10.0),
    );
    canvas.draw(None);
    let Some((_, NodeData::Group(group))) = &canvas.root.sent.bar.group else {
        unreachable!("a bar");
    };
    assert_eq!(group.translation.x, crate::tree::BAR_ROOM + 20.0);
    let Some((_, NodeData::Rectangle(fill))) = &canvas.root.sent.bar.fill else {
        unreachable!("a fill");
    };
    // A sixth of the content is hidden, but the thumb stays short.
    assert_eq!(fill.rect.width, 64.0);
}

#[test]
fn programmatic_scroll_glides_after_initial_layout() {
    let list = || -> View<()> {
        crate::scroll(
            crate::Axis::Down,
            crate::column![
                empty().key("top").min_size(100.0, 150.0),
                empty().key("bottom").min_size(100.0, 150.0),
            ],
        )
        .into()
    };
    let mut canvas = Canvas::new(list());
    let _ = canvas.draw(None);
    assert!(
        canvas
            .root
            .reveal_keyed(crate::view::Key::of("bottom"), false)
    );
    let _ = canvas.draw(None);
    let Shown::Scroll(scrolled) = &canvas.root.shown else {
        panic!("expected scroll node");
    };
    assert!(scrolled.offset > 0.0, "scroll moved to reveal bottom child");
    assert!(
        scrolled.glide.is_some(),
        "reveal after initial layout glides smoothly"
    );
}

#[test]
fn scroll_to_glides_while_jump_to_and_preserve_anchor_snap_on_canvas() {
    let make = |items: &[&str], target: Option<(f32, u32, bool)>| -> View<()> {
        let rows: Vec<View<()>> = items
            .iter()
            .map(|&id| empty().key(id).min_size(100.0, 80.0))
            .collect();
        let view = crate::scroll(crate::Axis::Down, crate::column(rows)).preserve_anchor();
        match target {
            Some((offset, generation, true)) => view.scroll_to(offset, generation).into(),
            Some((offset, generation, false)) => view.jump_to(offset, generation).into(),
            None => view.into(),
        }
    };

    let mut canvas = Canvas::new(make(&["m10", "m11", "m12"], None));
    let _ = canvas.draw(None);

    let glided = canvas.draw(Some(make(&["m10", "m11", "m12"], Some((40.0, 1, true)))));
    assert!(
        glided.iter().any(
            |edit| matches!(edit, Edit::Animate(anim) if anim.channel == Channel::Translation)
        ),
        "scroll_to after initial layout animates translation"
    );

    let jumped = canvas.draw(Some(make(&["m10", "m11", "m12"], Some((20.0, 2, false)))));
    assert!(
        !jumped.iter().any(
            |edit| matches!(edit, Edit::Animate(anim) if anim.channel == Channel::Translation)
        ),
        "jump_to snaps without animating translation"
    );

    let prepended = canvas.draw(Some(make(
        &["m8", "m9", "m10", "m11", "m12"],
        Some((20.0, 2, false)),
    )));
    assert!(
        !prepended.iter().any(
            |edit| matches!(edit, Edit::Animate(anim) if anim.channel == Channel::Translation)
        ),
        "preserve_anchor snaps without animating translation"
    );
    let Shown::Scroll(scrolled) = &canvas.root.shown else {
        panic!("expected scroll node");
    };
    assert_eq!(scrolled.offset, 180.0);
}

#[test]
fn scroll_to_repeated_same_target_preserves_glide_and_jump_to_same_target_snaps_canvas() {
    let make = |target: Option<(f32, u32, bool)>| -> View<()> {
        let view = crate::scroll(crate::Axis::Down, empty().min_size(100.0, 400.0));
        match target {
            Some((offset, generation, true)) => view.scroll_to(offset, generation).into(),
            Some((offset, generation, false)) => view.jump_to(offset, generation).into(),
            None => view.into(),
        }
    };

    let mut tree: meridian_canvas::Tree = meridian_canvas::Tree::default();
    let mut effects = Vec::new();
    let mut canvas = Canvas::new(make(None));
    for edit in canvas.draw(None) {
        tree.apply(edit, &mut effects).unwrap();
    }
    let content_id = group_of(&canvas.root.children[0]);

    effects.clear();
    for edit in canvas.draw(Some(make(Some((40.0, 1, true))))) {
        tree.apply(edit, &mut effects).unwrap();
    }
    assert!(effects.iter().any(|effect| matches!(
        effect,
        meridian_canvas::Effect::Animate { animation, .. }
            if animation.node == content_id && animation.channel == Channel::Translation
    )));

    // Repeated scroll_to with the same clamped target preserves the active glide.
    let _ = canvas.draw(Some(make(Some((40.0, 2, true)))));
    let Shown::Scroll(scrolled) = &canvas.root.shown else {
        panic!("expected scroll node");
    };
    assert!(
        scrolled.glide.is_some(),
        "repeated scroll_to to identical offset preserves active glide"
    );

    // jump_to to the same target offset cancels the in-flight compositor motion.
    effects.clear();
    for edit in canvas.draw(Some(make(Some((40.0, 3, false))))) {
        tree.apply(edit, &mut effects).unwrap();
    }
    let Shown::Scroll(scrolled) = &canvas.root.shown else {
        panic!("expected scroll node");
    };
    assert!(scrolled.glide.is_none());
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            meridian_canvas::Effect::Set { node, channel }
                if *node == content_id && *channel == Channel::Translation
        )),
        "jump_to to active glide target emits Effect::Set to stop compositor motion: {effects:?}"
    );
    assert_eq!(
        tree.get(content_id)
            .unwrap()
            .data
            .channel(Channel::Translation),
        Some([0.0, -40.0, 0.0, 0.0])
    );
}

#[test]
fn carousel_pop_keeps_popped_page_until_slide_back_settles() {
    let pages = |two: bool| -> View<()> {
        let mut list: Vec<View<()>> = vec![empty().background([1.0, 0.0, 0.0, 1.0]).key("p0")];
        if two {
            list.push(empty().background([0.0, 0.0, 1.0, 1.0]).key("p1"));
        }
        crate::carousel(crate::Axis::Across, list)
            .page(usize::from(two))
            .into()
    };
    let mut canvas = Canvas::new(pages(true));
    let _ = canvas.draw(None);
    let popped_id = canvas.root.children[0].children[1]
        .sent
        .group
        .as_ref()
        .expect("page 1 drawn")
        .0;

    let popping = canvas.draw(Some(pages(false)));
    assert!(
        !popping
            .iter()
            .any(|e| matches!(e, Edit::Destroy(id) if *id == popped_id)),
        "popped page stays alive while carousel glides back"
    );
    let glide_cookie = popping
        .iter()
        .find_map(|e| match e {
            Edit::Animate(a) if a.channel == Channel::Translation && a.cookie != 0 => {
                Some(a.cookie)
            }
            _ => None,
        })
        .expect("carousel glides back with settle cookie");

    canvas.settle(glide_cookie);
    let settled = canvas.draw(None);
    assert!(
        settled
            .iter()
            .any(|e| matches!(e, Edit::Destroy(id) if *id == popped_id)),
        "popped page is destroyed once carousel glide settles"
    );
}

#[test]
fn carousel_pop_does_not_clip_sliding_out_page_until_settled() {
    let pages = |two: bool| -> View<()> {
        let mut list: Vec<View<()>> = vec![empty().background([1.0, 0.0, 0.0, 1.0]).key("p0")];
        if two {
            list.push(empty().background([0.0, 0.0, 1.0, 1.0]).key("p1"));
        }
        crate::carousel(crate::Axis::Across, list)
            .page(usize::from(two))
            .into()
    };
    let mut canvas = Canvas::new(pages(true));
    let mut tree: meridian_canvas::Tree = meridian_canvas::Tree::default();
    let mut effects = Vec::new();
    for edit in canvas.draw(None) {
        tree.apply(edit, &mut effects).unwrap();
    }
    let content_id = canvas.root.children[0]
        .sent
        .group
        .as_ref()
        .expect("carousel content drawn")
        .0;
    let page_width = canvas.root.place.width;

    let popping = canvas.draw(Some(pages(false)));
    let glide_cookie = popping
        .iter()
        .find_map(|e| match e {
            Edit::Animate(a) if a.channel == Channel::Translation && a.cookie != 0 => {
                Some(a.cookie)
            }
            _ => None,
        })
        .expect("carousel glides back with settle cookie");
    for edit in popping {
        tree.apply(edit, &mut effects).unwrap();
    }
    let NodeData::Group(popping_group) = &tree.get(content_id).expect("content node").data else {
        panic!("expected content group");
    };
    assert!(
        popping_group.clip.is_none(),
        "sliding-out departing page must not be clipped by content group: {:?}",
        popping_group.clip
    );

    canvas.settle(glide_cookie);
    for edit in canvas.draw(None) {
        tree.apply(edit, &mut effects).unwrap();
    }
    let NodeData::Group(settled_group) = &tree.get(content_id).expect("content node").data else {
        panic!("expected content group");
    };
    let clip = settled_group
        .clip
        .as_ref()
        .expect("content window clip must restore once slide-out settles");
    assert!((clip.rect.width - page_width).abs() < 0.5);
}

#[test]
fn carousel_pop_without_glide_keeps_content_clip() {
    let pages = |two: bool| -> View<()> {
        let mut list: Vec<View<()>> = vec![empty().background([1.0, 0.0, 0.0, 1.0]).key("p0")];
        if two {
            list.push(empty().background([0.0, 0.0, 1.0, 1.0]).key("p1"));
        }
        crate::carousel(crate::Axis::Across, list).page(0).into()
    };
    let mut canvas = Canvas::new(pages(true));
    let mut tree: meridian_canvas::Tree = meridian_canvas::Tree::default();
    let mut effects = Vec::new();
    for edit in canvas.draw(None) {
        tree.apply(edit, &mut effects).unwrap();
    }
    let content_id = canvas.root.children[0]
        .sent
        .group
        .as_ref()
        .expect("carousel content drawn")
        .0;
    let popped_id = canvas.root.children[0].children[1]
        .sent
        .group
        .as_ref()
        .expect("trailing page drawn")
        .0;
    let page_width = canvas.root.place.width;

    let popped = canvas.draw(Some(pages(false)));
    assert!(
        popped
            .iter()
            .any(|edit| matches!(edit, Edit::Destroy(id) if *id == popped_id)),
        "unbaked departing page is destroyed immediately when no glide starts"
    );
    for edit in popped {
        tree.apply(edit, &mut effects).unwrap();
    }
    let NodeData::Group(group) = &tree.get(content_id).expect("content node").data else {
        panic!("expected content group");
    };
    let clip = group
        .clip
        .as_ref()
        .expect("content clip stays present when no slide-out glide runs");
    assert!((clip.rect.width - page_width).abs() < 0.5);
}

#[test]
fn repeated_scroll_target_does_not_abort_active_programmatic_glide() {
    let view = |gen_scroll: Option<u64>| -> View<()> {
        let mut list = crate::lazy_list(30, 20.0, |_| empty().min_size(0.0, 20.0));
        if let Some(g) = gen_scroll {
            list = list.scroll_to(10, g);
        }
        crate::scroll(crate::Axis::Down, list).into()
    };
    let mut canvas = Canvas::new(view(None));
    let _ = canvas.draw(None);

    let _ = canvas.draw(Some(view(Some(1))));
    let Shown::Scroll(scrolled) = &canvas.root.shown else {
        panic!("scroll node");
    };
    assert!(
        scrolled.glide.is_some(),
        "programmatic scroll starts a glide"
    );

    // Re-requesting the same target offset before glide settles keeps the glide alive.
    let _ = canvas.draw(Some(view(Some(2))));
    let Shown::Scroll(scrolled) = &canvas.root.shown else {
        panic!("scroll node");
    };
    assert!(
        scrolled.glide.is_some(),
        "re-emitting identical scroll target preserves active glide"
    );
}

#[test]
fn scroll_insets_clips_top_flows_past_bottom_and_reveal_centered_centers_in_visible_band() {
    let view = || -> View<()> {
        let rows = (0..10).map(|i| empty().min_size(100.0, 20.0).key(("row", i)));
        crate::scroll(crate::Axis::Down, crate::column(rows))
            .scroll_insets(10.0, 20.0)
            .radius(12.0)
            .into()
    };
    let mut canvas = Canvas::new(view());
    let _ = canvas.draw(None);
    let Some((_, NodeData::Group(cut_group))) = &canvas.root.sent.cut else {
        panic!("scroll cut group");
    };
    let clip = cut_group.clip.expect("scroll cut group has clip");
    assert_eq!(clip.fade, meridian_canvas::Point::default());
    assert_eq!(clip.rect.y, 10.0);
    assert_eq!(clip.rect.height, 90.0);
    assert_eq!(clip.radii[0], 0.0);
    assert_eq!(clip.radii[1], 0.0);
    assert!(clip.radii[2] > 0.0 && clip.radii[3] > 0.0);

    // Row 5 spans y = 10 (top inset) + 100..120 -> center = 120.
    // Visible band is [10..80], visible center = 45 -> target offset = 75.
    assert!(
        canvas
            .root
            .reveal_keyed(crate::view::Key::of(("row", 5)), true)
    );
    let _ = canvas.draw(None);
    let Shown::Scroll(scrolled) = &canvas.root.shown else {
        unreachable!("root is scroll");
    };
    assert!(
        (scrolled.offset - 75.0).abs() < 1.0,
        "expected centered offset ~75, got {}",
        scrolled.offset
    );
}

#[test]
fn pinned_search_bar_glides_scroll_cut_and_content_on_open_and_close() {
    let view = |open: bool| -> View<()> {
        let rows = (0..6).map(|i| empty().min_size(120.0, 40.0).key(("row", i)));
        crate::scroll(crate::Axis::Down, crate::column(rows))
            .scroll_insets(32.0, 0.0)
            .pinned_header(crate::search_bar(
                open,
                crate::search_entry("", "Find", |_| ()),
            ))
            .into()
    };
    let mut canvas = Canvas::new(view(false));
    let _ = canvas.draw(None);
    let cut_id = canvas.root.sent.cut.as_ref().expect("scroll cut").0;
    let content_id = group_of(&canvas.root.children[0]);

    let opened = animations(&canvas.draw(Some(view(true))));
    assert!(
        opened
            .iter()
            .any(|a| a.node == cut_id && a.channel == Channel::Bounds),
        "opening pinned search_bar glides scroll cut clip bounds: {opened:?}"
    );
    assert!(
        opened
            .iter()
            .any(|a| a.node == content_id && a.channel == Channel::Translation),
        "opening pinned search_bar glides scrolled content down: {opened:?}"
    );
    let Shown::Scroll(scrolled) = &canvas.root.shown else {
        unreachable!("root is scroll");
    };
    assert!(
        scrolled.covered > 32.0,
        "pinned search_bar expands top covered inset above base_covered"
    );

    canvas.now += Duration::from_millis(Spring::SWIFT.settled_millis() + 10);
    let _ = canvas.draw(None);

    let closed = animations(&canvas.draw(Some(view(false))));
    assert!(
        closed
            .iter()
            .any(|a| a.node == cut_id && a.channel == Channel::Bounds),
        "closing pinned search_bar glides scroll cut clip bounds back: {closed:?}"
    );
    let Shown::Scroll(scrolled) = &canvas.root.shown else {
        unreachable!("root is scroll");
    };
    assert_eq!(scrolled.covered, 32.0);
}

#[test]
fn touch_overscroll_damps_past_bounds_and_springs_back_on_release() {
    let rows = (0..10).map(|i| empty().min_size(120.0, 30.0).key(("row", i)));
    let view: View<()> = crate::scroll(crate::Axis::Down, crate::column(rows)).into();
    let mut canvas = Canvas::new(view);
    let _ = canvas.draw(None);

    let mut fingers = crate::input::Fingers::default();
    let touch = crate::Finger::Touch(1);
    let mut told = Vec::new();
    let mut changed = Vec::new();
    let t0 = canvas.now;
    for (dt_ms, input) in [
        (
            0,
            crate::seat::Input::Down {
                by: touch,
                x: 50.0,
                y: 20.0,
                keys: crate::view::Modifiers::default(),
            },
        ),
        (
            16,
            crate::seat::Input::Moved {
                by: touch,
                x: 50.0,
                y: 40.0,
            },
        ),
        (
            32,
            crate::seat::Input::Moved {
                by: touch,
                x: 50.0,
                y: 120.0,
            },
        ),
    ] {
        let at = t0 + Duration::from_millis(dt_ms);
        fingers.take(&mut canvas.root, &input, at, at, &mut told, &mut changed);
    }

    let Shown::Scroll(scrolled) = &canvas.root.shown else {
        unreachable!("root is scroll");
    };
    assert_eq!(scrolled.offset, 0.0, "logical scroll offset stays clamped");
    assert!(
        scrolled.overscroll < -10.0 && scrolled.overscroll > -96.0,
        "overscroll is damped negative displacement, got {}",
        scrolled.overscroll
    );

    let _ = canvas.draw(None);
    let t_up = t0 + Duration::from_millis(48);
    fingers.take(
        &mut canvas.root,
        &crate::seat::Input::Up { by: touch },
        t_up,
        t_up,
        &mut told,
        &mut changed,
    );
    let Shown::Scroll(scrolled) = &canvas.root.shown else {
        unreachable!("root is scroll");
    };
    assert_eq!(scrolled.overscroll, 0.0);
    assert!(
        matches!(
            scrolled.glide,
            Some(crate::tree::Glide {
                curve: Curve::Spring { .. },
                to,
                ..
            }) if to == 0.0
        ),
        "releasing overscroll starts spring back to clamped offset"
    );
}

#[test]
fn unclipped_rounded_children_inside_scroll_keep_square_window_clip() {
    let view: View<()> = crate::scroll(
        crate::Axis::Down,
        crate::column![
            empty()
                .min_size(120.0, 60.0)
                .radius(18.0)
                .key("unclipped-row"),
            empty()
                .min_size(120.0, 60.0)
                .radius(18.0)
                .clip()
                .key("clipped-row"),
        ],
    )
    .into();
    let mut canvas = Canvas::new(view);
    let _ = canvas.draw(None);

    let column = &canvas.root.children[0];
    let unclipped = &column.children[0];
    let clipped = &column.children[1];

    let Some((_, NodeData::Group(content_group))) = &column.sent.group else {
        panic!("expected group for scroll content");
    };
    let content_clip = content_group
        .clip
        .as_ref()
        .expect("scroll content reports square bounds for fade tracking");
    assert_eq!(content_clip.radii, [0.0; 4]);

    let Some((_, NodeData::Group(unclipped_group))) = &unclipped.sent.group else {
        panic!("expected group for unclipped row");
    };
    assert!(
        unclipped_group.clip.is_none(),
        "unclipped scroll descendants emit no clip box"
    );

    let Some((_, NodeData::Group(clipped_group))) = &clipped.sent.group else {
        panic!("expected group for clipped row");
    };
    let clipped_clip = clipped_group
        .clip
        .as_ref()
        .expect("explicit clip stays present");
    let expected = (18.0 * meridian_style::Choices::default().corner_scale)
        .min(60.0 / (2.0 * meridian_style::CONTINUOUS));
    assert_eq!(clipped_clip.radii, [expected; 4]);
}

fn find_shadowed_with_clips<M>(
    node: &crate::tree::Node<M>,
    offset: (f32, f32),
    ancestor_clip: Option<meridian_canvas::Rect>,
    out: &mut Vec<(meridian_canvas::Rect, Option<meridian_canvas::Rect>, bool)>,
) {
    let here = (offset.0 + node.place.x, offset.1 + node.place.y);
    let own_clip = match &node.sent.group {
        Some((_, NodeData::Group(group))) => group.clip.map(|clip| meridian_canvas::Rect {
            x: here.0 + clip.rect.x,
            y: here.1 + clip.rect.y,
            width: clip.rect.width,
            height: clip.rect.height,
        }),
        _ => None,
    };
    let effective = match (ancestor_clip, own_clip) {
        (Some(a), Some(b)) => {
            let left = a.x.max(b.x);
            let top = a.y.max(b.y);
            let right = (a.x + a.width).min(b.x + b.width);
            let bottom = (a.y + a.height).min(b.y + b.height);
            Some(meridian_canvas::Rect {
                x: left,
                y: top,
                width: (right - left).max(0.0),
                height: (bottom - top).max(0.0),
            })
        }
        (a, b) => a.or(b),
    };
    if node.sent.shadow.is_some() {
        let card = meridian_canvas::Rect {
            x: here.0,
            y: here.1,
            width: node.place.width,
            height: node.place.height,
        };
        let cut_clips_rows = node.sent.cut.is_some();
        out.push((card, effective, cut_clips_rows));
    }
    let child_clip = match &node.sent.cut {
        Some((_, NodeData::Group(group))) => group.clip.map(|clip| meridian_canvas::Rect {
            x: here.0 + clip.rect.x,
            y: here.1 + clip.rect.y,
            width: clip.rect.width,
            height: clip.rect.height,
        }),
        _ => None,
    };
    let child_effective = match (effective, child_clip) {
        (Some(a), Some(b)) => {
            let left = a.x.max(b.x);
            let top = a.y.max(b.y);
            let right = (a.x + a.width).min(b.x + b.width);
            let bottom = (a.y + a.height).min(b.y + b.height);
            Some(meridian_canvas::Rect {
                x: left,
                y: top,
                width: (right - left).max(0.0),
                height: (bottom - top).max(0.0),
            })
        }
        (a, b) => a.or(b),
    };
    for child in &node.children {
        find_shadowed_with_clips(child, here, child_effective, out);
    }
}

fn draw_styled(view: View<()>, style: &Style, width: f32, height: f32) -> crate::tree::Node<()> {
    let mut node = crate::tree::Node::new(view.styled_in(style));
    let mut typesetter = meridian_text::Typesetter::default();
    node.allocate_root(
        Place {
            x: 0.0,
            y: 0.0,
            width,
            height,
        },
        &mut typesetter,
    );
    super::super::drawn_with(
        &mut node,
        &mut typesetter,
        &mut Ids::default(),
        &mut Vec::new(),
    );
    node
}

#[test]
fn scrolled_sections_card_shadows_keep_all_four_sides_unclipped() {
    let style = meridian_style::Style::new(meridian_style::Choices {
        app: true,
        shadows: true,
        ..meridian_style::Choices::default()
    });
    let page: View<()> = View::from(crate::scroll(
        crate::Axis::Down,
        crate::column![crate::sections([
            crate::section("Display").rows([
                crate::list_row("Resolution"),
                crate::list_row("Refresh Rate"),
            ]),
            crate::section("Brightness").rows([crate::list_row("Wired Displays")]),
        ])]
        .margin(crate::Insets {
            top: 44.0,
            ..crate::Insets::default()
        }),
    ))
    .covered(44.0);
    let root = draw_styled(page, &style, 800.0, 600.0);

    let mut cards = Vec::new();
    find_shadowed_with_clips(&root, (0.0, 0.0), None, &mut cards);
    assert_eq!(cards.len(), 2, "both section cards emit a shadow");
    for (index, (card, clip, cut_clips_rows)) in cards.iter().enumerate() {
        assert!(cut_clips_rows, "card {index} must keep rounded inner clip");
        let clip = clip.expect("scroll viewport clip");
        let left_room = card.x - clip.x;
        let right_room = (clip.x + clip.width) - (card.x + card.width);
        let bottom_room = (clip.y + clip.height) - (card.y + card.height);
        assert!(
            left_room >= 16.0 && right_room >= 16.0,
            "card {index} shadow clipped horizontally: left={left_room}, right={right_room}, card={card:?}, clip={clip:?}"
        );
        assert!(
            bottom_room >= 16.0,
            "card {index} bottom shadow clipped: bottom={bottom_room}, card={card:?}, clip={clip:?}"
        );
    }
}

#[test]
fn scrolled_card_list_without_form_casts_shadow_outside_its_clip() {
    let style = meridian_style::Style::new(meridian_style::Choices {
        app: true,
        shadows: true,
        ..meridian_style::Choices::default()
    });
    let nested: View<()> = crate::scroll(
        crate::Axis::Down,
        crate::column![crate::section("Direct").rows([crate::list_row("Item")])]
            .padding(crate::Insets::all(24.0)),
    )
    .into();
    let direct: View<()> = crate::scroll(
        crate::Axis::Down,
        crate::card_list([crate::list_row("Only")]).margin(crate::Insets::all(24.0)),
    )
    .into();

    for (name, view) in [("nested", nested), ("direct", direct)] {
        let root = draw_styled(view, &style, 500.0, 400.0);

        let mut cards = Vec::new();
        find_shadowed_with_clips(&root, (0.0, 0.0), None, &mut cards);
        assert_eq!(cards.len(), 1, "{name}: card emits a shadow");
        let (card, clip, cut_clips_rows) = cards[0];
        assert!(cut_clips_rows, "{name}: card splits rounded inner clip");
        let clip = clip.expect("scroll viewport clip");
        assert!(
            card.x - clip.x >= 16.0
                && (clip.x + clip.width) - (card.x + card.width) >= 16.0
                && card.y - clip.y >= 16.0
                && (clip.y + clip.height) - (card.y + card.height) >= 16.0,
            "{name}: card shadow clipped: card={card:?}, clip={clip:?}"
        );
    }
}

#[test]
fn scroll_cross_bleed_and_sections_scrolled_top_margin_do_not_clip_shadows() {
    let style = meridian_style::Style::new(meridian_style::Choices {
        app: true,
        shadows: true,
        ..meridian_style::Choices::default()
    });
    let across: View<()> = crate::scroll(
        crate::Axis::Across,
        crate::overlay![empty().min_size(120.0, 32.0)],
    )
    .cross_bleed(12.0, 16.0)
    .into();
    let across_root = draw_styled(across, &style, 200.0, 32.0);
    let Some((_, NodeData::Group(content_group))) = &across_root.children[0].sent.group else {
        panic!("scroll content group");
    };
    let clip = content_group.clip.expect("scroll content tracking clip");
    assert!(
        clip.rect.y <= -12.0 && clip.rect.y + clip.rect.height >= 48.0,
        "across scroll content clip must preserve vertical cross_bleed: {:?}",
        clip.rect
    );

    let headerless: View<()> = crate::sections([crate::card_list([crate::list_row("Only")])])
        .scrolled()
        .into();
    let headerless_root = draw_styled(headerless, &style, 600.0, 400.0);
    let mut cards = Vec::new();
    find_shadowed_with_clips(&headerless_root, (0.0, 0.0), None, &mut cards);
    assert_eq!(cards.len(), 1);
    let (card, clip, _) = cards[0];
    let clip = clip.expect("scroll viewport clip");
    assert!(
        card.y - clip.y >= 16.0,
        "headerless card top shadow clipped in Sections::scrolled: card={card:?}, clip={clip:?}"
    );
}

#[test]
fn empty_shadowed_clipped_view_skips_empty_cut_group() {
    let style = meridian_style::Style::new(meridian_style::Choices {
        app: true,
        shadows: true,
        ..meridian_style::Choices::default()
    });
    let view: View<()> = empty()
        .min_size(120.0, 48.0)
        .radius(12.0)
        .clip()
        .background([0.95, 0.95, 0.97, 1.0])
        .box_shadow(crate::BoxShadow {
            offset: meridian_canvas::Point { x: 0.0, y: 2.0 },
            blur: 8.0,
            spread: 0.0,
            color: [0.0, 0.0, 0.0, 0.16],
            inset: false,
        });
    let root = draw_styled(view, &style, 200.0, 120.0);
    assert!(root.sent.shadow.is_some());
    assert!(
        root.sent.cut.is_none(),
        "empty shadowed clipped view should not emit an empty cut group"
    );
}

#[test]
fn crisp_scroll_edges_emit_zero_fade_and_flow_full_bleed_behind_bottom_controls() {
    let view = |axis: crate::Axis| -> View<()> {
        let rows = (0..10).map(|i| empty().min_size(100.0, 20.0).key(("row", i)));
        let list: View<()> = match axis {
            crate::Axis::Down => crate::column(rows).into(),
            crate::Axis::Across => crate::row(rows).into(),
        };
        crate::scroll(axis, list)
            .scroll_insets(10.0, 24.0)
            .radius(12.0)
            .into()
    };

    let mut vertical = Canvas::new(view(crate::Axis::Down));
    let _ = vertical.draw(None);
    let Some((_, NodeData::Group(cut_group))) = &vertical.root.sent.cut else {
        panic!("expected vertical scroll cut group");
    };
    let clip = cut_group.clip.expect("scroll cut clip");
    assert_eq!(clip.fade, meridian_canvas::Point::default());
    assert_eq!(clip.rect.y, 10.0);
    assert_eq!(
        clip.rect.height, 90.0,
        "vertical scroll must flow full-bleed behind floating bottom controls"
    );
    assert_eq!(clip.radii[0], 0.0);
    assert_eq!(clip.radii[1], 0.0);
    assert!(
        clip.radii[2] > 0.0 && clip.radii[3] > 0.0,
        "bottom corner radii stay intact without bottom clip cutoff: {:?}",
        clip.radii
    );

    // Bottom clearance still protects scroll-into-view / focus reveal.
    assert!(
        vertical
            .root
            .reveal_keyed(crate::view::Key::of(("row", 9)), false)
    );
    let _ = vertical.draw(None);
    let Shown::Scroll(scrolled) = &vertical.root.shown else {
        unreachable!("root is scroll");
    };
    // Row 9 sits at content y = 10 + 180..200; visible bottom = 100 - 24 = 76
    // -> target offset >= 200 - 76 = 124 (plus bottom margin keeps final item clear).
    assert!(
        scrolled.offset >= 123.5,
        "last item must scroll clear above covered_bottom, got offset {}",
        scrolled.offset
    );

    let mut horizontal = Canvas::new(view(crate::Axis::Across));
    let _ = horizontal.draw(None);
    let Some((_, NodeData::Group(h_cut))) = &horizontal.root.sent.cut else {
        panic!("expected horizontal scroll cut group");
    };
    assert_eq!(
        h_cut.clip.expect("horizontal cut clip").fade,
        meridian_canvas::Point::default()
    );
}

#[test]
fn programmatic_scroll_glide_inherits_canvas_motion_pace() {
    let make = |target: Option<(f32, u32)>| -> View<()> {
        let view = crate::scroll(crate::Axis::Down, empty().min_size(100.0, 400.0));
        match target {
            Some((offset, generation)) => view.scroll_to(offset, generation).into(),
            None => view.into(),
        }
    };

    let mut canvas = Canvas::new(make(None));
    canvas.mode.pace.speed = 2.0;
    let _ = canvas.draw(None);
    let _ = canvas.draw(Some(make(Some((80.0, 1)))));
    let Shown::Scroll(scrolled) = &canvas.root.shown else {
        panic!("expected scroll node");
    };
    let glide = scrolled.glide.expect("scroll_to creates a glide");
    assert_eq!(glide.pace, 2.0);

    // Changing pace before retargeting an in-flight glide stamps the updated pace.
    canvas.mode.pace.speed = 0.5;
    let _ = canvas.draw(Some(make(Some((160.0, 2)))));
    let Shown::Scroll(scrolled) = &canvas.root.shown else {
        panic!("expected scroll node");
    };
    assert_eq!(scrolled.glide.expect("updated glide").pace, 0.5);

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
        let mut snapped = Canvas::new(make(None));
        snapped.mode.pace = pace;
        let _ = snapped.draw(None);
        let _ = snapped.draw(Some(make(Some((80.0, 1)))));
        let Shown::Scroll(scrolled) = &snapped.root.shown else {
            panic!("expected scroll node");
        };
        assert!(scrolled.glide.expect("snapped glide").pace.is_infinite());
    }
}

#[test]
fn carousel_on_page_changed_emits_immediately_on_wheel_while_glide_runs() {
    use std::cell::RefCell;
    use std::rc::Rc;

    use crate::{
        input::Fingers,
        seat::Input,
        view::{Axis, Finger, Modifiers, ScrollSource, carousel},
    };

    let pages = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&pages);
    let make = move |page: usize| -> View<()> {
        let seen = Rc::clone(&seen);
        carousel(Axis::Across, [empty(), empty()])
            .page(page)
            .on_page_changed(move |next| {
                seen.borrow_mut().push(next);
            })
            .into()
    };

    let mut canvas = Canvas::new(make(0));
    let _ = canvas.draw(None);

    let mut fingers = Fingers::default();
    let mut told = Vec::new();
    let mut lifts = Vec::new();
    let _ = fingers.take(
        &mut canvas.root,
        &Input::Moved {
            by: Finger::Pointer,
            x: 100.0,
            y: 50.0,
        },
        canvas.now,
        canvas.now,
        &mut told,
        &mut lifts,
    );
    let _ = fingers.take(
        &mut canvas.root,
        &Input::Scroll {
            dx: 1.0,
            dy: 0.0,
            notches: true,
            keys: Modifiers::default(),
            source: ScrollSource::Wheel,
        },
        canvas.now,
        canvas.now,
        &mut told,
        &mut lifts,
    );

    // Frame 1 starts the compositor glide with a settle cookie.
    let _ = canvas.draw(None);
    let Shown::Scroll(scrolled) = &canvas.root.shown else {
        panic!("expected scroll node");
    };
    let cookie = scrolled
        .glide
        .and_then(|glide| glide.cookie)
        .expect("wheel page turn must start a compositor glide");

    // Public Carousel::on_page_changed must fire immediately after layout/draw
    // so page indicators track the turn without waiting for the 600ms tail.
    canvas.root.tell_laid_out(&mut told);
    assert_eq!(
        *pages.borrow(),
        vec![1],
        "on_page_changed must report page 1 immediately while the glide runs"
    );

    // Updating `.page(1)` mid-glide must preserve the running compositor glide.
    let _ = canvas.draw(Some(make(1)));
    let Shown::Scroll(scrolled) = &canvas.root.shown else {
        panic!("expected scroll node");
    };
    assert_eq!(
        scrolled.glide.and_then(|glide| glide.cookie),
        Some(cookie),
        "updating requested page to match active glide target must keep the glide running"
    );

    // Settling the glide later must not double-emit on_page_changed.
    let _ = canvas.settle(cookie);
    assert_eq!(*pages.borrow(), vec![1]);
}

#[test]
fn cancel_transitions_clears_inflight_scroll_glide_cookie() {
    use crate::view::{Axis, carousel};

    let mut canvas = Canvas::new(carousel(Axis::Across, [empty(), empty()]).page(0).into());
    let _ = canvas.draw(None);

    let Shown::Scroll(scrolled) = &mut canvas.root.shown else {
        panic!("expected scroll node");
    };
    scrolled.glide_to(200.0, None, canvas.now);
    let _ = canvas.draw(None);
    let Shown::Scroll(scrolled) = &canvas.root.shown else {
        panic!("expected scroll node");
    };
    assert!(
        scrolled.glide.and_then(|g| g.cookie).is_some(),
        "glide must have an active cookie before scheme switch"
    );

    // Scheme switch calls cancel_transitions; the glide cookie must be cleared
    // instead of stranding settle-gated callbacks forever.
    let mut edits = Vec::new();
    let mut drawing = Drawing {
        typesetter: &mut canvas.typesetter,
        fonts: &mut canvas.fonts,
        pictures: &mut Framed,
        ids: &mut canvas.ids,
        edits: &mut edits,
        signals: SIGNALS,
        foreground: [0.0, 0.0, 0.0, 1.0],
        ground: [1.0, 1.0, 1.0, 1.0],
        focus_ring: ([0.0, 0.0, 0.0, 1.0], 2.0),
        selection: [0.0, 0.0, 0.0, 1.0],
        link: [0.0, 0.0, 0.0, 1.0],
        default_link: [0.0, 0.0, 0.0, 1.0],
        transition: None,
        recolor: None,
        parent_fade: None,
        held: false,
        hover_revealed: false,
        afresh: true,
        leaving: Leaving::Canceled,
        mode: canvas.mode,
        scale: 1.0,
        now: canvas.now,
        blinks_until: None,
        surface: None,
    };
    drawing.cancel_transitions(&mut canvas.root);
    let _ = drawing.root(&mut canvas.root, None);

    let Shown::Scroll(scrolled) = &canvas.root.shown else {
        panic!("expected scroll node");
    };
    assert!(
        scrolled.glide.is_none(),
        "cancel_transitions must clear active scroll glides"
    );
}
