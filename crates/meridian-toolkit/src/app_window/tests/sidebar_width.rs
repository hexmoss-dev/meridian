use std::rc::Rc;

use meridian_canvas::{Channel, Edit};
use meridian_style::{Choices, Density, Style};
use meridian_text::Typesetter;

use super::{find_key, noop_run};
use crate::{
    WidgetLayout,
    about::About,
    app_window::{AppWindow, AppWindowMessage, Body, Page, SIDEBAR_LEAST},
    draw::{DrawMode, Ids, Pace, drawn, drawn_with_mode},
    navigation::empty_state,
    preferences::{SIDEBAR_ITEM_SIDES, sidebar, sidebar_item, sidebar_title},
    rows::search_entry,
    surface::WindowOptions,
    tree::{Node, Place, SIDEBAR_SHRINK_DEADBAND, Shown},
    view::{Align, Insets, Key, View, Widget, empty, label, lazy_grid, lazy_list},
};

fn build_sidebar_view(win: &AppWindow, body: Body<()>, style: &Style) -> View<()> {
    win.managed_window(
        Key::of("main"),
        WindowOptions::default(),
        body,
        noop_run(),
        Rc::new(|| {}),
        1.0,
    )
    .into_root()
    .styled_in(style)
}

fn allocate_at(root: &mut Node<()>, width: f32, height: f32, typesetter: &mut Typesetter) {
    root.allocate_root(
        Place {
            x: 0.0,
            y: 0.0,
            width,
            height,
        },
        typesetter,
    );
}

fn find_sidebar_panel(node: &Node<()>) -> Option<&Node<()>> {
    if matches!(node.shown, Shown::SidePanel(_))
        && let Some(panel) = node.children.last()
        && panel.key == Some(Key::of("sidebar"))
    {
        return Some(panel);
    }
    node.children.iter().find_map(find_sidebar_panel)
}

fn sidebar_width(root: &Node<()>) -> f32 {
    find_sidebar_panel(root).expect("sidebar panel").place.width
}

fn nav_sidebar(section: &str, labels: &[&str]) -> View<()> {
    let items: Vec<View<()>> = labels
        .iter()
        .enumerate()
        .map(|(at, &name)| sidebar_item("folder-symbolic", name, at == 0, ()).key(("row", at)))
        .collect();
    sidebar([(sidebar_title(section), items)]).into()
}

fn fixed_row_sidebar(row_width: f32, key: &'static str) -> View<()> {
    crate::column![empty::<()>().min_size(row_width, 32.0)]
        .key(key)
        .into()
}

#[test]
fn default_sidebar_fits_content_while_list_and_proportional_opt_out_stay_proportional() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let style = Style::new(Choices::default());
    let mut win = AppWindow::on_run(None, About::default(), &noop_run());
    win.update(AppWindowMessage::Sized(1200.0, 600.0));

    // Short navigation items clamp down to SIDEBAR_LEAST (200 px) instead of window_cap (280 px).
    let short_root = drawn(
        build_sidebar_view(
            &win,
            Body::sidebar(
                nav_sidebar("Places", &["Home", "Docs"]),
                Page::new(empty().expand()),
            ),
            &style,
        ),
        1200.0,
        600.0,
    );
    assert!(
        (sidebar_width(&short_root) - SIDEBAR_LEAST).abs() < 0.5,
        "short Body::sidebar must stay at min 200 px, got {}",
        sidebar_width(&short_root)
    );

    // Medium content (236 px) fits snugly between min (200) and window_cap (280).
    let medium_root = drawn(
        build_sidebar_view(
            &win,
            Body::sidebar(fixed_row_sidebar(236.0, "nav"), Page::new(empty().expand())),
            &style,
        ),
        1200.0,
        600.0,
    );
    assert!(
        (sidebar_width(&medium_root) - 236.0).abs() < 0.5,
        "Body::sidebar must settle to needed width 236 px, got {}",
        sidebar_width(&medium_root)
    );

    // Body::sidebar_proportional() opts out and stays at window_cap (280 px).
    let prop_root = drawn(
        build_sidebar_view(
            &win,
            Body::sidebar(
                nav_sidebar("Places", &["Home", "Docs"]),
                Page::new(empty().expand()),
            )
            .sidebar_proportional(),
            &style,
        ),
        1200.0,
        600.0,
    );
    assert!(
        (sidebar_width(&prop_root) - 280.0).abs() < 0.5,
        "Body::sidebar_proportional() must keep proportional window_cap 280 px, got {}",
        sidebar_width(&prop_root)
    );

    // Body::list stays strictly proportional (0.30 * 1200 = 360 px).
    let list_root = drawn(
        build_sidebar_view(
            &win,
            Body::list(
                nav_sidebar("Threads", &["Inbox"]),
                Some(Page::new(empty().expand())),
                (),
            ),
            &style,
        ),
        1200.0,
        600.0,
    );
    let (list_panel, _, _) = find_key(&list_root, Key::of("list-panel")).expect("list-panel");
    assert!(
        (list_panel.place.width - 360.0).abs() < 0.5,
        "Body::list must remain proportional at 360 px, got {}",
        list_panel.place.width
    );
}

