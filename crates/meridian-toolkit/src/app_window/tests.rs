mod chrome;
mod global_menu;
mod header_band;
mod shortcuts;
mod sidebar_width;
mod toolbar_relocation;

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use super::*;
use crate::{
    WidgetLayout,
    button::button,
    draw::drawn,
    i18n::tr,
    navigation::PillAction,
    rows::toggle_group,
    tree::Node,
    view::{Axis, Insets, Key, label},
};

fn noop_run() -> Rc<dyn Fn(AppWindowMessage)> {
    Rc::new(|_| {})
}

fn find_key<M>(node: &Node<M>, target: Key) -> Option<(&Node<M>, f32, f32)> {
    if node.key == Some(target) {
        return Some((node, node.place.x, node.place.y));
    }
    for child in &node.children {
        if let Some((found, x, y)) = find_key(child, target) {
            return Some((found, node.place.x + x, node.place.y + y));
        }
    }
    None
}

fn find_all_with_press<'a, M>(node: &'a Node<M>, out: &mut Vec<&'a Node<M>>) {
    if node.handlers.pressable() && node.layout.gives_way.is_some() {
        out.push(node);
    }
    for child in &node.children {
        find_all_with_press(child, out);
    }
}

#[test]
fn page_new_clears_toolbar_pinned_and_action_pill() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let win = AppWindow::on_run(None, About::default(), &noop_run());
    let body = Body::page(
        Page::new(empty().expand().key("content"))
            .title("Processes")
            .subtitle("142 running")
            .pinned(empty().min_size(0.0, 40.0).key("pinned"))
            .action_pill([PillAction::new("user-trash-symbolic", "End", Some(()))]),
    );
    let surface = win.managed_window(
        Key::of("main"),
        WindowOptions::default(),
        body,
        noop_run(),
        Rc::new(|| {}),
        1.0,
    );
    let root = drawn(surface.into_root(), 800.0, 600.0);

    let (toolbar, _, _) = find_key(&root, Key::of("toolbar")).expect("toolbar node");
    let (pinned, _, pinned_y) = find_key(&root, Key::of("pinned")).expect("pinned node");
    let (content, _, content_y) = find_key(&root, Key::of("content")).expect("content node");

    assert!(
        (pinned_y - toolbar.place.height).abs() < 0.5,
        "pinned starts right below toolbar: {pinned_y} vs {}",
        toolbar.place.height
    );
    assert!(
        (content_y - (toolbar.place.height + pinned.place.height)).abs() < 0.5,
        "content starts below pinned without overlap: {content_y} vs {}",
        toolbar.place.height + pinned.place.height
    );
    let expected_bottom = 600.0 - (navigation::PILL + navigation::PILL_BOTTOM);
    assert!(
        (content_y + content.place.height - expected_bottom).abs() < 0.5,
        "content reserves bottom clearance for action pill: end={} vs {expected_bottom}",
        content_y + content.place.height
    );
}

#[test]
fn page_scrolled_offsets_content_below_pinned_header() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let win = AppWindow::on_run(None, About::default(), &noop_run());
    let body = Body::page(
        Page::scrolled(empty::<()>().min_size(0.0, 1200.0).key("content"))
            .title("Library")
            .pinned(empty().min_size(0.0, 44.0).key("pinned")),
    );
    let surface = win.managed_window(
        Key::of("main"),
        WindowOptions::default(),
        body,
        noop_run(),
        Rc::new(|| {}),
        1.0,
    );
    let root = drawn(surface.into_root(), 800.0, 600.0);

    let (pinned, _, pinned_y) = find_key(&root, Key::of("pinned")).expect("pinned node");
    let (_, _, content_y) = find_key(&root, Key::of("content")).expect("content node");

    assert!(
        (pinned_y - TOOLBAR).abs() < 0.5,
        "pinned starts right below toolbar: {pinned_y}"
    );
    assert!(
        (content_y - (TOOLBAR + pinned.place.height)).abs() < 0.5,
        "scrolled content starts below pinned without overlap: {content_y} vs {}",
        TOOLBAR + pinned.place.height
    );
}

#[test]
fn page_scrolled_with_below_width_pinned_keeps_content_on_screen() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let win = AppWindow::on_run(None, About::default(), &noop_run());
    let pinned = empty()
        .min_size(0.0, 44.0)
        .margin(Insets::x(24.0))
        .below_width(600.0, empty().min_size(0.0, 44.0).margin(Insets::x(16.0)))
        .key("pinned");
    let body = Body::page(
        Page::scrolled(empty::<()>().min_size(0.0, 1200.0).key("content"))
            .title("Library")
            .pinned(pinned),
    );
    let surface = win.managed_window(
        Key::of("main"),
        WindowOptions::default(),
        body,
        noop_run(),
        Rc::new(|| {}),
        1.0,
    );
    let mut root = Node::new(surface.into_root());
    let mut typesetter = meridian_text::Typesetter::default();
    root.allocate_root(
        crate::tree::Place {
            x: 0.0,
            y: 0.0,
            width: 360.0,
            height: 600.0,
        },
        &mut typesetter,
    );

    let (pinned_node, _, pinned_y) = find_key(&root, Key::of("pinned")).expect("pinned node");
    let (_, _, content_y) = find_key(&root, Key::of("content")).expect("content node");

    assert!(
        (pinned_node.layout.margin.left - 16.0).abs() < 0.5,
        "below_width alternate must activate at 360 px: margin.left={}",
        pinned_node.layout.margin.left
    );
    assert!(
        (pinned_node.place.height - 44.0).abs() < 0.5,
        "below_width pinned header must keep natural height 44 px, got {}",
        pinned_node.place.height
    );
    assert!(
        (pinned_y - TOOLBAR).abs() < 0.5,
        "pinned starts right below toolbar: {pinned_y}"
    );
    assert!(
        (content_y - (TOOLBAR + 44.0)).abs() < 0.5,
        "scrolled content must stay on screen right below pinned header: {content_y}"
    );
}

