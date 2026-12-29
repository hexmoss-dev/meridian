use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use meridian_canvas::{Channel, Curve, Edit, NodeId, Point};
use meridian_motion::Spring;
use meridian_style::{Choices, Density, Style};

use super::find_key;
use crate::{
    App, Context, WidgetAccess, WidgetInput, WidgetLayout, WidgetMotion,
    about::About,
    app_window::{
        AppWindow, AppWindowMessage, BOTTOM_BAR_INSET, Body, Page, RELOCATION_HYSTERESIS,
        RelocatedPart, TOOLBAR_SPACING,
    },
    button::{button, icon_button},
    draw::{DrawMode, Ids, Pace, drawn, drawn_with_mode},
    navigation,
    preferences::ButtonLayout,
    rows::dropdown,
    surface::WindowOptions,
    testing::AppDriver,
    tree::{Node, Place, Shown},
    view::{FadeTransition, Insets, Key, Side, View, Widget, empty, label},
};

fn collect_top_toolbar_items<M>(
    node: &Node<M>,
    origin_x: f32,
    out: &mut Vec<(String, f32, f32, bool)>,
) {
    let x = origin_x + node.place.x;
    if node.left_out {
        return;
    }
    if matches!(node.shown, Shown::Centred(_)) {
        for (lane_idx, lane) in node.children.iter().enumerate() {
            if lane.left_out {
                continue;
            }
            let lane_x = x + lane.place.x;
            if lane_idx == 1 {
                if lane.place.width > 0.5 && !matches!(lane.shown, Shown::Empty) {
                    out.push((
                        "middle".to_owned(),
                        lane_x,
                        lane.place.width,
                        lane.look.clip,
                    ));
                }
            } else {
                for child in &lane.children {
                    if !child.left_out && child.place.width > 0.5 {
                        out.push((
                            format!("lane{lane_idx}"),
                            lane_x + child.place.x,
                            child.place.width,
                            child.look.clip,
                        ));
                    }
                }
            }
        }
        return;
    }
    for child in &node.children {
        collect_top_toolbar_items(child, x, out);
    }
}

fn assert_toolbar_invariants<M>(root: &Node<M>, page_x: f32, page_w: f32, ctx: &str) {
    let (toolbar, toolbar_x, _) = find_key(root, Key::of("toolbar")).expect("toolbar node");
    let mut items = Vec::new();
    collect_top_toolbar_items(toolbar, toolbar_x, &mut items);
    items.sort_by(|a, b| a.1.total_cmp(&b.1));

    let min_pill = navigation::capsule_height();
    for (tag, x, w, clipped) in &items {
        assert!(
            *x >= page_x - 0.5 && *x + *w <= page_x + page_w + 0.5,
            "{ctx}: toolbar item {tag} [{x}..{}] outside page [{page_x}..{}]",
            x + w,
            page_x + page_w
        );
        if *clipped {
            assert!(
                *w >= min_pill - 0.5,
                "{ctx}: clipped pill {tag} width {w} < capsule_height {min_pill}"
            );
        }
    }
    for pair in items.windows(2) {
        let gap = pair[1].1 - (pair[0].1 + pair[0].2);
        assert!(
            gap >= TOOLBAR_SPACING - 0.5,
            "{ctx}: toolbar items {:?} and {:?} gap {gap:.2} < {TOOLBAR_SPACING}",
            pair[0],
            pair[1]
        );
    }
}

#[test]
fn toolbar_never_overlaps_across_densities_corner_scales_and_button_sides() {
    let _loop = meridian_loop::Loop::new().expect("loop");

    let pill: View<()> = navigation::pill(label("Clipped"), Insets::x(14.0));
    assert!(
        pill.look.clip,
        "navigation::pill must clip inner content cleanly"
    );

    let layouts = [
        (
            "right",
            ButtonLayout::parse("appmenu:minimize,maximize,close"),
        ),
        (
            "left",
            ButtonLayout::parse("close,minimize,maximize:appmenu"),
        ),
    ];

    for tier in Density::ALL {
        crate::density::with_density(tier, || {
            for scale in [0.0_f32, 0.5, 1.0, 1.5, 2.0] {
                let style = Style::new(Choices {
                    density: tier,
                    corner_scale: scale,
                    ..Choices::default()
                });
                for (side_name, layout) in &layouts {
                    for width in [340.0_f32, 420.0, 560.0, 660.0, 900.0] {
                        let pending = Rc::new(RefCell::new(Vec::<AppWindowMessage>::new()));
                        let push = Rc::clone(&pending);
                        let run: Rc<dyn Fn(AppWindowMessage)> =
                            Rc::new(move |msg| push.borrow_mut().push(msg));
                        let mut win = AppWindow::on_run(None, About::default(), &run);
                        win.update(AppWindowMessage::Layout(layout.clone()));
                        win.update(AppWindowMessage::Sized(width, 600.0));

                        let build_root = |win: &AppWindow| {
                            let custom_popover = button("Jobs (2)")
                                .popover_on_press(
                                    Side::Bottom,
                                    crate::column![label("Copying files"), button("Cancel")],
                                    None,
                                )
                                .key("jobs-btn");
                            let page = Page::new(empty::<usize>().expand())
                                .title("Projects")
                                .back(0)
                                .leading(icon_button("go-next-symbolic", "Forward").on_press(1))
                                .up(icon_button("go-up-symbolic", "Up").on_press(2))
                                .middle(navigation::view_switcher(
                                    ["Explore", "Installed", "Updates (3)"],
                                    0,
                                    |idx| idx + 10,
                                ))
                                .action(
                                    dropdown(["Name", "Modified", "Size"], 0, |idx| idx + 20)
                                        .accessible_name("Sort"),
                                )
                                .action(icon_button("list-add-symbolic", "New").on_press(3))
                                .action(icon_button("edit-find-symbolic", "Find").on_press(4))
                                .action(custom_popover);
                            let body = Body::sidebar(empty().expand(), page);
                            let surface = win.managed_window(
                                Key::of("main"),
                                WindowOptions::default(),
                                body,
                                Rc::clone(&run),
                                Rc::new(|| {}),
                                scale,
                            );
                            drawn(surface.into_root().styled_in(&style), width, 600.0)
                        };

                        let mut root = build_root(&win);
                        for _ in 0..8 {
                            root.tell_laid_out(&mut Vec::new());
                            let msgs: Vec<_> = pending.borrow_mut().drain(..).collect();
                            let mut changed = false;
                            for msg in msgs {
                                changed |= win.update_changed(msg);
                            }
                            if !changed {
                                break;
                            }
                            root = build_root(&win);
                        }

                        let (page_node, page_x, _) =
                            find_key(&root, Key::of("page")).expect("page container");
                        assert_toolbar_invariants(
                            &root,
                            page_x,
                            page_node.place.width,
                            &format!("{tier:?} scale={scale} {side_name} w={width}"),
                        );
                    }
                }
            }
        });
    }
}