#[test]
fn structural_guards_skip_lazy_lists_and_ignore_empty_state() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let style = Style::new(Choices::default());
    let mut win = AppWindow::on_run(None, About::default(), &noop_run());
    win.update(AppWindowMessage::Sized(1200.0, 600.0));

    let lazy_list_root = drawn(
        build_sidebar_view(
            &win,
            Body::sidebar(
                lazy_list(20, 32.0, |_| label("Row")).expand(),
                Page::new(empty().expand()),
            ),
            &style,
        ),
        1200.0,
        600.0,
    );
    assert!(
        (sidebar_width(&lazy_list_root) - 280.0).abs() < 0.5,
        "LazyList sidebar must fall back to window_cap 280 px, got {}",
        sidebar_width(&lazy_list_root)
    );

    let lazy_grid_root = drawn(
        build_sidebar_view(
            &win,
            Body::sidebar(
                lazy_grid(12, 2, (48.0, 48.0), |_| empty()).expand(),
                Page::new(empty().expand()),
            ),
            &style,
        ),
        1200.0,
        600.0,
    );
    assert!(
        (sidebar_width(&lazy_grid_root) - 280.0).abs() < 0.5,
        "LazyGrid sidebar must fall back to window_cap 280 px, got {}",
        sidebar_width(&lazy_grid_root)
    );

    let empty_root = drawn(
        build_sidebar_view(
            &win,
            Body::sidebar(
                empty_state("edit-find-symbolic", "No results")
                    .description("Try a different search term."),
                Page::new(empty().expand()),
            ),
            &style,
        ),
        1200.0,
        600.0,
    );
    assert!(
        (sidebar_width(&empty_root) - SIDEBAR_LEAST).abs() < 0.5,
        "empty_state must not inflate sidebar width, got {}",
        sidebar_width(&empty_root)
    );
}