#[test]
fn page_pinned_preserves_caller_horizontal_alignment() {
    use crate::Align;
    let _loop = meridian_loop::Loop::new().expect("loop");
    for (mode, page) in [
        (
            "stacked",
            Page::new(empty::<()>().expand()).title("Stacked").pinned(
                empty()
                    .min_size(120.0, 40.0)
                    .align(Align::Center, Align::Start)
                    .key("pinned"),
            ),
        ),
        (
            "scrolled",
            Page::scrolled(empty::<()>().min_size(0.0, 1200.0))
                .title("Scrolled")
                .pinned(
                    empty()
                        .min_size(120.0, 40.0)
                        .align(Align::Center, Align::Start)
                        .key("pinned"),
                ),
        ),
        (
            "under_toolbar",
            Page::new(empty::<()>().expand())
                .title("Under")
                .under_toolbar()
                .pinned(
                    empty()
                        .min_size(120.0, 40.0)
                        .align(Align::Center, Align::Start)
                        .key("pinned"),
                ),
        ),
    ] {
        let win = AppWindow::on_run(None, About::default(), &noop_run());
        let surface = win.managed_window(
            Key::of("main"),
            WindowOptions::default(),
            Body::page(page),
            noop_run(),
            Rc::new(|| {}),
            1.0,
        );
        let root = drawn(surface.into_root(), 800.0, 600.0);
        let (pinned, pinned_x, _) = find_key(&root, Key::of("pinned")).expect(mode);
        assert!(
            (pinned.place.width - 120.0).abs() < 0.5 && (pinned_x - 340.0).abs() < 0.5,
            "{mode}: centered pinned header must keep 120 px centered at x=340, got x={pinned_x} w={}",
            pinned.place.width
        );
    }
}

#[test]
fn toolbar_text_buttons_overflow_before_shrinking_across_widths() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let layout_at = |width: f32| {
        let win = AppWindow::on_run(None, About::default(), &noop_run());
        let body = Body::page(
            Page::new(empty().expand())
                .title("Workspace Settings")
                .leading(toggle_group(
                    [
                        crate::rows::Toggle::text("Apps", ()),
                        crate::rows::Toggle::text("Tree", ()),
                    ],
                    Some(0),
                ))
                .action(
                    button("Sync Repository")
                        .icon("emblem-synchronizing-symbolic")
                        .on_press(()),
                )
                .action(button("Export Report").on_press(())),
        );
        let surface = win.managed_window(
            Key::of("main"),
            WindowOptions::default(),
            body,
            noop_run(),
            Rc::new(|| {}),
            1.0,
        );
        let root = drawn(surface.into_root(), width, 600.0);
        let mut actions = Vec::new();
        find_all_with_press(&root, &mut actions);
        actions
            .into_iter()
            .map(|node| (node.left_out, node.place.width))
            .collect::<Vec<_>>()
    };

    let narrow = layout_at(380.0);
    assert_eq!(narrow.len(), 2);
    assert!(
        narrow.iter().any(|&(left_out, _)| left_out),
        "at 380 px at least one text action overflows into the window menu: {narrow:?}"
    );
    for &(left_out, w) in &narrow {
        if !left_out {
            assert!(w >= 90.0, "kept text button must not clip to 'S...': {w}");
        }
    }

    let medium = layout_at(800.0);
    for &(left_out, w) in &medium {
        if !left_out {
            assert!(
                w >= 90.0,
                "at 800 px kept text button stays full width: {w}"
            );
        }
    }

    let wide = layout_at(1200.0);
    assert!(
        wide.iter().all(|&(left_out, w)| !left_out && w >= 90.0),
        "at 1200 px all text buttons stay visible at full width: {wide:?}"
    );
}