#[derive(Clone, Debug, PartialEq)]
enum OverflowMsg {
    Tab(usize),
    Sort(usize),
    Action(&'static str),
    SwitcherPlaced(crate::view::Placed),
}

struct OverflowOrderApp {
    tab: usize,
    sort: usize,
    picked: Vec<&'static str>,
    switcher: Option<crate::view::Placed>,
}

impl App for OverflowOrderApp {
    type Message = OverflowMsg;

    fn update(&mut self, message: OverflowMsg) {
        match message {
            OverflowMsg::Tab(tab) => self.tab = tab,
            OverflowMsg::Sort(sort) => self.sort = sort,
            OverflowMsg::Action(name) => self.picked.push(name),
            OverflowMsg::SwitcherPlaced(at) => self.switcher = Some(at),
        }
    }

    fn body(&self, _: &Context) -> Body<OverflowMsg> {
        let page = Page::new(label("Content").expand())
            .title("Catalog")
            .middle(
                navigation::view_switcher(
                    ["Explore", "Installed", "Updates (3)"],
                    self.tab,
                    OverflowMsg::Tab,
                )
                .on_placed(OverflowMsg::SwitcherPlaced),
            )
            .action(
                dropdown(["Name", "Modified", "Size"], self.sort, OverflowMsg::Sort)
                    .accessible_name("Sort"),
            )
            .action(button("Refresh").on_press(OverflowMsg::Action("refresh")))
            .action(button("Export").on_press(OverflowMsg::Action("export")));
        Body::page(page)
    }
}

#[test]
fn overflowable_actions_and_dropdown_submenu_overflow_before_view_switcher_relocates() {
    let mut driver = AppDriver::with_size(900.0, 600.0, |_| OverflowOrderApp {
        tab: 0,
        sort: 0,
        picked: Vec::new(),
        switcher: None,
    });
    let wide_sw = driver
        .with(|app| app.switcher)
        .expect("switcher placed wide");
    assert!(wide_sw.y < crate::app_window::TOOLBAR);

    // Narrow to a width where the switcher fits ONLY once actions + Dropdown overflow to the menu.
    // Find a width where Refresh/Export/Sort are in the window menu while the switcher stays at top.
    let mut overflowed_while_switcher_at_top = false;
    for step in 0..=20 {
        let w = 720 - step * 20;
        driver.resize(w as f32, 600.0);
        let sw = driver.with(|app| app.switcher).expect("switcher placed");
        if sw.y < crate::app_window::TOOLBAR {
            driver.press("Window Menu");
            let has_sort = driver.shows("Sort");
            let has_export = driver.shows("Export");
            driver.shortcut("Escape");
            if has_sort && has_export {
                overflowed_while_switcher_at_top = true;
                break;
            }
        }
    }
    assert!(
        overflowed_while_switcher_at_top,
        "overflowable Page::action items and Dropdown must overflow into window menu BEFORE view_switcher relocates"
    );

    // Open the window menu, open the overflowed Dropdown submenu ("Sort"), and choose "Size".
    driver.press("Window Menu");
    assert!(driver.shows("Sort"), "Dropdown must appear in window menu");
    driver.press("Sort");
    assert!(
        driver.shows("Size"),
        "Dropdown submenu must expose choices: {:?}",
        driver.texts()
    );
    driver.press("Size");
    assert_eq!(
        driver.with(|app| app.sort),
        2,
        "activating a choice in the overflowed Dropdown submenu must invoke the Dropdown callback"
    );

    // Narrowing further after all overflowable actions have moved forces the switcher to the bottom bar.
    driver.resize(300.0, 600.0);
    let bottom_sw = driver.with(|app| app.switcher).expect("bottom switcher");
    assert!(
        bottom_sw.y > 500.0,
        "switcher must relocate to floating bottom bar once top space runs out: {bottom_sw:?}"
    );
    assert!(
        driver.shows("Catalog"),
        "page title must appear in top toolbar once switcher relocates"
    );
}

#[derive(Clone)]
enum Tier3Msg {
    Back,
    Forward,
    JobsPlaced(crate::view::Placed),
    ForwardPlaced(crate::view::Placed),
}

struct Tier3App {
    jobs_at: Option<crate::view::Placed>,
    fwd_at: Option<crate::view::Placed>,
    back_count: usize,
    fwd_count: usize,
}

impl App for Tier3App {
    type Message = Tier3Msg;

    fn update(&mut self, message: Tier3Msg) {
        match message {
            Tier3Msg::Back => self.back_count += 1,
            Tier3Msg::Forward => self.fwd_count += 1,
            Tier3Msg::JobsPlaced(at) => self.jobs_at = Some(at),
            Tier3Msg::ForwardPlaced(at) => self.fwd_at = Some(at),
        }
    }

