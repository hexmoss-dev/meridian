use std::{cell::RefCell, rc::Rc};

use super::{find_key, noop_run};
use crate::{
    WidgetInput, WidgetLayout,
    about::About,
    app_window::{AppWindow, AppWindowMessage, Body, INSET, Page, TOOLBAR_SPACING, toolbar_height},
    button::{button, icon_button},
    draw::drawn,
    focus, navigation,
    preferences::ButtonLayout,
    surface::WindowOptions,
    view::{
        Align, Axis, Finger, Key, Keystroke, Keysym, Modifiers, View, Widget, empty, label, scroll,
    },
};

#[test]
fn body_pages_and_narrow_list_use_animated_page_carousels() {
    fn has_paged_carousel<M>(node: &crate::tree::Node<M>) -> bool {
        let own = matches!(
            &node.shown,
            crate::tree::Shown::Scroll(scrolled) if scrolled.paged.is_some()
        );
        own || node.children.iter().any(has_paged_carousel)
    }
    let _loop = meridian_loop::Loop::new().expect("loop");
    let mut win = AppWindow::on_run(None, About::default(), &noop_run());
    win.update(AppWindowMessage::Sized(400.0, 600.0));

    let pages_body = Body::pages(
        [
            Page::new(label("Root")).title("Home"),
            Page::new(label("Detail")).title("Item"),
        ],
        |left| left,
    );
    let pages_surface = win.managed_window(
        Key::of("pages"),
        WindowOptions::default(),
        pages_body,
        noop_run(),
        Rc::new(|| {}),
        1.0,
    );
    let mut pages_root = drawn(pages_surface.into_root(), 400.0, 600.0);
    assert!(
        has_paged_carousel(&pages_root),
        "Body::pages renders pages inside a horizontal carousel"
    );

    let mut told = Vec::new();
    let mut focus = focus::Focus::default();
    let mut typesetter = meridian_text::Typesetter::default();
    focus.key(
        &mut pages_root,
        &Keystroke {
            keysym: Keysym::Escape,
            plain: Keysym::Escape,
            text: String::new(),
            modifiers: Modifiers::default(),
            pressed: true,
            repeat: false,
            keycode: 0,
            latin_keysym: None,
        },
        &mut typesetter,
        &mut told,
    );
    assert_eq!(told, vec![1], "Escape pops top page to remaining count 1");

    let list_body = Body::list(
        label("Sidebar list"),
        Some(Page::new(label("Open item")).title("Item")),
        "back",
    );
    let list_surface = win.managed_window(
        Key::of("list"),
        WindowOptions::default(),
        list_body,
        noop_run(),
        Rc::new(|| {}),
        1.0,
    );
    let list_root = drawn(list_surface.into_root(), 400.0, 600.0);
    assert!(
        has_paged_carousel(&list_root),
        "narrow Body::list renders list + detail inside a horizontal carousel"
    );
}

#[test]
fn toolbar_and_sidebar_align_across_corner_presets() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    for (scale, expected_inset) in [(0.0, 3.0), (0.5, 3.0), (1.0, 5.0), (1.5, 8.0), (2.0, 10.0)] {
        let style = meridian_style::Style::new(meridian_style::Choices {
            corner_scale: scale,
            ..meridian_style::Choices::default()
        });
        let mut win = AppWindow::on_run(None, About::default(), &noop_run());
        win.update(AppWindowMessage::Sized(900.0, 600.0));
        let body = Body::sidebar(
            empty().expand(),
            Page::scrolled(empty::<()>().min_size(0.0, 1200.0))
                .title("Appearance")
                .leading(icon_button("go-previous-symbolic", "Back").on_press(())),
        );
        let surface = win.managed_window(
            Key::of("main"),
            WindowOptions::default(),
            body,
            noop_run(),
            Rc::new(|| {}),
            scale,
        );
        let root = drawn(surface.into_root().styled_in(&style), 900.0, 600.0);

        let (sidebar, sidebar_x, sidebar_y) = find_key(&root, Key::of("sidebar")).expect("sidebar");
        let (toolbar, _, toolbar_y) = find_key(&root, Key::of("toolbar")).expect("toolbar");
        let (_, title_x, title_y) = find_key(&root, Key::of("title")).expect("title");
        let (leading, leading_x, leading_y) =
            find_key(&root, Key::of("leading")).expect("leading pill");

        assert!(
            sidebar_x.abs() < 0.5 && sidebar_y.abs() < 0.5,
            "scale={scale}: docked sidebar must sit flush at (0, 0), got ({sidebar_x}, {sidebar_y})"
        );
        assert!(
            (toolbar.place.height - toolbar_height(scale)).abs() < 0.5,
            "scale={scale}: toolbar height {}, expected {}",
            toolbar.place.height,
            toolbar_height(scale)
        );
        assert!(
            toolbar_y.abs() < 0.5 && (title_y - expected_inset).abs() < 0.5,
            "scale={scale}: title_y={title_y} must sit at inset {expected_inset}"
        );
        assert!(
            (leading_y - expected_inset).abs() < 0.5,
            "scale={scale}: leading pill y={leading_y} must sit at inset {expected_inset}"
        );
        let gap_after_sidebar = leading_x - (sidebar_x + sidebar.place.width);
        let expected_gap = expected_inset.max(TOOLBAR_SPACING);
        assert!(
            (gap_after_sidebar - expected_gap).abs() < 0.5,
            "scale={scale}: docked sidebar gap {gap_after_sidebar} vs {expected_gap}"
        );
        assert!(
            (leading.place.height - navigation::CAPSULE).abs() < 0.5,
            "scale={scale}: capsule height {}",
            leading.place.height
        );

        let scrolled = crate::draw::find_scroll(&root).expect("page scroll");
        let expected_bar_bottom = meridian_style::WINDOW_RADIUS * scale;
        assert!(
            (scrolled.bar_ends.1 - expected_bar_bottom).abs() < 0.01,
            "scale={scale}: scroll bar_ends {:?} expected bottom {expected_bar_bottom}",
            scrolled.bar_ends
        );
        let _ = title_x;

        let plain_surface = win.managed_window(
            Key::of("plain"),
            WindowOptions::default(),
            Body::page(
                Page::new(empty::<()>().expand())
                    .title("Plain")
                    .leading(icon_button("go-previous-symbolic", "Back").on_press(())),
            ),
            noop_run(),
            Rc::new(|| {}),
            scale,
        );
        let plain_root = drawn(plain_surface.into_root().styled_in(&style), 900.0, 600.0);
        let (_, plain_leading_x, plain_leading_y) =
            find_key(&plain_root, Key::of("leading")).expect("plain leading");
        assert!(
            (plain_leading_x - expected_inset).abs() < 0.5
                && (plain_leading_y - expected_inset).abs() < 0.5,
            "scale={scale}: plain leading at ({plain_leading_x}, {plain_leading_y}) expected ({expected_inset}, {expected_inset})"
        );
    }
}

#[test]
fn left_buttons_panel_top_and_right_edge_align_across_corner_presets() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    for (scale, expected_inset) in [(0.0, 3.0), (0.5, 3.0), (1.0, 5.0), (1.5, 8.0), (2.0, 10.0)] {
        let style = meridian_style::Style::new(meridian_style::Choices {
            corner_scale: scale,
            ..meridian_style::Choices::default()
        });
        let mut left_win = AppWindow::on_run(None, About::default(), &noop_run());
        left_win.update(AppWindowMessage::Sized(900.0, 600.0));
        left_win.update(AppWindowMessage::Layout(ButtonLayout::parse(
            "close,minimize,maximize:",
        )));
        let panel_action_surface = left_win.managed_window(
            Key::of("left"),
            WindowOptions::default(),
            Body::sidebar(
                empty().expand(),
                Page::new(empty::<()>().expand()).title("Left"),
            )
            .action(icon_button("list-add-symbolic", "Add").on_press(())),
            noop_run(),
            Rc::new(|| {}),
            scale,
        );
        let left_root = drawn(
            panel_action_surface.into_root().styled_in(&style),
            900.0,
            600.0,
        );
        let (panel_top, _, panel_top_y) =
            find_key(&left_root, Key::of("panel-top")).expect("panel-top");
        assert!(
            (panel_top.place.height - navigation::CAPSULE).abs() < 0.5,
            "scale={scale}: panel_top height {} must stay CAPSULE ({})",
            panel_top.place.height,
            navigation::CAPSULE
        );
        let (left_toolbar, _, _) = find_key(&left_root, Key::of("toolbar")).expect("left toolbar");
        let panel_center = panel_top_y + panel_top.place.height / 2.0;
        let toolbar_center = left_toolbar.place.height / 2.0;
        assert!(
            (panel_center - toolbar_center).abs() < 0.5,
            "scale={scale}: panel_center={panel_center} toolbar_center={toolbar_center}"
        );
        let (trailing_pill, trailing_x, _) =
            find_key(&left_root, Key::of("trailing")).expect("trailing menu pill");
        let right_edge_gap = 900.0 - (trailing_x + trailing_pill.place.width);
        assert!(
            (right_edge_gap - expected_inset).abs() < 0.5,
            "scale={scale}: right edge gap {right_edge_gap} expected {expected_inset}"
        );
    }
}

#[test]
fn floating_info_sidebar_blocks_scrim_clicks_traps_modal_and_has_close_button() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let messages = Rc::new(RefCell::new(Vec::new()));
    let sink_msgs = Rc::clone(&messages);
    let run: Rc<dyn Fn(AppWindowMessage)> = Rc::new(move |msg| sink_msgs.borrow_mut().push(msg));
    let mut win = AppWindow::on_run(None, About::default(), &run);
    win.update(AppWindowMessage::Sized(360.0, 600.0));
    win.update(AppWindowMessage::Info);

    let body = Body::page(
        Page::new(empty().expand())
            .title("Chat")
            .action(icon_button("edit-find-symbolic", "Find").on_press("find")),
    )
    .shortcut("<Control>f", "ctrl-f")
    .on_key(|k| k.pressed.then_some("bg-key"))
    .info(
        crate::column![
            crate::entry("search")
                .min_size(120.0, 34.0)
                .key("info-entry")
        ]
        .expand(),
    );
    let surface = win.managed_window(
        Key::of("main"),
        WindowOptions::default(),
        body,
        run,
        Rc::new(|| {}),
        1.0,
    );
    let mut root = drawn(surface.into_root(), 360.0, 600.0);

    let (info_panel, _, _) = find_key(&root, Key::of("info")).expect("floating info panel");
    assert!(
        info_panel.handlers.modal(),
        "floating info sidebar must be modal"
    );

    let click =
        |fingers: &mut crate::input::Fingers, root: &mut crate::tree::Node<&'static str>, x, y| {
            let now = std::time::Instant::now();
            let mut out = Vec::new();
            for input in [
                crate::seat::Input::Down {
                    by: Finger::Pointer,
                    x,
                    y,
                    keys: Modifiers::default(),
                },
                crate::seat::Input::Up {
                    by: Finger::Pointer,
                },
            ] {
                fingers.take(root, &input, now, now, &mut out, &mut Vec::new());
            }
        };

    // Clicking an Entry inside the floating info sidebar must not fall through to the scrim.
    let (entry_node, entry_x, entry_y) =
        find_key(&root, Key::of("info-entry")).expect("info entry");
    let (click_x, click_y) = (
        entry_x + entry_node.place.width / 2.0,
        entry_y + entry_node.place.height / 2.0,
    );
    let mut fingers = crate::input::Fingers::default();
    click(&mut fingers, &mut root, click_x, click_y);
    assert!(
        messages.borrow().is_empty(),
        "clicking entry inside floating info must not fire InfoAway: {:?}",
        messages.borrow()
    );

    // Background shortcuts and Body::keys must not fire while floating info is modal.
    let mut focus = focus::Focus::default();
    let mut typesetter = meridian_text::Typesetter::default();
    focus.keyboard(true);
    let key_a = Keystroke {
        keysym: crate::view::Keysym::a,
        plain: crate::view::Keysym::a,
        text: "a".to_owned(),
        modifiers: Modifiers::default(),
        pressed: true,
        repeat: false,
        keycode: 0,
        latin_keysym: None,
    };
    let mut told = Vec::new();
    focus.key(&mut root, &key_a, &mut typesetter, &mut told);
    assert!(
        told.is_empty(),
        "background Body::keys must not fire under modal info sidebar: {told:?}"
    );

    // Floating info sidebar has a close button that dismisses it.
    let (close_btn, close_x, close_y) =
        find_key(&root, Key::of("info-close")).expect("floating info close button");
    let (bx, by) = (
        close_x + close_btn.place.width / 2.0,
        close_y + close_btn.place.height / 2.0,
    );
    click(&mut fingers, &mut root, bx, by);
    assert!(
        matches!(messages.borrow().as_slice(), [AppWindowMessage::InfoAway]),
        "close button should dismiss floating info: {:?}",
        messages.borrow()
    );
}

#[test]
fn body_list_supports_leading_title_tight_narrow_top_and_animated_slide() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let mut win = AppWindow::on_run(None, About::default(), &noop_run());
    win.update(AppWindowMessage::Layout(ButtonLayout::parse(
        "appmenu:minimize,maximize,close",
    )));

    let build = |win: &AppWindow, width: f32, height: f32| {
        let body = Body::list(
            label("Rows").key("list-body"),
            Some(Page::new(label("Open")).title("Detail")),
            "back",
        )
        .list_leading(
            icon_button("avatar-default-symbolic", "Account")
                .on_press("account")
                .key("list-lead"),
        )
        .list_title("Threads")
        .action(
            icon_button("list-add-symbolic", "New")
                .on_press("new")
                .key("list-add"),
        );
        let surface = win.managed_window(
            Key::of("list"),
            WindowOptions::default(),
            body,
            noop_run(),
            Rc::new(|| {}),
            1.0,
        );
        drawn(surface.into_root(), width, height)
    };

    // Wide layout: panel-top has leading item, title, and action; F9 / Sidebar slides it off.
    win.update(AppWindowMessage::Sized(960.0, 600.0));
    let wide = build(&win, 960.0, 600.0);
    assert!(find_key(&wide, Key::of("list-lead")).is_some());
    assert!(find_key(&wide, Key::of("panel-title")).is_some());
    assert!(find_key(&wide, Key::of("list-add")).is_some());
    let (panel, _, _) = find_key(&wide, Key::of("list-panel")).expect("wide list panel");
    assert!(panel.place.x.abs() < 0.01 && panel.look.opacity > 0.99);

    win.update(AppWindowMessage::Sidebar);
    let hidden = build(&win, 960.0, 600.0);
    let (panel, _, _) = find_key(&hidden, Key::of("list-panel")).expect("hidden list panel");
    assert!(
        panel.place.x < -200.0 && panel.look.opacity == 0.0,
        "hidden list panel must slide off left edge: place={:?} opacity={}",
        panel.place,
        panel.look.opacity
    );

    // Narrow layout: narrow-list-top aligns capsules at top inset with no extra bottom gap.
    win.update(AppWindowMessage::Sized(400.0, 600.0));
    let narrow = build(&win, 400.0, 600.0);
    assert!(find_key(&narrow, Key::of("list-lead")).is_some());
    assert!(find_key(&narrow, Key::of("list-title")).is_some());
    assert!(find_key(&narrow, Key::of("list-add")).is_some());
    let (top, _, top_y) = find_key(&narrow, Key::of("narrow-list-top")).expect("narrow list top");
    let (_, _, body_y) = find_key(&narrow, Key::of("list-body")).expect("list body");
    assert!(
        (top_y - INSET).abs() < 0.5 && (top.place.height - navigation::CAPSULE).abs() < 0.5,
        "narrow list top should sit at inset with capsule height: y={top_y} h={}",
        top.place.height
    );
    assert!(
        (body_y - (2.0 * INSET + navigation::CAPSULE)).abs() < 0.5,
        "non-scrolled list body should leave bottom inset below narrow top bar: body_y={body_y}"
    );
}

#[test]
fn body_list_animates_sidebar_slide_across_narrow_resize() {
    use crate::draw::{Ids, drawn_with};
    use crate::tree::{Node, Place};
    use meridian_canvas::{Channel, Edit};
    use meridian_style::{Choices, Style};
    use meridian_text::Typesetter;

    let _loop = meridian_loop::Loop::new().expect("loop");
    let mut win = AppWindow::on_run(None, About::default(), &noop_run());
    let style = Style::new(Choices::default());
    let mut typesetter = Typesetter::default();
    let mut ids = Ids::default();

    let make_view = |win: &AppWindow| {
        let body = Body::list(
            label("Rows").key("list-body"),
            Some(Page::new(label("Open")).title("Detail")),
            "back",
        );
        win.managed_window(
            Key::of("list"),
            WindowOptions::default(),
            body,
            noop_run(),
            Rc::new(|| {}),
            1.0,
        )
        .into_root()
        .styled_in(&style)
    };

    let paint_at = |root: &mut Node<&'static str>,
                    width: f32,
                    height: f32,
                    typesetter: &mut Typesetter,
                    ids: &mut Ids| {
        root.allocate(
            Place {
                x: 0.0,
                y: 0.0,
                width,
                height,
            },
            typesetter,
        );
        let mut edits = Vec::new();
        drawn_with(root, typesetter, ids, &mut edits);
        edits
    };

    win.update(AppWindowMessage::Sized(960.0, 600.0));
    let mut root = Node::new(make_view(&win));
    let _ = paint_at(&mut root, 960.0, 600.0, &mut typesetter, &mut ids);
    let panel_id = find_key(&root, Key::of("list-panel"))
        .and_then(|(node, _, _)| node.sent.group.as_ref().map(|(id, _)| *id))
        .expect("wide list-panel node id");
    let page_id = find_key(&root, Key::of("page"))
        .and_then(|(node, _, _)| node.sent.group.as_ref().map(|(id, _)| *id))
        .expect("wide page node id");

    // Resize across SPLIT_WIDTH to narrow: list-panel slides out and page glides left.
    win.update(AppWindowMessage::Sized(400.0, 600.0));
    let mut gone = Vec::new();
    root.update(make_view(&win), &mut gone);
    let edits = paint_at(&mut root, 400.0, 600.0, &mut typesetter, &mut ids);
    assert!(
        edits.iter().any(|edit| matches!(
            edit,
            Edit::Animate(anim) if anim.node == panel_id && anim.channel == Channel::Translation
        )),
        "narrowing across split width must animate list-panel translation"
    );
    assert!(
        edits.iter().any(|edit| matches!(
            edit,
            Edit::Animate(anim) if anim.node == panel_id && anim.channel == Channel::Opacity
        )),
        "narrowing across split width must animate list-panel opacity"
    );
    assert!(
        edits.iter().any(|edit| matches!(
            edit,
            Edit::Animate(anim) if anim.node == page_id && anim.channel == Channel::Translation
        )),
        "narrowing across split width must animate page translation"
    );

    // Resize back across SPLIT_WIDTH to wide: list-panel slides back in and page glides right.
    win.update(AppWindowMessage::Sized(960.0, 600.0));
    root.update(make_view(&win), &mut gone);
    let edits = paint_at(&mut root, 960.0, 600.0, &mut typesetter, &mut ids);
    assert!(
        edits.iter().any(|edit| matches!(
            edit,
            Edit::Animate(anim) if anim.node == panel_id && anim.channel == Channel::Translation
        )),
        "widening across split width must animate list-panel back in"
    );
    assert!(
        edits.iter().any(|edit| matches!(
            edit,
            Edit::Animate(anim) if anim.node == page_id && anim.channel == Channel::Translation
        )),
        "widening across split width must animate page back right"
    );
}

#[test]
fn panel_of_sets_scrollbar_corner_clearance_on_list_and_info_scrolls() {
    use crate::tree::Shown;
    use meridian_style::{Choices, Style};

    let _loop = meridian_loop::Loop::new().expect("loop");
    let mut win = AppWindow::on_run(None, About::default(), &noop_run());
    win.update(AppWindowMessage::Sized(1100.0, 600.0));

    for scale in [0.0_f32, 1.0, 2.0] {
        let style = Style::new(Choices {
            corner_scale: scale,
            ..Choices::default()
        });
        let list_content = crate::overlay![
            crate::column![
                crate::rows::search_bar(false, empty()),
                scroll(Axis::Down, empty().min_size(0.0, 1200.0))
                    .expand()
                    .key("list-scroll"),
            ]
            .expand(),
            empty().min_size(40.0, 40.0).align(Align::End, Align::End),
        ]
        .expand();
        let info_content = scroll(Axis::Down, empty().min_size(0.0, 1200.0))
            .expand()
            .key("info-scroll");
        let body = Body::list(
            list_content,
            Some(Page::new(label("Open")).title("Detail")),
            "back",
        )
        .info(info_content);
        let surface = win.managed_window(
            Key::of("panel-scrolls"),
            WindowOptions::default(),
            body,
            noop_run(),
            Rc::new(|| {}),
            scale,
        );
        let root = drawn(surface.into_root().styled_in(&style), 1100.0, 600.0);
        let expected_info = meridian_style::WINDOW_RADIUS * scale;

        let (list_node, _, _) = find_key(&root, Key::of("list-scroll")).expect("list scroll node");
        let Shown::Scroll(list_scrolled) = &list_node.shown else {
            panic!("expected scroll node for list-scroll");
        };
        assert!(
            list_scrolled.bar_ends.1.abs() < 1e-4,
            "scale={scale}: flush left list scroll bottom clearance {:?}, expected 0.0",
            list_scrolled.bar_ends
        );

        let (info_node, _, _) = find_key(&root, Key::of("info-scroll")).expect("info scroll node");
        let Shown::Scroll(info_scrolled) = &info_node.shown else {
            panic!("expected scroll node for info-scroll");
        };
        // Docked right info sits below window buttons at its top, so top is 0 and bottom clears the window corner.
        assert!(
            info_scrolled.bar_ends.0.abs() < 1e-4
                && (info_scrolled.bar_ends.1 - expected_info).abs() < 1e-4,
            "scale={scale}: info scroll clearance {:?}, expected (0.0, {expected_info})",
            info_scrolled.bar_ends
        );
    }
}

#[test]
fn body_list_crossfades_keyed_detail_page_and_slides_out_info_sidebar_when_cleared() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let style = meridian_style::Style::new(meridian_style::Choices::default());
    let mut win = AppWindow::on_run(None, About::default(), &noop_run());
    win.update(AppWindowMessage::Sized(1100.0, 600.0));

    let build = |win: &mut AppWindow, detail_key: &'static str, with_info: bool| {
        let mut body = Body::list(
            empty().min_size(100.0, 200.0),
            Some(Page::new(label(detail_key)).key(detail_key)),
            "back",
        );
        if with_info {
            body = body.info(empty().min_size(180.0, 200.0));
        }
        win.managed_window(
            Key::of("main"),
            WindowOptions::default(),
            body,
            noop_run(),
            Rc::new(|| {}),
            1.0,
        )
        .into_root()
        .styled_in(&style)
    };

    let mut node = crate::tree::Node::new(build(&mut win, "one", true));
    let mut typesetter = meridian_text::Typesetter::default();
    let mut ids = crate::draw::Ids::default();
    let mut draw_next = |node: &mut crate::tree::Node<&'static str>,
                         next: Option<View<&'static str>>| {
        let mut gone = Vec::new();
        if let Some(view) = next {
            node.update(view, &mut gone);
        }
        node.allocate_root(
            crate::tree::Place {
                x: 0.0,
                y: 0.0,
                width: 1100.0,
                height: 600.0,
            },
            &mut typesetter,
        );
        let mut edits = Vec::new();
        crate::draw::drawn_with(node, &mut typesetter, &mut ids, &mut edits);
        edits
    };

    let _ = draw_next(&mut node, None);
    let switched = draw_next(&mut node, Some(build(&mut win, "two", true)));
    assert!(
        switched.iter().any(|edit| matches!(
            edit,
            meridian_canvas::Edit::Animate(meridian_canvas::Animation {
                channel: meridian_canvas::Channel::Opacity,
                ..
            })
        )),
        "changing Page::key crossfades wide detail pane"
    );

    let cleared = draw_next(&mut node, Some(build(&mut win, "two", false)));
    assert!(
        cleared.iter().any(|edit| matches!(
            edit,
            meridian_canvas::Edit::Animate(meridian_canvas::Animation {
                channel: meridian_canvas::Channel::Translation,
                target,
                ..
            }) if target[0] > 50.0
        )),
        "clearing Body::info while open slides sidebar out horizontally"
    );
}