#[test]
fn page_background_and_toolbar_hidden_collapse_inset() {
    fn has_translucent_bg<M>(node: &crate::tree::Node<M>) -> bool {
        let own = node.look.fill.is_some_and(|f| {
            matches!(
                f,
                crate::view::Fill::Paint(crate::view::Paint::Color(c))
                    if (c[3] - 0.7).abs() < 1e-4
            )
        });
        own || node.children.iter().any(has_translucent_bg)
    }
    fn find_key_y<M>(node: &crate::tree::Node<M>, key: crate::view::Key, y: f32) -> Option<f32> {
        let y = y + node.place.y;
        if node.key == Some(key) {
            return Some(y);
        }
        node.children
            .iter()
            .find_map(|child| find_key_y(child, key, y))
    }
    let _loop = meridian_loop::Loop::new().expect("loop");
    let win = AppWindow::on_run(None, About::default(), &noop_run());
    let bg = [0.1, 0.2, 0.3, 0.7];
    let page = Page::new(empty::<&'static str>().expand().key("content"))
        .toolbar_hidden(true)
        .background(bg);
    let body = Body::page(page);
    let surface = win.managed_window(
        Key::of("translucent"),
        WindowOptions::default(),
        body,
        noop_run(),
        Rc::new(|| {}),
        1.0,
    );
    let root = drawn(surface.into_root(), 400.0, 300.0);
    assert!(
        has_translucent_bg(&root),
        "page must apply flat translucent background color"
    );
    let content_y = find_key_y(&root, crate::view::Key::of("content"), 0.0).expect("content");
    assert!(
        content_y.abs() < 0.5,
        "toolbar_hidden(true) must collapse top inset to 0, got {content_y}"
    );
    let _program = crate::Program::<()>::new("org.example.Multi").multi_instance();
}

#[test]
fn resize_skips_rebuild_when_layout_facts_are_unchanged() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let mut win = AppWindow::on_run(None, About::default(), &noop_run());
    let style = meridian_style::Style::new(meridian_style::Choices::default());
    let base_cx = crate::Context::of(&style);

    // Plain page without sidebars: initial size triggers rebuild, later resizes do not
    // until narrow threshold is crossed or size() is read.
    let _: crate::surface::Surface<()> = win.managed_window(
        Key::of("plain"),
        WindowOptions::default(),
        Body::page(Page::new(label("Body"))),
        noop_run(),
        Rc::new(|| {}),
        1.0,
    );
    assert!(win.update_changed(AppWindowMessage::Sized(900.0, 600.0)));
    assert!(!win.update_changed(AppWindowMessage::Sized(950.0, 620.0)));
    assert!(!win.update_changed(AppWindowMessage::Sized(1000.0, 700.0)));
    // Crossing narrow breakpoint triggers rebuild.
    assert!(win.update_changed(AppWindowMessage::Sized(500.0, 700.0)));
    assert!(!win.update_changed(AppWindowMessage::Sized(520.0, 700.0)));

    // Reading cx.size() opts back into rebuilds on every resize.
    win.reset_size_read();
    let cx = win.context(&base_cx);
    let _ = cx.size();
    win.note_size_read(cx.size_read.get());
    assert!(win.update_changed(AppWindowMessage::Sized(525.0, 700.0)));

    // Sidebar width is resolved in layout, so same-breakpoint resizes skip
    // rebuilding the view tree while re-allocating updates the sidebar width.
    win.reset_size_read();
    let _: crate::surface::Surface<()> = win.managed_window(
        Key::of("sidebar"),
        WindowOptions::default(),
        Body::sidebar(label("Nav"), Page::new(label("Main"))).sidebar_proportional(),
        noop_run(),
        Rc::new(|| {}),
        1.0,
    );
    assert!(win.update_changed(AppWindowMessage::Sized(1200.0, 700.0)));
    let surface: crate::surface::Surface<()> = win.managed_window(
        Key::of("sidebar"),
        WindowOptions::default(),
        Body::sidebar(label("Nav"), Page::new(label("Main"))).sidebar_proportional(),
        noop_run(),
        Rc::new(|| {}),
        1.0,
    );
    assert!(!win.update_changed(AppWindowMessage::Sized(1250.0, 720.0)));
    assert!(!win.update_changed(AppWindowMessage::Sized(1000.0, 720.0)));
    assert!(!win.update_changed(AppWindowMessage::Sized(1001.0, 720.0)));
    assert!(!win.update_changed(AppWindowMessage::Sized(1004.0, 720.0)));

    let mut root = Node::new(surface.into_root());
    let mut typesetter = meridian_text::Typesetter::default();
    root.allocate(
        crate::tree::Place {
            x: 0.0,
            y: 0.0,
            width: 1000.0,
            height: 720.0,
        },
        &mut typesetter,
    );
    let (sidebar_1000, _, _) = find_key(&root, Key::of("sidebar")).expect("sidebar at 1000");
    assert!(
        (sidebar_1000.place.width - 250.0).abs() < 0.5,
        "expected sidebar width 250 at 1000, got {:?}",
        sidebar_1000.place
    );

    root.allocate(
        crate::tree::Place {
            x: 0.0,
            y: 0.0,
            width: 1004.0,
            height: 720.0,
        },
        &mut typesetter,
    );
    let (sidebar_1004, _, _) = find_key(&root, Key::of("sidebar")).expect("sidebar at 1004");
    assert!(
        (sidebar_1004.place.width - 251.0).abs() < 0.5,
        "expected sidebar width 251 at 1004, got {:?}",
        sidebar_1004.place
    );
}

#[test]
fn page_leading_controls_are_preserved_after_back_button() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let mut win = AppWindow::on_run(None, About::default(), &noop_run());
    win.update(AppWindowMessage::Sized(480.0, 600.0));
    let labels_of = |root: &crate::tree::Node<i32>| -> Vec<String> {
        crate::access::tree(root, (crate::access::Role::Window, ""), None, &[])
            .nodes
            .into_iter()
            .filter_map(|(_, n)| n.label().map(str::to_owned))
            .collect()
    };
    let back_label = tr!("back");

    let page = Page::new(label("Body"))
        .title("Item")
        .back(1)
        .leading(button("Filter").on_press(2))
        .leading(button("Refresh").on_press(3));
    let surface = win.managed_window(
        Key::of("detail"),
        WindowOptions::default(),
        Body::page(page),
        noop_run(),
        Rc::new(|| {}),
        1.0,
    );
    let root = drawn(surface.into_root(), 480.0, 600.0);
    let (leading, _, _) = find_key(&root, Key::of("leading")).expect("leading capsule");
    let row = &leading.children[0];
    assert_eq!(row.children.len(), 3, "back button plus both leading items");
    assert_eq!(row.children[0].key, Some(Key::of("back")));
    assert!(row.children[0].place.x < row.children[1].place.x);
    assert!(row.children[1].place.x < row.children[2].place.x);
    let labels = labels_of(&root);
    assert!(labels.contains(&back_label));
    assert!(labels.iter().any(|l| l == "Filter"));
    assert!(labels.iter().any(|l| l == "Refresh"));

    let list_body = Body::list(
        label("List"),
        Some(
            Page::new(label("Detail"))
                .title("Detail")
                .leading(button("Pin").on_press(2)),
        ),
        1,
    );
    let list_surface = win.managed_window(
        Key::of("narrow-list"),
        WindowOptions::default(),
        list_body,
        noop_run(),
        Rc::new(|| {}),
        1.0,
    );
    let list_labels = labels_of(&drawn(list_surface.into_root(), 480.0, 600.0));
    assert!(list_labels.contains(&back_label));
    assert!(list_labels.iter().any(|l| l == "Pin"));
}