#[test]
fn sidebar_search_freezes_sidebar_width_while_focused_or_non_empty() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let style = Style::new(Choices::default());
    let mut win = AppWindow::on_run(None, About::default(), &noop_run());
    win.update(AppWindowMessage::Sized(1200.0, 600.0));
    let mut typesetter = Typesetter::default();

    let build_searchable = |win: &AppWindow, query: &str, rows_view: View<()>| {
        build_sidebar_view(
            win,
            Body::sidebar(rows_view, Page::new(empty().expand())).sidebar_search(search_entry(
                query,
                "Search",
                |_| (),
            )),
            &style,
        )
    };
    let mut root = Node::new(build_searchable(
        &win,
        "",
        fixed_row_sidebar(248.0, "pages"),
    ));
    allocate_at(&mut root, 1200.0, 600.0, &mut typesetter);
    assert!((sidebar_width(&root) - 248.0).abs() < 0.5);

    let mut gone = Vec::new();
    root.update(
        build_searchable(
            &win,
            "zzz",
            empty_state("edit-find-symbolic", "No results")
                .key("found")
                .into(),
        ),
        &mut gone,
    );
    allocate_at(&mut root, 1200.0, 600.0, &mut typesetter);
    assert!(
        (sidebar_width(&root) - 248.0).abs() < 0.5,
        "non-empty sidebar_search must freeze width at 248 px, got {}",
        sidebar_width(&root)
    );

    root.update(
        build_searchable(&win, "net", fixed_row_sidebar(280.0, "found")),
        &mut gone,
    );
    allocate_at(&mut root, 1300.0, 600.0, &mut typesetter);
    assert!(
        (sidebar_width(&root) - 248.0).abs() < 0.5,
        "non-empty sidebar_search must not widen on window drag, got {}",
        sidebar_width(&root)
    );

    root.update(
        build_searchable(&win, "", fixed_row_sidebar(160.0, "pages")),
        &mut gone,
    );
    mark_key_focused(&mut root, Key::of("sidebar-search"), true);
    allocate_at(&mut root, 1300.0, 600.0, &mut typesetter);
    assert!(
        (sidebar_width(&root) - 248.0).abs() < 0.5,
        "focused empty sidebar_search must freeze width at 248 px, got {}",
        sidebar_width(&root)
    );

    mark_key_focused(&mut root, Key::of("sidebar-search"), false);
    allocate_at(&mut root, 1300.0, 600.0, &mut typesetter);
    assert!(
        (sidebar_width(&root) - SIDEBAR_LEAST).abs() < 0.5,
        "clearing and unfocusing sidebar_search must unfreeze spring-back to 200 px, got {}",
        sidebar_width(&root)
    );
}

fn mark_key_focused<M>(node: &mut Node<M>, target: Key, focused: bool) {
    if node.key == Some(target) {
        node.touched.focused = focused;
        node.touched.holds_focus = focused;
    }
    for child in &mut node.children {
        mark_key_focused(child, target, focused);
    }
}

#[test]
fn stationary_additions_hold_steady_widening_ramps_1_to_1_and_narrowing_never_widens() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let style = Style::new(Choices::default());
    let mut win = AppWindow::on_run(None, About::default(), &noop_run());
    win.update(AppWindowMessage::Sized(1000.0, 600.0));
    let mut typesetter = Typesetter::default();
    let mut gone = Vec::new();

    // Start at 1000 px (window_cap = 250) with short items -> settles at 200 px.
    let mut root = Node::new(build_sidebar_view(
        &win,
        Body::sidebar(fixed_row_sidebar(180.0, "nav"), Page::new(empty().expand())),
        &style,
    ));
    allocate_at(&mut root, 1000.0, 600.0, &mut typesetter);
    assert!((sidebar_width(&root) - 200.0).abs() < 0.5);

    // Dynamic addition (e.g. long USB drive mounted -> needed = 272 px) at stationary 1000 px:
    // strictly stationary (0 px widening).
    root.update(
        build_sidebar_view(
            &win,
            Body::sidebar(fixed_row_sidebar(272.0, "nav"), Page::new(empty().expand())),
            &style,
        ),
        &mut gone,
    );
    allocate_at(&mut root, 1000.0, 600.0, &mut typesetter);
    assert!(
        (sidebar_width(&root) - 200.0).abs() < 0.5,
        "dynamic addition at stationary width must cause 0 px shift, got {}",
        sidebar_width(&root)
    );

    // Narrowing 1000 -> 960 never widens even though needed (272) > current (200).
    allocate_at(&mut root, 960.0, 600.0, &mut typesetter);
    assert!(
        (sidebar_width(&root) - 200.0).abs() < 0.5,
        "narrowing must never widen sidebar, got {}",
        sidebar_width(&root)
    );

    // Active widening +1 px (960 -> 961) ramps smoothly 1:1 (200 -> 201, zero jump).
    allocate_at(&mut root, 961.0, 600.0, &mut typesetter);
    assert!(
        (sidebar_width(&root) - 201.0).abs() < 0.5,
        "+1 px drag must grow sidebar by +1 px (201), got {}",
        sidebar_width(&root)
    );

    // Active widening +15 px (961 -> 976) ramps 1:1 (201 -> 216).
    allocate_at(&mut root, 976.0, 600.0, &mut typesetter);
    assert!(
        (sidebar_width(&root) - 216.0).abs() < 0.5,
        "+15 px drag must grow sidebar to 216 px, got {}",
        sidebar_width(&root)
    );

    // Widening to 1400 px caps at needed (272 px), never growing to window_cap (280 px).
    allocate_at(&mut root, 1400.0, 600.0, &mut typesetter);
    assert!(
        (sidebar_width(&root) - 272.0).abs() < 0.5,
        "widening must stop at needed width 272 px, got {}",
        sidebar_width(&root)
    );

    // Narrowing 1400 -> 900 (window_cap = 225) clamps smoothly to window_cap down to min.
    allocate_at(&mut root, 900.0, 600.0, &mut typesetter);
    assert!(
        (sidebar_width(&root) - 225.0).abs() < 0.5,
        "narrowing must clamp to window_cap 225 px, got {}",
        sidebar_width(&root)
    );
    allocate_at(&mut root, 700.0, 600.0, &mut typesetter);
    assert!(
        (sidebar_width(&root) - SIDEBAR_LEAST).abs() < 0.5,
        "narrowing past min must clamp at 200 px, got {}",
        sidebar_width(&root)
    );
}