#[test]
fn body_sidebar_crossfades_keyed_detail_page_in_wide_and_narrow_modes() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let style = meridian_style::Style::new(meridian_style::Choices::default());

    for (width, with_info, mode) in [(1100.0, true, "wide"), (480.0, false, "narrow")] {
        let mut win = AppWindow::on_run(None, About::default(), &noop_run());
        win.update(AppWindowMessage::Sized(width, 600.0));

        let build = |win: &mut AppWindow, page_key: &'static str| {
            let mut body = Body::sidebar(
                empty().min_size(100.0, 200.0),
                Page::new(label(page_key)).key(page_key),
            );
            if with_info {
                body = body.info(empty().min_size(180.0, 200.0));
            }
            win.managed_window(
                Key::of("main"),
                WindowOptions::default(),
                body,
                noop_run(),
                Rc::new(|| {}),
                1.0,
            )
            .into_root()
            .styled_in(&style)
        };

        let mut node = crate::tree::Node::new(build(&mut win, "one"));
        let mut typesetter = meridian_text::Typesetter::default();
        let mut ids = crate::draw::Ids::default();
        let mut draw_next = |node: &mut crate::tree::Node<&'static str>,
                             next: Option<View<&'static str>>| {
            let mut gone = Vec::new();
            if let Some(view) = next {
                node.update(view, &mut gone);
            }
            node.allocate_root(
                crate::tree::Place {
                    x: 0.0,
                    y: 0.0,
                    width,
                    height: 600.0,
                },
                &mut typesetter,
            );
            let mut edits = Vec::new();
            crate::draw::drawn_with(node, &mut typesetter, &mut ids, &mut edits);
            edits
        };

        let _ = draw_next(&mut node, None);
        let switched = draw_next(&mut node, Some(build(&mut win, "two")));
        assert!(
            switched.iter().any(|edit| matches!(
                edit,
                meridian_canvas::Edit::Animate(meridian_canvas::Animation {
                    channel: meridian_canvas::Channel::Opacity,
                    ..
                })
            )),
            "changing Page::key must crossfade Body::sidebar detail page in {mode} mode"
        );
    }
}

#[test]
fn body_page_crossfades_when_page_key_changes() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let style = meridian_style::Style::new(meridian_style::Choices::default());
    let mut win = AppWindow::on_run(None, About::default(), &noop_run());
    win.update(AppWindowMessage::Sized(800.0, 600.0));

    let build = |win: &mut AppWindow, page: Page<&'static str>| {
        win.managed_window(
            Key::of("main"),
            WindowOptions::default(),
            Body::page(page),
            noop_run(),
            Rc::new(|| {}),
            1.0,
        )
        .into_root()
        .styled_in(&style)
    };

    let mut node = crate::tree::Node::new(build(
        &mut win,
        Page::new(label("unlocking")).key("unlocking"),
    ));
    let mut typesetter = meridian_text::Typesetter::default();
    let mut ids = crate::draw::Ids::default();
    let mut draw_next = |node: &mut crate::tree::Node<&'static str>,
                         next: Option<View<&'static str>>| {
        let mut gone = Vec::new();
        if let Some(view) = next {
            node.update(view, &mut gone);
        }
        node.allocate_root(
            crate::tree::Place {
                x: 0.0,
                y: 0.0,
                width: 800.0,
                height: 600.0,
            },
            &mut typesetter,
        );
        let mut edits = Vec::new();
        crate::draw::drawn_with(node, &mut typesetter, &mut ids, &mut edits);
        edits
    };

    let _ = draw_next(&mut node, None);
    let switched = draw_next(
        &mut node,
        Some(build(
            &mut win,
            Page::scrolled(label("locked")).key("locked"),
        )),
    );
    assert!(
        switched.iter().any(|edit| matches!(
            edit,
            meridian_canvas::Edit::Animate(meridian_canvas::Animation {
                channel: meridian_canvas::Channel::Opacity,
                ..
            })
        )),
        "changing Page::key on Body::page crossfades across Page::new and Page::scrolled"
    );
}

#[test]
fn toolbar_panel_top_and_narrow_list_top_scale_with_density_capsule_height() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    for tier in meridian_style::Density::ALL {
        let expected = tier.metrics();
        let style = meridian_style::Style::new(meridian_style::Choices {
            density: tier,
            ..meridian_style::Choices::default()
        });
        crate::density::with_density(tier, || {
            assert!((navigation::capsule_height() - expected.capsule_height).abs() < 1e-4);
            let expected_toolbar = expected.capsule_height + 2.0 * crate::app_window::INSET;
            assert!((toolbar_height(1.0) - expected_toolbar).abs() < 1e-4);

            let mut wide = AppWindow::on_run(None, About::default(), &noop_run());
            wide.update(AppWindowMessage::Sized(900.0, 600.0));
            let wide_surface = wide.managed_window(
                Key::of("wide"),
                WindowOptions::default(),
                Body::sidebar(
                    empty().expand(),
                    Page::new(empty::<()>().expand()).title("Files").action(
                        icon_button("list-add-symbolic", "Add")
                            .on_press(())
                            .key("add"),
                    ),
                )
                .list_title("Places"),
                noop_run(),
                Rc::new(|| {}),
                1.0,
            );
            let wide_node = drawn(wide_surface.into_root().styled_in(&style), 900.0, 600.0);
            let (panel_top, _, _) =
                find_key(&wide_node, Key::of("panel-top")).expect("panel-top present");
            assert!(
                (panel_top.place.height - expected.capsule_height).abs() < 0.5,
                "{tier:?} panel-top height {} must equal capsule_height ({})",
                panel_top.place.height,
                expected.capsule_height
            );
            let (toolbar, _, _) =
                find_key(&wide_node, Key::of("toolbar")).expect("toolbar present");
            assert!(
                (toolbar.place.height - expected_toolbar).abs() < 0.5,
                "{tier:?} toolbar height {} must equal {expected_toolbar}",
                toolbar.place.height,
            );
            let (add_btn, _, _) = find_key(&wide_node, Key::of("add")).expect("add button present");
            assert!(
                (add_btn.place.height - expected.small_button).abs() < 0.5,
                "{tier:?} toolbar button height {} must equal small_button ({})",
                add_btn.place.height,
                expected.small_button
            );

            let mut narrow = AppWindow::on_run(None, About::default(), &noop_run());
            narrow.update(AppWindowMessage::Sized(420.0, 600.0));
            let narrow_surface = narrow.managed_window(
                Key::of("narrow"),
                WindowOptions::default(),
                Body::list(empty().expand(), None, ()).list_title("Places"),
                noop_run(),
                Rc::new(|| {}),
                1.0,
            );
            let narrow_node = drawn(narrow_surface.into_root().styled_in(&style), 420.0, 600.0);
            let (narrow_top, _, _) = find_key(&narrow_node, Key::of("narrow-list-top"))
                .expect("narrow-list-top present");
            assert!(
                (narrow_top.place.height - expected.capsule_height).abs() < 0.5,
                "{tier:?} narrow-list-top height {} must equal capsule_height ({})",
                narrow_top.place.height,
                expected.capsule_height
            );
        });
    }
}

#[test]
fn resizing_from_narrow_to_medium_keeps_floating_info_sidebar_open() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let build_sidebar = |win: &AppWindow| {
        let _ = win.managed_window(
            Key::of("main"),
            WindowOptions::default(),
            Body::sidebar(empty().expand(), Page::new(empty::<()>().expand()))
                .info(empty().expand()),
            noop_run(),
            Rc::new(|| {}),
            1.0,
        );
    };

    let mut win = AppWindow::on_run(None, About::default(), &noop_run());
    win.update(AppWindowMessage::Sized(500.0, 600.0));
    build_sidebar(&win);
    win.update(AppWindowMessage::Info);
    assert!(win.info_out);
    build_sidebar(&win);
    assert!(win.facts().info_open && win.facts().info_floating);

    win.update(AppWindowMessage::Sized(650.0, 600.0));
    assert!(
        !win.info_docks(),
        "info sidebar cannot dock at 650 px when primary sidebar docks at 205 px"
    );
    assert!(
        win.info_out,
        "floating info sidebar must stay open after resizing from 500 px to 650 px"
    );
    build_sidebar(&win);
    assert!(win.facts().info_open && win.facts().info_floating);

    win.update(AppWindowMessage::Sized(850.0, 600.0));
    assert!(win.info_docks());
    assert!(!win.info_out);

    let build_list = |win: &AppWindow| {
        let _ = win.managed_window(
            Key::of("list"),
            WindowOptions::default(),
            Body::list(
                empty().expand(),
                Some(Page::new(empty::<()>().expand())),
                (),
            )
            .info(empty().expand()),
            noop_run(),
            Rc::new(|| {}),
            1.0,
        );
    };
    let mut list_win = AppWindow::on_run(None, About::default(), &noop_run());
    list_win.update(AppWindowMessage::Sized(500.0, 600.0));
    build_list(&list_win);
    list_win.update(AppWindowMessage::Info);
    assert!(list_win.info_out);
    list_win.update(AppWindowMessage::Sized(650.0, 600.0));
    assert!(!list_win.info_docks());
    assert!(list_win.info_out);
}

#[test]
fn body_pages_hides_offscreen_lower_pages_from_focus_and_access() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let mut win = AppWindow::on_run(None, About::default(), &noop_run());
    win.update(AppWindowMessage::Sized(400.0, 600.0));

    let body = Body::pages(
        [
            Page::new(button("Root Action").on_press(1)).title("Home"),
            Page::new(button("Detail Action").on_press(2)).title("Item"),
        ],
        |left| left + 100,
    );
    let surface = win.managed_window(
        Key::of("pages"),
        WindowOptions::default(),
        body,
        noop_run(),
        Rc::new(|| {}),
        1.0,
    );
    let mut root = drawn(surface.into_root(), 400.0, 600.0);
    let update = crate::access::tree(&root, (crate::access::Role::Window, ""), None, &[]);
    let labels: Vec<&str> = update.nodes.iter().filter_map(|(_, n)| n.label()).collect();
    assert!(labels.contains(&"Detail Action"));
    assert!(
        !labels.contains(&"Root Action"),
        "off-screen lower page must be hidden from AccessKit: {labels:?}"
    );

    let told = crate::navigation::tab_and_activate(&mut root, 8);
    assert!(told.contains(&2), "top page action must remain focusable");
    assert!(
        !told.contains(&1),
        "off-screen lower page must not be Tab-focusable: {told:?}"
    );
}

fn draw_window_buttons_root(
    page: Page<()>,
    style: &meridian_style::Style,
    state: crate::surface::WindowState,
    info: bool,
) -> crate::tree::Node<()> {
    let mut win = AppWindow::on_run(None, About::default(), &noop_run());
    win.update(AppWindowMessage::Layout(ButtonLayout::parse(
        "appmenu:minimize,maximize,close",
    )));
    win.update(AppWindowMessage::Sized(900.0, 600.0));
    win.update(AppWindowMessage::State(state));
    let body = if info {
        Body::page(page).info(empty().expand())
    } else {
        Body::page(page)
    };
    let surface = win.managed_window(
        Key::of("main"),
        WindowOptions::default(),
        body,
        noop_run(),
        Rc::new(|| {}),
        1.0,
    );
    crate::draw::drawn_in_style(surface.into_root(), style, 900.0, 600.0)
}

fn button_rect(node: &crate::tree::Node<()>) -> &meridian_canvas::Rectangle {
    match node.sent.background.as_ref().map(|(_, data)| data) {
        Some(meridian_canvas::NodeData::Rectangle(rect)) => rect,
        other => panic!("expected button rectangle, got {other:?}"),
    }
}

fn button_icon_color(node: &crate::tree::Node<()>) -> [f32; 4] {
    let icon_node = node.children.first().expect("button icon child");
    match icon_node.sent.content.first().map(|(_, data)| data) {
        Some(meridian_canvas::NodeData::Icon(icon)) => icon.palette[0],
        other => panic!("expected button icon node, got {other:?}"),
    }
}

fn close_button_ink(page: Page<()>, style: &meridian_style::Style, info: bool) -> [f32; 4] {
    let root = draw_window_buttons_root(page, style, crate::surface::WindowState::default(), info);
    let (close, _, _) =
        find_key(&root, Key::of("window-close-symbolic")).expect("close button node");
    button_rect(close).color
}

fn opaque(color: [f32; 4]) -> [f32; 4] {
    [color[0], color[1], color[2], 1.0]
}

fn color_close(a: [f32; 4], b: [f32; 4]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-4)
}

fn mark_button_touched(node: &mut crate::tree::Node<()>, key: Key, hovered: bool, pressed: bool) {
    if node.key == Some(key) {
        node.touched.hovered = hovered;
        node.touched.pressed = pressed;
        node.sent.subtree_clean = false;
    }
    for child in &mut node.children {
        mark_button_touched(child, key, hovered, pressed);
    }
    if node.children.iter().any(|c| !c.sent.subtree_clean) {
        node.sent.subtree_clean = false;
    }
}

fn assert_floating_circle(
    node: &crate::tree::Node<()>,
    style: &meridian_style::Style,
    expected_ink: [f32; 4],
    label: &str,
) {
    use meridian_style::window_buttons::CIRCLE;

    assert!((node.place.width - CIRCLE).abs() < 1e-3);
    assert!((node.place.height - CIRCLE).abs() < 1e-3);
    let rect = button_rect(node);
    assert!(rect.radii.iter().all(|&r| (r - CIRCLE / 2.0).abs() < 1e-4));
    assert!(
        color_close(rect.color, style.floating.background),
        "{label}: expected opaque floating fill {:?}, got {:?}",
        style.floating.background,
        rect.color
    );
    assert!((rect.color[3] - 1.0).abs() < 1e-4);
    let border = rect.border.expect("floating button rim");
    assert!((border.width - 1.0).abs() < 1e-4);
    assert!(color_close(border.color, style.floating.rim));
    match node.sent.shadow.as_ref().map(|(_, data)| data) {
        Some(meridian_canvas::NodeData::Shadow(shadow)) => {
            assert!((shadow.blur - style.shadows.bar.blur).abs() < 1e-4);
            assert!((shadow.offset.y - style.shadows.bar.y).abs() < 1e-4);
        }
        other => panic!("{label}: expected floating shadow, got {other:?}"),
    }
    assert!(
        color_close(button_icon_color(node), expected_ink),
        "{label}: expected floating rest ink {expected_ink:?}, got {:?}",
        button_icon_color(node)
    );
}

#[test]
fn window_buttons_keep_contrast_over_custom_page_background() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let light = meridian_style::Style::new(meridian_style::Choices {
        scheme: meridian_style::Scheme::Light,
        ..Default::default()
    });
    let dark = meridian_style::Style::new(meridian_style::Choices {
        scheme: meridian_style::Scheme::Dark,
        ..Default::default()
    });

    let black = [0.0, 0.0, 0.0, 1.0];
    let white = [1.0, 1.0, 1.0, 1.0];
    let on_black = close_button_ink(Page::new(empty().expand()).background(black), &light, false);
    assert!(
        meridian_style::contrast_ratio(opaque(on_black), black) >= 4.5,
        "light-theme window buttons over dark Page::background must switch to light ink, got {on_black:?}"
    );
    assert!(
        on_black[3] < 0.99,
        "non-under_toolbar window buttons must keep translucent fill, got {on_black:?}"
    );

    let on_white = close_button_ink(Page::new(empty().expand()).background(white), &dark, false);
    assert!(
        meridian_style::contrast_ratio(opaque(on_white), white) >= 4.5,
        "dark-theme window buttons over light Page::background must switch to dark ink, got {on_white:?}"
    );

    let on_docked_info =
        close_button_ink(Page::new(empty().expand()).background(black), &light, true);
    assert!(
        meridian_style::contrast_ratio(opaque(on_docked_info), light.sidebar.background) >= 4.5,
        "docked info window buttons must keep contrast against the sidebar, got {on_docked_info:?}"
    );

    let default_light = close_button_ink(Page::new(empty().expand()), &light, false);
    assert!(
        meridian_style::contrast_ratio(opaque(default_light), light.dialog.background) >= 4.5,
        "default page window buttons must keep session ink, got {default_light:?}"
    );

    let on_translucent = close_button_ink(
        Page::new(empty().expand()).background([0.0, 0.0, 0.0, 0.85]),
        &light,
        false,
    );
    assert!(
        meridian_style::contrast_ratio(opaque(on_translucent), [0.15, 0.15, 0.15, 1.0]) >= 4.5,
        "translucent dark Page::background must switch window buttons to light ink, got {on_translucent:?}"
    );

    let on_transparent = close_button_ink(
        Page::new(empty().expand()).background([0.0, 0.0, 0.0, 0.0]),
        &light,
        false,
    );
    assert_eq!(
        on_transparent.map(f32::to_bits),
        default_light.map(f32::to_bits),
        "fully transparent Page::background must leave session ink unchanged"
    );
}

#[test]
fn window_buttons_over_under_toolbar_use_floating_circles() {
    use meridian_style::window_buttons::{AT_REST, CIRCLE, SPACING, UNFOCUSED};
    use meridian_style::{Choices, Scheme, Style};

    let _loop = meridian_loop::Loop::new().expect("loop");
    let active = crate::surface::WindowState::default().active(true);
    let unfocused = crate::surface::WindowState::default().active(false);
    let keys = [
        "window-minimize-symbolic",
        "window-maximize-symbolic",
        "window-close-symbolic",
    ];

    for scheme in [Scheme::Light, Scheme::Dark] {
        let style = Style::new(Choices {
            scheme,
            app: true,
            glass_apps: false,
            shadows: true,
            colored_window_buttons: false,
            ..Default::default()
        });
        let plain = draw_window_buttons_root(Page::new(empty().expand()), &style, active, false);
        let under = draw_window_buttons_root(
            Page::new(empty().expand())
                .under_toolbar()
                .background([0.0, 0.0, 0.0, 1.0]),
            &style,
            active,
            false,
        );
        let expected_rest = meridian_style::alpha(style.floating.foreground, AT_REST);
        let mut xs = Vec::new();
        for name in keys {
            let (_, plain_x, plain_y) = find_key(&plain, Key::of(name)).expect("plain button");
            let (node, x, y) = find_key(&under, Key::of(name)).expect("under_toolbar button");
            assert!((x - plain_x).abs() < 1e-3 && (y - plain_y).abs() < 1e-3);
            assert_floating_circle(node, &style, expected_rest, &format!("{scheme:?} {name}"));
            xs.push(x);
        }
        assert!(((xs[1] - xs[0]) - (CIRCLE + SPACING)).abs() < 1e-3);
        assert!(((xs[2] - xs[1]) - (CIRCLE + SPACING)).abs() < 1e-3);

        let unfocused_root = draw_window_buttons_root(
            Page::new(empty().expand()).under_toolbar(),
            &style,
            unfocused,
            false,
        );
        let (close_dim, _, _) =
            find_key(&unfocused_root, Key::of("window-close-symbolic")).expect("unfocused close");
        assert_floating_circle(
            close_dim,
            &style,
            meridian_style::alpha(style.floating.foreground, UNFOCUSED),
            "unfocused close",
        );

        let no_shadow = Style::new(Choices {
            scheme,
            app: true,
            glass_apps: false,
            shadows: false,
            colored_window_buttons: false,
            ..Default::default()
        });
        let no_shadow_root = draw_window_buttons_root(
            Page::new(empty().expand()).under_toolbar(),
            &no_shadow,
            active,
            false,
        );
        let (close_plain_shadow, _, _) =
            find_key(&no_shadow_root, Key::of("window-close-symbolic")).expect("no-shadow close");
        assert!(close_plain_shadow.sent.shadow.is_none());
        assert!(color_close(
            button_rect(close_plain_shadow).color,
            no_shadow.floating.background
        ));

        let docked = draw_window_buttons_root(
            Page::new(empty().expand()).under_toolbar(),
            &style,
            active,
            true,
        );
        let (docked_close, _, _) =
            find_key(&docked, Key::of("window-close-symbolic")).expect("docked close");
        assert!(docked_close.sent.shadow.is_none());
        assert!(button_rect(docked_close).color[3] < 0.99);
    }
}

#[test]
fn window_buttons_over_under_toolbar_preserve_hover_and_close_destructive() {
    use meridian_style::{Choices, Scheme, Style};

    let _loop = meridian_loop::Loop::new().expect("loop");
    let active = crate::surface::WindowState::default().active(true);

    for scheme in [Scheme::Light, Scheme::Dark] {
        for glass_apps in [false, true] {
            let style = Style::new(Choices {
                scheme,
                app: true,
                glass: true,
                glass_apps,
                shadows: true,
                colored_window_buttons: false,
                ..Default::default()
            });
            let (hover_share, pressed_share) =
                crate::controls::app_glass_interaction_shares(style.glass_dark_ink());
            let (base_fg, base_fill) = if glass_apps {
                let bar = style.app_glass_surface(meridian_style::Tier::Bar);
                (bar.foreground, bar.fill)
            } else {
                (style.floating.foreground, style.floating.background)
            };
            let expected_hover_fill =
                crate::controls::over_glass_fill(base_fill, base_fg, hover_share);
            let expected_pressed_fill =
                crate::controls::over_glass_fill(base_fill, base_fg, pressed_share);
            let (expected_close_hover, expected_close_fg) = if glass_apps && scheme == Scheme::Dark
            {
                let destructive = style.app_glass_destructive();
                (destructive.fill, destructive.foreground)
            } else {
                (style.destructive.background, style.destructive.foreground)
            };
            let expected_close_pressed = crate::controls::mixed(
                expected_close_hover,
                [0.0, 0.0, 0.0, 1.0],
                crate::controls::SIGNAL_PRESSED,
            );
            let mut root = draw_window_buttons_root(
                Page::new(empty().expand()).under_toolbar(),
                &style,
                active,
                false,
            );
            let mut typesetter = meridian_text::Typesetter::default();
            let mut ids = crate::draw::Ids::default();

            for key_name in ["window-minimize-symbolic", "window-maximize-symbolic"] {
                let key = Key::of(key_name);
                let (rest, _, _) = find_key(&root, key).expect("rest neutral button");
                assert!(color_close(button_rect(rest).color, base_fill));

                mark_button_touched(&mut root, key, true, false);
                crate::draw::unseen(&mut root, &mut typesetter, &mut ids);
                let (hovered, _, _) = find_key(&root, key).expect("hovered neutral button");
                assert!(color_close(button_icon_color(hovered), base_fg));
                assert!(color_close(button_rect(hovered).color, expected_hover_fill));
                assert!(!color_close(button_rect(hovered).color, base_fill));

                mark_button_touched(&mut root, key, false, true);
                crate::draw::unseen(&mut root, &mut typesetter, &mut ids);
                let (pressed, _, _) = find_key(&root, key).expect("pressed neutral button");
                assert!(color_close(
                    button_rect(pressed).color,
                    expected_pressed_fill
                ));
                assert!(!color_close(
                    button_rect(pressed).color,
                    expected_hover_fill
                ));
                mark_button_touched(&mut root, key, false, false);
            }

            mark_button_touched(&mut root, Key::of("window-close-symbolic"), true, false);
            crate::draw::unseen(&mut root, &mut typesetter, &mut ids);
            let (close_hovered, _, _) =
                find_key(&root, Key::of("window-close-symbolic")).expect("hovered close");
            assert!(color_close(
                button_rect(close_hovered).color,
                expected_close_hover
            ));
            assert!(color_close(
                button_icon_color(close_hovered),
                expected_close_fg
            ));

            mark_button_touched(&mut root, Key::of("window-close-symbolic"), false, true);
            crate::draw::unseen(&mut root, &mut typesetter, &mut ids);
            let (close_pressed, _, _) =
                find_key(&root, Key::of("window-close-symbolic")).expect("pressed close");
            assert!(color_close(
                button_rect(close_pressed).color,
                expected_close_pressed
            ));
            assert!(color_close(
                button_icon_color(close_pressed),
                expected_close_fg
            ));
        }
    }
}