#[test]
fn component_update_changed_skips_view_rebuild_on_same_breakpoint_resize() {
    #[derive(Clone)]
    enum Msg {
        Window(AppWindowMessage),
        Close,
    }

    struct Host {
        window: AppWindow,
        views: Cell<usize>,
    }

    impl crate::surface::Component for Host {
        type Message = Msg;

        fn update(&mut self, message: Msg) {
            let _ = self.update_changed(message);
        }

        fn update_changed(&mut self, message: Msg) -> bool {
            match message {
                Msg::Window(msg) => self.window.update_changed(msg),
                Msg::Close => true,
            }
        }

        fn view(&self, cx: &crate::Context) -> Vec<crate::surface::Surface<Msg>> {
            self.views.set(self.views.get() + 1);
            vec![self.window.window(
                "main",
                WindowOptions::default(),
                Body::page(Page::new(label("Hello")).title("Main")),
                Msg::Window,
                Msg::Close,
                cx.style.corner_scale,
            )]
        }
    }

    let mut driver = crate::testing::Driver::new(|sender| Host {
        window: AppWindow::new(None, About::default(), &sender, Msg::Window),
        views: Cell::new(0),
    });
    let settled_views = driver.with(|c| c.views.get());

    driver
        .sender()
        .send(Msg::Window(AppWindowMessage::Sized(900.0, 620.0)));
    driver
        .sender()
        .send(Msg::Window(AppWindowMessage::Sized(960.0, 640.0)));
    driver
        .sender()
        .send(Msg::Window(AppWindowMessage::ToolbarSized(
            "Main".to_owned(),
            TOOLBAR,
        )));
    driver.settle();
    assert_eq!(
        driver.with(|c| c.views.get()),
        settled_views,
        "same-breakpoint resizes and no-op toolbar sizes must not rebuild view()"
    );

    driver
        .sender()
        .send(Msg::Window(AppWindowMessage::Sized(500.0, 640.0)));
    driver.settle();
    assert_eq!(
        driver.with(|c| c.views.get()),
        settled_views + 1,
        "crossing SPLIT_WIDTH must trigger a view() rebuild"
    );
}

fn lay_out_at_text_scale<M: 'static>(
    view: View<M>,
    width: f32,
    height: f32,
    scale: f64,
) -> crate::tree::Node<M> {
    let mut typesetter = meridian_text::Typesetter::default();
    typesetter.follow_session("", scale);
    let mut root = crate::tree::Node::new(view);
    root.allocate_root(
        crate::tree::Place {
            x: 0.0,
            y: 0.0,
            width,
            height,
        },
        &mut typesetter,
    );
    root
}

fn assert_subtitle_clearance<M>(root: &crate::tree::Node<M>, scale: f64, scrolled: bool) {
    let (bar, _, _) = find_key(root, Key::of("toolbar")).expect("toolbar");
    let (title, _, title_y) = find_key(root, Key::of("title")).expect("title pill");
    let (pinned, _, pinned_y) = find_key(root, Key::of("pinned")).expect("pinned");
    let (_, _, content_y) = find_key(root, Key::of("content")).expect("content");
    let capsule = navigation::capsule_height();

    assert!(
        (title.place.height - capsule).abs() < 0.5,
        "scale={scale} scrolled={scrolled}: subtitle pill height {} must match capsule height {capsule}",
        title.place.height
    );
    assert!(
        (bar.place.height - TOOLBAR).abs() < 0.5,
        "scale={scale} scrolled={scrolled}: toolbar height {} must stay at {TOOLBAR}",
        bar.place.height
    );
    assert!(
        title_y >= INSET - 0.5 && bar.place.height >= title_y + title.place.height + INSET - 0.5,
        "scale={scale} scrolled={scrolled}: subtitle pill overflows toolbar inset: bar_h={} title_y={} title_h={}",
        bar.place.height,
        title_y,
        title.place.height
    );
    assert!(
        pinned_y >= bar.place.height - 0.5,
        "scale={scale} scrolled={scrolled}: pinned header ({pinned_y}) overlaps toolbar ({})",
        bar.place.height
    );
    assert!(
        content_y >= pinned_y + pinned.place.height - 0.5,
        "scale={scale} scrolled={scrolled}: content ({content_y}) overlaps pinned ({} + {})",
        pinned_y,
        pinned.place.height
    );
}