#[test]
fn startup_settles_on_first_populated_layout_and_on_font_density_or_key_changes() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let style = Style::new(Choices::default());
    let mut win = AppWindow::on_run(None, About::default(), &noop_run());
    win.update(AppWindowMessage::Sized(1200.0, 600.0));
    let mut typesetter = Typesetter::default();
    let mut gone = Vec::new();

    // Frame 1 starts with empty_state (unpopulated) -> stays at min (200) without latching settled.
    let mut root = Node::new(build_sidebar_view(
        &win,
        Body::sidebar(
            empty_state("folder-symbolic", "Loading"),
            Page::new(empty().expand()),
        ),
        &style,
    ));
    allocate_at(&mut root, 1200.0, 600.0, &mut typesetter);
    assert!((sidebar_width(&root) - SIDEBAR_LEAST).abs() < 0.5);

    // Frame 2 populates with a 244 px sidebar -> settles immediately to 244 px on startup.
    root.update(
        build_sidebar_view(
            &win,
            Body::sidebar(
                fixed_row_sidebar(244.0, "nav-a"),
                Page::new(empty().expand()),
            ),
            &style,
        ),
        &mut gone,
    );
    allocate_at(&mut root, 1200.0, 600.0, &mut typesetter);
    assert!(
        (sidebar_width(&root) - 244.0).abs() < 0.5,
        "first populated layout must settle to 244 px, got {}",
        sidebar_width(&root)
    );

    // Structural key change ("nav-a" -> "nav-b") re-settles directly even at stationary width.
    root.update(
        build_sidebar_view(
            &win,
            Body::sidebar(
                fixed_row_sidebar(264.0, "nav-b"),
                Page::new(empty().expand()),
            ),
            &style,
        ),
        &mut gone,
    );
    allocate_at(&mut root, 1200.0, 600.0, &mut typesetter);
    assert!(
        (sidebar_width(&root) - 264.0).abs() < 0.5,
        "structural key change must re-settle to 264 px, got {}",
        sidebar_width(&root)
    );

    // Font-scale change re-settles cleanly on real text labels.
    let text_view = |win: &AppWindow| {
        build_sidebar_view(
            win,
            Body::sidebar(
                nav_sidebar("System", &["Power & Battery", "Keyboard & Input Sources"]),
                Page::new(empty().expand()),
            ),
            &style,
        )
    };
    let mut text_root = Node::new(text_view(&win));
    typesetter.follow_session("", 1.0);
    allocate_at(&mut text_root, 1200.0, 600.0, &mut typesetter);
    let at_1x = sidebar_width(&text_root);

    typesetter.follow_session("", 1.5);
    text_root.retypeset();
    allocate_at(&mut text_root, 1200.0, 600.0, &mut typesetter);
    let at_1_5x = sidebar_width(&text_root);
    assert!(
        at_1_5x > at_1x,
        "font-scale increase must re-settle sidebar wider ({at_1x} -> {at_1_5x})"
    );

    typesetter.follow_session("", 1.0);
    crate::density::with_density(Density::Compact, || {
        let mut dens_root = Node::new(build_sidebar_view(
            &win,
            Body::sidebar(fixed_row_sidebar(212.0, "nav"), Page::new(empty().expand())),
            &style,
        ));
        allocate_at(&mut dens_root, 1200.0, 600.0, &mut typesetter);
        assert!((sidebar_width(&dens_root) - 212.0).abs() < 0.5);

        // Stationary addition holds at 212 px.
        dens_root.update(
            build_sidebar_view(
                &win,
                Body::sidebar(fixed_row_sidebar(260.0, "nav"), Page::new(empty().expand())),
                &style,
            ),
            &mut gone,
        );
        allocate_at(&mut dens_root, 1200.0, 600.0, &mut typesetter);
        assert!((sidebar_width(&dens_root) - 212.0).abs() < 0.5);

        // Switching to Density::Comfortable triggers env_changed -> settles directly to 260 px.
        crate::density::with_density(Density::Comfortable, || {
            allocate_at(&mut dens_root, 1200.0, 600.0, &mut typesetter);
            assert!(
                (sidebar_width(&dens_root) - 260.0).abs() < 0.5,
                "density change must re-settle sidebar to 260 px, got {}",
                sidebar_width(&dens_root)
            );
        });
    });
}