#[test]
fn light_neutral_close_hover_keeps_wcag_aa_contrast_over_white() {
    use meridian_style::{Choices, Scheme, Style};

    let _loop = meridian_loop::Loop::new().expect("loop");
    let active = crate::surface::WindowState::default().active(true);

    for clarity in [0.0_f32, 0.25, 1.0] {
        let style = Style::new(Choices {
            scheme: Scheme::Light,
            app: true,
            glass: true,
            glass_apps: true,
            glass_apps_clarity: clarity,
            colored_window_buttons: false,
            ..Default::default()
        });
        let mut root = draw_window_buttons_root(
            Page::new(empty().expand()).under_toolbar(),
            &style,
            active,
            false,
        );
        let mut typesetter = meridian_text::Typesetter::default();
        let mut ids = crate::draw::Ids::default();
        mark_button_touched(&mut root, Key::of("window-close-symbolic"), true, false);
        crate::draw::unseen(&mut root, &mut typesetter, &mut ids);
        let (close_hovered, _, _) =
            find_key(&root, Key::of("window-close-symbolic")).expect("hovered close");
        let fill = button_rect(close_hovered).color;
        let fg = button_icon_color(close_hovered);
        let over_white = [
            fill[0] * fill[3] + (1.0 - fill[3]),
            fill[1] * fill[3] + (1.0 - fill[3]),
            fill[2] * fill[3] + (1.0 - fill[3]),
            1.0,
        ];
        let ratio = meridian_style::contrast_ratio(fg, over_white);
        assert!(
            ratio >= 4.5,
            "light neutral Close hover at clarity={clarity} must keep >= 4.5:1 contrast over white, got {ratio:.2} (fill={fill:?})"
        );
    }
}

#[test]
fn window_buttons_respect_app_glass_at_same_size_and_keep_glass_in_scrolled_header() {
    use meridian_style::window_buttons::CIRCLE;
    use meridian_style::{Choices, Scheme, Style, Tier};

    let _loop = meridian_loop::Loop::new().expect("loop");
    let active = crate::surface::WindowState::default().active(true);
    let keys = [
        "window-minimize-symbolic",
        "window-maximize-symbolic",
        "window-close-symbolic",
    ];

    for scheme in [Scheme::Light, Scheme::Dark] {
        let solid_style = Style::new(Choices {
            scheme,
            app: true,
            glass: true,
            glass_apps: false,
            shadows: true,
            colored_window_buttons: false,
            ..Default::default()
        });
        let glass_style = Style::new(Choices {
            scheme,
            app: true,
            glass: true,
            glass_apps: true,
            shadows: true,
            colored_window_buttons: false,
            ..Default::default()
        });

        let plain_solid =
            draw_window_buttons_root(Page::new(empty().expand()), &solid_style, active, false);
        let plain_glass =
            draw_window_buttons_root(Page::new(empty().expand()), &glass_style, active, false);
        let under_glass = draw_window_buttons_root(
            Page::new(empty().expand()).under_toolbar(),
            &glass_style,
            active,
            false,
        );
        let bar_glass = glass_style.app_glass_surface(Tier::Bar);
        let expected_ink =
            meridian_style::alpha(bar_glass.foreground, crate::window_buttons::GLASS_AT_REST);

        for name in keys {
            let (solid_node, sx, sy) = find_key(&plain_solid, Key::of(name)).expect("solid btn");
            assert!(solid_node.sent.glass.is_none());
            for (label, root) in [("page", &plain_glass), ("under_toolbar", &under_glass)] {
                let (node, gx, gy) = find_key(root, Key::of(name)).expect("glass btn");
                assert!((gx - sx).abs() < 1e-3 && (gy - sy).abs() < 1e-3);
                assert!(
                    (node.place.width - CIRCLE).abs() < 1e-3
                        && (node.place.height - CIRCLE).abs() < 1e-3
                );
                let Some((_, meridian_canvas::NodeData::Glass(glass))) = &node.sent.glass else {
                    panic!("{scheme:?} {label} {name} must emit Glass when app_glass is on");
                };
                assert_eq!(glass.frost, bar_glass.frost);
                assert_eq!(glass.radii, [CIRCLE / 2.0; 4]);
                assert!(color_close(button_rect(node).color, bar_glass.fill));
                assert!(color_close(button_icon_color(node), expected_ink));
            }
        }

        // Docked scrolled header keeps neutral window buttons on glass while
        // coalescing into the header band's shared backdrop.
        let mut win = AppWindow::on_run(None, About::default(), &noop_run());
        win.update(AppWindowMessage::Layout(ButtonLayout::parse(
            "appmenu:minimize,maximize,close",
        )));
        win.update(AppWindowMessage::Sized(900.0, 600.0));
        win.update(AppWindowMessage::State(active));
        win.update(AppWindowMessage::PageScrolled(
            "Scrolled".to_owned(),
            crate::view::ScrollPastTop::plain(true),
        ));
        let surface = win.managed_window(
            Key::of("main"),
            WindowOptions::default(),
            Body::page(Page::scrolled(empty::<()>().min_size(0.0, 2000.0)).title("Scrolled")),
            noop_run(),
            Rc::new(|| {}),
            1.0,
        );
        let docked_scrolled =
            crate::draw::drawn_in_style(surface.into_root(), &glass_style, 900.0, 600.0);
        let (band, _, _) =
            find_key(&docked_scrolled, Key::of("scrolled-header-band")).expect("scrolled band");
        assert!(band.sent.glass.is_some());
        for name in keys {
            let (node, _, _) = find_key(&docked_scrolled, Key::of(name)).expect("docked btn");
            assert!(node.sent.glass.is_some());
            assert!(
                (node.place.width - CIRCLE).abs() < 1e-3
                    && (node.place.height - CIRCLE).abs() < 1e-3
            );
        }

        let docked_info =
            draw_window_buttons_root(Page::new(empty().expand()), &glass_style, active, true);
        let (info_close, _, _) =
            find_key(&docked_info, Key::of("window-close-symbolic")).expect("info close");
        assert!(info_close.sent.glass.is_none());
    }
}

#[test]
fn colored_window_buttons_render_active_hover_and_press_at_same_size() {
    use meridian_style::window_buttons::{CIRCLE, CLOSE, MAXIMIZE, MINIMIZE};
    use meridian_style::{Choices, Scheme, Style};

    let _loop = meridian_loop::Loop::new().expect("loop");
    let active = crate::surface::WindowState::default().active(true);
    let buttons = [
        ("window-minimize-symbolic", MINIMIZE),
        ("window-maximize-symbolic", MAXIMIZE),
        ("window-close-symbolic", CLOSE),
    ];

    assert!(Choices::default().colored_window_buttons);
    for scheme in [Scheme::Light, Scheme::Dark] {
        let colored_glass = Style::new(Choices {
            scheme,
            app: true,
            glass: true,
            glass_apps: true,
            shadows: true,
            colored_window_buttons: true,
            ..Default::default()
        });
        assert!(colored_glass.colored_window_buttons);

        let mut active_root = draw_window_buttons_root(
            Page::new(empty().expand()).under_toolbar(),
            &colored_glass,
            active,
            false,
        );
        let mut typesetter = meridian_text::Typesetter::default();
        let mut ids = crate::draw::Ids::default();

        for (name, tokens) in buttons {
            let (node, _, _) = find_key(&active_root, Key::of(name)).expect("active button");
            assert!((node.place.width - CIRCLE).abs() < 1e-3);
            assert!((node.place.height - CIRCLE).abs() < 1e-3);
            assert!(
                node.sent.glass.is_none(),
                "{scheme:?} {name}: colored button must not layer glass over semantic fill"
            );
            assert!(node.sent.shadow.is_some());
            let rect = button_rect(node);
            assert_eq!(rect.radii, [CIRCLE / 2.0; 4]);
            assert!(color_close(rect.color, tokens.fill));
            assert!(color_close(
                rect.border.expect("colored rim").color,
                tokens.rim
            ));
            assert!(color_close(button_icon_color(node), tokens.ink_rest));

            mark_button_touched(&mut active_root, Key::of(name), true, false);
            crate::draw::redraw_in_style(
                &mut active_root,
                &colored_glass,
                &mut typesetter,
                &mut ids,
            );
            let (hovered, _, _) = find_key(&active_root, Key::of(name)).expect("hovered button");
            assert!(color_close(button_rect(hovered).color, tokens.fill));
            assert!(color_close(button_icon_color(hovered), tokens.ink_hover));

            mark_button_touched(&mut active_root, Key::of(name), false, true);
            crate::draw::redraw_in_style(
                &mut active_root,
                &colored_glass,
                &mut typesetter,
                &mut ids,
            );
            let (pressed, _, _) = find_key(&active_root, Key::of(name)).expect("pressed button");
            assert!(color_close(button_rect(pressed).color, tokens.pressed));
            assert!(color_close(button_icon_color(pressed), tokens.ink_hover));
            mark_button_touched(&mut active_root, Key::of(name), false, false);
        }
    }
}

#[test]
fn colored_window_buttons_mute_when_unfocused_and_keep_close_sink_neutral() {
    use meridian_style::window_buttons::{CLOSE, MAXIMIZE, MINIMIZE};
    use meridian_style::{Choices, Scheme, Style};

    let _loop = meridian_loop::Loop::new().expect("loop");
    let unfocused = crate::surface::WindowState::default().active(false);
    let buttons = [
        ("window-minimize-symbolic", MINIMIZE),
        ("window-maximize-symbolic", MAXIMIZE),
        ("window-close-symbolic", CLOSE),
    ];

    for scheme in [Scheme::Light, Scheme::Dark] {
        let colored_glass = Style::new(Choices {
            scheme,
            app: true,
            glass: true,
            glass_apps: true,
            shadows: true,
            colored_window_buttons: true,
            ..Default::default()
        });
        let mut typesetter = meridian_text::Typesetter::default();
        let mut ids = crate::draw::Ids::default();
        let mut unfocused_root = draw_window_buttons_root(
            Page::new(empty().expand()),
            &colored_glass,
            unfocused,
            false,
        );
        for (name, tokens) in buttons {
            let (node, _, _) = find_key(&unfocused_root, Key::of(name)).expect("unfocused button");
            assert!(node.sent.glass.is_none());
            assert!(node.sent.shadow.is_none());
            let rest_fill = button_rect(node).color;
            assert!(
                !color_close(rest_fill, tokens.fill) && rest_fill[3] < 0.5,
                "{scheme:?} {name}: unfocused button must mute to neutral gray, got {rest_fill:?}"
            );

            mark_button_touched(&mut unfocused_root, Key::of(name), true, false);
            crate::draw::redraw_in_style(
                &mut unfocused_root,
                &colored_glass,
                &mut typesetter,
                &mut ids,
            );
            let (hovered, _, _) =
                find_key(&unfocused_root, Key::of(name)).expect("hovered unfocused button");
            let hovered_rect = button_rect(hovered);
            assert!(color_close(hovered_rect.color, tokens.fill));
            assert!(color_close(
                hovered_rect.border.expect("hovered colored rim").color,
                tokens.rim
            ));
            assert!(color_close(button_icon_color(hovered), tokens.ink_hover));
            mark_button_touched(&mut unfocused_root, Key::of(name), false, false);
        }

        // Non-titlebar close_button_sink stays neutral even when colored_window_buttons is true.
        let close_btn = crate::window_buttons::close_button_sink(crate::view::Sink::Tell(()));
        let close_drawn = crate::draw::drawn_in_style(close_btn, &colored_glass, 40.0, 28.0);
        let close_fill = button_rect(&close_drawn).color;
        assert!(
            !color_close(close_fill, CLOSE.fill) && close_fill[3] < 0.5,
            "{scheme:?}: close_button_sink must stay neutral, got {close_fill:?}"
        );
    }
}

#[derive(Clone)]
enum SwitcherMsg {
    Tab(usize),
    SwitcherPlaced(crate::view::Placed),
    PinnedPlaced(crate::view::Placed),
}

struct SwitcherApp {
    tabs: Vec<&'static str>,
    active: usize,
    with_pinned: bool,
    scrolled: bool,
    switcher: Option<crate::view::Placed>,
    pinned: Option<crate::view::Placed>,
}

impl crate::App for SwitcherApp {
    type Message = SwitcherMsg;

    fn update(&mut self, message: SwitcherMsg) {
        match message {
            SwitcherMsg::Tab(tab) => self.active = tab,
            SwitcherMsg::SwitcherPlaced(placed) => self.switcher = Some(placed),
            SwitcherMsg::PinnedPlaced(placed) => self.pinned = Some(placed),
        }
    }

    fn body(&self, _: &crate::Context) -> Body<SwitcherMsg> {
        let content = label(format!("Tab {}", self.active)).expand();
        let page = if self.scrolled {
            Page::scrolled(content)
        } else {
            Page::new(content)
        }
        .title("Overview")
        .middle(
            navigation::view_switcher(self.tabs.iter().copied(), self.active, SwitcherMsg::Tab)
                .on_placed(SwitcherMsg::SwitcherPlaced),
        )
        .when_some(
            self.with_pinned
                .then(|| label("Notice").on_placed(SwitcherMsg::PinnedPlaced)),
            Page::pinned,
        );
        Body::page(page)
    }
}

fn switcher_driver(
    tabs: &[&'static str],
    with_pinned: bool,
    scrolled: bool,
) -> crate::testing::AppDriver<SwitcherApp> {
    crate::testing::AppDriver::new(|_| SwitcherApp {
        tabs: tabs.to_vec(),
        active: 0,
        with_pinned,
        scrolled,
        switcher: None,
        pinned: None,
    })
}

#[test]
fn cramped_or_narrow_view_switcher_moves_to_bottom_bar_and_returns_when_wide() {
    let mut driver = switcher_driver(&["Settings", "Mascot", "Pages"], false, false);
    let wide = driver
        .with(|app| app.switcher)
        .expect("wide switcher placed");
    assert!(wide.y < crate::app_window::TOOLBAR);
    assert!(!driver.shows("Overview"));

    driver.resize(300.0, 600.0);
    let narrow = driver
        .with(|app| app.switcher)
        .expect("narrow switcher placed");
    assert!(
        narrow.y > 500.0,
        "narrow 3-tab switcher at 300x600 must float near the bottom: {narrow:?}"
    );
    assert!(
        (narrow.width - wide.width).abs() < 1.0,
        "bottom switcher must keep its full natural width ({} vs wide {})",
        narrow.width,
        wide.width
    );
    assert!(driver.shows("Overview"));
    driver.press("Mascot");
    assert_eq!(driver.with(|app| app.active), 1);

    // Restoring to wide desktop width (>= SPLIT_WIDTH) puts the switcher back in the top toolbar.
    driver.resize(700.0, 600.0);
    let restored = driver
        .with(|app| app.switcher)
        .expect("restored switcher placed");
    assert!(restored.y < crate::app_window::TOOLBAR);
    assert!(!driver.shows("Overview"));

    // A short 2-tab switcher fits cleanly at 360 px and stays in the top toolbar
    // under pure fit-driven relocation, moving to the bottom bar only when cramped.
    let mut short = switcher_driver(&["Day", "Week"], false, false);
    short.resize(360.0, 600.0);
    let short_360 = short
        .with(|app| app.switcher)
        .expect("short switcher placed at 360");
    assert!(
        short_360.y < crate::app_window::TOOLBAR,
        "short 2-tab switcher that fits at 360 px must stay in the top toolbar: {short_360:?}"
    );
    assert!(!short.shows("Overview"));
    short.resize(200.0, 600.0);
    let short_cramped = short
        .with(|app| app.switcher)
        .expect("short switcher placed when cramped");
    assert!(
        short_cramped.y > 500.0,
        "cramped short switcher must float at the bottom: {short_cramped:?}"
    );
    assert!(short.shows("Overview"));

    // Existing Page::pinned stays right under the top toolbar while the switcher floats at the bottom.
    let mut with_pinned = switcher_driver(&["Settings", "Mascot", "Pages"], true, true);
    with_pinned.resize(300.0, 600.0);
    let sw = with_pinned.with(|app| app.switcher).expect("switcher");
    let pn = with_pinned.with(|app| app.pinned).expect("existing pinned");
    assert!(
        pn.y < 120.0 && sw.y > 500.0,
        "existing pinned ({pn:?}) stays at top while switcher ({sw:?}) floats at bottom"
    );
}

#[test]
fn bottom_bar_adds_scroll_fade_lifts_toasts_and_yields_to_action_pill() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let mut win = AppWindow::on_run(None, About::default(), &noop_run());
    win.update(AppWindowMessage::Sized(480.0, 600.0));
    win.show_toast(crate::sender::ToastAsk {
        target: None,
        text: "Saved".to_owned(),
        action: None,
        above_modal: false,
    });

    let bottom_nav = crate::navigation::capsule([
        crate::icon_button("go-home-symbolic", "Home"),
        crate::icon_button("system-search-symbolic", "Search"),
    ])
    .key("custom-bottom");
    let surface = win.managed_window(
        Key::of("bottom"),
        WindowOptions::default(),
        Body::page(
            Page::scrolled(empty::<()>().min_size(0.0, 900.0).key("tall"))
                .title("Feed")
                .bottom_bar(bottom_nav),
        ),
        noop_run(),
        Rc::new(|| {}),
        1.0,
    );
    let root = drawn(surface.into_root(), 480.0, 600.0);
    let (bar_node, _, bar_y) = find_key(&root, Key::of("custom-bottom")).expect("bottom bar");
    assert!(
        bar_y > 500.0,
        "bottom_bar must float near the bottom, got y={bar_y}"
    );
    let scroll = crate::draw::find_scroll(&root).expect("page scroll");
    let expected_clearance =
        navigation::capsule_height() + 2.0 * crate::app_window::BOTTOM_BAR_INSET;
    assert!(
        (scroll.covered_bottom - expected_clearance).abs() < 0.5,
        "scroll must fade behind bottom_bar ({expected_clearance}), got {}",
        scroll.covered_bottom
    );
    let (toast_node, _, toast_y) =
        find_key(&root, Key::of(("app-toast", 1_u64))).expect("active toast");
    assert!(
        toast_y + toast_node.place.height <= bar_y + 0.5,
        "toast ({toast_y}..{}) must lift above bottom_bar (y={bar_y}, h={})",
        toast_y + toast_node.place.height,
        bar_node.place.height
    );

    // Selection mode action_pill temporarily replaces bottom_bar.
    let pill_surface = win.managed_window(
        Key::of("bottom-pill"),
        WindowOptions::default(),
        Body::page(
            Page::scrolled(empty::<()>().min_size(0.0, 900.0).key("tall"))
                .title("Feed")
                .bottom_bar(
                    crate::navigation::capsule([crate::icon_button("go-home-symbolic", "Home")])
                        .key("custom-bottom"),
                )
                .action_pill([crate::navigation::PillAction::new(
                    "user-trash-symbolic",
                    "Delete",
                    Some(()),
                )]),
        ),
        noop_run(),
        Rc::new(|| {}),
        1.0,
    );
    let pill_root = drawn(pill_surface.into_root(), 480.0, 600.0);
    let (_, _, pill_y) = find_key(&pill_root, Key::of("pill")).expect("action pill");
    assert!(find_key(&pill_root, Key::of("custom-bottom")).is_none());
    let (pill_toast, _, pill_toast_y) =
        find_key(&pill_root, Key::of(("app-toast", 1_u64))).expect("toast over action pill");
    assert!(
        pill_toast_y + pill_toast.place.height
            <= pill_y - crate::app_window::BOTTOM_BAR_INSET + 0.5,
        "toast ({pill_toast_y}..{}) must keep a gap above action_pill (y={pill_y})",
        pill_toast_y + pill_toast.place.height
    );
}

fn draw_relocated_switcher(
    win: &mut AppWindow,
    key: &'static str,
    title: &str,
    build: impl Fn() -> Body<()>,
    (width, height): (f32, f32),
) -> crate::tree::Node<()> {
    let _ = win.managed_window(
        Key::of(key),
        WindowOptions::default(),
        build(),
        noop_run(),
        Rc::new(|| {}),
        1.0,
    );
    win.update(AppWindowMessage::ToolbarMiddleFit(
        title.to_owned(),
        80.0,
        220.0,
    ));
    let surface = win.managed_window(
        Key::of(key),
        WindowOptions::default(),
        build(),
        noop_run(),
        Rc::new(|| {}),
        1.0,
    );
    drawn(surface.into_root(), width, height)
}

#[test]
fn multi_pill_bottom_bar_and_stacked_switcher_fill_width_and_clear_both_rows() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let mut win = AppWindow::on_run(None, About::default(), &noop_run());
    win.update(AppWindowMessage::Sized(480.0, 600.0));
    win.show_toast(crate::sender::ToastAsk {
        target: None,
        text: "Updated".to_owned(),
        action: None,
        above_modal: false,
    });

    let multi_pill = crate::row![
        crate::navigation::capsule([crate::icon_button("go-home-symbolic", "Home")])
            .key("left-pill"),
        empty::<()>().expand_width(),
        crate::navigation::capsule([crate::icon_button("system-search-symbolic", "Search")])
            .key("right-pill"),
    ];
    let surface = win.managed_window(
        Key::of("multi"),
        WindowOptions::default(),
        Body::page(
            Page::scrolled(empty::<()>().min_size(0.0, 900.0))
                .title("Explore")
                .bottom_bar(multi_pill),
        ),
        noop_run(),
        Rc::new(|| {}),
        1.0,
    );
    let root = drawn(surface.into_root(), 480.0, 600.0);
    let (_, left_x, _) = find_key(&root, Key::of("left-pill")).expect("left pill");
    let (right_node, right_x, _) = find_key(&root, Key::of("right-pill")).expect("right pill");
    assert!(
        left_x < 24.0 && right_x + right_node.place.width > 456.0,
        "multi-pill row with inner spacer must span bottom bar width: left={left_x}, right={}",
        right_x + right_node.place.width
    );

    let stacked_root = draw_relocated_switcher(
        &mut win,
        "stacked",
        "Explore",
        || {
            Body::page(
                Page::scrolled(empty::<()>().min_size(0.0, 900.0))
                    .title("Explore")
                    .middle(crate::navigation::view_switcher(
                        ["All", "Saved"],
                        0,
                        |_| (),
                    ))
                    .bottom_bar(crate::row![
                        crate::navigation::capsule([crate::icon_button(
                            "go-home-symbolic",
                            "Home",
                        )])
                        .key("left-pill"),
                        empty::<()>().expand_width(),
                        crate::navigation::capsule([crate::icon_button(
                            "system-search-symbolic",
                            "Search",
                        )])
                        .key("right-pill"),
                    ]),
            )
        },
        (480.0, 600.0),
    );
    let (_, stacked_left_x, _) = find_key(&stacked_root, Key::of("left-pill")).expect("left pill");
    let (stacked_right_node, stacked_right_x, _) =
        find_key(&stacked_root, Key::of("right-pill")).expect("right pill");
    assert!(
        stacked_left_x < 24.0 && stacked_right_x + stacked_right_node.place.width > 456.0,
        "stacked switcher must preserve existing multi-pill full width"
    );
    let expected_stacked =
        2.0 * navigation::capsule_height() + 6.0 + 2.0 * crate::app_window::BOTTOM_BAR_INSET;
    let scroll = crate::draw::find_scroll(&stacked_root).expect("stacked scroll");
    assert!(
        (scroll.covered_bottom - expected_stacked).abs() < 0.5,
        "stacked switcher + bottom_bar must clear both rows ({expected_stacked}), got {}",
        scroll.covered_bottom
    );
    let (stack_bar, _, stack_bar_y) =
        find_key(&stacked_root, Key::of("bottom-switcher")).expect("stacked bottom bar");
    let (toast_node, _, toast_y) =
        find_key(&stacked_root, Key::of(("app-toast", 1_u64))).expect("toast over stacked");
    assert!(
        toast_y + toast_node.place.height <= stack_bar_y + 0.5,
        "toast ({toast_y}..{}) must clear stacked bottom bar (y={stack_bar_y}, h={})",
        toast_y + toast_node.place.height,
        stack_bar.place.height
    );
}