#[test]
fn inline_subtitle_pill_shrinks_subtitle_first_and_clamps_pill_height() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let oversized = navigation::pill(empty::<()>().min_size(60.0, 60.0), Insets::default());
    let oversized_root = lay_out_at_text_scale(oversized, 200.0, 200.0, 1.0);
    assert!(
        (oversized_root.place.height - navigation::capsule_height()).abs() < 0.5,
        "toolbar pill must clamp height to {}, got {}",
        navigation::capsule_height(),
        oversized_root.place.height
    );

    let win = AppWindow::on_run(None, About::default(), &noop_run());
    let build = |win: &AppWindow| {
        let page = Page::new(empty::<()>().expand())
            .title("Architecture Overview")
            .subtitle("Secondary Status Summary");
        win.managed_window(
            Key::of("inline-sub"),
            WindowOptions::default(),
            Body::page(page),
            noop_run(),
            Rc::new(|| {}),
            1.0,
        )
    };
    let wide = lay_out_at_text_scale(build(&win).into_root(), 900.0, 400.0, 1.0);
    let (wide_pill, _, _) = find_key(&wide, Key::of("title")).expect("wide title pill");
    let wide_row = &wide_pill.children[0];
    assert_eq!(wide_row.children.len(), 3, "title + dot + subtitle row");
    let natural_title_w = wide_row.children[0].place.width;
    let natural_sub_w = wide_row.children[2].place.width;
    assert!((wide_pill.place.height - navigation::capsule_height()).abs() < 0.5);

    // Constrain window width so title + subtitle cannot both fit at natural width,
    // while title alone still fits comfortably beside the default window buttons.
    let narrow = lay_out_at_text_scale(build(&win).into_root(), 430.0, 400.0, 1.0);
    let (narrow_pill, _, _) = find_key(&narrow, Key::of("title")).expect("narrow title pill");
    let narrow_row = &narrow_pill.children[0];
    let narrow_title_w = narrow_row.children[0].place.width;
    let narrow_sub_w = narrow_row.children[2].place.width;
    assert!((narrow_pill.place.height - navigation::capsule_height()).abs() < 0.5);
    assert!(
        (narrow_title_w - natural_title_w).abs() < 1.0,
        "title must keep full width ({narrow_title_w} vs {natural_title_w}) while subtitle shrinks"
    );
    assert!(
        narrow_sub_w < natural_sub_w - 5.0,
        "subtitle must shrink first ({narrow_sub_w} vs {natural_sub_w})"
    );
}

#[test]
fn inline_subtitle_pill_keeps_short_subtitle_readable_beside_long_title() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let win = AppWindow::on_run(None, About::default(), &noop_run());
    let make = |title: &str, sub: &str| {
        let page = Page::new(empty::<()>().expand()).title(title).subtitle(sub);
        win.managed_window(
            Key::of("long-title-short-sub"),
            WindowOptions::default(),
            Body::page(page),
            noop_run(),
            Rc::new(|| {}),
            1.0,
        )
        .into_root()
    };

    let short = lay_out_at_text_scale(make("Title", "3 tracks"), 900.0, 400.0, 1.0);
    let (short_pill, _, _) = find_key(&short, Key::of("title")).expect("short title pill");
    let natural_sub_w = short_pill.children[0].children[2].place.width;

    let long = lay_out_at_text_scale(
        make(
            "A Very Long Classical Symphony Movement Title That Should Ellipsize Cleanly",
            "3 tracks",
        ),
        620.0,
        400.0,
        1.0,
    );
    let (long_pill, _, _) = find_key(&long, Key::of("title")).expect("long title pill");
    let long_sub_w = long_pill.children[0].children[2].place.width;
    assert!(
        (long_sub_w - natural_sub_w).abs() < 1.0,
        "short subtitle must stay intact ({long_sub_w} vs {natural_sub_w}) instead of collapsing to ellipsis"
    );
}

#[test]
fn page_subtitle_pill_and_toolbar_clear_pinned_and_content_across_text_scales() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let pending = Rc::new(RefCell::new(Vec::<AppWindowMessage>::new()));
    let push = Rc::clone(&pending);
    let run: Rc<dyn Fn(AppWindowMessage)> = Rc::new(move |msg| push.borrow_mut().push(msg));
    let mut win = AppWindow::on_run(None, About::default(), &run);

    let plain = win.managed_window(
        Key::of("plain"),
        WindowOptions::default(),
        Body::page(
            Page::new(empty::<()>().expand().key("content"))
                .title("Processes")
                .pinned(empty().min_size(0.0, 40.0).key("pinned")),
        ),
        Rc::clone(&run),
        Rc::new(|| {}),
        1.0,
    );
    let plain_root = lay_out_at_text_scale(plain.into_root(), 800.0, 600.0, 1.0);
    let (plain_bar, _, _) = find_key(&plain_root, Key::of("toolbar")).expect("toolbar");
    let (_, _, plain_pinned_y) = find_key(&plain_root, Key::of("pinned")).expect("pinned");
    assert!((plain_bar.place.height - TOOLBAR).abs() < 0.5);
    assert!((plain_pinned_y - TOOLBAR).abs() < 0.5);

    for scale in [1.0_f64, 1.5_f64] {
        for scrolled in [false, true] {
            let build = |win: &AppWindow| {
                let page = if scrolled {
                    Page::scrolled(empty::<()>().min_size(0.0, 1200.0).key("content"))
                } else {
                    Page::new(empty::<()>().expand().key("content"))
                }
                .title("Processes")
                .subtitle("142 running")
                .pinned(empty().min_size(0.0, 40.0).key("pinned"));
                win.managed_window(
                    Key::of("sub"),
                    WindowOptions::default(),
                    Body::page(page),
                    Rc::clone(&run),
                    Rc::new(|| {}),
                    1.0,
                )
            };
            let mut root = lay_out_at_text_scale(build(&win).into_root(), 800.0, 600.0, scale);
            root.tell_laid_out(&mut Vec::new());
            let msgs: Vec<_> = pending.borrow_mut().drain(..).collect();
            if msgs.into_iter().any(|msg| win.update_changed(msg)) {
                root = lay_out_at_text_scale(build(&win).into_root(), 800.0, 600.0, scale);
            }
            assert_subtitle_clearance(&root, scale, scrolled);
        }
    }
}