    fn body(&self, _: &Context) -> Body<Tier3Msg> {
        let jobs = button("Background Jobs (3)")
            .popover_on_press(
                Side::Bottom,
                crate::column![label("Copying 42 files"), button("Cancel")],
                None,
            )
            .on_placed(Tier3Msg::JobsPlaced);
        let forward = button("Scope Filters")
            .on_press(Tier3Msg::Forward)
            .on_placed(Tier3Msg::ForwardPlaced);
        let page = Page::new(empty().expand())
            .title("Documents")
            .back(Tier3Msg::Back)
            .leading(forward)
            .action(jobs);
        Body::sidebar(label("Places"), page)
    }
}

#[test]
fn custom_popover_and_secondary_leading_fall_back_to_bottom_bar_keeping_core_chrome_at_top() {
    let mut driver = AppDriver::with_size(900.0, 600.0, |_| Tier3App {
        jobs_at: None,
        fwd_at: None,
        back_count: 0,
        fwd_count: 0,
    });
    assert!(driver.with(|a| a.jobs_at).expect("jobs wide").y < crate::app_window::TOOLBAR);
    assert!(driver.with(|a| a.fwd_at).expect("fwd wide").y < crate::app_window::TOOLBAR);

    // Cramp window so custom popover and secondary leading cannot fit beside the title.
    driver.resize(330.0, 600.0);
    let jobs_narrow = driver.with(|a| a.jobs_at).expect("jobs narrow");
    let fwd_narrow = driver.with(|a| a.fwd_at).expect("fwd narrow");
    assert!(
        jobs_narrow.y > 480.0,
        "custom non-menu popover must fall back to floating bottom bar when cramped: {jobs_narrow:?}"
    );
    assert!(
        fwd_narrow.y > 480.0,
        "excess secondary leading control must fall back to floating bottom bar when cramped: {fwd_narrow:?}"
    );
    // Core top-toolbar chrome (Back, Show Sidebar, Window Menu) stays in the top toolbar.
    assert!(driver.shows("Back"));
    assert!(driver.shows("Show Sidebar"));
    assert!(driver.shows("Window Menu"));

    // Interactive presses on both Back (top) and relocated secondary leading (bottom) work.
    driver.press("Back");
    assert_eq!(driver.with(|a| a.back_count), 1);
    driver.press("Scope Filters");
    assert_eq!(driver.with(|a| a.fwd_count), 1);

    // Widening back restores both to the top toolbar.
    driver.resize(900.0, 600.0);
    assert!(driver.with(|a| a.jobs_at).expect("jobs restored").y < crate::app_window::TOOLBAR);
    assert!(driver.with(|a| a.fwd_at).expect("fwd restored").y < crate::app_window::TOOLBAR);
}

#[test]
fn fit_driven_relocation_uses_28px_hysteresis_without_actions_return_deadlock() {
    let mut driver = AppDriver::with_size(900.0, 600.0, |_| OverflowOrderApp {
        tab: 0,
        sort: 0,
        picked: Vec::new(),
        switcher: None,
    });

    // Find exact width where the switcher drops to the bottom bar.
    let mut drop_width = None;
    for w in (260..=600).rev() {
        driver.resize(w as f32, 600.0);
        let sw = driver.with(|a| a.switcher).expect("switcher");
        if sw.y > 500.0 {
            drop_width = Some(w);
            break;
        }
    }
    let drop_w = drop_width.expect("switcher must drop when narrowed enough");

    // Staying inside the 28 px hysteresis band keeps the switcher relocated (zero wobble).
    for offset in [1, 10, 20, (RELOCATION_HYSTERESIS as i32) - 2] {
        driver.resize((drop_w + offset) as f32, 600.0);
        let sw = driver.with(|a| a.switcher).expect("switcher in band");
        assert!(
            sw.y > 500.0,
            "at drop_w + {offset} ({}) switcher must stay relocated inside {RELOCATION_HYSTERESIS} px hysteresis band: {sw:?}",
            drop_w + offset
        );
    }

    // Crossing drop_w + 28 px restores the switcher to top EVEN THOUGH actions returned beside
    // the short title while the switcher was at the bottom (proves zero actions-return deadlock).
    let restore_w = drop_w + (RELOCATION_HYSTERESIS as i32) + 4;
    driver.resize(restore_w as f32, 600.0);
    let restored = driver.with(|a| a.switcher).expect("restored switcher");
    assert!(
        restored.y < crate::app_window::TOOLBAR,
        "at drop_w + {} ({restore_w}) switcher must restore cleanly without deadlock by returned actions: {restored:?}",
        restore_w - drop_w
    );
}

#[derive(Clone)]
enum ClearanceMsg {
    Tab(usize),
    ShowTall(bool),
}

struct ClearanceApp {
    tab: usize,
    tall_bar: bool,
    last_clearance: Cell<f32>,
}

impl App for ClearanceApp {
    type Message = ClearanceMsg;

    fn update(&mut self, message: ClearanceMsg) {
        match message {
            ClearanceMsg::Tab(tab) => self.tab = tab,
            ClearanceMsg::ShowTall(show) => self.tall_bar = show,
        }
    }

    fn body(&self, cx: &Context) -> Body<ClearanceMsg> {
        self.last_clearance.set(cx.bottom_clearance());
        let mut page = Page::new(empty().expand())
            .under_toolbar()
            .title("Gallery")
            .middle(navigation::view_switcher(
                ["Explore", "Installed", "Updates (3)"],
                self.tab,
                ClearanceMsg::Tab,
            ));
        if self.tall_bar {
            page = page.bottom_bar(
                navigation::floating_surface(empty().min_size(240.0, 80.0), Insets::all(4.0))
                    .key("tall-composer"),
            );
        }
        Body::page(page)
    }
}

#[test]
fn floating_bottom_bar_measures_actual_height_and_exposes_live_bottom_clearance() {
    let mut driver = AppDriver::with_size(900.0, 600.0, |_| ClearanceApp {
        tab: 0,
        tall_bar: false,
        last_clearance: Cell::new(-1.0),
    });
    assert!(
        driver.with(|a| a.last_clearance.get()).abs() < 0.5,
        "wide page without bottom bar must report 0.0 bottom_clearance"
    );

    // Relocating switcher updates live cx.bottom_clearance() on the under_toolbar page.
    driver.resize(300.0, 600.0);
    let expected_reloc = navigation::capsule_height() + 2.0 * BOTTOM_BAR_INSET;
    let reloc_clearance = driver.with(|a| a.last_clearance.get());
    assert!(
        (reloc_clearance - expected_reloc).abs() < 1.0,
        "relocated switcher must expose live bottom_clearance ~{expected_reloc}, got {reloc_clearance}"
    );

    // Restoring switcher clears bottom_clearance back to 0.0.
    driver.resize(900.0, 600.0);
    assert!(
        driver.with(|a| a.last_clearance.get()).abs() < 0.5,
        "restored switcher must return bottom_clearance to 0.0"
    );

    // Showing a taller 88 px custom bottom bar measures actual height (not hardcoded capsule_height).
    driver.send(ClearanceMsg::ShowTall(true));
    let expected_tall = 88.0 + 2.0 * BOTTOM_BAR_INSET;
    let tall_clearance = driver.with(|a| a.last_clearance.get());
    assert!(
        (tall_clearance - expected_tall).abs() < 1.5,
        "tall 88 px floating bottom bar must report actual measured clearance ~{expected_tall}, got {tall_clearance}"
    );
}

fn paint_frame<M>(
    root: &mut Node<M>,
    width: f32,
    snap_resize: bool,
    reduced: bool,
    typesetter: &mut meridian_text::Typesetter,
    ids: &mut Ids,
) -> Vec<Edit> {
    root.allocate_root(
        Place {
            x: 0.0,
            y: 0.0,
            width,
            height: 600.0,
        },
        typesetter,
    );
    let mut edits = Vec::new();
    let mode = DrawMode {
        pace: Pace {
            speed: 1.0,
            reduced,
            ..Pace::default()
        },
        snap_layout: snap_resize,
        ..DrawMode::default()
    };
    drawn_with_mode(root, typesetter, ids, &mut edits, mode, snap_resize);
    edits
}

#[test]
fn toolbar_relocation_animates_across_resize_and_crossfades_under_reduced_motion() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let style = Style::new(Choices::default());
    let pending = Rc::new(RefCell::new(Vec::<AppWindowMessage>::new()));
    let push = Rc::clone(&pending);
    let run: Rc<dyn Fn(AppWindowMessage)> = Rc::new(move |msg| push.borrow_mut().push(msg));
    let mut win = AppWindow::on_run(None, About::default(), &run);