#[test]
fn buried_pages_bottom_bar_does_not_lift_top_page_toast() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let mut win = AppWindow::on_run(None, About::default(), &noop_run());
    win.update(AppWindowMessage::Sized(480.0, 600.0));
    win.show_toast(crate::sender::ToastAsk {
        target: None,
        text: "Copied".to_owned(),
        action: None,
        above_modal: false,
    });

    let root_page = Page::new(empty::<()>())
        .title("Home")
        .bottom_bar(crate::navigation::capsule([crate::icon_button(
            "go-home-symbolic",
            "Home",
        )]));
    let detail_page = Page::new(empty::<()>()).title("Detail");
    let surface = win.managed_window(
        Key::of("pages"),
        WindowOptions::default(),
        Body::pages([root_page, detail_page], |_| ()),
        noop_run(),
        Rc::new(|| {}),
        1.0,
    );
    let root = drawn(surface.into_root(), 480.0, 600.0);
    let (toast_node, _, toast_y) =
        find_key(&root, Key::of(("app-toast", 1_u64))).expect("toast on detail page");
    let bottom_gap = 600.0 - (toast_y + toast_node.place.height);
    assert!(
        (bottom_gap - crate::dialog::TOAST_BOTTOM).abs() < 1.0,
        "buried page bottom_bar must not lift top page toast: gap={bottom_gap}"
    );
}

#[test]
fn width_bounded_bottom_search_and_stacked_narrow_capsule_stay_centered() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let mut win = AppWindow::on_run(None, About::default(), &noop_run());
    win.update(AppWindowMessage::Sized(480.0, 600.0));

    let bounded_surface = win.managed_window(
        Key::of("bounded"),
        WindowOptions::default(),
        Body::page(
            Page::new(empty::<()>()).title("Search").bottom_bar(
                crate::search_entry("", "Filter", |_| ())
                    .fixed_width(200.0)
                    .key("bounded-search"),
            ),
        ),
        noop_run(),
        Rc::new(|| {}),
        1.0,
    );
    let bounded_root = drawn(bounded_surface.into_root(), 480.0, 600.0);
    let (search_node, search_x, _) =
        find_key(&bounded_root, Key::of("bounded-search")).expect("bounded search");
    assert!((search_node.place.width - 200.0).abs() < 0.5);
    let search_center = search_x + search_node.place.width / 2.0;
    assert!(
        (search_center - 240.0).abs() <= 2.0,
        "width-bounded bottom search_entry must stay centered: x={search_x}, w={}",
        search_node.place.width
    );

    let hybrid_surface = win.managed_window(
        Key::of("hybrid"),
        WindowOptions::default(),
        Body::page(
            Page::new(empty::<()>()).title("Hybrid").bottom_bar(
                crate::row![
                    crate::navigation::capsule([crate::icon_button("go-home-symbolic", "Home")]),
                    crate::search_entry("", "Filter", |_| ()).fixed_width(180.0),
                ]
                .spacing(8.0)
                .key("hybrid-bar"),
            ),
        ),
        noop_run(),
        Rc::new(|| {}),
        1.0,
    );
    let hybrid_root = drawn(hybrid_surface.into_root(), 480.0, 600.0);
    let (hybrid_node, hybrid_x, _) =
        find_key(&hybrid_root, Key::of("hybrid-bar")).expect("hybrid bar");
    assert!(
        hybrid_node.place.width < 300.0,
        "spacer-less hybrid bar with fixed_width search must not stretch full width: w={}",
        hybrid_node.place.width
    );
    let hybrid_center = hybrid_x + hybrid_node.place.width / 2.0;
    assert!(
        (hybrid_center - 240.0).abs() <= 2.0,
        "spacer-less hybrid bar must stay centered: x={hybrid_x}, w={}",
        hybrid_node.place.width
    );

    let stacked_root = draw_relocated_switcher(
        &mut win,
        "stacked-narrow-capsule",
        "Library",
        || {
            Body::page(
                Page::new(empty::<()>())
                    .title("Library")
                    .middle(crate::navigation::view_switcher(
                        ["Library", "Explore", "Queue"],
                        0,
                        |_| (),
                    ))
                    .bottom_bar(
                        crate::navigation::capsule([crate::icon_button(
                            "media-playback-start-symbolic",
                            "Play",
                        )])
                        .key("compact-capsule"),
                    ),
            )
        },
        (480.0, 600.0),
    );
    let (capsule_node, capsule_x, _) =
        find_key(&stacked_root, Key::of("compact-capsule")).expect("compact capsule");
    let expected_side = crate::navigation::capsule_height();
    assert!(
        (capsule_node.place.width - expected_side).abs() < 0.5,
        "narrow capsule under wider relocated switcher must keep natural width ({expected_side}), got {}",
        capsule_node.place.width
    );
    let capsule_center = capsule_x + capsule_node.place.width / 2.0;
    assert!(
        (capsule_center - 240.0).abs() <= 2.0,
        "narrow capsule under wider relocated switcher must stay centered: x={capsule_x}, w={}",
        capsule_node.place.width
    );
}

#[test]
fn narrow_body_list_scroll_has_top_fade_and_header_clearance() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let mut win = AppWindow::on_run(None, About::default(), &noop_run());
    win.update(AppWindowMessage::Sized(400.0, 600.0));
    let body = Body::list(
        crate::scroll(
            Axis::Down,
            crate::column![empty::<()>().min_size(0.0, 800.0).key("list-content")],
        ),
        None,
        (),
    )
    .list_title("Threads");
    let surface = win.managed_window(
        Key::of("list"),
        WindowOptions::default(),
        body,
        noop_run(),
        Rc::new(|| {}),
        1.0,
    );
    let root = drawn(surface.into_root(), 400.0, 600.0);
    let (list_pane, _, _) = find_key(&root, Key::of("list")).expect("narrow list pane");
    let scrolled = crate::draw::find_scroll(list_pane).expect("narrow list scroll");
    let (_, _, content_y) = find_key(&root, Key::of("list-content")).expect("list content");
    let expected = crate::app_window::TOOLBAR;
    assert!(
        scrolled.covered >= expected - 0.5,
        "narrow Body::list scroll must set top fade clearance >= {expected}, got {}",
        scrolled.covered
    );
    assert!(
        content_y >= expected - 0.5,
        "narrow Body::list scrolled content must start below header clearance >= {expected}, got {content_y}"
    );
}

#[test]
fn body_sidebar_hidden_by_default_and_sidebar_open_control_visibility() {
    use crate::{App, Context, testing::AppDriver};

    struct DefaultHiddenApp {
        last_open: std::cell::Cell<bool>,
    }

    impl App for DefaultHiddenApp {
        type Message = ();

        fn update(&mut self, (): ()) {}

        fn body(&self, cx: &Context) -> Body<()> {
            self.last_open.set(cx.sidebar_open());
            Body::sidebar(label("Nav"), Page::new(label("Main")).title("Home"))
                .sidebar_hidden_by_default()
        }
    }

    #[derive(Clone)]
    enum Msg {
        Toggle,
    }

    struct ControlledSidebarApp {
        open: bool,
        toggles: usize,
    }

    impl App for ControlledSidebarApp {
        type Message = Msg;

        fn update(&mut self, message: Msg) {
            match message {
                Msg::Toggle => {
                    self.toggles += 1;
                    self.open = !self.open;
                }
            }
        }

        fn body(&self, _: &Context) -> Body<Msg> {
            Body::sidebar(label("Nav"), Page::new(label("Main")).title("Home"))
                .sidebar_open(self.open, Msg::Toggle)
        }
    }

    let mut hidden_driver = AppDriver::with_size(960.0, 600.0, |_| DefaultHiddenApp {
        last_open: std::cell::Cell::new(true),
    });
    hidden_driver.press("Window Menu");
    assert!(
        hidden_driver.shows("Show Sidebar"),
        "sidebar_hidden_by_default must start hidden on wide windows"
    );
    hidden_driver.press("Show Sidebar");
    assert!(
        hidden_driver.with(|app| app.last_open.get()),
        "first toggle must open a default-hidden sidebar"
    );
    hidden_driver.shortcut("F9");
    assert!(
        !hidden_driver.with(|app| app.last_open.get()),
        "second toggle must hide the sidebar again"
    );
    hidden_driver.press("Window Menu");
    assert!(hidden_driver.shows("Show Sidebar"));

    let mut driver = AppDriver::with_size(960.0, 600.0, |_| ControlledSidebarApp {
        open: false,
        toggles: 0,
    });
    driver.press("Window Menu");
    assert!(driver.shows("Show Sidebar"));
    driver.press("Show Sidebar");
    assert_eq!(driver.with(|app| (app.open, app.toggles)), (true, 1));
    driver.press("Window Menu");
    assert!(driver.shows("Hide Sidebar"));
    driver.press("Hide Sidebar");
    assert_eq!(driver.with(|app| (app.open, app.toggles)), (false, 2));

    driver.shortcut("F9");
    assert_eq!(driver.with(|app| (app.open, app.toggles)), (true, 3));
    driver.shortcut("F9");
    assert_eq!(driver.with(|app| (app.open, app.toggles)), (false, 4));

    driver.resize(420.0, 600.0);
    driver.press("Show Sidebar");
    assert_eq!(driver.with(|app| (app.open, app.toggles)), (true, 5));

    driver.shortcut("Escape");
    assert_eq!(driver.with(|app| (app.open, app.toggles)), (false, 6));
}

#[test]
fn fixed_size_window_omits_maximize_button_and_ignores_toolbar_double_click() {
    use std::time::{Duration, Instant};

    use crate::{
        input::{Fingers, WindowAsk},
        seat::Input,
        view::WindowControl,
    };

    let _loop = meridian_loop::Loop::new().expect("loop");

    let run_case = |options: WindowOptions| -> (bool, Vec<WindowAsk>) {
        let mut win = AppWindow::on_run(None, About::default(), &noop_run());
        win.update(AppWindowMessage::Layout(ButtonLayout::parse(
            "appmenu:minimize,maximize,close",
        )));
        let surface = win.managed_window(
            Key::of("main"),
            options,
            Body::page(Page::new(empty::<()>().expand()).title("Tool")),
            noop_run(),
            Rc::new(|| {}),
            1.0,
        );
        let mut root = drawn(surface.into_root(), 500.0, 400.0);
        let has_maximize = find_key(&root, Key::of("window-maximize-symbolic")).is_some();
        let (toolbar, tx, ty) = find_key(&root, Key::of("toolbar")).expect("toolbar");
        let (cx, cy) = (
            tx + toolbar.place.width * 0.25,
            ty + toolbar.place.height * 0.5,
        );
        let mut fingers = Fingers::default();
        let (mut told, mut lifts) = (Vec::new(), Vec::new());
        let t0 = Instant::now();
        for dt in [0, 80] {
            let at = t0 + Duration::from_millis(dt);
            let down = Input::Down {
                by: Finger::Pointer,
                x: cx,
                y: cy,
                keys: Modifiers::default(),
            };
            let up = Input::Up {
                by: Finger::Pointer,
            };
            fingers.take(&mut root, &down, at, at, &mut told, &mut lifts);
            fingers.take(&mut root, &up, at, at, &mut told, &mut lifts);
        }
        (has_maximize, std::mem::take(&mut fingers.asks))
    };

    let (resizable_btn, resizable_asks) = run_case(WindowOptions::new().size(500, 400));
    assert!(resizable_btn);
    assert_eq!(
        resizable_asks,
        [WindowAsk::Control(WindowControl::Maximize)]
    );

    let (fixed_btn, fixed_asks) = run_case(WindowOptions::new().size(500, 400).resizable(false));
    assert!(!fixed_btn);
    assert_eq!(fixed_asks, [] as [WindowAsk; 0]);

    let (equal_btn, equal_asks) = run_case(
        WindowOptions::new()
            .size(500, 400)
            .min_size(500, 400)
            .max_size(500, 400),
    );
    assert!(!equal_btn);
    assert_eq!(equal_asks, [] as [WindowAsk; 0]);
}

#[cfg(feature = "testing")]
#[test]
fn info_label_overrides_default_window_menu_item_label() {
    use crate::{App, Context, testing::AppDriver};

    struct InfoApp {
        custom_label: Option<&'static str>,
        open: bool,
    }

    impl App for InfoApp {
        type Message = ();

        fn update(&mut self, (): ()) {
            self.open = !self.open;
        }

        fn body(&self, _: &Context) -> Body<()> {
            let body = Body::page(Page::new(label("Main")).title("Player"))
                .info(label("Up Next"))
                .info_open(self.open, ());
            match self.custom_label {
                Some(text) => body.info_label(text),
                None => body,
            }
        }
    }

    let mut default_driver = AppDriver::with_size(800.0, 600.0, |_| InfoApp {
        custom_label: None,
        open: false,
    });
    default_driver.shortcut("F10");
    assert!(
        default_driver.shows("Show Details"),
        "default info menu item must show Show Details, got {:?}",
        default_driver.texts()
    );

    let mut custom_driver = AppDriver::with_size(800.0, 600.0, |_| InfoApp {
        custom_label: Some("Show Queue"),
        open: false,
    });
    custom_driver.shortcut("F10");
    assert!(
        custom_driver.shows("Show Queue"),
        "custom info_label must appear in window menu, got {:?}",
        custom_driver.texts()
    );
    assert!(!custom_driver.shows("Show Details"));
    custom_driver.press("Show Queue");
    assert!(custom_driver.with(|app| app.open));

    let mut empty_driver = AppDriver::with_size(800.0, 600.0, |_| InfoApp {
        custom_label: Some(""),
        open: false,
    });
    empty_driver.shortcut("F10");
    assert!(empty_driver.shows("Show Details"));
}

fn collect_label_baselines<M>(
    node: &crate::tree::Node<M>,
    origin_y: f32,
    out: &mut Vec<(String, f32)>,
) {
    let y = origin_y + node.place.y;
    if let crate::tree::Shown::Label(text) = &node.shown
        && let (Some(set), Some((_, oy))) = (
            text.shown(),
            text.origin(node.place.width, node.place.height, node.layout.align[0]),
        )
        && let Some(glyph_y) = set
            .runs
            .first()
            .and_then(|run| run.glyphs.first())
            .map(|g| g.y)
    {
        out.push((text.label.text.clone(), y + oy + glyph_y));
    }
    for child in &node.children {
        collect_label_baselines(child, y, out);
    }
}

fn title_pill_baselines(win: &mut AppWindow, scale: f64) -> Vec<(String, f32)> {
    let body = Body::<()>::page(
        Page::new(label("Main"))
            .title("Documents")
            .subtitle("3 items"),
    );
    let surface = win.managed_window(
        Key::of("toolbar-baseline"),
        WindowOptions::default(),
        body,
        noop_run(),
        Rc::new(|| {}),
        1.0,
    );
    let mut root = crate::tree::Node::new(surface.into_root());
    let mut typesetter = meridian_text::Typesetter::default();
    typesetter.follow_session("", scale);
    root.allocate_root(
        crate::tree::Place {
            x: 0.0,
            y: 0.0,
            width: 640.0,
            height: 480.0,
        },
        &mut typesetter,
    );
    let (title_pill, _, pill_y) = find_key(&root, Key::of("title")).expect("title pill");
    let mut baselines = Vec::new();
    collect_label_baselines(title_pill, pill_y - title_pill.place.y, &mut baselines);
    baselines
}

#[test]
fn toolbar_title_and_subtitle_align_on_baseline() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let mut win = AppWindow::on_run(None, About::default(), &noop_run());
    win.update(AppWindowMessage::Sized(640.0, 480.0));

    for scale in [1.0, 1.25, 1.5] {
        let baselines = title_pill_baselines(&mut win, scale);
        let baseline_of = |needle: &str| {
            baselines
                .iter()
                .find(|(text, _)| text == needle)
                .map_or_else(
                    || panic!("missing label {needle:?} in {baselines:?}"),
                    |&(_, y)| y,
                )
        };
        let title_y = baseline_of("Documents");
        let dot_y = baseline_of("·");
        let sub_y = baseline_of("3 items");
        assert!(
            (title_y - sub_y).abs() < 0.5,
            "scale={scale}: title baseline ({title_y}) and subtitle baseline ({sub_y}) must align"
        );
        assert!(
            (title_y - dot_y).abs() < 0.5,
            "scale={scale}: title baseline ({title_y}) and separator dot baseline ({dot_y}) must align"
        );
    }
}

#[test]
fn controlled_sidebar_open_responds_to_left_edge_and_dismiss_touch_swipes() {
    use crate::{input::Fingers, seat::Input};

    let _loop = meridian_loop::Loop::new().expect("loop");
    let mut win = AppWindow::on_run(None, About::default(), &noop_run());
    win.update(AppWindowMessage::Sized(420.0, 600.0));

    let swipe = |root: &mut crate::tree::Node<&'static str>, from_x: f32, steps: &[f32]| {
        let mut fingers = Fingers::default();
        let now = std::time::Instant::now();
        let mut told = Vec::new();
        let finger = Finger::Touch(1);
        fingers.take(
            root,
            &Input::Down {
                by: finger,
                x: from_x,
                y: 200.0,
                keys: Modifiers::default(),
            },
            now,
            now,
            &mut told,
            &mut Vec::new(),
        );
        for &x in steps {
            fingers.take(
                root,
                &Input::Moved {
                    by: finger,
                    x,
                    y: 200.0,
                },
                now,
                now,
                &mut told,
                &mut Vec::new(),
            );
        }
        fingers.take(
            root,
            &Input::Up { by: finger },
            now,
            now,
            &mut told,
            &mut Vec::new(),
        );
        told
    };

    // Controlled closed sidebar: right touch swipe from left edge emits Toggle once.
    let closed_surface = win.managed_window(
        Key::of("ctrl-closed"),
        WindowOptions::default(),
        Body::sidebar(label("Nav"), Page::new(empty().expand()).title("Home"))
            .sidebar_open(false, "toggle"),
        noop_run(),
        Rc::new(|| {}),
        1.0,
    );
    let mut closed_root = drawn(closed_surface.into_root(), 420.0, 600.0);
    assert_eq!(
        swipe(&mut closed_root, 6.0, &[20.0, 56.0, 80.0]),
        vec!["toggle"],
        "left-edge touch swipe must dispatch controlled sidebar toggle once"
    );
    assert!(
        swipe(&mut closed_root, 6.0, &[20.0, 30.0]).is_empty(),
        "short touch swipe below threshold must not toggle sidebar"
    );

    // Controlled open sidebar: left touch swipe across panel emits Toggle once.
    let open_surface = win.managed_window(
        Key::of("ctrl-open"),
        WindowOptions::default(),
        Body::sidebar(label("Nav"), Page::new(empty().expand()).title("Home"))
            .sidebar_open(true, "toggle"),
        noop_run(),
        Rc::new(|| {}),
        1.0,
    );
    let mut open_root = drawn(open_surface.into_root(), 420.0, 600.0);
    assert_eq!(
        swipe(&mut open_root, 120.0, &[100.0, 60.0, 40.0]),
        vec!["toggle"],
        "leftward touch swipe on open floating sidebar must dispatch controlled dismiss once"
    );

    // Uncontrolled sidebar still opens and closes via touch swipes.
    let messages = Rc::new(RefCell::new(Vec::new()));
    let sink_msgs = Rc::clone(&messages);
    let run: Rc<dyn Fn(AppWindowMessage)> = Rc::new(move |msg| sink_msgs.borrow_mut().push(msg));
    let mut unctrl_win = AppWindow::on_run(None, About::default(), &run);
    unctrl_win.update(AppWindowMessage::Sized(420.0, 600.0));
    let unctrl_closed = unctrl_win.managed_window(
        Key::of("unctrl-closed"),
        WindowOptions::default(),
        Body::sidebar(label("Nav"), Page::new(empty().expand()).title("Home")),
        Rc::clone(&run),
        Rc::new(|| {}),
        1.0,
    );
    let mut unctrl_root = drawn(unctrl_closed.into_root(), 420.0, 600.0);
    let _ = swipe(&mut unctrl_root, 6.0, &[60.0, 80.0]);
    assert!(matches!(
        messages.borrow().as_slice(),
        [AppWindowMessage::Sidebar]
    ));
}

#[test]
fn narrow_list_top_keeps_scrolled_overlay_and_overflows_actions() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let messages = Rc::new(RefCell::new(Vec::new()));
    let sink_msgs = Rc::clone(&messages);
    let run: Rc<dyn Fn(AppWindowMessage)> = Rc::new(move |msg| sink_msgs.borrow_mut().push(msg));
    let mut win = AppWindow::on_run(None, About::default(), &run);
    win.update(AppWindowMessage::Layout(ButtonLayout::parse(
        "appmenu:minimize,maximize,close",
    )));
    win.update(AppWindowMessage::Sized(280.0, 600.0));

    let build = |win: &AppWindow| {
        let body = Body::list(
            scroll(Axis::Down, label("Rows").min_size(200.0, 800.0)).key("list-scroll"),
            None,
            "back",
        )
        .list_title("Conversations")
        .action(icon_button("list-add-symbolic", "New").on_press("new"))
        .action(icon_button("edit-find-symbolic", "Search").on_press("search"))
        .action(icon_button("view-refresh-symbolic", "Refresh").on_press("refresh"))
        .action(icon_button("mail-send-symbolic", "Send").on_press("send"));
        let surface = win.managed_window(
            Key::of("narrow-overflow"),
            WindowOptions::default(),
            body,
            Rc::clone(&run),
            Rc::new(|| {}),
            1.0,
        );
        let mut root = drawn(surface.into_root(), 280.0, 600.0);
        let mut told = Vec::new();
        root.tell_laid_out(&mut told);
        root
    };

    // Scrolled narrow list keeps tight overlay with top_bar at top inset and scroll starting at y=0.
    let first = build(&win);
    let (_, _, scroll_y) = find_key(&first, Key::of("list-scroll")).expect("list scroll");
    assert!(
        scroll_y.abs() < 0.5,
        "scrolled narrow list must sit underneath overlay top bar at y=0: scroll_y={scroll_y}"
    );
    let overflow_msgs: Vec<AppWindowMessage> = std::mem::take(&mut *messages.borrow_mut());
    let has_overflow = overflow_msgs.iter().any(
        |msg| matches!(msg, AppWindowMessage::ActionsLeftOut(key, dropped) if key.starts_with("\0list:") && !dropped.is_empty()),
    );
    assert!(
        has_overflow,
        "cramped narrow list actions must report overflow: {overflow_msgs:?}"
    );

    // Applying the overflow update moves dropped actions into the window menu button.
    for msg in overflow_msgs {
        win.update(msg);
    }
    let mut second = build(&win);
    let mut typesetter = meridian_text::Typesetter::default();
    let mut ids = crate::draw::Ids::default();
    let menu_button = find_popover_button_mut(&mut second).expect("window menu popover");
    let popover = menu_button
        .closed_popover
        .as_mut()
        .expect("closed window menu popover");
    popover.root.allocate_root(
        crate::tree::Place {
            x: 0.0,
            y: 0.0,
            width: 240.0,
            height: 300.0,
        },
        &mut typesetter,
    );
    crate::draw::unseen(&mut popover.root, &mut typesetter, &mut ids);
    let update = crate::access::tree(&popover.root, (crate::access::Role::Menu, ""), None, &[]);
    let labels: Vec<&str> = update.nodes.iter().filter_map(|(_, n)| n.label()).collect();
    assert!(
        labels
            .iter()
            .any(|l| matches!(*l, "New" | "Search" | "Refresh" | "Send")),
        "overflowed narrow list actions must appear in window menu: {labels:?}"
    );
}

fn find_popover_button_mut<M>(
    node: &mut crate::tree::Node<M>,
) -> Option<&mut crate::tree::Node<M>> {
    if node.closed_popover.is_some() {
        return Some(node);
    }
    node.children.iter_mut().find_map(find_popover_button_mut)
}