#[derive(Clone)]
enum SwitcherScrollMsg {
    Window(AppWindowMessage),
    Tab(usize),
    Scrolled(f32),
    Close,
}

struct SwitcherScrollHost {
    window: AppWindow,
    tab: usize,
    offset: f32,
}

impl crate::surface::Component for SwitcherScrollHost {
    type Message = SwitcherScrollMsg;

    fn update(&mut self, message: SwitcherScrollMsg) {
        let _ = self.update_changed(message);
    }

    fn update_changed(&mut self, message: SwitcherScrollMsg) -> bool {
        match message {
            SwitcherScrollMsg::Window(msg) => self.window.update_changed(msg),
            SwitcherScrollMsg::Tab(tab) => {
                self.tab = tab;
                true
            }
            SwitcherScrollMsg::Scrolled(offset) => {
                self.offset = offset;
                false
            }
            SwitcherScrollMsg::Close => true,
        }
    }

    fn view(&self, cx: &crate::Context) -> Vec<crate::surface::Surface<SwitcherScrollMsg>> {
        let scroller = crate::view::scroll(
            Axis::Down,
            empty().min_size(0.0, 2000.0).key("tall-content"),
        )
        .on_scrolled(SwitcherScrollMsg::Scrolled);
        let mut page = Page::new(scroller).title("Library");
        if !self.window.narrow() {
            page = page.middle(navigation::view_switcher(
                [
                    "Overview",
                    "Subscriptions",
                    "Recommendations",
                    "Downloads",
                    "Watch History",
                ],
                self.tab,
                SwitcherScrollMsg::Tab,
            ));
        }
        vec![self.window.window(
            "main",
            WindowOptions::default(),
            Body::page(page),
            SwitcherScrollMsg::Window,
            SwitcherScrollMsg::Close,
            cx.style.corner_scale,
        )]
    }
}

#[test]
fn scroll_offset_survives_cramped_switcher_and_split_width_resizes() {
    let mut driver =
        crate::testing::Driver::with_size(1000.0, 600.0, |sender| SwitcherScrollHost {
            window: AppWindow::new(None, About::default(), &sender, SwitcherScrollMsg::Window),
            tab: 0,
            offset: 0.0,
        });
    assert!(
        !driver.with(|host| host.window.is_switcher_dropped("Library")),
        "switcher must fit in toolbar at 1000 px"
    );

    driver.scroll(400.0);
    assert!(
        (driver.with(|host| host.offset) - 400.0).abs() < 1.0,
        "initial scroll offset must reach 400 px, got {}",
        driver.with(|host| host.offset)
    );

    let steps = [
        (640.0, false, true, "switcher drops to pinned bar"),
        (520.0, true, true, "crossing SPLIT_WIDTH into narrow"),
        (640.0, false, true, "returning from narrow to pinned bar"),
        (1000.0, false, false, "restoring switcher to toolbar"),
    ];
    for (width, expect_narrow, expect_dropped, stage) in steps {
        driver.resize(width, 600.0);
        assert_eq!(
            driver.with(|host| host.window.narrow()),
            expect_narrow,
            "{stage}"
        );
        if !expect_narrow {
            assert_eq!(
                driver.with(|host| host.window.is_switcher_dropped("Library")),
                expect_dropped,
                "{stage}"
            );
        }
        let offset = driver.with(|host| host.offset);
        assert!(
            (offset - 400.0).abs() < 1.0,
            "scroll offset must survive {stage}, got {offset}"
        );
    }
}