#[test]
fn dynamic_removal_springs_back_past_16px_deadband_and_snaps_under_reduced_motion() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let style = Style::new(Choices::default());
    let mut win = AppWindow::on_run(None, About::default(), &noop_run());
    win.update(AppWindowMessage::Sized(1200.0, 600.0));

    let run_case = |reduced: bool| -> (f32, f32, Vec<Edit>) {
        let mut typesetter = Typesetter::default();
        let mut ids = Ids::default();
        let mut gone = Vec::new();
        let mode = DrawMode {
            pace: Pace {
                speed: 1.0,
                reduced,
                ..Pace::default()
            },
            ..DrawMode::default()
        };

        let make = |row_w: f32| {
            build_sidebar_view(
                &win,
                Body::sidebar(fixed_row_sidebar(row_w, "nav"), Page::new(empty().expand())),
                &style,
            )
        };

        let mut root = Node::new(make(270.0));
        allocate_at(&mut root, 1200.0, 600.0, &mut typesetter);
        drawn_with_mode(
            &mut root,
            &mut typesetter,
            &mut ids,
            &mut Vec::new(),
            mode,
            false,
        );
        assert!((sidebar_width(&root) - 270.0).abs() < 0.5);

        // Small removal within the 16 px deadband (e.g. 12 px eject button -> spinner swap):
        // must stay strictly stationary at 270 px.
        let within_deadband = 270.0 - (SIDEBAR_SHRINK_DEADBAND - 4.0);
        root.update(make(within_deadband), &mut gone);
        allocate_at(&mut root, 1200.0, 600.0, &mut typesetter);
        let mut small_edits = Vec::new();
        drawn_with_mode(
            &mut root,
            &mut typesetter,
            &mut ids,
            &mut small_edits,
            mode,
            false,
        );
        let after_small = sidebar_width(&root);

        // Dynamic removal dropping > 16 px deadband (270 -> 200 px): springs back smoothly.
        root.update(make(180.0), &mut gone);
        allocate_at(&mut root, 1200.0, 600.0, &mut typesetter);
        let mut shrink_edits = Vec::new();
        drawn_with_mode(
            &mut root,
            &mut typesetter,
            &mut ids,
            &mut shrink_edits,
            mode,
            false,
        );
        (after_small, sidebar_width(&root), shrink_edits)
    };

    let (small_normal, shrunk_normal, normal_edits) = run_case(false);
    assert!(
        (small_normal - 270.0).abs() < 0.5,
        "12 px swap inside 16 px deadband must hold steady at 270 px, got {small_normal}"
    );
    assert!(
        (shrunk_normal - SIDEBAR_LEAST).abs() < 0.5,
        "removal > 16 px must shrink sidebar back to 200 px, got {shrunk_normal}"
    );
    assert!(
        normal_edits.iter().any(|edit| matches!(
            edit,
            Edit::Animate(anim) if matches!(anim.channel, Channel::Translation | Channel::Bounds)
        )),
        "spring-back removal must emit Spring::SWIFT spatial glide under normal motion"
    );

    let (_, shrunk_reduced, reduced_edits) = run_case(true);
    assert!(
        (shrunk_reduced - SIDEBAR_LEAST).abs() < 0.5,
        "reduced motion must still shrink sidebar to 200 px, got {shrunk_reduced}"
    );
    assert!(
        !reduced_edits.iter().any(|edit| matches!(
            edit,
            Edit::Animate(anim) if matches!(anim.channel, Channel::Translation | Channel::Bounds)
        )),
        "reduced motion must snap spring-back immediately without spatial animations: {reduced_edits:?}"
    );
}