fn paged_cookie<M>(node: &crate::tree::Node<M>) -> Option<u32> {
    if let crate::tree::Shown::Scroll(scrolled) = &node.shown
        && scrolled.paged.is_some()
        && let Some(cookie) = scrolled.glide.and_then(|g| g.cookie)
    {
        return Some(cookie);
    }
    node.children.iter().find_map(paged_cookie)
}

#[test]
fn narrow_list_back_swipe_waits_for_exit_glide_settle_before_emitting_back() {
    use std::time::{Duration, Instant};

    use crate::draw::{Ids, drawn_with};
    use crate::input::Fingers;
    use crate::seat::Input;
    use crate::tree::{Node, Place};
    use meridian_style::{Choices, Style};
    use meridian_text::Typesetter;

    let _loop = meridian_loop::Loop::new().expect("loop");
    let mut win = AppWindow::on_run(None, About::default(), &noop_run());
    win.update(AppWindowMessage::Sized(400.0, 600.0));
    let style = Style::new(Choices::default());
    let mut typesetter = Typesetter::default();
    let mut ids = Ids::default();

    let body = Body::list(
        label("List").key("list-body"),
        Some(Page::new(label("Detail Body").expand()).title("Detail")),
        "back",
    );
    let view = win
        .managed_window(
            Key::of("swipe-back"),
            WindowOptions::default(),
            body,
            noop_run(),
            Rc::new(|| {}),
            1.0,
        )
        .into_root()
        .styled_in(&style);
    let mut root = Node::new(view);
    let bounds = Place {
        x: 0.0,
        y: 0.0,
        width: 400.0,
        height: 600.0,
    };
    root.allocate(bounds, &mut typesetter);
    let mut edits = Vec::new();
    drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);

    // Swipe right on the detail page to navigate back to the list page.
    let mut fingers = Fingers::default();
    let finger = Finger::Touch(1);
    let mut now = Instant::now();
    let mut told = Vec::new();
    let mut lifts = Vec::new();
    let events = [
        Input::Down {
            by: finger,
            x: 30.0,
            y: 300.0,
            keys: Modifiers::default(),
        },
        Input::Moved {
            by: finger,
            x: 90.0,
            y: 300.0,
        },
        Input::Moved {
            by: finger,
            x: 190.0,
            y: 300.0,
        },
        Input::Moved {
            by: finger,
            x: 260.0,
            y: 300.0,
        },
        Input::Up { by: finger },
    ];
    for event in &events {
        let _ = fingers.take(&mut root, event, now, now, &mut told, &mut lifts);
        now += Duration::from_millis(12);
    }

    // Draw frame 1 after release: starts exit glide with a settle cookie.
    root.allocate(bounds, &mut typesetter);
    edits.clear();
    drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
    root.tell_laid_out(&mut told);
    assert_eq!(
        told,
        Vec::<&str>::new(),
        "on_page_changed must wait while exit settle glide is active"
    );
    assert!(
        find_key(&root, Key::of("detail")).is_some(),
        "detail page must stay mounted during exit settle glide"
    );

    let cookie = paged_cookie(&root).expect("active paged glide cookie");
    let mut gone = Vec::new();
    root.settle(cookie, &mut gone, &mut told);
    assert_eq!(
        told,
        vec!["back"],
        "settling exit glide must emit on_page_changed once"
    );
}

#[test]
fn window_buttons_hide_maximize_when_non_maximizable_but_keep_restore_when_maximized() {
    use meridian_style::{Choices, Style};

    let _loop = meridian_loop::Loop::new().expect("loop");
    let style = Style::new(Choices::default());

    let non_max = draw_window_buttons_root(
        Page::new(empty().expand()),
        &style,
        crate::surface::WindowState::default()
            .active(true)
            .no_maximize(true),
        false,
    );
    assert!(find_key(&non_max, Key::of("window-minimize-symbolic")).is_some());
    assert!(find_key(&non_max, Key::of("window-close-symbolic")).is_some());
    assert!(find_key(&non_max, Key::of("window-maximize-symbolic")).is_none());
    assert!(find_key(&non_max, Key::of("window-restore-symbolic")).is_none());

    let maximized_non_max = draw_window_buttons_root(
        Page::new(empty().expand()),
        &style,
        crate::surface::WindowState::default()
            .active(true)
            .maximized(true)
            .no_maximize(true),
        false,
    );
    assert!(find_key(&maximized_non_max, Key::of("window-restore-symbolic")).is_some());
}

#[test]
fn flush_docked_sidebar_fills_edge_has_divider_no_shadow_and_aligns_buttons() {
    use meridian_style::{Choices, Style};

    let _loop = meridian_loop::Loop::new().expect("loop");
    let scale = 1.5;
    let style = Style::new(Choices {
        corner_scale: scale,
        shadows: true,
        ..Choices::default()
    });
    let mut win = AppWindow::on_run(None, About::default(), &noop_run());
    win.update(AppWindowMessage::Sized(1100.0, 600.0));
    win.update(AppWindowMessage::Layout(ButtonLayout::parse(
        "close,minimize,maximize:",
    )));
    let body = Body::sidebar(
        scroll(Axis::Down, empty().min_size(0.0, 1200.0))
            .expand()
            .key("side-scroll"),
        Page::new(empty::<()>().expand()).title("Appearance"),
    )
    .info(
        scroll(Axis::Down, empty().min_size(0.0, 1200.0))
            .expand()
            .key("info-scroll"),
    );
    let surface = win.managed_window(
        Key::of("flush"),
        WindowOptions::default(),
        body,
        noop_run(),
        Rc::new(|| {}),
        scale,
    );
    let root = drawn(surface.into_root().styled_in(&style), 1100.0, 600.0);

    let (sidebar, sx, sy) = find_key(&root, Key::of("sidebar")).expect("sidebar");
    assert!(sx.abs() < 0.5 && sy.abs() < 0.5, "sidebar at ({sx}, {sy})");
    assert!((sidebar.place.height - 600.0).abs() < 0.5);
    assert_eq!(sidebar.look.radii, [0.0; 4]);
    assert!(sidebar.look.border.is_none());
    assert!(sidebar.look.box_shadow.is_none());

    let (_, page_x, _) = find_key(&root, Key::of("page")).expect("page");
    assert!(
        (page_x - sidebar.place.width).abs() < 0.5,
        "page_x={page_x} must touch sidebar width {}",
        sidebar.place.width
    );

    let (divider, div_x, div_y) =
        find_key(sidebar, Key::of("sidebar-divider")).expect("left divider");
    assert!((div_x - (sidebar.place.width - 1.0)).abs() < 0.5 && div_y.abs() < 0.5);
    assert!((divider.place.width - 1.0).abs() < 0.5 && (divider.place.height - 600.0).abs() < 0.5);
    assert_eq!(divider.look.fill, Some(style.sidebar.rim.into()));

    let (panel_top, _, top_y) = find_key(&root, Key::of("panel-top")).expect("panel-top");
    let (toolbar, _, _) = find_key(&root, Key::of("toolbar")).expect("toolbar");
    let panel_center = top_y + panel_top.place.height / 2.0;
    let toolbar_center = toolbar.place.height / 2.0;
    assert!(
        (panel_center - toolbar_center).abs() < 0.5,
        "panel_center={panel_center} must match toolbar_center={toolbar_center}"
    );

    let (info, ix, iy) = find_key(&root, Key::of("info")).expect("info sidebar");
    assert!((ix + info.place.width - 1100.0).abs() < 0.5 && iy.abs() < 0.5);
    assert!((info.place.height - 600.0).abs() < 0.5);
    assert!(info.look.box_shadow.is_none());
    let (_, info_div_x, _) = find_key(info, Key::of("sidebar-divider")).expect("info divider");
    assert!(
        (info_div_x - ix).abs() < 0.5,
        "info divider must sit at inner left edge: div={info_div_x}, info_x={ix}"
    );
}

#[test]
fn flush_narrow_overlay_sidebar_and_list_panel_follow_mode() {
    use meridian_style::{Choices, Style};

    // In narrow mode the toolbar's toggle button also carries key("sidebar"),
    // so locate the modal sidebar panel directly.
    fn find_modal_sidebar<M>(
        node: &crate::tree::Node<M>,
    ) -> Option<(&crate::tree::Node<M>, f32, f32)> {
        if node.key == Some(Key::of("sidebar")) && node.handlers.modal() {
            return Some((node, node.place.x, node.place.y));
        }
        for child in &node.children {
            if let Some((found, x, y)) = find_modal_sidebar(child) {
                return Some((found, node.place.x + x, node.place.y + y));
            }
        }
        None
    }

    let _loop = meridian_loop::Loop::new().expect("loop");
    let style = Style::new(Choices {
        shadows: true,
        ..Choices::default()
    });
    let mut win = AppWindow::on_run(None, About::default(), &noop_run());
    win.update(AppWindowMessage::Sized(420.0, 600.0));
    win.update(AppWindowMessage::Sidebar);
    let overlay_surface = win.managed_window(
        Key::of("narrow-flush"),
        WindowOptions::default(),
        Body::sidebar(
            empty().expand(),
            Page::new(empty::<()>().expand()).title("Narrow"),
        ),
        noop_run(),
        Rc::new(|| {}),
        style.corner_scale,
    );
    let overlay_root = drawn(overlay_surface.into_root().styled_in(&style), 420.0, 600.0);
    let (sidebar, sx, sy) = find_modal_sidebar(&overlay_root).expect("modal overlay sidebar");
    assert!(
        sx.abs() < 0.5 && sy.abs() < 0.5,
        "overlay sidebar at ({sx}, {sy})"
    );
    assert!((sidebar.place.height - 600.0).abs() < 0.5);
    assert_eq!(sidebar.look.radii, [0.0; 4]);
    assert!(sidebar.handlers.modal());
    assert!(
        sidebar.look.box_shadow.is_some(),
        "narrow overlay sidebar must cast card shadow when shadows are enabled"
    );
    assert!(
        sidebar.place.width <= 420.0 - 48.0,
        "narrow flush sidebar must leave scrim room: width={}",
        sidebar.place.width
    );

    win.update(AppWindowMessage::Sized(960.0, 600.0));
    let list_surface = win.managed_window(
        Key::of("list-flush"),
        WindowOptions::default(),
        Body::list(
            label("Threads"),
            Some(Page::new(label("Open")).title("Detail")),
            "back",
        ),
        noop_run(),
        Rc::new(|| {}),
        style.corner_scale,
    );
    let list_root = drawn(list_surface.into_root().styled_in(&style), 960.0, 600.0);
    let (list_panel, lx, ly) = find_key(&list_root, Key::of("list-panel")).expect("list panel");
    assert!(lx.abs() < 0.5 && ly.abs() < 0.5);
    assert!((list_panel.place.height - 600.0).abs() < 0.5);
    assert_eq!(list_panel.look.radii, [0.0; 4]);
    assert!(list_panel.look.box_shadow.is_none());
    assert!(find_key(list_panel, Key::of("sidebar-divider")).is_some());
}

fn find_modal_panel<M>(node: &crate::tree::Node<M>, key: Key) -> Option<&crate::tree::Node<M>> {
    if node.key == Some(key) && node.handlers.modal() {
        return Some(node);
    }
    node.children
        .iter()
        .find_map(|child| find_modal_panel(child, key))
}

fn draw_sidebar_window(
    win: &AppWindow,
    key: &'static str,
    width: f32,
    style: &meridian_style::Style,
) -> crate::tree::Node<()> {
    let surface = win.managed_window(
        Key::of(key),
        WindowOptions::default(),
        Body::sidebar(
            empty::<()>().expand(),
            Page::new(empty::<()>().expand()).title("Main"),
        )
        .info(empty::<()>().expand()),
        noop_run(),
        Rc::new(|| {}),
        style.corner_scale,
    );
    crate::draw::drawn_in_style(surface.into_root(), style, width, 600.0)
}

#[test]
fn wide_sidebars_use_subdued_behind_window_glass_when_app_glass_is_on() {
    use meridian_style::{Choices, Scheme, Style};

    let _loop = meridian_loop::Loop::new().expect("loop");

    for scheme in [Scheme::Light, Scheme::Dark] {
        for active in [true, false] {
            let mut win = AppWindow::on_run(None, About::default(), &noop_run());
            win.update(AppWindowMessage::Sized(1100.0, 600.0));
            win.update(AppWindowMessage::State(crate::surface::WindowState {
                active,
                ..crate::surface::WindowState::default()
            }));
            let off = Style::new(Choices {
                scheme,
                app: true,
                glass: true,
                glass_apps: false,
                ..Choices::default()
            });
            let on = Style::new(Choices {
                scheme,
                app: true,
                glass: true,
                glass_apps: true,
                ..Choices::default()
            });

            let root_off = draw_sidebar_window(&win, "wide-off", 1100.0, &off);
            for key in ["sidebar", "info"] {
                let (panel, _, _) = find_key(&root_off, Key::of(key)).expect(key);
                assert!(
                    panel.look.glass.is_none(),
                    "{scheme:?} active={active} wide {key} must stay solid when app glass is OFF"
                );
                assert_eq!(panel.look.fill, Some(off.sidebar.background.into()));
                assert!(panel.look.border.is_none() && panel.look.box_shadow.is_none());
            }

            let root_on = draw_sidebar_window(&win, "wide-on", 1100.0, &on);
            let expected = on.app_sidebar_glass();
            for key in ["sidebar", "info"] {
                let (panel, _, _) = find_key(&root_on, Key::of(key)).expect(key);
                let glass = panel
                    .look
                    .glass
                    .expect("wide docked sidebar glass when app glass is ON");
                assert!(glass.behind_window, "wide {key} must sample behind_window");
                assert_eq!(glass.frost, expected.frost);
                assert_eq!(glass.contrast, meridian_canvas::Contrast::None);
                assert_eq!(glass.at_edge, [true; 4]);
                assert_eq!(panel.look.fill, Some(expected.fill.into()));
                assert_eq!(panel.look.foreground, Some(expected.foreground.into()));
                assert!(panel.look.border.is_none() && panel.look.box_shadow.is_none());
            }
        }
    }
}

#[test]
fn narrow_drawers_use_card_glass_and_flush_edge_layout() {
    use meridian_style::{Choices, Style, Tier};

    let _loop = meridian_loop::Loop::new().expect("loop");
    let app_on = Style::new(Choices {
        app: true,
        glass: true,
        glass_apps: true,
        shadows: true,
        ..Choices::default()
    });
    let app_off = Style::new(Choices {
        app: true,
        glass: true,
        glass_apps: false,
        shadows: true,
        ..Choices::default()
    });
    let mut narrow_win = AppWindow::on_run(None, About::default(), &noop_run());
    narrow_win.update(AppWindowMessage::Sized(420.0, 600.0));
    narrow_win.update(AppWindowMessage::Sidebar);

    let narrow_on = draw_sidebar_window(&narrow_win, "narrow", 420.0, &app_on);
    let drawer_on = find_modal_panel(&narrow_on, Key::of("sidebar")).expect("modal sidebar");
    let drawer_glass = drawer_on.look.glass.expect("narrow overlay glass");
    assert!(!drawer_glass.behind_window);
    assert_eq!(drawer_glass.at_edge, [true; 4]);
    assert_eq!(drawer_glass.contrast, meridian_canvas::Contrast::None);
    assert_eq!(
        drawer_on.look.fill,
        Some(app_on.app_glass_surface(Tier::Card).fill.into())
    );
    assert!(drawer_on.look.box_shadow.is_some());
    let (div_on, _, _) = find_key(drawer_on, Key::of("sidebar-divider")).expect("drawer divider");
    assert_eq!(
        div_on.look.fill,
        Some(app_on.sidebar.rim.into()),
        "narrow frosted glass drawer keeps its 1 px hairline sidebar divider"
    );

    let narrow_off = draw_sidebar_window(&narrow_win, "narrow", 420.0, &app_off);
    let drawer_off = find_modal_panel(&narrow_off, Key::of("sidebar")).expect("modal sidebar");
    assert!(drawer_off.look.glass.is_none());
    assert_eq!(
        drawer_off.look.fill,
        Some(app_off.sidebar.background.into())
    );
    assert!(drawer_off.look.box_shadow.is_some());
    let (div_off, _, _) =
        find_key(drawer_off, Key::of("sidebar-divider")).expect("solid drawer divider");
    assert_eq!(div_off.look.fill, Some(app_off.sidebar.rim.into()));

    narrow_win.update(AppWindowMessage::Info);
    let info_on = draw_sidebar_window(&narrow_win, "narrow", 420.0, &app_on);
    let info_drawer = find_modal_panel(&info_on, Key::of("info")).expect("modal info");
    let info_glass = info_drawer.look.glass.expect("narrow info glass");
    assert!(!info_glass.behind_window);
    assert_eq!(info_glass.at_edge, [true; 4]);
    assert_eq!(info_glass.contrast, meridian_canvas::Contrast::None);
}

fn find_scroll_mut<M>(node: &mut crate::tree::Node<M>) -> Option<&mut crate::tree::Scrolled> {
    if let crate::tree::Shown::Scroll(scrolled) = &mut node.shown {
        return Some(scrolled);
    }
    node.children.iter_mut().find_map(find_scroll_mut)
}

fn draw_scrolled_header_page(
    win: &AppWindow,
    run: &Rc<dyn Fn(AppWindowMessage)>,
    style: &meridian_style::Style,
) -> crate::tree::Node<()> {
    let surface = win.managed_window(
        Key::of("scrolled-header"),
        WindowOptions::default(),
        Body::page(
            Page::scrolled(empty::<()>().min_size(0.0, 1400.0))
                .title("Privacy & Security")
                .action(icon_button("system-search-symbolic", "Search").on_press(())),
        ),
        Rc::clone(run),
        Rc::new(|| {}),
        style.corner_scale,
    );
    crate::draw::drawn_in_style(surface.into_root(), style, 700.0, 600.0)
}

fn assert_docked_scrolled_header(root: &crate::tree::Node<()>, style: &meridian_style::Style) {
    use meridian_style::Tier;

    let (band, bx, by) = find_key(root, Key::of("scrolled-header-band")).expect("header band");
    assert!(bx.abs() < 0.5 && by.abs() < 0.5 && (band.place.width - 700.0).abs() < 0.5);
    let band_glass = band.look.glass.expect("band");
    assert_eq!(band_glass.contrast, meridian_canvas::Contrast::None);
    assert_eq!(band_glass.frost, style.app_header_glass().frost);
    assert_eq!(band_glass.at_edge, [true; 4]);
    assert_eq!(band.look.fill, Some(style.app_header_glass().fill.into()));
    let (hairline, _, _) = find_key(band, Key::of("header-hairline")).expect("1 px hairline");
    assert!((hairline.place.height - 1.0).abs() < 0.01);
    for key in ["title", "actions"] {
        let (pill, _, _) = find_key(root, Key::of(key)).expect(key);
        assert!(pill.look.glass.is_some());
        assert_eq!(
            pill.look.fill,
            Some(style.app_glass_surface(Tier::Bar).fill.into())
        );
    }
}

#[test]
fn scrolled_top_header_band_tracks_scroll_boundary_and_app_glass() {
    use meridian_style::{Choices, Style, Tier};

    let _loop = meridian_loop::Loop::new().expect("loop");
    let messages: Rc<RefCell<Vec<AppWindowMessage>>> = Rc::new(RefCell::new(Vec::new()));
    let push = Rc::clone(&messages);
    let run: Rc<dyn Fn(AppWindowMessage)> = Rc::new(move |msg| push.borrow_mut().push(msg));
    let mut win = AppWindow::on_run(None, About::default(), &run);
    win.update(AppWindowMessage::Sized(700.0, 600.0));

    let style_for = |glass_apps| {
        Style::new(Choices {
            app: true,
            glass: true,
            glass_apps,
            ..Choices::default()
        })
    };
    let (glass_on, glass_off) = (style_for(true), style_for(false));

    let mut at_top = draw_scrolled_header_page(&win, &run, &glass_on);
    assert!(find_key(&at_top, Key::of("scrolled-header-band")).is_none());
    let (title_top, _, _) = find_key(&at_top, Key::of("title")).expect("title pill");
    assert!(title_top.look.glass.is_some());
    assert_eq!(
        title_top.look.fill,
        Some(glass_on.app_glass_surface(Tier::Bar).fill.into())
    );
    let (actions_top, _, _) = find_key(&at_top, Key::of("actions")).expect("actions capsule");
    assert!(actions_top.look.glass.is_some());

    find_scroll_mut(&mut at_top).expect("page scroll").offset = 48.0;
    at_top.tell_laid_out(&mut Vec::new());
    assert!(
        messages
            .borrow_mut()
            .drain(..)
            .fold(false, |acc, msg| acc | win.update_changed(msg)),
        "crossing scroll_y == 0 must mount the docked scrolled header band"
    );
    // Continuing to scroll past top triggers zero rebuilds.
    assert!(
        !win.update_changed(AppWindowMessage::PageScrolled(
            "Privacy & Security".to_owned(),
            crate::view::ScrollPastTop::plain(true),
        )),
        "staying scrolled past top must not rebuild"
    );

    let mut scrolled_on = draw_scrolled_header_page(&win, &run, &glass_on);
    assert_docked_scrolled_header(&scrolled_on, &glass_on);
    assert!(!find_scroll_mut(&mut scrolled_on).expect("scroll").clip_top);

    let mut scrolled_off = draw_scrolled_header_page(&win, &run, &glass_off);
    let (band_off, _, _) =
        find_key(&scrolled_off, Key::of("scrolled-header-band")).expect("solid band");
    assert!(band_off.look.glass.is_none());
    assert_eq!(band_off.look.fill, Some(glass_off.dialog.background.into()));
    assert!(find_scroll_mut(&mut scrolled_off).expect("scroll").clip_top);
}

#[test]
fn title_and_path_bar_middle_use_app_glass_pills() {
    use crate::navigation::{Crumb, path_bar};
    use meridian_style::{Choices, Scheme, Style, Tier};

    let _loop = meridian_loop::Loop::new().expect("loop");
    let mut win = AppWindow::on_run(None, About::default(), &noop_run());
    win.update(AppWindowMessage::Sized(900.0, 600.0));

    for scheme in [Scheme::Light, Scheme::Dark] {
        let style = Style::new(Choices {
            scheme,
            app: true,
            glass: true,
            glass_apps: true,
            ..Choices::default()
        });
        let middle = path_bar([Crumb::new("Home", ()), Crumb::new("Documents", ())]).key("path");
        let surface = win.managed_window(
            Key::of("path-middle"),
            WindowOptions::default(),
            Body::page(Page::new(empty::<()>().expand()).middle(middle)),
            noop_run(),
            Rc::new(|| {}),
            style.corner_scale,
        );
        let root = crate::draw::drawn_in_style(surface.into_root(), &style, 900.0, 600.0);
        let (path_node, _, _) = find_key(&root, Key::of("path")).expect("path bar capsule");
        assert!(
            path_node.look.glass.is_some(),
            "{scheme:?}: interactive path_bar middle must keep app glass capsule"
        );
        assert_eq!(
            path_node.look.fill,
            Some(style.app_glass_surface(Tier::Bar).fill.into())
        );

        let title_surface = win.managed_window(
            Key::of("title"),
            WindowOptions::default(),
            Body::page(
                Page::new(empty::<()>().expand())
                    .title("Appearance")
                    .subtitle("2 items"),
            ),
            noop_run(),
            Rc::new(|| {}),
            style.corner_scale,
        );
        let title_root =
            crate::draw::drawn_in_style(title_surface.into_root(), &style, 900.0, 600.0);
        let (title, _, _) = find_key(&title_root, Key::of("title")).expect("static title pill");
        assert!(
            title.look.glass.is_some(),
            "{scheme:?}: static page title must sit inside a glass pill"
        );
        assert_eq!(
            title.look.fill,
            Some(style.app_glass_surface(Tier::Bar).fill.into())
        );
    }
}

fn find_scroll_by_key_mut<M>(
    node: &mut crate::tree::Node<M>,
    key: Key,
) -> Option<&mut crate::tree::Scrolled> {
    if node.key == Some(key)
        && let crate::tree::Shown::Scroll(scrolled) = &mut node.shown
    {
        return Some(scrolled);
    }
    for child in &mut node.children {
        if let Some(found) = find_scroll_by_key_mut(child, key) {
            return Some(found);
        }
    }
    None
}