    let make_view = |win: &AppWindow| {
        let page = Page::new(empty::<usize>().expand())
            .title("Overview")
            .middle(navigation::view_switcher(
                ["Explore", "Installed", "Updates (3)"],
                0,
                |idx| idx,
            ));
        win.managed_window(
            Key::of("reloc-anim"),
            WindowOptions::default(),
            Body::page(page),
            Rc::clone(&run),
            Rc::new(|| {}),
            1.0,
        )
        .into_root()
        .styled_in(&style)
    };

    let mut typesetter = meridian_text::Typesetter::default();
    let mut ids = Ids::default();

    win.update(AppWindowMessage::Sized(800.0, 600.0));
    let mut root = Node::new(make_view(&win));
    let _ = paint_frame(&mut root, 800.0, false, false, &mut typesetter, &mut ids);

    // Resize to 300 px -> ToolbarMiddleFit triggers switcher relocation during a resize frame.
    win.update(AppWindowMessage::Sized(300.0, 600.0));
    let _ = paint_frame(&mut root, 300.0, true, false, &mut typesetter, &mut ids);
    root.tell_laid_out(&mut Vec::new());
    for msg in pending.borrow_mut().drain(..) {
        let _ = win.update_changed(msg);
    }
    let mut gone = Vec::new();
    root.update(make_view(&win), &mut gone);
    let drop_edits = paint_frame(&mut root, 300.0, true, false, &mut typesetter, &mut ids);
    assert!(
        drop_edits.iter().any(|edit| matches!(
            edit,
            Edit::Animate(anim) if anim.channel == Channel::Translation
        )),
        "relocating switcher across resize must preserve Spring::SWIFT slide translation via transition_on_resize"
    );
    assert!(
        drop_edits.iter().any(|edit| matches!(
            edit,
            Edit::Animate(anim) if anim.channel == Channel::Opacity
        )),
        "relocating switcher across resize must emit opacity fade animation"
    );

    // Under reduced_motion, slide_fade_transition degrades to opacity crossfade only (no translation).
    let mut reduced_root = Node::new(
        View::from(crate::overlay![
            navigation::capsule([icon_button("go-home-symbolic", "Home")])
                .slide_fade_transition(meridian_motion::Spring::SWIFT, 0.0, 16.0)
                .key("pill")
        ])
        .styled_in(&style),
    );
    let mut reduced_ids = Ids::default();
    let _ = paint_frame(
        &mut reduced_root,
        400.0,
        false,
        true,
        &mut typesetter,
        &mut reduced_ids,
    );
    let mut reduced_gone = Vec::new();
    reduced_root.update(
        View::from(crate::overlay![empty::<()>().key("empty")]).styled_in(&style),
        &mut reduced_gone,
    );
    let reduced_edits = paint_frame(
        &mut reduced_root,
        400.0,
        false,
        true,
        &mut typesetter,
        &mut reduced_ids,
    );
    assert!(
        reduced_edits.iter().any(|edit| matches!(
            edit,
            Edit::Animate(anim) if anim.channel == Channel::Opacity
        )),
        "reduced_motion must still emit opacity crossfade"
    );
    assert!(
        !reduced_edits.iter().any(|edit| matches!(
            edit,
            Edit::Animate(anim) if anim.channel == Channel::Translation
        )),
        "reduced_motion must not emit slide translation: {reduced_edits:?}"
    );
}

#[test]
fn wide_toolbar_preserves_caller_action_order_when_popover_precedes_plain_action() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let style = Style::new(Choices::default());
    let run: Rc<dyn Fn(AppWindowMessage)> = Rc::new(|_| {});
    let mut win = AppWindow::on_run(None, About::default(), &run);
    win.update(AppWindowMessage::Sized(800.0, 600.0));

    let custom_popover = button("Jobs (2)")
        .popover_on_press(
            Side::Bottom,
            crate::column![label("Copying files"), button("Cancel")],
            None,
        )
        .key("popover-first");
    let plain = button("Refresh").on_press(1usize).key("plain-second");
    let page = Page::new(empty::<usize>().expand())
        .title("Files")
        .action(custom_popover)
        .action(plain);
    let view = win
        .managed_window(
            Key::of("action-order"),
            WindowOptions::default(),
            Body::page(page),
            Rc::clone(&run),
            Rc::new(|| {}),
            1.0,
        )
        .into_root()
        .styled_in(&style);
    let root = drawn(view, 800.0, 600.0);

    let (_, popover_x, _) = find_key(&root, Key::of("popover-first")).expect("popover action");
    let (_, plain_x, _) = find_key(&root, Key::of("plain-second")).expect("plain action");
    assert!(
        popover_x < plain_x,
        "custom popover before plain action must keep caller order on wide windows (popover_x={popover_x}, plain_x={plain_x})"
    );
}

#[test]
fn widening_before_relocated_size_settles_restores_bottom_popover_on_first_measurement() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let style = Style::new(Choices::default());
    let run: Rc<dyn Fn(AppWindowMessage)> = Rc::new(|_| {});
    let mut win = AppWindow::on_run(None, About::default(), &run);

    let build_root = |win: &AppWindow| {
        let custom_popover = button("Jobs (2)")
            .popover_on_press(
                Side::Bottom,
                crate::column![label("Copying files"), button("Cancel")],
                None,
            )
            .key("jobs-btn");
        let page = Page::new(empty::<usize>().expand())
            .title("Projects")
            .action(custom_popover);
        win.managed_window(
            Key::of("reloc-race"),
            WindowOptions::default(),
            Body::page(page),
            Rc::clone(&run),
            Rc::new(|| {}),
            1.0,
        )
        .into_root()
        .styled_in(&style)
    };

    // Start cramped so popovers relocate with popovers_width == 0.0.
    win.update(AppWindowMessage::Sized(320.0, 600.0));
    let _ = build_root(&win);
    assert!(
        win.update_changed(AppWindowMessage::ToolbarMiddleFit(
            "Projects".to_owned(),
            20.0,
            120.0,
        )),
        "cramped fit must relocate custom popovers to the bottom bar"
    );
    let cramped = drawn(build_root(&win), 320.0, 600.0);
    assert!(find_key(&cramped, Key::of("bottom-popovers")).is_some());

    // While still cramped, measuring the relocated capsule must not restore it.
    let mut cramped_win = AppWindow::on_run(None, About::default(), &run);
    cramped_win.update(AppWindowMessage::Sized(320.0, 600.0));
    let _ = build_root(&cramped_win);
    assert!(
        cramped_win.update_changed(AppWindowMessage::ToolbarMiddleFit(
            "Projects".to_owned(),
            20.0,
            120.0,
        ))
    );
    assert!(
        !cramped_win.update_changed(AppWindowMessage::RelocatedSized(
            "Projects".to_owned(),
            RelocatedPart::Popovers,
            88.0,
        )),
        "measuring a relocated capsule while still cramped must not restore it"
    );

    // Widen straight to 800 px before RelocatedSized settles: ToolbarMiddleFit
    // fires first (seeing width == 0.0), then RelocatedSized arrives.
    win.update(AppWindowMessage::Sized(800.0, 600.0));
    let _ = build_root(&win);
    assert!(
        !win.update_changed(AppWindowMessage::ToolbarMiddleFit(
            "Projects".to_owned(),
            500.0,
            120.0,
        )),
        "wide fit before RelocatedSized must defer restore until capsule cost is measured"
    );
    assert!(
        win.update_changed(AppWindowMessage::RelocatedSized(
            "Projects".to_owned(),
            RelocatedPart::Popovers,
            88.0,
        )),
        "first RelocatedSized measurement must re-evaluate cached wide fit and restore immediately"
    );
    let restored = drawn(build_root(&win), 800.0, 600.0);
    assert!(
        find_key(&restored, Key::of("bottom-popovers")).is_none(),
        "custom popover capsule must not remain stranded at the bottom after widening"
    );
    let (toolbar, _, _) = find_key(&restored, Key::of("toolbar")).expect("toolbar");
    assert!(
        find_key(toolbar, Key::of("jobs-btn")).is_some(),
        "custom popover button must return to the top toolbar"
    );
}