#[test]
fn narrow_drawer_info_docks_slide_offset_and_sidebar_title_padding_match_spec() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let style = Style::new(Choices::default());

    // Narrow modal drawer (< 600 px) uses fixed floating_panel_width(window_cap) without
    // dynamic content fitting.
    let mut narrow_win = AppWindow::on_run(None, About::default(), &noop_run());
    narrow_win.update(AppWindowMessage::Sized(480.0, 600.0));
    narrow_win.update(AppWindowMessage::Sidebar);
    let narrow_root = drawn(
        build_sidebar_view(
            &narrow_win,
            Body::sidebar(fixed_row_sidebar(120.0, "nav"), Page::new(empty().expand()))
                .sidebar_width(240.0, 280.0),
            &style,
        ),
        480.0,
        600.0,
    );
    assert!(
        (sidebar_width(&narrow_root) - 240.0).abs() < 0.5,
        "narrow modal drawer must stay at fixed floating_panel_width(240), got {}",
        sidebar_width(&narrow_root)
    );

    // info_docks() uses conservative window_cap (800 - 220 - 200 = 380 < 400 -> floating),
    // even when sidebar content only needs 120 px.
    let mut info_win = AppWindow::on_run(None, About::default(), &noop_run());
    info_win.update(AppWindowMessage::Sized(800.0, 600.0));
    let _ = build_sidebar_view(
        &info_win,
        Body::sidebar(fixed_row_sidebar(120.0, "nav"), Page::new(empty().expand()))
            .sidebar_width(220.0, 280.0)
            .info(empty().expand())
            .info_width(200.0, 280.0),
        &style,
    );
    assert!(
        !info_win.info_docks(),
        "info_docks() must evaluate conservatively against window_cap (220), not content width"
    );

    // Hiding a docked content-fitted sidebar slides by exact -panel_w (-232 px, not -280 px).
    let mut slide_win = AppWindow::on_run(None, About::default(), &noop_run());
    slide_win.update(AppWindowMessage::Sized(1200.0, 600.0));
    let mut typesetter = Typesetter::default();
    let mut gone = Vec::new();
    let make_slide = |win: &AppWindow| {
        build_sidebar_view(
            win,
            Body::sidebar(fixed_row_sidebar(232.0, "nav"), Page::new(empty().expand())),
            &style,
        )
    };
    let mut slide_root = Node::new(make_slide(&slide_win));
    allocate_at(&mut slide_root, 1200.0, 600.0, &mut typesetter);
    assert!((sidebar_width(&slide_root) - 232.0).abs() < 0.5);

    slide_win.update(AppWindowMessage::Sidebar);
    slide_root.update(make_slide(&slide_win), &mut gone);
    allocate_at(&mut slide_root, 1200.0, 600.0, &mut typesetter);
    let hidden_panel = find_sidebar_panel(&slide_root).expect("hidden sidebar");
    assert!(
        (hidden_panel.place.width - 232.0).abs() < 0.5
            && (hidden_panel.place.x + 232.0).abs() < 0.5,
        "hidden content-fitted sidebar must keep width 232 and slide to x=-232, got place={:?}",
        hidden_panel.place
    );

    // sidebar_title has symmetric left: 14 px and right: 14 px padding.
    let heading: View<()> = sidebar_title("Personalization");
    let heading_node = drawn(
        heading
            .align(Align::Start, Align::Start)
            .margin(Insets::default()),
        300.0,
        40.0,
    );
    let inner_label = &heading_node.children[0];
    assert!(
        (inner_label.layout.margin.left - SIDEBAR_ITEM_SIDES).abs() < 1e-4
            && (inner_label.layout.margin.right - SIDEBAR_ITEM_SIDES).abs() < 1e-4,
        "sidebar_title must use symmetric 14 px horizontal padding, got {:?}",
        inner_label.layout.margin
    );
}