fn draw_under_toolbar_page(
    win: &AppWindow,
    run: &Rc<dyn Fn(AppWindowMessage)>,
    style: &meridian_style::Style,
    content: View<()>,
) -> crate::tree::Node<()> {
    let surface = win.managed_window(
        Key::of("main"),
        WindowOptions::default(),
        Body::page(Page::new(content).title("Files").under_toolbar()),
        Rc::clone(run),
        Rc::new(|| {}),
        style.corner_scale,
    );
    crate::draw::drawn_in_style(surface.into_root(), style, 700.0, 600.0)
}

#[test]
fn under_toolbar_detects_inner_vertical_scrolls_across_memo_columns_and_split_panes() {
    use meridian_style::{Choices, Style};

    let _loop = meridian_loop::Loop::new().expect("loop");
    let messages: Rc<RefCell<Vec<AppWindowMessage>>> = Rc::new(RefCell::new(Vec::new()));
    let push = Rc::clone(&messages);
    let run: Rc<dyn Fn(AppWindowMessage)> = Rc::new(move |msg| push.borrow_mut().push(msg));
    let mut win = AppWindow::on_run(None, About::default(), &run);
    win.update(AppWindowMessage::Sized(700.0, 600.0));

    let glass_on = Style::new(Choices {
        app: true,
        glass: true,
        glass_apps: true,
        ..Choices::default()
    });
    let sync = |root: &mut crate::tree::Node<()>, win: &mut AppWindow| {
        root.tell_scroll_past_top(&mut Vec::new());
        for msg in messages.borrow_mut().drain(..) {
            win.update(msg);
        }
    };

    // 1. memo (Kind::Kept) wrapping a vertical scroll.
    let memo_content = || {
        crate::memo(1u32, |_| {
            crate::scroll(Axis::Down, empty::<()>().min_size(0.0, 1400.0))
                .expand()
                .key("memo-scroll")
                .into()
        })
    };
    let mut memo_root = draw_under_toolbar_page(&win, &run, &glass_on, memo_content());
    assert!(find_key(&memo_root, Key::of("scrolled-header-band")).is_none());
    let memo_scroll = find_scroll_by_key_mut(&mut memo_root, Key::of("memo-scroll")).expect("memo");
    assert!(!memo_scroll.clip_top, "memo scroll must clear clip_top");
    memo_scroll.offset = 32.0;
    sync(&mut memo_root, &mut win);
    let scrolled_memo = draw_under_toolbar_page(&win, &run, &glass_on, memo_content());
    assert!(find_key(&scrolled_memo, Key::of("scrolled-header-band")).is_some());

    // 2. Horizontal scroll containing multiple vertical column scrolls + split panes.
    let columns_content = || {
        crate::scroll(
            Axis::Across,
            crate::row![
                crate::scroll(Axis::Down, empty::<()>().min_size(240.0, 1400.0))
                    .expand_height()
                    .key("col-a"),
                crate::scroll(Axis::Down, empty::<()>().min_size(240.0, 1400.0))
                    .expand_height()
                    .key("col-b"),
            ]
            .expand_height(),
        )
        .expand()
        .key("cols-across")
        .into()
    };
    let mut cols_root = draw_under_toolbar_page(&win, &run, &glass_on, columns_content());
    sync(&mut cols_root, &mut win);
    assert!(!win.page_scrolled("Files"));
    find_scroll_by_key_mut(&mut cols_root, Key::of("cols-across"))
        .expect("across")
        .offset = 60.0;
    sync(&mut cols_root, &mut win);
    assert!(!win.page_scrolled("Files"));
    let col_b = find_scroll_by_key_mut(&mut cols_root, Key::of("col-b")).expect("col-b");
    assert!(!col_b.clip_top);
    col_b.offset = 40.0;
    sync(&mut cols_root, &mut win);
    assert!(win.page_scrolled("Files"));

    find_scroll_by_key_mut(&mut cols_root, Key::of("col-a"))
        .expect("col-a")
        .offset = 24.0;
    find_scroll_by_key_mut(&mut cols_root, Key::of("col-b"))
        .expect("col-b")
        .offset = 0.0;
    sync(&mut cols_root, &mut win);
    assert!(win.page_scrolled("Files"));
    find_scroll_by_key_mut(&mut cols_root, Key::of("col-a"))
        .expect("col-a")
        .offset = 0.0;
    sync(&mut cols_root, &mut win);
    assert!(!win.page_scrolled("Files"));
}

fn sample_sidebar_items() -> Vec<View<()>> {
    (0..20)
        .map(|i| {
            crate::preferences::sidebar_item("user-home-symbolic", format!("Page {i}"), i == 0, ())
                .key(("row", i))
        })
        .collect()
}

#[test]
fn sidebar_scroll_clips_at_panel_top_edge_while_preserving_resting_row_offset() {
    use crate::app_window::PANEL_TOP;
    use crate::preferences::{sidebar, sidebar_title};
    use crate::tree::Shown;
    use meridian_style::{Choices, Style};

    let _loop = meridian_loop::Loop::new().expect("loop");
    let style = Style::new(Choices {
        app: true,
        ..Choices::default()
    });
    let mut win = AppWindow::on_run(None, About::default(), &noop_run());
    win.update(AppWindowMessage::Sized(1100.0, 600.0));
    win.update(AppWindowMessage::Layout(ButtonLayout::parse(
        "appmenu:close",
    )));

    let sb: View<()> = sidebar([(
        sidebar_title("Devices").key("sec-devices"),
        sample_sidebar_items(),
    )])
    .key("pages")
    .into();
    let surface = win.managed_window(
        Key::of("sb-top-clip"),
        WindowOptions::default(),
        Body::sidebar(sb, Page::new(empty().expand()).title("Displays")),
        noop_run(),
        Rc::new(|| {}),
        style.corner_scale,
    );
    let root = crate::draw::drawn_in_style(surface.into_root(), &style, 1100.0, 600.0);

    let (_, _, panel_y) = find_key(&root, Key::of("sidebar")).expect("sidebar panel");
    let (scroll_node, _, scroll_y) = find_key(&root, Key::of("pages")).expect("pages scroll");
    let (_, _, first_y) = find_key(&root, Key::of("sec-devices")).expect("first section");
    let expected_top_pad = PANEL_TOP + win.inset();

    assert!((scroll_y - panel_y).abs() < 0.5);
    assert!((first_y - (panel_y + expected_top_pad)).abs() < 0.5);

    let Shown::Scroll(scrolled) = &scroll_node.shown else {
        panic!("expected scroll node");
    };
    assert!(scrolled.bar_ends.0.abs() < 0.01);
    assert!(scrolled.bar_ends.1.abs() < 0.01);
}

#[test]
fn sidebar_scroll_inside_memo_column_clips_at_panel_top_edge_and_stays_cached() {
    use crate::app_window::PANEL_TOP;
    use crate::preferences::{sidebar, sidebar_title};
    use crate::tree::Shown;
    use meridian_style::{Choices, Style};
    use std::cell::Cell;

    #[derive(Clone)]
    struct MemoKey {
        id: u32,
        builds: Rc<Cell<usize>>,
    }

    impl PartialEq for MemoKey {
        fn eq(&self, other: &Self) -> bool {
            self.id == other.id
        }
    }

    fn build_memo_sidebar(key: &MemoKey) -> View<()> {
        key.builds.set(key.builds.get() + 1);
        sidebar([(
            sidebar_title("Places").key("sec-places"),
            sample_sidebar_items(),
        )])
        .expand()
        .key("pages")
        .into()
    }

    let _loop = meridian_loop::Loop::new().expect("loop");
    let style = Style::new(Choices {
        app: true,
        corner_scale: 1.5,
        ..Choices::default()
    });
    let mut win = AppWindow::on_run(None, About::default(), &noop_run());
    win.update(AppWindowMessage::Sized(1100.0, 600.0));
    win.update(AppWindowMessage::Layout(ButtonLayout::parse(
        "appmenu:close",
    )));

    let builds = Rc::new(Cell::new(0));
    let make_memo_column = |corner_scale: f32| {
        let sb: View<()> = crate::column![
            crate::memo(
                MemoKey {
                    id: 1,
                    builds: Rc::clone(&builds),
                },
                build_memo_sidebar,
            )
            .expand(),
            empty().min_size(0.0, 28.0).key("footer"),
        ]
        .into();
        win.managed_window(
            Key::of("sb-memo-col"),
            WindowOptions::default(),
            Body::sidebar(sb, Page::new(empty().expand()).title("Files")),
            noop_run(),
            Rc::new(|| {}),
            corner_scale,
        )
        .into_root()
    };

    let mut root =
        crate::draw::drawn_in_style(make_memo_column(style.corner_scale), &style, 1100.0, 600.0);
    let expected_top_pad = PANEL_TOP + win.inset();
    let (_, _, panel_y) = find_key(&root, Key::of("sidebar")).expect("sidebar panel");
    let (scroll_node, _, scroll_y) = find_key(&root, Key::of("pages")).expect("pages scroll");
    let (_, _, first_y) = find_key(&root, Key::of("sec-places")).expect("first section");
    assert!(
        (scroll_y - panel_y).abs() < 0.5,
        "scroll_y={scroll_y} must start flush at panel_y={panel_y}"
    );
    assert!((first_y - (panel_y + expected_top_pad)).abs() < 0.5);
    let Shown::Scroll(scrolled) = &scroll_node.shown else {
        panic!("expected scroll node");
    };
    assert!(scrolled.bar_ends.0.abs() < 0.01);
    assert_eq!(builds.get(), 1);

    let mut next_same = make_memo_column(style.corner_scale);
    next_same.in_style(&style);
    root.update(next_same, &mut Vec::new());
    assert_eq!(builds.get(), 1);

    let wider_corners = Style::new(Choices {
        app: true,
        corner_scale: 2.0,
        ..Choices::default()
    });
    let mut next_scaled = make_memo_column(wider_corners.corner_scale);
    next_scaled.in_style(&wider_corners);
    root.update(next_scaled, &mut Vec::new());
    assert_eq!(builds.get(), 2);
}

#[test]
fn sidebar_scroll_inside_column_and_overlay_clips_at_panel_top_edge() {
    use crate::app_window::PANEL_TOP;
    use crate::preferences::{sidebar, sidebar_title};
    use meridian_style::{Choices, Style};

    let _loop = meridian_loop::Loop::new().expect("loop");
    let style = Style::new(Choices {
        app: true,
        corner_scale: 1.5,
        ..Choices::default()
    });
    let mut win = AppWindow::on_run(None, About::default(), &noop_run());
    win.update(AppWindowMessage::Sized(1100.0, 600.0));
    win.update(AppWindowMessage::Layout(ButtonLayout::parse(
        "appmenu:close",
    )));

    for (tag, sb) in [
        (
            "col",
            View::from(crate::column![
                sidebar([(
                    sidebar_title("Places").key("sec-places"),
                    sample_sidebar_items(),
                )])
                .expand()
                .key("pages"),
                empty().min_size(0.0, 28.0).key("footer"),
            ]),
        ),
        (
            "overlay",
            View::from(crate::overlay![
                sidebar([(
                    sidebar_title("Places").key("sec-places"),
                    sample_sidebar_items(),
                )])
                .expand()
                .key("pages"),
                empty().min_size(12.0, 12.0).align(Align::End, Align::End),
            ]),
        ),
    ] {
        let surface = win.managed_window(
            Key::of(tag),
            WindowOptions::default(),
            Body::sidebar(sb, Page::new(empty().expand()).title("Files")),
            noop_run(),
            Rc::new(|| {}),
            style.corner_scale,
        );
        let expected_top_pad = PANEL_TOP + win.inset();
        let drawn_root = crate::draw::drawn_in_style(surface.into_root(), &style, 1100.0, 600.0);
        let (_, _, py) = find_key(&drawn_root, Key::of("sidebar")).expect(tag);
        let (_, _, sy) = find_key(&drawn_root, Key::of("pages")).expect(tag);
        let (_, _, fy) = find_key(&drawn_root, Key::of("sec-places")).expect(tag);
        assert!(
            (sy - py).abs() < 0.5,
            "{tag}: scroll_y={sy} must match panel_y={py}"
        );
        assert!(
            (fy - (py + expected_top_pad)).abs() < 0.5,
            "{tag}: first_y={fy}"
        );
    }
}

#[test]
fn body_sidebar_search_works_through_memo_wrapped_sidebar() {
    use crate::preferences::{sidebar, sidebar_title};
    use crate::rows::search_entry;
    use crate::tree::Shown;
    use meridian_style::{Choices, Style};

    let _loop = meridian_loop::Loop::new().expect("loop");
    let style = Style::new(Choices {
        app: true,
        glass: true,
        glass_apps: true,
        ..Choices::default()
    });
    let mut win = AppWindow::on_run(None, About::default(), &noop_run());
    win.update(AppWindowMessage::Sized(1100.0, 600.0));
    win.update(AppWindowMessage::Layout(ButtonLayout::parse(
        "appmenu:minimize,maximize,close",
    )));

    let sb: View<()> = crate::column![
        crate::memo(1u32, |_| {
            sidebar([(
                sidebar_title("Devices").key("sec-devices"),
                sample_sidebar_items(),
            )])
            .expand()
            .key("pages")
            .into()
        })
        .expand()
    ]
    .into();
    let surface = win.managed_window(
        Key::of("sb-search-memo"),
        WindowOptions::default(),
        Body::sidebar(sb, Page::new(empty().expand()).title("Displays"))
            .sidebar_search(search_entry("", "Search", |_| ())),
        noop_run(),
        Rc::new(|| {}),
        style.corner_scale,
    );
    let root = crate::draw::drawn_in_style(surface.into_root(), &style, 1100.0, 600.0);
    let expected_clearance = win.inset() + navigation::capsule_height() + TOOLBAR_SPACING;
    let (scroll_node, _, scroll_y) = find_key(&root, Key::of("pages")).expect("pages scroll");
    let (_, _, first_y) = find_key(&root, Key::of("sec-devices")).expect("first section");
    assert!(
        scroll_y.abs() < 0.5,
        "scroll_y={scroll_y} must start flush at top of search area"
    );
    assert!((first_y - expected_clearance).abs() < 0.5);
    let Shown::Scroll(scrolled) = &scroll_node.shown else {
        panic!("expected scroll");
    };
    assert!((scrolled.covered - expected_clearance).abs() < 0.5);
    assert!((scrolled.bar_ends.0 - expected_clearance).abs() < 0.5);
    assert!(!scrolled.clip_top);
}

#[test]
fn sidebar_scroll_below_search_or_panel_top_keeps_top_margin_and_clears_corner() {
    use crate::app_window::PANEL_TOP;
    use crate::preferences::{sidebar, sidebar_title};
    use crate::tree::Shown;
    use meridian_style::{Choices, Style};

    let _loop = meridian_loop::Loop::new().expect("loop");
    let style = Style::new(Choices {
        app: true,
        ..Choices::default()
    });
    let mut win = AppWindow::on_run(None, About::default(), &noop_run());
    win.update(AppWindowMessage::Sized(1100.0, 600.0));
    win.update(AppWindowMessage::Layout(ButtonLayout::parse(
        "appmenu:close",
    )));

    let searching_sb: View<()> = crate::column![
        empty().min_size(0.0, 34.0).key("search"),
        sidebar([(
            sidebar_title("Devices").key("sec-devices"),
            sample_sidebar_items(),
        )])
        .expand()
        .key("pages"),
    ]
    .into();
    let search_surface = win.managed_window(
        Key::of("sb-search"),
        WindowOptions::default(),
        Body::sidebar(searching_sb, Page::new(empty().expand()).title("Displays")),
        noop_run(),
        Rc::new(|| {}),
        style.corner_scale,
    );
    let search_root =
        crate::draw::drawn_in_style(search_surface.into_root(), &style, 1100.0, 600.0);
    let (_, _, panel_y) = find_key(&search_root, Key::of("sidebar")).expect("search sidebar");
    let (_, _, search_y) = find_key(&search_root, Key::of("search")).expect("search field");
    assert!((search_y - (panel_y + PANEL_TOP + win.inset())).abs() < 0.5);
    let (scroll_node, _, _) = find_key(&search_root, Key::of("pages")).expect("search list scroll");
    let Shown::Scroll(scrolled) = &scroll_node.shown else {
        panic!("expected search scroll node");
    };
    assert!(scrolled.bar_ends.0.abs() < 0.01);

    let mut left_win = AppWindow::on_run(None, About::default(), &noop_run());
    left_win.update(AppWindowMessage::Sized(1100.0, 600.0));
    left_win.update(AppWindowMessage::Layout(ButtonLayout::parse(
        "close:appmenu",
    )));
    let sb: View<()> = sidebar([(
        sidebar_title("Devices").key("sec-devices"),
        sample_sidebar_items(),
    )])
    .key("pages")
    .into();
    let surface = left_win.managed_window(
        Key::of("sb-left-buttons"),
        WindowOptions::default(),
        Body::sidebar(sb, Page::new(empty().expand()).title("Displays")),
        noop_run(),
        Rc::new(|| {}),
        style.corner_scale,
    );
    let root = crate::draw::drawn_in_style(surface.into_root(), &style, 1100.0, 600.0);
    let (scroll_node, _, _) = find_key(&root, Key::of("pages")).expect("left-buttons scroll");
    let Shown::Scroll(scrolled) = &scroll_node.shown else {
        panic!("expected scroll node");
    };
    assert!(scrolled.bar_ends.0.abs() < 0.01);
}

fn draw_sidebar_search_window(
    win: &AppWindow,
    run: &Rc<dyn Fn(AppWindowMessage)>,
    style: &meridian_style::Style,
    query: &str,
) -> crate::tree::Node<()> {
    use crate::preferences::{sidebar, sidebar_title};
    use crate::rows::search_entry;

    let sb = sidebar([(
        sidebar_title("Devices").key("sec-devices"),
        sample_sidebar_items(),
    )])
    .key("pages");
    let search = search_entry(query, "Search settings", |_| ()).key("search-field");
    let surface = win.managed_window(
        Key::of("sb-search"),
        WindowOptions::default(),
        Body::sidebar(
            sb,
            Page::scrolled(empty().min_size(0.0, 1200.0)).title("Displays"),
        )
        .sidebar_search(search),
        Rc::clone(run),
        Rc::new(|| {}),
        style.corner_scale,
    );
    crate::draw::drawn_in_style(surface.into_root(), style, 1100.0, 600.0)
}

#[test]
fn body_sidebar_search_aligns_with_toolbar_and_strips_inner_box() {
    use crate::tree::Shown;
    use meridian_style::{Choices, Style, Tier};

    let _loop = meridian_loop::Loop::new().expect("loop");
    let run = noop_run();
    let mut win = AppWindow::on_run(None, About::default(), &run);
    win.update(AppWindowMessage::Sized(1100.0, 600.0));
    win.update(AppWindowMessage::Layout(ButtonLayout::parse(
        "appmenu:minimize,maximize,close",
    )));
    let glass_on = Style::new(Choices {
        app: true,
        glass: true,
        glass_apps: true,
        shadows: true,
        corner_scale: 1.5,
        ..Choices::default()
    });

    let mut at_top = draw_sidebar_search_window(&win, &run, &glass_on, "net");
    let (pill, _, pill_y) = find_key(&at_top, Key::of("sidebar-search")).expect("search pill");
    let (_, _, title_y) = find_key(&at_top, Key::of("title")).expect("toolbar title pill");
    assert!(
        (pill_y - title_y).abs() < 0.5 && (pill_y - win.inset()).abs() < 0.5,
        "sidebar search pill y={pill_y} must align with toolbar pill y={title_y}"
    );
    assert!((pill.place.height - navigation::capsule_height()).abs() < 0.5);
    assert!(pill.look.glass.is_some());
    assert_eq!(
        pill.look.fill,
        Some(glass_on.app_glass_surface(Tier::Bar).fill.into())
    );
    assert!(pill.look.box_shadow.is_some());
    assert!(pill.look.focus_within);

    let (inner, _, _) = find_key(&at_top, Key::of("search-field")).expect("inner search entry");
    assert!(inner.look.fill.is_none());
    assert!(inner.look.border.is_none());
    assert!(!inner.look.clip);
    assert!(!inner.look.focus_within);
    assert!(find_key(inner, Key::of("clear")).is_some());
    assert!(
        at_top.ask_focus_keyed(Key::of("search-field"), true),
        "focus_typing on caller key must still locate inner search entry"
    );

    let expected_clearance = win.inset() + navigation::capsule_height() + TOOLBAR_SPACING;
    let (_, _, first_y) = find_key(&at_top, Key::of("sec-devices")).expect("first section");
    assert!((first_y - expected_clearance).abs() < 0.5);
    assert!(find_key(&at_top, Key::of("sidebar-search-fade")).is_none());
    let (scroll_node, _, scroll_y) = find_key(&at_top, Key::of("pages")).expect("pages scroll");
    assert!(scroll_y.abs() < 0.5);
    let Shown::Scroll(scrolled) = &scroll_node.shown else {
        panic!("expected scroll");
    };
    assert!((scrolled.covered - expected_clearance).abs() < 0.5);
    assert!((scrolled.bar_ends.0 - expected_clearance).abs() < 0.5);
    assert!(!scrolled.clip_top);
}

#[test]
fn body_sidebar_search_mounts_soft_fade_on_scroll_in_glass_and_solid_modes() {
    use crate::tree::Shown;
    use meridian_style::{Choices, Style, Tier};

    let _loop = meridian_loop::Loop::new().expect("loop");
    let messages: Rc<RefCell<Vec<AppWindowMessage>>> = Rc::new(RefCell::new(Vec::new()));
    let push = Rc::clone(&messages);
    let run: Rc<dyn Fn(AppWindowMessage)> = Rc::new(move |msg| push.borrow_mut().push(msg));
    let mut win = AppWindow::on_run(None, About::default(), &run);
    win.update(AppWindowMessage::Sized(1100.0, 600.0));
    win.update(AppWindowMessage::Layout(ButtonLayout::parse(
        "appmenu:minimize,maximize,close",
    )));
    let glass_on = Style::new(Choices {
        app: true,
        glass: true,
        glass_apps: true,
        shadows: true,
        corner_scale: 1.5,
        ..Choices::default()
    });
    let glass_off = Style::new(Choices {
        app: true,
        glass: true,
        glass_apps: false,
        shadows: true,
        corner_scale: 1.5,
        ..Choices::default()
    });

    let mut at_top = draw_sidebar_search_window(&win, &run, &glass_on, "");
    find_scroll_by_key_mut(&mut at_top, Key::of("pages"))
        .expect("pages scroll")
        .offset = 36.0;
    at_top.tell_scroll_past_top(&mut Vec::new());
    assert!(
        messages
            .borrow_mut()
            .drain(..)
            .fold(false, |acc, msg| acc | win.update_changed(msg)),
        "scrolling sidebar past top must trigger soft top fade"
    );

    let expected_fade = win.inset() + navigation::capsule_height();
    let scrolled_glass = draw_sidebar_search_window(&win, &run, &glass_on, "");
    let (fade_on, fx, fy) =
        find_key(&scrolled_glass, Key::of("sidebar-search-fade")).expect("glass search fade");
    let (sidebar_panel, _, _) = find_key(&scrolled_glass, Key::of("sidebar")).expect("sidebar");
    assert!(fx.abs() < 0.5 && fy.abs() < 0.5);
    assert!((fade_on.place.width - sidebar_panel.place.width).abs() < 0.5);
    assert!((fade_on.place.height - expected_fade).abs() < 0.5);
    let fade_glass = fade_on.look.glass.expect("progressive glass blur fade");
    assert_eq!(fade_glass.contrast, meridian_canvas::Contrast::None);
    assert_eq!(
        fade_glass.frost,
        glass_on.app_glass_surface(Tier::Bar).frost
    );
    assert!((fade_glass.fade - expected_fade).abs() < 0.5);
    assert_eq!(fade_glass.at_edge, [true; 4]);
    assert!(!fade_glass.behind_window);
    assert!(matches!(
        fade_on.look.fill,
        Some(crate::view::Fill::Gradient { top, bottom })
            if (top[3] - glass_on.app_sidebar_glass().fill[3]).abs() < 1e-4 && bottom[3] == 0.0
    ));

    let scrolled_solid = draw_sidebar_search_window(&win, &run, &glass_off, "");
    let (pill_off, _, _) =
        find_key(&scrolled_solid, Key::of("sidebar-search")).expect("solid search pill");
    assert!(pill_off.look.glass.is_none());
    assert_eq!(
        pill_off.look.fill,
        Some(glass_off.sidebar.background.into())
    );
    assert_eq!(
        pill_off.look.border,
        Some((1.0, glass_off.sidebar.rim.into()))
    );
    let (fade_off, _, _) =
        find_key(&scrolled_solid, Key::of("sidebar-search-fade")).expect("solid search fade");
    assert!(fade_off.look.glass.is_none());
    assert!((fade_off.place.height - expected_fade).abs() < 0.5);
    let (scroll_off, _, _) = find_key(&scrolled_solid, Key::of("pages")).expect("solid scroll");
    let Shown::Scroll(scrolled_off) = &scroll_off.shown else {
        panic!("expected scroll");
    };
    assert!(!scrolled_off.clip_top);
}