fn path_to_key<'a, M>(node: &'a Node<M>, target: Key, out: &mut Vec<&'a Node<M>>) -> bool {
    out.push(node);
    if node.key == Some(target) {
        return true;
    }
    for child in &node.children {
        if path_to_key(child, target, out) {
            return true;
        }
    }
    out.pop();
    false
}

fn has_transition_on_resize_in_subtree<M>(node: &Node<M>) -> bool {
    node.look.transition_on_resize
        || node
            .children
            .iter()
            .any(has_transition_on_resize_in_subtree)
}

fn collect_node_ids<M>(node: &Node<M>, out: &mut Vec<NodeId>) {
    if let Some((id, _)) = &node.sent.group {
        out.push(*id);
    }
    for child in &node.children {
        collect_node_ids(child, out);
    }
}

struct WindowHarness {
    win: AppWindow,
    pending: Rc<RefCell<Vec<AppWindowMessage>>>,
    run: Rc<dyn Fn(AppWindowMessage)>,
    typesetter: meridian_text::Typesetter,
    ids: Ids,
}

impl WindowHarness {
    fn new() -> Self {
        let pending = Rc::new(RefCell::new(Vec::<AppWindowMessage>::new()));
        let push = Rc::clone(&pending);
        let run: Rc<dyn Fn(AppWindowMessage)> = Rc::new(move |msg| push.borrow_mut().push(msg));
        let win = AppWindow::on_run(None, About::default(), &run);
        Self {
            win,
            pending,
            run,
            typesetter: meridian_text::Typesetter::default(),
            ids: Ids::default(),
        }
    }

    fn settle<M>(
        &mut self,
        root: &mut Node<M>,
        width: f32,
        make_view: &impl Fn(&AppWindow, &Rc<dyn Fn(AppWindowMessage)>) -> View<M>,
    ) {
        let place = Place {
            x: 0.0,
            y: 0.0,
            width,
            height: 600.0,
        };
        for _ in 0..8 {
            root.allocate_root(place, &mut self.typesetter);
            root.tell_laid_out(&mut Vec::new());
            let mut changed = false;
            for msg in self.pending.borrow_mut().drain(..) {
                changed |= self.win.update_changed(msg);
            }
            if !changed {
                break;
            }
            let mut gone = Vec::new();
            root.update(make_view(&self.win, &self.run), &mut gone);
        }
    }

    fn start<M>(
        &mut self,
        width: f32,
        reduced: bool,
        make_view: &impl Fn(&AppWindow, &Rc<dyn Fn(AppWindowMessage)>) -> View<M>,
    ) -> Node<M> {
        self.win.update(AppWindowMessage::Sized(width, 600.0));
        let mut root = Node::new(make_view(&self.win, &self.run));
        self.settle(&mut root, width, make_view);
        let _ = paint_frame(
            &mut root,
            width,
            false,
            reduced,
            &mut self.typesetter,
            &mut self.ids,
        );
        root
    }

    fn resize_and_paint<M>(
        &mut self,
        root: &mut Node<M>,
        width: f32,
        snap_resize: bool,
        reduced: bool,
        make_view: &impl Fn(&AppWindow, &Rc<dyn Fn(AppWindowMessage)>) -> View<M>,
    ) -> Vec<Edit> {
        self.win.update(AppWindowMessage::Sized(width, 600.0));
        self.settle(root, width, make_view);
        paint_frame(
            root,
            width,
            snap_resize,
            reduced,
            &mut self.typesetter,
            &mut self.ids,
        )
    }
}

fn assert_fade_scaled_enter(
    edits: &[Edit],
    node_id: NodeId,
    place: Place,
    reduced: bool,
    label: &str,
) {
    let quick = Curve::Spring {
        response: Spring::QUICK.response as f32,
    };
    let has_anim = |channel: Channel, target_x: Option<f32>| {
        edits.iter().any(|edit| {
            matches!(
                edit,
                Edit::Animate(anim)
                    if anim.node == node_id
                        && anim.channel == channel
                        && target_x.is_none_or(|v| (anim.target[0] - v).abs() < 1e-4)
                        && (target_x.is_none() || anim.curve == quick)
            )
        })
    };
    assert!(
        has_anim(Channel::Opacity, Some(1.0)),
        "{label} (reduced={reduced}): must fade opacity to 1.0 on Spring::QUICK"
    );
    let init_node = edits
        .iter()
        .find_map(|edit| match edit {
            Edit::Node { id, node } if *id == node_id => Some(node),
            _ => None,
        })
        .expect("initial Edit::Node for entering top pill");
    let init_scale = init_node.channel(Channel::Scale).expect("scale channel");
    if reduced {
        assert!(
            (init_scale[0] - 1.0).abs() < 1e-4
                && !has_anim(Channel::Scale, Some(1.0))
                && !has_anim(Channel::Translation, None),
            "{label}: reduced_motion must crossfade in place at scale 1.0, got {init_scale:?}"
        );
        return;
    }
    assert!(
        (init_scale[0] - 0.85).abs() < 1e-4 && (init_scale[1] - 0.85).abs() < 1e-4,
        "{label}: normal motion must start scaled to 0.85, got {init_scale:?}"
    );
    assert!(
        has_anim(Channel::Scale, Some(1.0)),
        "{label}: normal motion must animate scale to 1.0 on Spring::QUICK"
    );
    let init_tr = init_node
        .channel(Channel::Translation)
        .expect("translation channel");
    let expected_y = place.y + place.height * (1.0 - 0.85) / 2.0;
    assert!(
        (init_tr[1] - expected_y).abs() < 0.5,
        "{label}: must scale in place about center (expected y={expected_y:.2}, got {:.2})",
        init_tr[1]
    );
}