#[test]
fn toolbar_maps_key_by_page_key_and_evict_stale_entries() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let mut win = AppWindow::on_run(None, About::default(), &noop_run());
    let build = |win: &AppWindow, page: Page<()>| {
        let _: crate::surface::Surface<()> = win.managed_window(
            Key::of("main"),
            WindowOptions::default(),
            Body::page(page),
            noop_run(),
            Rc::new(|| {}),
            1.0,
        );
    };

    let keyed_id = format!("\0key:{:016x}", Key::of("now-playing").raw());
    for track in 0..20 {
        build(
            &win,
            Page::new(label("Track"))
                .key("now-playing")
                .title(format!("Track {track}"))
                .middle(navigation::view_switcher(["A", "B"], 0, |_| ())),
        );
        if track == 0 {
            assert!(win.update_changed(AppWindowMessage::ToolbarSized(keyed_id.clone(), 60.0)));
            assert!(
                win.update_changed(AppWindowMessage::ActionsLeftOut(keyed_id.clone(), vec![0],))
            );
            assert!(win.update_changed(AppWindowMessage::ToolbarMiddleFit(
                keyed_id.clone(),
                100.0,
                160.0,
            )));
        }
        assert_eq!(win.toolbar_height_for(&keyed_id), 60.0);
        assert_eq!(win.toolbar_heights.borrow().len(), 1);
        assert_eq!(win.left_out.borrow().len(), 1);
        assert_eq!(win.relocations.borrow().len(), 1);
    }

    // Switching to unkeyed dynamic titles evicts previous entries immediately on build.
    for track in 0..20 {
        let title = format!("Dynamic {track}");
        build(
            &win,
            Page::new(label("Track"))
                .title(title.clone())
                .middle(navigation::view_switcher(["A", "B"], 0, |_| ())),
        );
        assert!(win.update_changed(AppWindowMessage::ToolbarSized(title.clone(), 58.0)));
        assert!(win.update_changed(AppWindowMessage::ActionsLeftOut(title.clone(), vec![1])));
        assert!(win.update_changed(AppWindowMessage::ToolbarMiddleFit(
            title.clone(),
            100.0,
            180.0,
        )));
        assert_eq!(win.toolbar_heights.borrow().len(), 1);
        assert_eq!(win.left_out.borrow().len(), 1);
        assert_eq!(win.relocations.borrow().len(), 1);
    }

    // Stale message for an evicted title is ignored and empty overflow removes the entry.
    assert!(!win.update_changed(AppWindowMessage::ToolbarSized("Dynamic 0".to_owned(), 70.0)));
    assert_eq!(win.toolbar_heights.borrow().len(), 1);
    assert!(win.update_changed(AppWindowMessage::ActionsLeftOut(
        "Dynamic 19".to_owned(),
        Vec::new(),
    )));
    assert!(win.left_out.borrow().is_empty());
}

#[test]
fn active_toast_renders_beneath_modal_body_overlays() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let mut win = AppWindow::on_run(None, About::default(), &noop_run());
    assert!(win.update_changed(AppWindowMessage::NotOpened(
        "file:///missing.flac".to_owned()
    )));

    let modal = crate::settings_dialog("Preferences", ())
        .page("General", [crate::section("Audio").rows([label("Output")])])
        .key("prefs-modal");
    let non_modal = label("Drop halo").key("drop-halo");
    let surface = win.managed_window(
        Key::of("main"),
        WindowOptions::default(),
        Body::page(Page::new(label("Main"))).over([View::from(non_modal), View::from(modal)]),
        noop_run(),
        Rc::new(|| {}),
        1.0,
    );
    let root = surface.into_root();
    let crate::view::Kind::Overlay(layers) = root.kind else {
        panic!("expected root overlay");
    };
    let index_of = |key: Key| {
        layers
            .iter()
            .position(|view| view.key == Some(key))
            .expect("layer present")
    };
    let non_modal_at = index_of(Key::of("drop-halo"));
    let toast_at = index_of(Key::of(("app-toast", 1_u64)));
    let modal_at = index_of(Key::of("prefs-modal"));
    assert!(
        non_modal_at < toast_at && toast_at < modal_at,
        "toast must sit above non-modal overlays and beneath modal dialogs (non_modal={non_modal_at}, toast={toast_at}, modal={modal_at})"
    );
}

#[test]
fn sender_clear_toast_dismisses_active_toast_on_main_and_secondary_windows() {
    #[derive(Clone)]
    enum Msg {
        ShowMain,
        ClearMain,
        ShowExtra,
        ClearExtra,
    }

    struct ToastApp {
        sender: crate::Sender<Msg>,
    }

    impl crate::App for ToastApp {
        type Message = Msg;

        fn update(&mut self, msg: Msg) {
            match msg {
                Msg::ShowMain => self.sender.toast("Call ended"),
                Msg::ClearMain => self.sender.clear_toast(),
                Msg::ShowExtra => self.sender.toast_on("detail", "Saved draft"),
                Msg::ClearExtra => self.sender.clear_toast_on("detail"),
            }
        }

        fn body(&self, _: &crate::Context) -> Body<Msg> {
            Body::page(Page::new(crate::row![
                crate::button("Show Main").on_press(Msg::ShowMain),
                crate::button("Clear Main").on_press(Msg::ClearMain),
                crate::button("Show Extra").on_press(Msg::ShowExtra),
                crate::button("Clear Extra").on_press(Msg::ClearExtra),
            ]))
        }

        fn windows(&self) -> Vec<crate::ExtraWindow<Msg>> {
            vec![crate::ExtraWindow::new("detail", "Detail", |_| {
                Body::page(Page::new(label("Secondary")))
            })]
        }
    }

    let mut driver = crate::testing::AppDriver::new(|sender| ToastApp { sender });
    driver.press("Show Main");
    assert!(driver.shows("Call ended"));
    driver.press("Clear Main");
    assert!(!driver.shows("Call ended"));

    // Clearing when no toast is active is a clean no-op.
    driver.press("Clear Main");
    assert!(!driver.shows("Call ended"));

    driver.press("Show Extra");
    assert!(driver.shows("Saved draft"));
    driver.press("Clear Extra");
    assert!(!driver.shows("Saved draft"));
}