#[test]
fn sidebar_search_fade_top_alpha_tracks_app_sidebar_glass_across_clarity() {
    use meridian_style::{Choices, Style};

    let _loop = meridian_loop::Loop::new().expect("loop");
    let messages: Rc<RefCell<Vec<AppWindowMessage>>> = Rc::new(RefCell::new(Vec::new()));
    let push = Rc::clone(&messages);
    let run: Rc<dyn Fn(AppWindowMessage)> = Rc::new(move |msg| push.borrow_mut().push(msg));
    let mut win = AppWindow::on_run(None, About::default(), &run);
    win.update(AppWindowMessage::Sized(1100.0, 600.0));
    win.update(AppWindowMessage::Layout(ButtonLayout::parse(
        "appmenu:minimize,maximize,close",
    )));
    let base = Style::new(Choices {
        app: true,
        glass: true,
        glass_apps: true,
        ..Choices::default()
    });
    let mut at_top = draw_sidebar_search_window(&win, &run, &base, "");
    find_scroll_by_key_mut(&mut at_top, Key::of("pages"))
        .expect("pages scroll")
        .offset = 36.0;
    at_top.tell_scroll_past_top(&mut Vec::new());
    for msg in messages.borrow_mut().drain(..) {
        let _ = win.update_changed(msg);
    }

    for clarity in [0.0_f32, 0.25, 1.0] {
        let style = Style::new(Choices {
            app: true,
            glass: true,
            glass_apps: true,
            glass_apps_clarity: clarity,
            ..Choices::default()
        });
        let scrolled = draw_sidebar_search_window(&win, &run, &style, "");
        let (fade, _, _) = find_key(&scrolled, Key::of("sidebar-search-fade")).expect("fade");
        let expected_alpha = style.app_sidebar_glass().fill[3];
        assert!(
            matches!(
                fade.look.fill,
                Some(crate::view::Fill::Gradient { top, bottom })
                    if (top[3] - expected_alpha).abs() < 1e-4 && bottom[3] == 0.0
            ),
            "clarity={clarity}: expected top alpha {expected_alpha}, got {:?}",
            fade.look.fill
        );
    }
}

#[test]
fn body_sidebar_search_with_top_header_covers_top_inset_in_glass_mode() {
    use crate::preferences::{sidebar, sidebar_title};
    use crate::rows::search_entry;
    use meridian_style::{Choices, Style, Tier};

    let _loop = meridian_loop::Loop::new().expect("loop");
    let messages: Rc<RefCell<Vec<AppWindowMessage>>> = Rc::new(RefCell::new(Vec::new()));
    let push = Rc::clone(&messages);
    let run: Rc<dyn Fn(AppWindowMessage)> = Rc::new(move |msg| push.borrow_mut().push(msg));
    let mut win = AppWindow::on_run(None, About::default(), &run);
    win.update(AppWindowMessage::Sized(1100.0, 600.0));
    win.update(AppWindowMessage::Layout(ButtonLayout::parse(
        "appmenu:minimize,maximize,close",
    )));
    let glass_on = Style::new(Choices {
        app: true,
        glass: true,
        glass_apps: true,
        shadows: true,
        ..Choices::default()
    });
    let draw = |win: &AppWindow| {
        let sb = sidebar([(
            sidebar_title("Chats").key("sec-chats"),
            sample_sidebar_items(),
        )])
        .key("pages");
        let search = search_entry("", "Search chats", |_| ()).key("search-field");
        let surface = win.managed_window(
            Key::of("sb-top-search"),
            WindowOptions::default(),
            Body::sidebar(
                sb,
                Page::scrolled(empty().min_size(0.0, 1200.0)).title("Saved Messages"),
            )
            .list_title("Chats")
            .sidebar_search(search),
            Rc::clone(&run),
            Rc::new(|| {}),
            glass_on.corner_scale,
        );
        crate::draw::drawn_in_style(surface.into_root(), &glass_on, 1100.0, 600.0)
    };

    let mut at_top = draw(&win);
    find_scroll_by_key_mut(&mut at_top, Key::of("pages"))
        .expect("pages scroll")
        .offset = 36.0;
    at_top.tell_scroll_past_top(&mut Vec::new());
    assert!(
        messages
            .borrow_mut()
            .drain(..)
            .fold(false, |acc, msg| acc | win.update_changed(msg)),
        "scrolling sidebar past top must mount search fade"
    );

    let scrolled = draw(&win);
    let (cap, _, cap_y) =
        find_key(&scrolled, Key::of("sidebar-search-fade-cap")).expect("solid top cap above pill");
    let (grad, _, grad_y) =
        find_key(&scrolled, Key::of("sidebar-search-fade-grad")).expect("frosted fade behind pill");
    let (_, _, pill_y) = find_key(&scrolled, Key::of("sidebar-search")).expect("search pill");
    assert!((cap.place.height - crate::app_window::TOOLBAR_SPACING).abs() < 0.5);
    assert!(
        (cap_y + cap.place.height - pill_y).abs() < 0.5,
        "top cap must meet the search pill top edge ({cap_y} + {} vs {pill_y})",
        cap.place.height
    );
    assert_eq!(cap.look.fill, Some(glass_on.sidebar.background.into()));
    assert!((grad_y - pill_y).abs() < 0.5);
    assert!((grad.place.height - navigation::capsule_height()).abs() < 0.5);
    let fade_glass = grad.look.glass.expect("frosted gradient behind pill");
    assert_eq!(
        fade_glass.frost,
        glass_on.app_glass_surface(Tier::Bar).frost
    );
    assert!((fade_glass.fade - navigation::capsule_height()).abs() < 0.5);
}

#[test]
fn body_sidebar_search_sits_below_panel_top_when_buttons_are_on_start() {
    use crate::preferences::{sidebar, sidebar_title};
    use crate::rows::search_entry;
    use meridian_style::{Choices, Style};

    let _loop = meridian_loop::Loop::new().expect("loop");
    let style = Style::new(Choices {
        app: true,
        glass: true,
        glass_apps: true,
        ..Choices::default()
    });
    let mut left_win = AppWindow::on_run(None, About::default(), &noop_run());
    left_win.update(AppWindowMessage::Sized(1100.0, 600.0));
    left_win.update(AppWindowMessage::Layout(ButtonLayout::parse(
        "close,minimize,maximize:",
    )));
    let sb = sidebar([(
        sidebar_title("Devices").key("sec-devices"),
        sample_sidebar_items(),
    )])
    .key("pages");
    let surface = left_win.managed_window(
        Key::of("left-search"),
        WindowOptions::default(),
        Body::sidebar(sb, Page::new(empty().expand()).title("Displays"))
            .sidebar_search(search_entry("", "Search", |_| ())),
        noop_run(),
        Rc::new(|| {}),
        style.corner_scale,
    );
    let left_root = crate::draw::drawn_in_style(surface.into_root(), &style, 1100.0, 600.0);
    let (panel_top, _, top_y) = find_key(&left_root, Key::of("panel-top")).expect("panel-top");
    let panel_top_bottom = top_y + panel_top.place.height;
    let (_, _, scroll_y) = find_key(&left_root, Key::of("pages")).expect("pages scroll");
    let (_, _, pill_y) = find_key(&left_root, Key::of("sidebar-search")).expect("search pill");
    assert!((scroll_y - panel_top_bottom).abs() < 0.5);
    assert!((pill_y - (panel_top_bottom + TOOLBAR_SPACING)).abs() < 0.5);
}

#[test]
fn body_sidebar_search_inside_narrow_drawer_does_not_dismiss_on_clear() {
    use crate::preferences::{sidebar, sidebar_title};
    use crate::rows::search_entry;
    use meridian_style::{Choices, Style};

    let _loop = meridian_loop::Loop::new().expect("loop");
    let style = Style::new(Choices {
        app: true,
        glass: true,
        glass_apps: true,
        ..Choices::default()
    });
    let msgs: Rc<RefCell<Vec<AppWindowMessage>>> = Rc::new(RefCell::new(Vec::new()));
    let push = Rc::clone(&msgs);
    let run: Rc<dyn Fn(AppWindowMessage)> = Rc::new(move |msg| push.borrow_mut().push(msg));
    let mut narrow_win = AppWindow::on_run(None, About::default(), &run);
    narrow_win.update(AppWindowMessage::Sized(420.0, 600.0));
    narrow_win.update(AppWindowMessage::Sidebar);
    let drawer_surface = narrow_win.managed_window(
        Key::of("narrow-drawer-search"),
        WindowOptions::default(),
        Body::sidebar(
            sidebar([(sidebar_title("Devices"), sample_sidebar_items())]),
            Page::new(empty().expand()).title("Displays"),
        )
        .sidebar_search(search_entry("wifi", "Search", |_| ())),
        run,
        Rc::new(|| {}),
        style.corner_scale,
    );
    let mut drawer_root =
        crate::draw::drawn_in_style(drawer_surface.into_root(), &style, 420.0, 600.0);
    let (clear_btn, cx, cy) = find_key(&drawer_root, Key::of("clear")).expect("clear button");
    let mut fingers = crate::input::Fingers::default();
    let now = std::time::Instant::now();
    for input in [
        crate::seat::Input::Down {
            by: Finger::Pointer,
            x: cx + clear_btn.place.width / 2.0,
            y: cy + clear_btn.place.height / 2.0,
            keys: Modifiers::default(),
        },
        crate::seat::Input::Up {
            by: Finger::Pointer,
        },
    ] {
        fingers.take(
            &mut drawer_root,
            &input,
            now,
            now,
            &mut Vec::new(),
            &mut Vec::new(),
        );
    }
    assert!(
        msgs.borrow().is_empty(),
        "clicking clear inside narrow sidebar_search must not dismiss drawer: {:?}",
        msgs.borrow()
    );
}

#[test]
fn body_sidebar_search_in_narrow_list_sits_below_narrow_list_top() {
    use crate::rows::search_entry;
    use meridian_style::{Choices, Style};

    let _loop = meridian_loop::Loop::new().expect("loop");
    let style = Style::new(Choices {
        app: true,
        glass: true,
        glass_apps: true,
        ..Choices::default()
    });
    let mut list_win = AppWindow::on_run(None, About::default(), &noop_run());
    list_win.update(AppWindowMessage::Sized(420.0, 600.0));
    let list_surface = list_win.managed_window(
        Key::of("narrow-list-search"),
        WindowOptions::default(),
        Body::list(
            scroll(Axis::Down, empty::<()>().min_size(0.0, 1200.0)).key("list-scroll"),
            None,
            (),
        )
        .list_title("Contacts")
        .sidebar_search(search_entry("", "Search contacts", |_| ())),
        noop_run(),
        Rc::new(|| {}),
        style.corner_scale,
    );
    let list_root = crate::draw::drawn_in_style(list_surface.into_root(), &style, 420.0, 600.0);
    let (narrow_top, _, ntop_y) =
        find_key(&list_root, Key::of("narrow-list-top")).expect("narrow-list-top");
    let (_, _, list_pill_y) =
        find_key(&list_root, Key::of("sidebar-search")).expect("narrow list search pill");
    let (_, _, list_scroll_y) =
        find_key(&list_root, Key::of("list-scroll")).expect("narrow list scroll");
    assert!((list_scroll_y - (ntop_y + narrow_top.place.height)).abs() < 0.5);
    assert!((list_pill_y - (list_scroll_y + TOOLBAR_SPACING)).abs() < 0.5);
}

#[test]
fn escape_in_narrow_sidebar_drawer_clears_search_first_then_dismisses() {
    use crate::preferences::{sidebar, sidebar_item, sidebar_title};
    use crate::rows::search_entry;
    use meridian_style::{Choices, Style};

    let _loop = meridian_loop::Loop::new().expect("loop");
    let style = Style::new(Choices {
        app: true,
        glass: true,
        glass_apps: true,
        ..Choices::default()
    });

    let press_escape = |query: &str,
                        focus_search: bool,
                        modifiers: Modifiers|
     -> (Vec<String>, Vec<AppWindowMessage>) {
        let win_msgs: Rc<RefCell<Vec<AppWindowMessage>>> = Rc::new(RefCell::new(Vec::new()));
        let push = Rc::clone(&win_msgs);
        let run: Rc<dyn Fn(AppWindowMessage)> = Rc::new(move |msg| push.borrow_mut().push(msg));
        let mut narrow_win = AppWindow::on_run(None, About::default(), &run);
        narrow_win.update(AppWindowMessage::Sized(420.0, 600.0));
        narrow_win.update(AppWindowMessage::Sidebar);

        let items = vec![sidebar_item(
            "video-display-symbolic",
            "Displays",
            true,
            "displays".to_owned(),
        )];
        let surface = narrow_win.managed_window(
            Key::of("narrow-escape-search"),
            WindowOptions::default(),
            Body::sidebar(
                sidebar([(sidebar_title("Devices"), items)]),
                Page::new(empty::<String>().expand()).title("Displays"),
            )
            .sidebar_search(search_entry(query, "Search", |text| text)),
            run,
            Rc::new(|| {}),
            style.corner_scale,
        );
        let mut root = crate::draw::drawn_in_style(surface.into_root(), &style, 420.0, 600.0);
        let mut focus = crate::focus::Focus::default();
        focus.keyboard(true);
        if focus_search {
            let (entry_node, _, _) =
                find_key(&root, Key::of("field")).expect("sidebar search entry");
            let entry_id = entry_node.sent.group.as_ref().expect("drawn entry").0;
            focus.focus_on(entry_id);
        }
        let mut typesetter = meridian_text::Typesetter::default();
        let escape = crate::Keystroke {
            keysym: crate::view::Keysym::Escape,
            plain: crate::view::Keysym::Escape,
            text: String::new(),
            modifiers,
            pressed: true,
            repeat: false,
            keycode: 0,
            latin_keysym: None,
        };
        let mut search_told = Vec::new();
        focus.key(&mut root, &escape, &mut typesetter, &mut search_told);
        let emitted_win = win_msgs.borrow().clone();
        (search_told, emitted_win)
    };

    // Non-empty query: first plain Escape clears the search without dismissing
    // the drawer, both when the search entry is focused and when unfocused.
    for focus_search in [false, true] {
        let (cleared, win_msgs) = press_escape("wifi", focus_search, Modifiers::default());
        assert_eq!(cleared, vec![String::new()]);
        assert!(
            win_msgs.is_empty(),
            "clearing non-empty sidebar search must not dismiss drawer (focused={focus_search}): {win_msgs:?}"
        );
    }

    // Modified Ctrl+Escape does not clear the search query.
    let (ctrl_cleared, _) = press_escape(
        "wifi",
        true,
        Modifiers {
            control: true,
            ..Modifiers::default()
        },
    );
    assert_eq!(ctrl_cleared, Vec::<String>::new());

    // Empty query: plain Escape dismisses the drawer even while search is focused.
    for focus_search in [false, true] {
        let (empty_cleared, dismissed) = press_escape("", focus_search, Modifiers::default());
        assert_eq!(empty_cleared, Vec::<String>::new());
        assert!(
            matches!(dismissed.as_slice(), [AppWindowMessage::SidebarAway]),
            "expected SidebarAway on empty search Escape (focused={focus_search}), got {dismissed:?}"
        );
    }
}

#[test]
fn scrolled_header_band_tints_from_page_background_and_adapts_hairline() {
    use meridian_style::{Choices, Scheme, Style};

    let _loop = meridian_loop::Loop::new().expect("loop");
    let run = noop_run();
    let mut win = AppWindow::on_run(None, About::default(), &run);
    win.update(AppWindowMessage::Sized(700.0, 600.0));

    let draw_with = |win: &AppWindow, style: &Style, bg: [f32; 4]| {
        let surface = win.managed_window(
            Key::of("custom-bg-header"),
            WindowOptions::default(),
            Body::page(
                Page::scrolled(empty::<()>().min_size(0.0, 1400.0))
                    .title("Terminal")
                    .background(bg),
            ),
            Rc::clone(&run),
            Rc::new(|| {}),
            style.corner_scale,
        );
        crate::draw::drawn_in_style(surface.into_root(), style, 700.0, 600.0)
    };

    let light_glass = Style::new(Choices {
        scheme: Scheme::Light,
        app: true,
        glass: true,
        glass_apps: true,
        glass_apps_clarity: 0.25,
        ..Choices::default()
    });
    let dark_bg = [0.1, 0.11, 0.13, 1.0];
    let _ = draw_with(&win, &light_glass, dark_bg);
    assert!(win.update_changed(AppWindowMessage::PageScrolled(
        "Terminal".to_owned(),
        crate::view::ScrollPastTop::plain(true),
    )));

    let root_glass = draw_with(&win, &light_glass, dark_bg);
    let (band, _, _) = find_key(&root_glass, Key::of("scrolled-header-band")).expect("header band");
    assert!(band.look.glass.is_some());
    let expected_fill = meridian_style::alpha(dark_bg, light_glass.app_header_glass().fill[3]);
    assert_eq!(band.look.fill, Some(expected_fill.into()));

    let (hairline, _, _) = find_key(band, Key::of("header-hairline")).expect("header hairline");
    let expected_ink =
        crate::window_buttons::contrast_ink_on(dark_bg, &light_glass).expect("contrasting ink");
    let expected_rim = meridian_style::alpha(expected_ink, meridian_style::LINE);
    assert_eq!(hairline.look.fill, Some(expected_rim.into()));

    let translucent_dark = [0.1, 0.11, 0.13, 0.8];
    let root_translucent = draw_with(&win, &light_glass, translucent_dark);
    let (band_translucent, _, _) =
        find_key(&root_translucent, Key::of("scrolled-header-band")).expect("translucent band");
    let expected_translucent =
        meridian_style::alpha(translucent_dark, light_glass.app_header_glass().fill[3]);
    assert_eq!(
        band_translucent.look.fill,
        Some(expected_translucent.into())
    );

    let light_solid = Style::new(Choices {
        scheme: Scheme::Light,
        app: true,
        glass: true,
        glass_apps: false,
        ..Choices::default()
    });
    let root_solid = draw_with(&win, &light_solid, translucent_dark);
    let (band_solid, _, _) =
        find_key(&root_solid, Key::of("scrolled-header-band")).expect("solid band");
    assert!(band_solid.look.glass.is_none());
    assert_eq!(band_solid.look.fill, Some(translucent_dark.into()));

    let dark_glass = Style::new(Choices {
        scheme: Scheme::Dark,
        app: true,
        glass: true,
        glass_apps: true,
        ..Choices::default()
    });
    let root_same_polarity = draw_with(&win, &dark_glass, dark_bg);
    let (band_dark, _, _) =
        find_key(&root_same_polarity, Key::of("scrolled-header-band")).expect("dark band");
    let (hairline_dark, _, _) =
        find_key(band_dark, Key::of("header-hairline")).expect("dark hairline");
    assert_eq!(hairline_dark.look.fill, Some(dark_glass.sidebar.rim.into()));
}

#[test]
fn under_toolbar_toolbar_hidden_collapses_pinned_and_sticky_clearance() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let win = AppWindow::on_run(None, About::default(), &noop_run());

    let build = |hidden: bool| {
        let page = Page::new(empty::<()>().expand().key("content"))
            .under_toolbar()
            .toolbar_hidden(hidden)
            .pinned(empty().min_size(0.0, 40.0).key("pinned"))
            .sticky_overlay(empty().min_size(0.0, 24.0).key("sticky"));
        let surface = win.managed_window(
            Key::of("under-hidden"),
            WindowOptions::default(),
            Body::page(page),
            noop_run(),
            Rc::new(|| {}),
            1.0,
        );
        drawn(surface.into_root(), 800.0, 600.0)
    };

    let hidden_root = build(true);
    let (_, _, pinned_y) = find_key(&hidden_root, Key::of("pinned")).expect("hidden pinned");
    let (_, _, sticky_y) = find_key(&hidden_root, Key::of("sticky")).expect("hidden sticky");
    assert!(
        pinned_y.abs() < 0.5,
        "under_toolbar with toolbar_hidden(true) must place pinned at y=0, got {pinned_y}"
    );
    assert!(
        sticky_y.abs() < 0.5,
        "under_toolbar with toolbar_hidden(true) must place sticky_overlay at y=0, got {sticky_y}"
    );

    let shown_root = build(false);
    let expected_top = toolbar_height(1.0);
    let (_, _, shown_pinned_y) = find_key(&shown_root, Key::of("pinned")).expect("shown pinned");
    let (_, _, shown_sticky_y) = find_key(&shown_root, Key::of("sticky")).expect("shown sticky");
    assert!(
        (shown_pinned_y - expected_top).abs() < 0.5,
        "visible toolbar must keep pinned below toolbar: {shown_pinned_y}"
    );
    assert!(
        (shown_sticky_y - expected_top).abs() < 0.5,
        "visible toolbar must keep sticky_overlay below toolbar: {shown_sticky_y}"
    );
}

#[test]
fn under_toolbar_scrolled_past_top_drives_header_band_and_survives_map() {
    use meridian_style::{Choices, Style};

    let _loop = meridian_loop::Loop::new().expect("loop");
    let run = noop_run();
    let mut win = AppWindow::on_run(None, About::default(), &run);
    win.update(AppWindowMessage::Sized(700.0, 600.0));
    let style = Style::new(Choices {
        app: true,
        glass: true,
        glass_apps: true,
        ..Choices::default()
    });

    let draw_override = |win: &AppWindow, past_top: bool| {
        let page = Page::new(empty::<u8>().expand())
            .under_toolbar()
            .title("Terminal")
            .scrolled_past_top(past_top)
            .map(|_| ());
        let surface = win.managed_window(
            Key::of("under-toolbar-override"),
            WindowOptions::default(),
            Body::page(page),
            Rc::clone(&run),
            Rc::new(|| {}),
            style.corner_scale,
        );
        crate::draw::drawn_in_style(surface.into_root(), &style, 700.0, 600.0)
    };

    let at_top = draw_override(&win, false);
    assert!(
        find_key(&at_top, Key::of("scrolled-header-band")).is_none(),
        "scrolled_past_top(false) must keep header band unmounted"
    );

    let past_top = draw_override(&win, true);
    let (band, _, _) = find_key(&past_top, Key::of("scrolled-header-band"))
        .expect("scrolled_past_top(true) must mount header band without a Scroll child");
    assert!(band.look.glass.is_some());

    // Explicit false overrides any recorded PageScrolled state.
    assert!(win.update_changed(AppWindowMessage::PageScrolled(
        "Terminal".to_owned(),
        crate::view::ScrollPastTop::plain(true),
    )));
    let suppressed = draw_override(&win, false);
    assert!(
        find_key(&suppressed, Key::of("scrolled-header-band")).is_none(),
        "scrolled_past_top(false) must override stored PageScrolled(true)"
    );
}