fn assert_toolbar_has_no_resize_translation(edits: &[Edit], toolbar_ids: &[NodeId], ctx: &str) {
    assert!(
        !edits.iter().any(|edit| matches!(
            edit,
            Edit::Animate(anim)
                if anim.channel == Channel::Translation && toolbar_ids.contains(&anim.node)
        )),
        "{ctx}: top toolbar pills must stay pinned 1:1 with zero horizontal spring glide during resize"
    );
}

fn verify_toolbar_transition_scope(scrolled: bool, style: &Style) {
    let swift = Curve::Spring {
        response: Spring::SWIFT.response as f32,
    };
    let mut harness = WindowHarness::new();
    let make_view = |win: &AppWindow, run: &Rc<dyn Fn(AppWindowMessage)>| {
        let page = if scrolled {
            Page::scrolled(empty::<usize>().min_size(0.0, 900.0))
        } else {
            Page::new(empty::<usize>().expand())
        }
        .title("Overview")
        .middle(navigation::view_switcher(
            ["Explore", "Installed", "Updates (3)"],
            0,
            |idx| idx,
        ))
        .action(button("Refresh").on_press(1));
        win.managed_window(
            Key::of(("toolbar-scope", scrolled)),
            WindowOptions::default(),
            Body::page(page),
            Rc::clone(run),
            Rc::new(|| {}),
            1.0,
        )
        .into_root()
        .styled_in(style)
    };
    let mut root = harness.start(800.0, false, &make_view);

    let (main_node, _, _) = find_key(&root, Key::of("main")).expect("main page node");
    let mut toolbar_path = Vec::new();
    assert!(path_to_key(
        main_node,
        Key::of("toolbar"),
        &mut toolbar_path
    ));
    assert!(
        toolbar_path.iter().all(|n| !n.look.transition_on_resize)
            && !has_transition_on_resize_in_subtree(*toolbar_path.last().expect("toolbar")),
        "scrolled={scrolled}: top toolbar and page ancestors must stay free of transition_on_resize"
    );
    let mut toolbar_ids = Vec::new();
    collect_node_ids(*toolbar_path.last().expect("toolbar"), &mut toolbar_ids);

    let drop_edits = harness.resize_and_paint(&mut root, 300.0, true, false, &make_view);
    collect_node_ids(
        find_key(&root, Key::of("toolbar")).expect("toolbar").0,
        &mut toolbar_ids,
    );
    assert_toolbar_has_no_resize_translation(
        &drop_edits,
        &toolbar_ids,
        &format!("scrolled={scrolled}"),
    );
    let (main_after, _, _) = find_key(&root, Key::of("main")).expect("main page after");
    assert_bottom_bar_slide_fade(main_after, &drop_edits, swift, scrolled);
}

fn assert_bottom_bar_slide_fade<M>(
    main_node: &Node<M>,
    edits: &[Edit],
    swift: Curve,
    scrolled: bool,
) {
    let mut bottom_path = Vec::new();
    assert!(path_to_key(
        main_node,
        Key::of("bottom-switcher"),
        &mut bottom_path
    ));
    assert!(
        bottom_path.iter().any(|n| n.look.transition_on_resize
            && n.look.transition.is_some_and(|(s, _)| s == Spring::SWIFT)),
        "scrolled={scrolled}: bottom overlay area inside page must retain Spring::SWIFT transition_on_resize"
    );
    let bottom_node = *bottom_path.last().expect("bottom switcher");
    assert_eq!(
        bottom_node.look.fade,
        Some(FadeTransition {
            spring: Spring::SWIFT,
            scale: None,
            offset: Point { x: 0.0, y: 16.0 },
            turn: 0.0,
            lift: 0.0,
            children_only: false,
        }),
    );
    let bottom_id = bottom_node.sent.group.as_ref().expect("bottom group").0;
    for channel in [Channel::Translation, Channel::Opacity] {
        assert!(
            edits.iter().any(|edit| matches!(
                edit,
                Edit::Animate(anim)
                    if anim.node == bottom_id && anim.channel == channel && anim.curve == swift
            )),
            "scrolled={scrolled}: bottom bar must animate {channel:?} across resize"
        );
    }
}

#[test]
fn top_toolbar_stays_outside_transition_on_resize_while_bottom_bar_keeps_slide_fade() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let style = Style::new(Choices::default());
    for scrolled in [false, true] {
        verify_toolbar_transition_scope(scrolled, &style);
    }
}

fn verify_returning_top_pills(reduced: bool, style: &Style) {
    let expected_fade = Some(FadeTransition {
        spring: Spring::QUICK,
        scale: Some(0.85),
        offset: Point::default(),
        turn: 0.0,
        lift: 0.0,
        children_only: false,
    });
    let mut harness = WindowHarness::new();
    let make_view = |win: &AppWindow, run: &Rc<dyn Fn(AppWindowMessage)>| {
        let page = Page::new(empty::<usize>().expand())
            .title("Documents")
            .leading(button("Scope Filters").on_press(1))
            .up(button("Parent Folder").on_press(2))
            .middle(navigation::view_switcher(
                ["Explore", "Installed", "Updates (3)"],
                0,
                |idx| idx + 10,
            ))
            .action(button("Refresh Library").on_press(3));
        win.managed_window(
            Key::of(("top-pill-fade", reduced)),
            WindowOptions::default(),
            Body::page(page),
            Rc::clone(run),
            Rc::new(|| {}),
            1.0,
        )
        .into_root()
        .styled_in(style)
    };

    let mut root = harness.start(280.0, reduced, &make_view);
    assert_eq!(
        find_key(&root, Key::of("title"))
            .expect("title")
            .0
            .look
            .fade,
        expected_fade
    );
    for gone_key in ["leading", "up", "switcher"] {
        assert!(find_key(&root, Key::of(gone_key)).is_none());
    }

    let return_edits = harness.resize_and_paint(&mut root, 900.0, false, reduced, &make_view);
    for pill_key in ["leading", "up", "switcher", "actions"] {
        let (pill, _, _) = find_key(&root, Key::of(pill_key)).expect(pill_key);
        assert_eq!(pill.look.fade, expected_fade, "{pill_key} fade spec");
        let node_id = pill.sent.group.as_ref().expect("pill group").0;
        assert_fade_scaled_enter(&return_edits, node_id, pill.place, reduced, pill_key);
    }
}