#[test]
fn above_modal_toasts_render_above_app_modals_stay_accessible_and_yield_to_builtin_dialogs() {
    #[derive(Clone)]
    enum Msg {
        NormalToast,
        UrgentActionToast,
        Retried,
        ToggleBodyAbove,
        CloseLightbox,
    }

    struct ModalToastApp {
        sender: crate::Sender<Msg>,
        body_above: bool,
        retried: usize,
    }

    impl crate::App for ModalToastApp {
        type Message = Msg;

        fn update(&mut self, msg: Msg) {
            match msg {
                Msg::NormalToast => self.sender.toast("Camera disconnected"),
                Msg::UrgentActionToast => {
                    self.sender
                        .toast_action_above_modal("Save failed", "Retry", Msg::Retried);
                }
                Msg::Retried => self.retried += 1,
                Msg::ToggleBodyAbove => self.body_above = !self.body_above,
                Msg::CloseLightbox => {}
            }
        }

        fn body(&self, _: &crate::Context) -> Body<Msg> {
            let stage = crate::column![
                label("Preview"),
                crate::button("Normal Toast").on_press(Msg::NormalToast),
                crate::button("Urgent Toast").on_press(Msg::UrgentActionToast),
                crate::button("Toggle Above").on_press(Msg::ToggleBodyAbove),
            ];
            let overlay = crate::lightbox(stage, Msg::CloseLightbox);
            Body::page(Page::new(label("Main page")))
                .over([View::from(overlay)])
                .toast_above_modal(self.body_above)
        }
    }

    let mut driver = crate::testing::AppDriver::new(|sender| ModalToastApp {
        sender,
        body_above: false,
        retried: 0,
    });
    assert!(driver.shows("Preview"));
    assert!(!driver.shows("Main page"));

    // Default toast remains beneath modal overlays and pruned from AT-SPI.
    driver.press("Normal Toast");
    assert!(!driver.shows("Camera disconnected"));

    // Opting the Body in lifts active toasts above app modal overlays in AT-SPI too.
    driver.press("Toggle Above");
    assert!(driver.shows("Camera disconnected"));

    // Per-toast above-modal flag also works when Body::toast_above_modal is false,
    // and its action button can be invoked through AT-SPI while the modal stays open.
    driver.press("Toggle Above");
    assert!(!driver.shows("Camera disconnected"));
    driver.press("Urgent Toast");
    assert!(driver.shows("Save failed"));
    driver.press("Retry");
    assert_eq!(driver.with(|app| app.retried), 1);
    assert!(!driver.shows("Save failed"));

    // Verify z-order: above-modal toast sits above app modal and beneath built-in About dialog.
    let mut win = AppWindow::on_run(None, About::default(), &noop_run());
    win.show_toast(crate::sender::ToastAsk {
        target: None,
        text: "Urgent".to_owned(),
        action: None,
        above_modal: true,
    });
    assert!(win.update_changed(AppWindowMessage::About));
    let modal = crate::lightbox(label("Stage"), ()).key("modal-lightbox");
    let surface = win.managed_window(
        Key::of("main"),
        WindowOptions::default(),
        Body::page(Page::new(label("Main"))).over([View::from(modal)]),
        noop_run(),
        Rc::new(|| {}),
        1.0,
    );
    let root = surface.into_root();
    let crate::view::Kind::Overlay(layers) = root.kind else {
        panic!("expected root overlay");
    };
    let modal_at = layers
        .iter()
        .position(|view| view.key == Some(Key::of("modal-lightbox")))
        .expect("modal layer");
    let toast_at = layers
        .iter()
        .position(|view| view.key == Some(Key::of(("app-toast", 1_u64))))
        .expect("toast layer");
    let about_at = layers.len() - 1;
    assert!(
        modal_at < toast_at && toast_at < about_at,
        "above-modal toast must sit above app modals and beneath built-in dialogs (modal={modal_at}, toast={toast_at}, about={about_at})"
    );
}

#[test]
fn window_max_size_toggle_predicts_no_maximize_on_frame_one_without_redraw() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let mut win = AppWindow::on_run(None, About::default(), &noop_run());
    let build = |win: &AppWindow, max_h: Option<u32>| {
        let mut body = Body::page(Page::new(label("Deck")).title("Player"));
        if let Some(h) = max_h {
            body = body.window_max_size(0, h);
        }
        let _: crate::surface::Surface<()> = win.managed_window(
            Key::of("main"),
            WindowOptions::default(),
            body,
            noop_run(),
            Rc::new(|| {}),
            1.0,
        );
    };

    // Initial startup with compact max height < work area bounds: compositor sets no_maximize=true.
    build(&win, Some(307));
    assert!(!win.update_changed(AppWindowMessage::Bounds(Some((1280, 760)))));
    assert!(
        win.update_changed(AppWindowMessage::State(
            crate::surface::WindowState::default()
                .active(true)
                .no_maximize(true)
        ))
    );
    assert!(win.effective_state().no_maximize);

    // Clearing window_max_size predicts no_maximize=false immediately on Frame 1,
    // and compositor WmCapabilities confirmation triggers no redundant Frame-2 redraw.
    build(&win, None);
    assert!(
        !win.effective_state().no_maximize,
        "clearing max_size below bounds must restore Maximize button on frame one"
    );
    assert!(
        !win.update_changed(AppWindowMessage::State(
            crate::surface::WindowState::default()
                .active(true)
                .no_maximize(false)
        )),
        "matching WmCapabilities confirmation must not trigger a frame-two redraw"
    );

    // Re-applying compact max height predicts no_maximize=true immediately on Frame 1,
    // and compositor WmCapabilities confirmation triggers no redundant Frame-2 redraw.
    build(&win, Some(307));
    assert!(
        win.effective_state().no_maximize,
        "setting max_size below bounds must hide Maximize button on frame one"
    );
    assert!(
        !win.update_changed(AppWindowMessage::State(
            crate::surface::WindowState::default()
                .active(true)
                .no_maximize(true)
        )),
        "matching WmCapabilities confirmation must not trigger a frame-two redraw"
    );
}