fn drain_page_scrolled(
    seen: &RefCell<Vec<AppWindowMessage>>,
    win: &mut AppWindow,
) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    for msg in seen.borrow_mut().drain(..) {
        if let AppWindowMessage::PageScrolled(title, past_top) = &msg {
            out.push((title.clone(), past_top.any()));
        }
        win.update(msg);
    }
    out
}

#[test]
fn under_toolbar_table_top_clearance_uses_unified_header_band_without_middle_hairline() {
    use meridian_style::{Choices, Style};

    let _loop = meridian_loop::Loop::new().expect("loop");
    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = Rc::clone(&seen);
    let run: Rc<dyn Fn(AppWindowMessage)> = Rc::new(move |msg| sink.borrow_mut().push(msg));
    let mut win = AppWindow::on_run(None, About::default(), &run);
    win.update(AppWindowMessage::Sized(700.0, 500.0));
    let style = Style::new(Choices {
        app: true,
        glass: true,
        glass_apps: true,
        ..Choices::default()
    });
    let clearance = toolbar_height(style.corner_scale);

    let draw_page = |win: &AppWindow| {
        let content = crate::table(
            [
                crate::TableColumn::<()>::new("Process"),
                crate::TableColumn::new("CPU").width(90.0).align(Align::End),
            ],
            40,
            |row, col| {
                label(if col == 0 {
                    format!("proc-{row}")
                } else {
                    format!("{row}%")
                })
            },
        )
        .top_clearance(clearance);
        let page = Page::new(content).title("Processes").under_toolbar();
        let surface = win.managed_window(
            Key::of("table-under-toolbar"),
            WindowOptions::default(),
            Body::page(page),
            Rc::clone(&run),
            Rc::new(|| {}),
            style.corner_scale,
        );
        crate::draw::drawn_in_style(surface.into_root(), &style, 700.0, 500.0)
    };

    let mut at_top = draw_page(&win);
    assert!(find_key(&at_top, Key::of("scrolled-header-band")).is_none());
    assert!(find_key(&at_top, Key::of("table-header-backdrop")).is_none());

    find_scroll_mut(&mut at_top).expect("table scroll").offset = 64.0;
    at_top.tell_laid_out(&mut Vec::new());
    let past_top = drain_page_scrolled(&seen, &mut win);
    assert!(past_top.contains(&("Processes".to_owned(), true)));

    let mut scrolled = draw_page(&win);
    assert!(
        find_key(&scrolled, Key::of("scrolled-header-band")).is_none(),
        "scrolled table with top_clearance must suppress toolbar scrolled-header-band at y={clearance}"
    );
    let (backdrop, _, backdrop_y) = find_key(&scrolled, Key::of("table-header-backdrop"))
        .expect("scrolled table page must mount unified table-header-backdrop");
    assert!(backdrop_y.abs() < 0.5 && backdrop.look.glass.is_some());
    assert!((backdrop.place.height - (clearance + 36.0)).abs() < 0.5);
    let (hairline, _, hairline_y) = find_key(&scrolled, Key::of("table-header-hairline"))
        .expect("single bottom hairline under column headers");
    assert!((hairline.place.height - 1.0).abs() < 0.05);
    assert!((hairline_y - (clearance + 36.0 - 1.0)).abs() < 0.5);

    find_scroll_mut(&mut scrolled).expect("table scroll").offset = 0.0;
    scrolled.tell_scroll_past_top(&mut Vec::new());
    let _ = drain_page_scrolled(&seen, &mut win);
    let back_at_top = draw_page(&win);
    assert!(find_key(&back_at_top, Key::of("table-header-backdrop")).is_none());
}

#[test]
fn under_toolbar_memoized_table_top_clearance_uses_unified_header_band() {
    use meridian_style::{Choices, Style};

    let _loop = meridian_loop::Loop::new().expect("loop");
    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = Rc::clone(&seen);
    let run: Rc<dyn Fn(AppWindowMessage)> = Rc::new(move |msg| sink.borrow_mut().push(msg));
    let mut win = AppWindow::on_run(None, About::default(), &run);
    win.update(AppWindowMessage::Sized(700.0, 500.0));
    let style = Style::new(Choices {
        app: true,
        glass: true,
        glass_apps: true,
        ..Choices::default()
    });
    let clearance = toolbar_height(style.corner_scale);

    let draw_page = |win: &AppWindow| {
        let content = crate::memo((40usize, clearance.to_bits()), |&(rows, bits)| {
            crate::table(
                [
                    crate::TableColumn::<()>::new("Name"),
                    crate::TableColumn::new("Size")
                        .width(90.0)
                        .align(Align::End),
                ],
                rows,
                |row, col| {
                    label(if col == 0 {
                        format!("item-{row}")
                    } else {
                        format!("{row} B")
                    })
                },
            )
            .top_clearance(f32::from_bits(bits))
            .into()
        });
        let page = Page::new(content).title("Files").under_toolbar();
        let surface = win.managed_window(
            Key::of("memo-table-under-toolbar"),
            WindowOptions::default(),
            Body::page(page),
            Rc::clone(&run),
            Rc::new(|| {}),
            style.corner_scale,
        );
        crate::draw::drawn_in_style(surface.into_root(), &style, 700.0, 500.0)
    };

    let mut at_top = draw_page(&win);
    assert!(find_key(&at_top, Key::of("scrolled-header-band")).is_none());
    assert!(
        find_key(&at_top, Key::of("table-header-backdrop")).is_none(),
        "memoized table at top must not show table-header-backdrop"
    );

    find_scroll_mut(&mut at_top).expect("table scroll").offset = 64.0;
    at_top.tell_laid_out(&mut Vec::new());
    let _ = drain_page_scrolled(&seen, &mut win);

    let mut scrolled = draw_page(&win);
    assert!(
        find_key(&scrolled, Key::of("scrolled-header-band")).is_none(),
        "scrolled memoized table must suppress toolbar scrolled-header-band"
    );
    let (backdrop, _, backdrop_y) = find_key(&scrolled, Key::of("table-header-backdrop"))
        .expect("scrolled memoized table must mount unified table-header-backdrop");
    assert!(backdrop_y.abs() < 0.5 && backdrop.look.glass.is_some());
    assert!((backdrop.place.height - (clearance + 36.0)).abs() < 0.5);

    find_scroll_mut(&mut scrolled).expect("table scroll").offset = 0.0;
    scrolled.tell_scroll_past_top(&mut Vec::new());
    let _ = drain_page_scrolled(&seen, &mut win);
    let back_at_top = draw_page(&win);
    assert!(find_key(&back_at_top, Key::of("table-header-backdrop")).is_none());

    // Explicit scrolled_past_top(true) still recognizes a memoized table band.
    let explicit_page = Page::new(crate::memo(
        (40usize, clearance.to_bits()),
        |&(rows, bits)| {
            crate::table(
                [
                    crate::TableColumn::<()>::new("Name"),
                    crate::TableColumn::new("Size").width(90.0),
                ],
                rows,
                |row, col| label(format!("{row}-{col}")),
            )
            .top_clearance(f32::from_bits(bits))
            .into()
        },
    ))
    .title("Files")
    .under_toolbar()
    .scrolled_past_top(true);
    let explicit_surface = win.managed_window(
        Key::of("memo-table-under-toolbar"),
        WindowOptions::default(),
        Body::page(explicit_page),
        Rc::clone(&run),
        Rc::new(|| {}),
        style.corner_scale,
    );
    let explicit_root =
        crate::draw::drawn_in_style(explicit_surface.into_root(), &style, 700.0, 500.0);
    assert!(find_key(&explicit_root, Key::of("scrolled-header-band")).is_none());
    assert!(find_key(&explicit_root, Key::of("table-header-backdrop")).is_some());
}

#[test]
fn mixed_split_page_offsets_table_header_backdrop_below_scrolled_toolbar() {
    use meridian_style::{Choices, Style};

    fn scroll_all<M>(node: &mut crate::tree::Node<M>, offset: f32) {
        if let crate::tree::Shown::Scroll(scrolled) = &mut node.shown {
            scrolled.offset = offset;
        }
        for child in &mut node.children {
            scroll_all(child, offset);
        }
    }

    let _loop = meridian_loop::Loop::new().expect("loop");
    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = Rc::clone(&seen);
    let run: Rc<dyn Fn(AppWindowMessage)> = Rc::new(move |msg| sink.borrow_mut().push(msg));
    let mut win = AppWindow::on_run(None, About::default(), &run);
    win.update(AppWindowMessage::Sized(900.0, 500.0));

    let style = Style::new(Choices {
        app: true,
        glass: true,
        glass_apps: true,
        ..Choices::default()
    });
    let clearance = toolbar_height(style.corner_scale);
    let draw_split = |win: &AppWindow| {
        let plain_pane = scroll(
            Axis::Down,
            crate::column((0..40).map(|i| label(format!("row {i}")).min_size(0.0, 32.0))),
        )
        .scroll_insets(clearance, 0.0)
        .expand();
        let table_pane = crate::memo((40usize, clearance.to_bits()), |&(rows, bits)| {
            crate::table([crate::TableColumn::<()>::new("Name")], rows, |row, _| {
                label(format!("item-{row}"))
            })
            .top_clearance(f32::from_bits(bits))
            .expand()
            .into()
        });
        let page = Page::new(crate::row![plain_pane, table_pane].expand())
            .title("Split")
            .under_toolbar();
        let surface = win.managed_window(
            Key::of("mixed-split-under-toolbar"),
            WindowOptions::default(),
            Body::page(page),
            Rc::clone(&run),
            Rc::new(|| {}),
            style.corner_scale,
        );
        crate::draw::drawn_in_style(surface.into_root(), &style, 900.0, 500.0)
    };

    let mut initial = draw_split(&win);
    scroll_all(&mut initial, 64.0);
    initial.tell_laid_out(&mut Vec::new());
    let _ = drain_page_scrolled(&seen, &mut win);

    let scrolled = draw_split(&win);
    let (toolbar_band, _, toolbar_y) = find_key(&scrolled, Key::of("scrolled-header-band"))
        .expect("plain scrolled pane mounts scrolled-header-band");
    assert!(toolbar_y.abs() < 0.5);
    assert!((toolbar_band.place.height - clearance).abs() < 0.5);

    let (table_backdrop, _, table_y) = find_key(&scrolled, Key::of("table-header-backdrop"))
        .expect("scrolled table pane mounts below-toolbar backdrop");
    assert!(
        (table_y - clearance).abs() < 0.5,
        "mixed split backdrop must start below toolbar ({clearance}), got y={table_y}"
    );
    assert!(
        (table_backdrop.place.height - 36.0).abs() < 0.5,
        "mixed split backdrop height must cover header row only (36), got {}",
        table_backdrop.place.height
    );
}

#[test]
fn under_toolbar_code_editor_scroll_mounts_scrolled_header_band() {
    use meridian_style::{Choices, Style};

    fn find_editor_mut<M>(
        node: &mut crate::tree::Node<M>,
    ) -> Option<(
        &mut crate::code_editor::CodeEditorNode<M>,
        crate::tree::Place,
    )> {
        let place = node.place;
        if let crate::tree::Shown::CodeEditor(editor) = &mut node.shown {
            return Some((editor, place));
        }
        node.children.iter_mut().find_map(find_editor_mut)
    }

    let _loop = meridian_loop::Loop::new().expect("loop");
    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = Rc::clone(&seen);
    let run: Rc<dyn Fn(AppWindowMessage)> = Rc::new(move |msg| sink.borrow_mut().push(msg));
    let mut win = AppWindow::on_run(None, About::default(), &run);
    win.update(AppWindowMessage::Sized(700.0, 500.0));

    let style = Style::new(Choices {
        app: true,
        glass: true,
        glass_apps: true,
        ..Choices::default()
    });
    let clearance = toolbar_height(style.corner_scale);
    let text = (0..80)
        .map(|i| format!("let line_{i} = {i};"))
        .collect::<Vec<_>>()
        .join("\n");
    let handle = crate::CodeEditorHandle::from_str(&text);

    let draw_page = |win: &AppWindow| {
        let page = Page::new(
            crate::code_editor::<()>(&handle)
                .scroll_insets(clearance, 0.0)
                .expand(),
        )
        .title("Editor")
        .under_toolbar();
        let surface = win.managed_window(
            Key::of("editor-under-toolbar"),
            WindowOptions::default(),
            Body::page(page),
            Rc::clone(&run),
            Rc::new(|| {}),
            style.corner_scale,
        );
        crate::draw::drawn_in_style(surface.into_root(), &style, 700.0, 500.0)
    };

    let mut at_top = draw_page(&win);
    assert!(
        find_key(&at_top, Key::of("scrolled-header-band")).is_none(),
        "unscrolled code editor must not mount scrolled-header-band"
    );

    let (editor, place) = find_editor_mut(&mut at_top).expect("code editor node");
    assert!(editor.scroll_by_y(48.0, place, &mut Vec::new()));
    at_top.tell_scroll_past_top(&mut Vec::new());

    let msgs: Vec<_> = seen
        .borrow_mut()
        .drain(..)
        .filter(|msg| matches!(msg, AppWindowMessage::PageScrolled(..)))
        .collect();
    assert!(
        msgs.iter().any(|msg| {
            matches!(msg, AppWindowMessage::PageScrolled(title, state) if title == "Editor" && state.plain)
        }),
        "scrolling CodeEditor past 0.5 must report PageScrolled(true): {msgs:?}"
    );
    for msg in msgs {
        win.update(msg);
    }

    let mut scrolled = draw_page(&win);
    assert!(
        find_key(&scrolled, Key::of("scrolled-header-band")).is_some(),
        "scrolled CodeEditor under_toolbar must mount scrolled-header-band"
    );

    let (editor, place) = find_editor_mut(&mut scrolled).expect("code editor node");
    assert!(editor.set_scroll_xy((0.0, 0.0), place, &mut Vec::new()));
    scrolled.tell_scroll_past_top(&mut Vec::new());
    for msg in seen.borrow_mut().drain(..) {
        win.update(msg);
    }
    let back_at_top = draw_page(&win);
    assert!(
        find_key(&back_at_top, Key::of("scrolled-header-band")).is_none(),
        "scrolling CodeEditor back to top must unmount scrolled-header-band"
    );
}

#[test]
fn keyed_scrolled_page_preserves_scroll_and_focused_entry_across_live_title_edits() {
    struct LiveTitleApp {
        title: String,
        keyed: bool,
    }

    #[derive(Clone)]
    enum Msg {
        Title(String),
    }

    impl crate::App for LiveTitleApp {
        type Message = Msg;

        fn update(&mut self, msg: Msg) {
            match msg {
                Msg::Title(text) => self.title = text,
            }
        }

        fn body(&self, _: &crate::Context) -> Body<Msg> {
            let content = crate::column![
                crate::entry(&self.title)
                    .on_input(Msg::Title)
                    .focus_on_show()
                    .key("title-entry"),
                empty().min_size(0.0, 1400.0),
            ];
            let mut page = Page::scrolled(content).title(self.title.clone());
            if self.keyed {
                page = page.key("note-1");
            }
            Body::page(page)
        }
    }

    let mut driver = crate::testing::AppDriver::with_size(600.0, 400.0, |_| LiveTitleApp {
        title: "A".to_owned(),
        keyed: true,
    });
    driver.scroll(160.0);
    let scrolled_before = crate::draw::find_scroll(driver.primary_root())
        .expect("page scroll")
        .offset;
    assert!(
        scrolled_before > 100.0,
        "page should scroll down before live title edits: {scrolled_before}"
    );

    // focus_on_show selects the initial text once; typing two letters in sequence
    // must keep both characters instead of remounting and re-selecting after the first.
    driver.shortcut("x");
    driver.shortcut("y");
    assert_eq!(
        driver.with(|app| app.title.clone()),
        "xy",
        "keyed Page::scrolled must not remount focused Entry on live title updates"
    );
    let scrolled_after = crate::draw::find_scroll(driver.primary_root())
        .expect("page scroll")
        .offset;
    assert!(
        (scrolled_after - scrolled_before).abs() < 1.0,
        "keyed Page::scrolled must preserve scroll offset across live title updates: {scrolled_before} -> {scrolled_after}"
    );

    let mut unkeyed = crate::testing::AppDriver::with_size(600.0, 400.0, |_| LiveTitleApp {
        title: "First".to_owned(),
        keyed: false,
    });
    unkeyed.scroll(160.0);
    assert!(
        crate::draw::find_scroll(unkeyed.primary_root())
            .expect("unkeyed scroll")
            .offset
            > 100.0
    );
    unkeyed.send(Msg::Title("Second".to_owned()));
    assert!(
        crate::draw::find_scroll(unkeyed.primary_root())
            .expect("unkeyed scroll")
            .offset
            < 1.0,
        "unkeyed Page::scrolled keeps separate scroll state per title"
    );
}

fn collect_adaptive_glass<M>(
    node: &crate::tree::Node<M>,
    out: &mut Vec<meridian_canvas::Contrast>,
) {
    if let Some(glass) = node.look.glass
        && glass.contrast.is_adaptive()
    {
        out.push(glass.contrast);
    }
    for child in &node.children {
        if node.shown.shows(child) {
            collect_adaptive_glass(child, out);
        }
    }
}

fn assert_standard_page_scheme_anchored(
    scheme: meridian_style::Scheme,
    base: &meridian_style::Style,
    flipped: &meridian_style::Style,
    scrolled: bool,
) {
    use meridian_canvas::Contrast;
    use meridian_style::{Scheme, Tier};

    let expected_contrast = if scheme == Scheme::Dark {
        Contrast::Dark
    } else {
        Contrast::Light
    };
    let expected_ink = base.app_glass_surface(Tier::Bar).foreground;
    let win = AppWindow::on_run(None, About::default(), &noop_run());
    let body = Body::sidebar(
        crate::column![crate::list_row("Home")],
        Page::scrolled(empty().min_size(0.0, 1200.0))
            .title("Documents")
            .scrolled_past_top(scrolled)
            .action(crate::button("New").key("new-action"))
            .bottom_bar(crate::navigation::pill(
                crate::label("Status"),
                crate::view::Insets::x(10.0),
            )),
    )
    .sidebar_search(crate::search_entry("", "Search", |_| ()));
    let surface = win.managed_window(
        Key::of("main"),
        WindowOptions::default(),
        body,
        noop_run(),
        Rc::new(|| {}),
        1.0,
    );
    let root = crate::draw::drawn_in_style(surface.into_root(), flipped, 900.0, 640.0);

    let mut adaptive = Vec::new();
    collect_adaptive_glass(&root, &mut adaptive);
    assert!(
        adaptive.is_empty(),
        "{scheme:?} scrolled={scrolled}: standard AppWindow must emit zero adaptive glass panes, got {adaptive:?}"
    );
    assert_eq!(
        crate::app::active_glass_bounds(&root, (900, 640)),
        None,
        "{scheme:?} scrolled={scrolled}: standard AppWindow must not arm a backdrop gauge"
    );

    for key_name in [
        "title",
        "actions",
        "sidebar-search",
        "window-close-symbolic",
    ] {
        let (node, _, _) = find_key(&root, Key::of(key_name))
            .unwrap_or_else(|| panic!("{scheme:?} missing {key_name}"));
        let glass = node
            .look
            .glass
            .unwrap_or_else(|| panic!("{scheme:?} {key_name} must keep crystal glass"));
        assert_eq!(
            glass.frost, 3,
            "{scheme:?} scrolled={scrolled} {key_name} must use app Tier::Bar frost=3"
        );
        assert_eq!(
            glass.contrast, expected_contrast,
            "{scheme:?} scrolled={scrolled} {key_name} must be scheme-anchored"
        );
        if key_name != "window-close-symbolic" {
            assert_eq!(
                node.look.foreground,
                Some(expected_ink.into()),
                "{scheme:?} scrolled={scrolled} {key_name} must keep scheme glass ink"
            );
        }
    }
}

fn assert_custom_background_page_anchored(
    scheme: meridian_style::Scheme,
    flipped: &meridian_style::Style,
    bg: meridian_style::Color,
    expected_contrast: meridian_canvas::Contrast,
    expected_ink: meridian_style::Color,
) {
    let media_win = AppWindow::on_run(None, About::default(), &noop_run());
    let media_body = Body::page(
        Page::new(empty::<()>().expand())
            .background(bg)
            .under_toolbar()
            .title("Photo")
            .action(crate::button("Zoom").key("zoom"))
            .over([
                crate::navigation::floating_circle(crate::label("100%"), 44.0)
                    .align(Align::End, Align::End)
                    .key("zoom-hud"),
            ]),
    );
    let media_surface = media_win.managed_window(
        Key::of("main"),
        WindowOptions::default(),
        media_body,
        noop_run(),
        Rc::new(|| {}),
        1.0,
    );
    let media_root = crate::draw::drawn_in_style(media_surface.into_root(), flipped, 900.0, 640.0);
    for key_name in ["title", "actions", "zoom-hud", "window-close-symbolic"] {
        let (node, _, _) = find_key(&media_root, Key::of(key_name))
            .unwrap_or_else(|| panic!("{scheme:?} media stage missing {key_name}"));
        let glass = node
            .look
            .glass
            .unwrap_or_else(|| panic!("{scheme:?} media stage {key_name} glass"));
        assert_eq!(glass.frost, 3, "{scheme:?} media stage {key_name} frost");
        assert_eq!(
            glass.contrast, expected_contrast,
            "{scheme:?} media stage {key_name} must anchor to custom background luminance"
        );
        if key_name != "window-close-symbolic" {
            assert_eq!(
                node.look.foreground,
                Some(expected_ink.into()),
                "{scheme:?} media stage {key_name} must match background luminance ink"
            );
        }
    }
    assert_eq!(
        crate::app::active_glass_bounds(&media_root, (900, 640)),
        None,
        "{scheme:?} custom-background page must not arm a backdrop gauge"
    );
}

#[test]
fn app_page_chrome_anchors_to_scheme_or_custom_background_luminance() {
    use meridian_canvas::Contrast;
    use meridian_style::{Choices, DARK_GLASS_INK, LIGHT_GLASS_INK, Scheme, Style, Tier};

    let _loop = meridian_loop::Loop::new().expect("loop");

    for scheme in [Scheme::Light, Scheme::Dark] {
        let base = Style::new(Choices {
            scheme,
            app: true,
            glass: true,
            glass_apps: true,
            shadows: true,
            colored_window_buttons: false,
            ..Default::default()
        });
        let flipped = base.for_glass_polarity(!base.glass_dark_ink());
        let expected_scheme_contrast = if scheme == Scheme::Dark {
            Contrast::Dark
        } else {
            Contrast::Light
        };
        let expected_scheme_ink = base.app_glass_surface(Tier::Bar).foreground;

        for scrolled in [false, true] {
            assert_standard_page_scheme_anchored(scheme, &base, &flipped, scrolled);
        }

        let touch_bar = crate::focus::build_touch_bar_view::<()>(&[
            crate::focus::TextAction::Copy,
            crate::focus::TextAction::Paste,
        ])
        .styled_in(&flipped);
        let touch_glass = touch_bar.look.glass.expect("touch bar glass");
        assert_eq!(touch_glass.frost, 3);
        assert_eq!(touch_glass.contrast, expected_scheme_contrast);
        assert_eq!(touch_bar.look.foreground, Some(expected_scheme_ink.into()));

        // Dark custom background locks to Contrast::Dark + DARK_GLASS_INK in both schemes.
        assert_custom_background_page_anchored(
            scheme,
            &flipped,
            [0.0, 0.0, 0.0, 1.0],
            Contrast::Dark,
            DARK_GLASS_INK,
        );
        // Light custom background locks to Contrast::Light + LIGHT_GLASS_INK in both schemes.
        assert_custom_background_page_anchored(
            scheme,
            &flipped,
            [1.0, 1.0, 1.0, 1.0],
            Contrast::Light,
            LIGHT_GLASS_INK,
        );
        // Transparent custom background falls back to scheme-anchored polarity.
        assert_custom_background_page_anchored(
            scheme,
            &flipped,
            [0.0, 0.0, 0.0, 0.0],
            expected_scheme_contrast,
            expected_scheme_ink,
        );
    }
}