#[test]
fn top_toolbar_returning_pills_use_fade_scaled_quick_and_degrade_under_reduced_motion() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let style = Style::new(Choices::default());
    for reduced in [false, true] {
        verify_returning_top_pills(reduced, &style);
    }
}

fn verify_actions_overflow_recovery(snap_resize: bool, reduced: bool, style: &Style) {
    let mut harness = WindowHarness::new();
    let make_view = |win: &AppWindow, run: &Rc<dyn Fn(AppWindowMessage)>| {
        let page = Page::new(empty::<usize>().expand())
            .title("Library")
            .action(button("Refresh Library").on_press(1))
            .action(button("Export Archive").on_press(2));
        win.managed_window(
            Key::of(("actions-overflow", snap_resize, reduced)),
            WindowOptions::default(),
            Body::page(page),
            Rc::clone(run),
            Rc::new(|| {}),
            1.0,
        )
        .into_root()
        .styled_in(style)
    };

    let mut root = harness.start(800.0, reduced, &make_view);
    let (actions_wide, _, _) = find_key(&root, Key::of("actions")).expect("wide actions");
    assert!(!actions_wide.left_out && actions_wide.sent.group.is_some());
    assert_toolbar_invariants(&root, 0.0, 800.0, "wide actions");

    let _ = harness.resize_and_paint(&mut root, 280.0, snap_resize, reduced, &make_view);
    assert!(
        find_key(&root, Key::of("actions")).is_none(),
        "actions pill must unmount when all overflowable actions leave for menu"
    );
    let (holder, _, _) = find_key(&root, Key::of("actions-empty")).expect("overflow holder");
    assert!(holder.left_out && holder.sent.group.is_none());
    assert_toolbar_invariants(&root, 0.0, 280.0, "overflowed actions");

    let mut toolbar_ids = Vec::new();
    collect_node_ids(
        find_key(&root, Key::of("toolbar")).expect("toolbar").0,
        &mut toolbar_ids,
    );
    let recover_edits =
        harness.resize_and_paint(&mut root, 800.0, snap_resize, reduced, &make_view);
    let (actions_back, _, _) = find_key(&root, Key::of("actions")).expect("recovered actions");
    assert!(!actions_back.left_out && actions_back.sent.group.is_some());
    assert_toolbar_invariants(&root, 0.0, 800.0, "recovered actions");
    collect_node_ids(
        find_key(&root, Key::of("toolbar")).expect("toolbar").0,
        &mut toolbar_ids,
    );
    if snap_resize {
        assert_toolbar_has_no_resize_translation(&recover_edits, &toolbar_ids, "actions recovery");
    } else {
        let actions_id = actions_back
            .sent
            .group
            .as_ref()
            .expect("recovered actions group")
            .0;
        assert_fade_scaled_enter(
            &recover_edits,
            actions_id,
            actions_back.place,
            reduced,
            "recovered actions",
        );
    }
}

#[test]
fn actions_pill_unmounts_when_all_overflow_and_recovers_with_fade_scaled_without_overlap() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let style = Style::new(Choices::default());
    for (snap_resize, reduced) in [(true, false), (false, false), (false, true)] {
        verify_actions_overflow_recovery(snap_resize, reduced, &style);
    }
}

#[test]
fn inline_submenu_heading_and_strip_menus_overflow_into_window_menu() {
    struct InlineMenuApp {
        picked: Vec<u8>,
        placed: Option<crate::view::Placed>,
    }

    #[derive(Clone)]
    enum InlineMsg {
        Pick(u8),
        Placed(crate::view::Placed),
    }

    impl App for InlineMenuApp {
        type Message = InlineMsg;

        fn update(&mut self, msg: InlineMsg) {
            match msg {
                InlineMsg::Pick(v) => self.picked.push(v),
                InlineMsg::Placed(at) => self.placed = Some(at),
            }
        }

        fn body(&self, _: &Context) -> Body<InlineMsg> {
            let menu_btn = button("View Options")
                .popover_on_press(
                    Side::Bottom,
                    crate::menu([
                        vec![
                            crate::MenuItem::heading("Layout"),
                            crate::MenuItem::strip([
                                crate::MenuItem::new("Compact", InlineMsg::Pick(1)),
                                crate::MenuItem::new("Wide", InlineMsg::Pick(2)),
                            ]),
                        ],
                        vec![crate::MenuItem::inline_submenu(
                            "Sort By",
                            [vec![
                                crate::MenuItem::new("Name", InlineMsg::Pick(3)),
                                crate::MenuItem::new("Date", InlineMsg::Pick(4)),
                            ]],
                        )],
                    ]),
                    None,
                )
                .on_placed(InlineMsg::Placed);
            Body::page(
                Page::new(empty().expand())
                    .title("Workspace Documents")
                    .action(menu_btn),
            )
        }
    }

    let mut driver = AppDriver::with_size(900.0, 600.0, |_| InlineMenuApp {
        picked: Vec::new(),
        placed: None,
    });
    assert!(driver.with(|a| a.placed).expect("wide placed").y < crate::app_window::TOOLBAR);

    driver.resize(260.0, 600.0);
    assert!(
        !driver.shows("View Options"),
        "menu button with heading, strip, and inline submenu must overflow into window menu"
    );
    driver.press("Window Menu");
    assert!(
        driver.shows("View Options"),
        "overflowed menu button must appear as submenu inside window menu"
    );
}

#[test]
fn disabled_on_press_maybe_none_toolbar_buttons_overflow_into_window_menu() {
    fn find_menu_item_insensitive<M>(node: &Node<M>, wanted: &str) -> Option<bool> {
        if let Some(handlers) = node.handlers.get()
            && handlers
                .access
                .as_deref()
                .and_then(|access| access.name.as_deref())
                == Some(wanted)
            && handlers.access.as_deref().and_then(|access| access.role)
                == Some(crate::access::Role::MenuItem)
        {
            return Some(handlers.insensitive);
        }
        if let Some(popover) = &node.popover
            && let Some(found) = find_menu_item_insensitive(&popover.root, wanted)
        {
            return Some(found);
        }
        node.children
            .iter()
            .find_map(|child| find_menu_item_insensitive(child, wanted))
    }

    struct DisabledActionsApp;

    impl App for DisabledActionsApp {
        type Message = ();

        fn update(&mut self, (): ()) {}

        fn body(&self, _: &Context) -> Body<()> {
            Body::page(
                Page::new(empty().expand())
                    .title("Workspace Documents")
                    .action(
                        icon_button("document-save-symbolic", "Save Document").on_press_maybe(None),
                    )
                    .action(button("Export PDF").on_press_maybe(None)),
            )
        }
    }

    let mut driver = AppDriver::with_size(260.0, 600.0, |_| DisabledActionsApp);
    driver.press("Window Menu");
    assert_eq!(
        find_menu_item_insensitive(driver.primary_root(), "Save Document"),
        Some(true),
        "disabled icon_button with on_press_maybe(None) must overflow into window menu as a disabled MenuItem"
    );
    assert_eq!(
        find_menu_item_insensitive(driver.primary_root(), "Export PDF"),
        Some(true),
        "disabled text button with on_press_maybe(None) must overflow into window menu as a disabled MenuItem"
    );
}