#[test]
fn closed_info_panel_keeps_hidden_position_across_updates() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let style = Style::new(Choices::default());
    let mut win = AppWindow::on_run(None, About::default(), &noop_run());
    win.update(AppWindowMessage::Sized(1000.0, 600.0));
    let mut typesetter = Typesetter::default();
    let mut ids = Ids::default();
    let mut edits = Vec::new();
    let mut gone = Vec::new();
    let build = |win: &AppWindow, title: &str| {
        let page = Page::new(label(title).expand()).title(title);
        let body = Body::page(page)
            .info(label("Details").expand())
            .info_hidden_by_default();
        build_sidebar_view(win, body, &style)
    };

    let mut root = Node::new(build(&win, "Main"));
    allocate_at(&mut root, 1000.0, 600.0, &mut typesetter);
    drawn_with_mode(
        &mut root,
        &mut typesetter,
        &mut ids,
        &mut edits,
        DrawMode::default(),
        false,
    );

    // Frame 2: identical layout update (SidePanel skips relayout).
    root.update(build(&win, "Main"), &mut gone);
    allocate_at(&mut root, 1000.0, 600.0, &mut typesetter);
    drawn_with_mode(
        &mut root,
        &mut typesetter,
        &mut ids,
        &mut edits,
        DrawMode::default(),
        false,
    );
    let (info, _, _) = find_key(&root, Key::of("info")).expect("closed info panel");
    assert!(
        info.place.x + info.look.offset.x >= 999.5,
        "closed info panel must stay off the right edge: place={:?} offset={:?}",
        info.place,
        info.look.offset
    );

    // Frame 3: page layout changes at the same window size so SidePanel
    // re-runs allocate_side_panel while info's rect stays unchanged.
    root.update(build(&win, "Longer Page Title"), &mut gone);
    allocate_at(&mut root, 1000.0, 600.0, &mut typesetter);
    drawn_with_mode(
        &mut root,
        &mut typesetter,
        &mut ids,
        &mut edits,
        DrawMode::default(),
        false,
    );
    let (info, _, _) = find_key(&root, Key::of("info")).expect("closed info panel after relayout");
    assert!(
        info.place.x + info.look.offset.x >= 999.5,
        "closed info panel must stay off the right edge after relayout: place={:?} offset={:?}",
        info.place,
        info.look.offset
    );
}