#[test]
fn lone_leading_controls_relocate_when_cramped_and_restore_on_widen_via_layout() {
    struct LeadingApp;

    impl App for LeadingApp {
        type Message = ();

        fn update(&mut self, (): ()) {}

        fn body(&self, _: &Context) -> Body<()> {
            let page = Page::new(empty().expand())
                .title("Processes Overview")
                .leading(button("Applications").key("lead-apps").on_press(()))
                .leading(button("Process Tree").key("lead-tree").on_press(()))
                .leading(button("All Processes").key("lead-all").on_press(()))
                .action(icon_button("edit-find-symbolic", "Search").on_press(()));
            Body::sidebar(empty().expand(), page)
        }
    }

    let mut driver = AppDriver::with_size(1100.0, 600.0, |_| LeadingApp);
    let (toolbar, _, _) = find_key(driver.primary_root(), Key::of("toolbar")).expect("toolbar");
    assert!(
        find_key(toolbar, Key::of("lead-apps")).is_some(),
        "leading controls start in the top toolbar when wide"
    );
    assert!(find_key(driver.primary_root(), Key::of("bottom-leading")).is_none());

    // Cramped width still above SPLIT_WIDTH (600 px) so sidebar stays docked and
    // squeezes the page toolbar, relocating lone page.leading into the bottom bar.
    driver.resize(620.0, 600.0);
    assert!(
        find_key(driver.primary_root(), Key::of("bottom-leading")).is_some(),
        "cramped split page must relocate lone leading controls to bottom-leading"
    );

    driver.resize(1100.0, 600.0);
    assert!(
        find_key(driver.primary_root(), Key::of("bottom-leading")).is_none(),
        "widening must restore lone leading controls out of bottom-leading"
    );
    let (toolbar, _, _) = find_key(driver.primary_root(), Key::of("toolbar")).expect("toolbar");
    assert!(
        find_key(toolbar, Key::of("lead-apps")).is_some(),
        "leading controls must return to the top toolbar on resize wider"
    );
}

#[test]
fn lone_custom_popover_relocates_when_cramped_and_restores_on_widen_via_layout() {
    struct PopoverApp;

    impl App for PopoverApp {
        type Message = ();

        fn update(&mut self, (): ()) {}

        fn body(&self, _: &Context) -> Body<()> {
            let filter = button("Filter Options")
                .key("custom-filter")
                .popover_on_press(Side::Bottom, label("Custom filter panel"), None);
            Body::page(
                Page::new(empty().expand())
                    .title("Workspace Documents")
                    .action(filter),
            )
        }
    }

    let mut driver = AppDriver::with_size(900.0, 600.0, |_| PopoverApp);
    let (toolbar, _, _) = find_key(driver.primary_root(), Key::of("toolbar")).expect("toolbar");
    assert!(find_key(toolbar, Key::of("custom-filter")).is_some());
    assert!(find_key(driver.primary_root(), Key::of("bottom-popovers")).is_none());

    driver.resize(280.0, 600.0);
    assert!(
        find_key(driver.primary_root(), Key::of("bottom-popovers")).is_some(),
        "cramped toolbar must relocate lone custom popover to bottom-popovers"
    );

    driver.resize(900.0, 600.0);
    assert!(
        find_key(driver.primary_root(), Key::of("bottom-popovers")).is_none(),
        "widening must restore lone custom popover out of bottom-popovers"
    );
    let (toolbar, _, _) = find_key(driver.primary_root(), Key::of("toolbar")).expect("toolbar");
    assert!(
        find_key(toolbar, Key::of("custom-filter")).is_some(),
        "lone custom popover must return to the top toolbar on resize wider"
    );
}

#[test]
fn switching_from_leading_to_narrow_bottom_bar_clears_stale_leading_relocation() {
    struct AdaptiveLeadingApp;

    impl App for AdaptiveLeadingApp {
        type Message = ();

        fn update(&mut self, (): ()) {}

        fn body(&self, cx: &Context) -> Body<()> {
            let page = Page::new(empty().expand())
                .title("Processes Overview")
                .action(icon_button("edit-find-symbolic", "Search").on_press(()));
            let page = if cx.narrow() {
                page.bottom_bar(
                    navigation::capsule([
                        button("Apps").key("narrow-apps").on_press(()),
                        button("Tree").key("narrow-tree").on_press(()),
                        button("All").key("narrow-all").on_press(()),
                    ])
                    .key("narrow-switcher"),
                )
            } else {
                page.leading(button("Applications").key("lead-apps").on_press(()))
                    .leading(button("Process Tree").key("lead-tree").on_press(()))
                    .leading(button("All Processes").key("lead-all").on_press(()))
            };
            Body::sidebar(empty().expand(), page)
        }
    }

    let mut driver = AppDriver::with_size(1100.0, 600.0, |_| AdaptiveLeadingApp);
    // Cramp above SPLIT_WIDTH so leading_dropped becomes true.
    driver.resize(620.0, 600.0);
    assert!(find_key(driver.primary_root(), Key::of("bottom-leading")).is_some());

    // Cross below SPLIT_WIDTH so cx.narrow() switches controls into page.bottom_bar
    // and page.leading becomes empty (has_sec_leading = false).
    driver.resize(500.0, 600.0);
    assert!(find_key(driver.primary_root(), Key::of("narrow-switcher")).is_some());
    assert!(find_key(driver.primary_root(), Key::of("bottom-leading")).is_none());

    // Widen straight back: stale leading_dropped must already be cleared so
    // controls appear directly in the top toolbar instead of sticking at the bottom.
    driver.resize(1100.0, 600.0);
    assert!(
        find_key(driver.primary_root(), Key::of("bottom-leading")).is_none(),
        "stale leading_dropped must not strand controls at the bottom after returning from narrow mode"
    );
    let (toolbar, _, _) = find_key(driver.primary_root(), Key::of("toolbar")).expect("toolbar");
    assert!(
        find_key(toolbar, Key::of("lead-apps")).is_some(),
        "leading controls must render in the top toolbar after returning from narrow mode"
    );
}
