use std::{cell::RefCell, rc::Rc};

use meridian_canvas::{Channel, Curve, Edit, NodeData, NodeId, Tree};
use meridian_style::{Choices, Style};
use meridian_text::Typesetter;

use super::find_key;
use crate::{
    WidgetLayout,
    about::About,
    app_window::{
        AppWindow, AppWindowMessage, Body, Page, toolbar::HEADER_BAND_FADE, toolbar_height,
    },
    draw::{DrawMode, Ids, Pace, drawn_with_gone},
    input::Fingers,
    seat::Input,
    surface::WindowOptions,
    tree::{Node, Place, Scrolled, Shown},
    view::{Axis, Finger, Key, Modifiers, ScrollPastTop, View, Widget, empty, label, scroll},
};

struct FrameDriver<M = ()> {
    win: AppWindow,
    run: Rc<dyn Fn(AppWindowMessage)>,
    seen: Rc<RefCell<Vec<AppWindowMessage>>>,
    typesetter: Typesetter,
    ids: Ids,
    canvas: Tree,
    root: Option<Node<M>>,
    gone: Vec<Node<M>>,
    size: (f32, f32),
    style: Style,
    mode: DrawMode,
}

impl<M: Clone + 'static> FrameDriver<M> {
    fn new(width: f32, height: f32, style: &Style, pace: Pace) -> Self {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let sink = Rc::clone(&seen);
        let run: Rc<dyn Fn(AppWindowMessage)> = Rc::new(move |msg| sink.borrow_mut().push(msg));
        let mut win = AppWindow::on_run(None, About::default(), &run);
        win.update(AppWindowMessage::Sized(width, height));
        Self {
            win,
            run,
            seen,
            typesetter: Typesetter::default(),
            ids: Ids::default(),
            canvas: Tree::default(),
            root: None,
            gone: Vec::new(),
            size: (width, height),
            style: *style,
            mode: DrawMode {
                pace,
                ..DrawMode::default()
            },
        }
    }

    fn drain_messages(&mut self) -> Vec<AppWindowMessage> {
        let msgs: Vec<_> = self.seen.borrow_mut().drain(..).collect();
        for msg in &msgs {
            self.win.update(msg.clone());
        }
        msgs
    }

    fn step(&mut self, body: Body<M>) -> Vec<Edit> {
        let surface = self.win.managed_window(
            Key::of("main"),
            WindowOptions::default(),
            body,
            Rc::clone(&self.run),
            Rc::new(|| {}),
            self.style.corner_scale,
        );
        let mut view = surface.into_root();
        view.in_style(&self.style);
        let area = Place {
            x: 0.0,
            y: 0.0,
            width: self.size.0,
            height: self.size.1,
        };
        let root = match self.root.as_mut() {
            Some(root) => {
                root.update(view, &mut self.gone);
                root
            }
            None => self.root.insert(Node::new(view)),
        };
        root.allocate_root(area, &mut self.typesetter);
        let mut edits = Vec::new();
        drawn_with_gone(
            root,
            &mut self.gone,
            &mut self.typesetter,
            &mut self.ids,
            &mut edits,
            self.mode,
            false,
        );
        let mut effects = Vec::new();
        for edit in &edits {
            self.canvas
                .apply(edit.clone(), &mut effects)
                .unwrap_or_else(|err| panic!("invalid canvas edit {edit:?}: {err}"));
        }
        self.ids.sent();
        edits
    }

    fn settle(&mut self, cookie: u32) {
        let root = self.root.as_mut().expect("drawn root");
        root.settle(cookie, &mut self.gone, &mut Vec::new());
    }

    fn root(&self) -> &Node<M> {
        self.root.as_ref().expect("drawn root")
    }

    fn root_mut(&mut self) -> &mut Node<M> {
        self.root.as_mut().expect("drawn root")
    }
}

#[derive(Clone, Copy)]
enum TableTab {
    Grid,
    Table(&'static str),
    MemoTable,
}

fn make_table_tab_body(
    tab: TableTab,
    clearance: f32,
    past_top: Option<bool>,
) -> Body<Option<crate::Sorted>> {
    let content: View<Option<crate::Sorted>> = match tab {
        TableTab::Grid => scroll(
            Axis::Down,
            empty::<Option<crate::Sorted>>().min_size(0.0, 1200.0),
        )
        .scroll_insets(clearance, 0.0)
        .key("tab-grid")
        .into(),
        TableTab::Table(key) => crate::table(
            [
                crate::TableColumn::new("Name"),
                crate::TableColumn::new("Size").width(90.0),
            ],
            40,
            |row, col| label(format!("{row}-{col}")),
        )
        .sorted(None, Some)
        .top_clearance(clearance)
        .key(key)
        .into(),
        TableTab::MemoTable => crate::memo((40usize, clearance.to_bits()), |&(rows, bits)| {
            crate::table(
                [
                    crate::TableColumn::new("Name"),
                    crate::TableColumn::new("Size").width(90.0),
                ],
                rows,
                |row, col| label(format!("{row}-{col}")),
            )
            .top_clearance(f32::from_bits(bits))
            .into()
        })
        .key("tab-memo-table"),
    };
    let mut page = Page::new(content).title("Files").under_toolbar();
    if let Some(past) = past_top {
        page = page.scrolled_past_top(past);
    }
    Body::page(page)
}

fn find_scroll_mut<M>(node: &mut Node<M>) -> Option<&mut Scrolled> {
    if let Shown::Scroll(scrolled) = &mut node.shown {
        return Some(scrolled);
    }
    node.children.iter_mut().find_map(find_scroll_mut)
}

fn group_id<M>(node: &Node<M>) -> Option<NodeId> {
    node.sent.group.as_ref().map(|(id, _)| *id)
}

fn opacity_anims(edits: &[Edit], node: NodeId) -> Vec<(f32, Curve, u32)> {
    edits
        .iter()
        .filter_map(|edit| match edit {
            Edit::Animate(anim) if anim.node == node && anim.channel == Channel::Opacity => {
                Some((anim.target[0], anim.curve, anim.cookie))
            }
            _ => None,
        })
        .collect()
}

fn is_destroyed(edits: &[Edit], node: NodeId) -> bool {
    edits
        .iter()
        .any(|edit| matches!(edit, Edit::Destroy(id) if *id == node))
}

fn node_sent_opacity(edits: &[Edit], node: NodeId) -> Vec<f32> {
    edits
        .iter()
        .filter_map(|edit| match edit {
            Edit::Node {
                id,
                node: NodeData::Group(group),
            } if *id == node => Some(group.opacity),
            _ => None,
        })
        .collect()
}

fn expected_band_curve() -> Curve {
    Curve::Spring {
        response: HEADER_BAND_FADE.response as f32,
    }
}

fn assert_opacity_anim(edits: &[Edit], node: NodeId, target: f32, context: &str) -> u32 {
    let anims = opacity_anims(edits, node);
    let expected = expected_band_curve();
    let found = anims
        .iter()
        .find(|&&(t, curve, _)| (t - target).abs() < 1e-4 && curve == expected);
    match found {
        Some(&(_, _, cookie)) => cookie,
        None => panic!(
            "{context}: expected Opacity -> {target} on {expected:?} for {node:?}, got {anims:?}"
        ),
    }
}

#[test]
fn case_a_toolbar_header_band_animates_enter_exit_reversal_and_reduced_motion() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let cases = [
        (true, None, Pace::default()),
        (true, Some(false), Pace::default()),
        (false, None, Pace::default()),
        (false, Some(false), Pace::default()),
        (
            true,
            Some(false),
            Pace {
                reduced: true,
                ..Pace::default()
            },
        ),
    ];
    for (glass_apps, toolbar_hidden, pace) in cases {
        let style = Style::new(Choices {
            app: true,
            glass: true,
            glass_apps,
            ..Choices::default()
        });
        let mut driver = FrameDriver::new(700.0, 500.0, &style, pace);
        let make = |past_top: bool| {
            let mut page = Page::new(empty::<()>().expand())
                .under_toolbar()
                .title("Document")
                .scrolled_past_top(past_top);
            if let Some(hidden) = toolbar_hidden {
                page = page.toolbar_hidden(hidden);
            }
            Body::page(page)
        };

        let _ = driver.step(make(false));
        assert!(find_key(driver.root(), Key::of("scrolled-header-band")).is_none());

        let enter_edits = driver.step(make(true));
        let (band, _, _) = find_key(driver.root(), Key::of("scrolled-header-band"))
            .expect("scrolled-header-band mounted on enter");
        let band_id = group_id(band).expect("band group id");
        assert_opacity_anim(&enter_edits, band_id, 1.0, "case A enter");

        let exit_edits = driver.step(make(false));
        assert!(
            !is_destroyed(&exit_edits, band_id),
            "case A exit must fade out instead of destroying immediately"
        );
        let exit_cookie = assert_opacity_anim(&exit_edits, band_id, 0.0, "case A exit");
        assert_ne!(
            exit_cookie, 0,
            "departing fade-out must carry settle cookie"
        );

        let reverse_edits = driver.step(make(true));
        let (rev_band, _, _) = find_key(driver.root(), Key::of("scrolled-header-band"))
            .expect("scrolled-header-band remounted on reversal");
        let rev_id = group_id(rev_band).expect("reversed band group id");
        assert_eq!(rev_id, band_id, "rapid reversal must reuse departing group");
        assert!(!is_destroyed(&reverse_edits, band_id));
        assert!(
            !node_sent_opacity(&reverse_edits, band_id)
                .iter()
                .any(|op| op.abs() < 1e-4),
            "rapid reversal must not reset opacity to 0"
        );
        assert_opacity_anim(&reverse_edits, band_id, 1.0, "case A reversal");

        let second_exit = driver.step(make(false));
        let cookie = assert_opacity_anim(&second_exit, band_id, 0.0, "case A second exit");
        driver.settle(cookie);
        let settled_edits = driver.step(make(false));
        assert!(
            is_destroyed(&settled_edits, band_id),
            "settling departing header band must destroy its canvas group"
        );
    }
}

#[test]
fn case_b_narrow_list_top_fades_header_band_without_remounting() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let style = Style::new(Choices {
        app: true,
        glass: true,
        glass_apps: true,
        ..Choices::default()
    });
    let mut driver = FrameDriver::new(400.0, 600.0, &style, Pace::default());
    let make = || {
        Body::list(
            scroll(Axis::Down, label("Rows").min_size(200.0, 1200.0)).key("list-scroll"),
            None,
            (),
        )
        .list_title("Threads")
    };

    let _ = driver.step(make());
    let (top_before, _, _) =
        find_key(driver.root(), Key::of("narrow-list-top")).expect("narrow-list-top");
    let top_id = group_id(top_before).expect("narrow-list-top group");

    driver.win.update(AppWindowMessage::PageScrolled(
        "\0list:Threads".to_owned(),
        ScrollPastTop::plain(true),
    ));
    let enter_edits = driver.step(make());
    let (top_scrolled, _, _) =
        find_key(driver.root(), Key::of("narrow-list-top")).expect("narrow-list-top scrolled");
    assert_eq!(group_id(top_scrolled), Some(top_id));
    let (band, _, _) =
        find_key(driver.root(), Key::of("scrolled-header-band")).expect("narrow header band");
    let band_id = group_id(band).expect("narrow header band id");
    assert_opacity_anim(&enter_edits, band_id, 1.0, "case B enter");

    driver.win.update(AppWindowMessage::PageScrolled(
        "\0list:Threads".to_owned(),
        ScrollPastTop::plain(false),
    ));
    let exit_edits = driver.step(make());
    let (top_after, _, _) =
        find_key(driver.root(), Key::of("narrow-list-top")).expect("narrow-list-top after");
    assert_eq!(group_id(top_after), Some(top_id));
    assert!(!is_destroyed(&exit_edits, band_id));
    assert_opacity_anim(&exit_edits, band_id, 0.0, "case B exit");

    driver.win.update(AppWindowMessage::PageScrolled(
        "\0list:Threads".to_owned(),
        ScrollPastTop::plain(true),
    ));
    let rev_edits = driver.step(make());
    let (rev_band, _, _) =
        find_key(driver.root(), Key::of("scrolled-header-band")).expect("reversed narrow band");
    assert_eq!(group_id(rev_band), Some(band_id));
    assert_opacity_anim(&rev_edits, band_id, 1.0, "case B reversal");
}

#[test]
fn case_c_table_unified_header_backdrop_fades_across_tab_switches() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let style = Style::new(Choices {
        app: true,
        glass: true,
        glass_apps: true,
        ..Choices::default()
    });
    let clearance = toolbar_height(style.corner_scale);
    let mut driver = FrameDriver::new(700.0, 500.0, &style, Pace::default());

    let _ = driver.step(make_table_tab_body(TableTab::Grid, clearance, Some(false)));

    let enter_edits = driver.step(make_table_tab_body(
        TableTab::Table("t1"),
        clearance,
        Some(true),
    ));
    let (first_backdrop, _, _) =
        find_key(driver.root(), Key::of("table-header-backdrop")).expect("table 1 backdrop");
    let first_id = group_id(first_backdrop).expect("table 1 backdrop id");
    assert_opacity_anim(&enter_edits, first_id, 1.0, "case C grid->table enter");

    let switch_edits = driver.step(make_table_tab_body(
        TableTab::Table("t2"),
        clearance,
        Some(true),
    ));
    let (second_backdrop, _, _) =
        find_key(driver.root(), Key::of("table-header-backdrop")).expect("table 2 backdrop");
    let second_id = group_id(second_backdrop).expect("table 2 backdrop id");
    assert!(
        opacity_anims(&switch_edits, second_id).is_empty(),
        "switching between two scrolled Table tabs must keep the unified backdrop continuous"
    );

    let exit_edits = driver.step(make_table_tab_body(TableTab::Grid, clearance, Some(false)));
    assert!(find_key(driver.root(), Key::of("table-header-backdrop")).is_none());
    assert!(!is_destroyed(&exit_edits, second_id));
    let exit_cookie = assert_opacity_anim(&exit_edits, second_id, 0.0, "case C table->grid exit");
    assert_ne!(exit_cookie, 0);

    driver.settle(exit_cookie);
    let settled_edits = driver.step(make_table_tab_body(TableTab::Grid, clearance, Some(false)));
    assert!(is_destroyed(&settled_edits, second_id));
}

#[test]
fn case_c_memo_table_and_auto_scroll_fade_while_preserving_sort_clicks() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let style = Style::new(Choices {
        app: true,
        glass: true,
        glass_apps: true,
        ..Choices::default()
    });
    let clearance = toolbar_height(style.corner_scale);
    let mut driver = FrameDriver::new(700.0, 500.0, &style, Pace::default());

    let _ = driver.step(make_table_tab_body(
        TableTab::MemoTable,
        clearance,
        Some(false),
    ));
    driver.root_mut().tell_laid_out(&mut Vec::new());
    let _ = driver.drain_messages();
    let _ = driver.step(make_table_tab_body(TableTab::Grid, clearance, Some(false)));

    let memo_enter = driver.step(make_table_tab_body(
        TableTab::MemoTable,
        clearance,
        Some(true),
    ));
    driver.root_mut().tell_laid_out(&mut Vec::new());
    let memo_enter = if find_key(driver.root(), Key::of("table-header-backdrop")).is_none() {
        let _ = driver.drain_messages();
        driver.step(make_table_tab_body(
            TableTab::MemoTable,
            clearance,
            Some(true),
        ))
    } else {
        memo_enter
    };
    let (memo_backdrop, _, _) =
        find_key(driver.root(), Key::of("table-header-backdrop")).expect("memo backdrop");
    let memo_id = group_id(memo_backdrop).expect("memo backdrop id");
    assert_opacity_anim(&memo_enter, memo_id, 1.0, "case C memo table enter");

    let memo_exit = driver.step(make_table_tab_body(
        TableTab::Table("t3"),
        clearance,
        Some(false),
    ));
    assert!(!is_destroyed(&memo_exit, memo_id));
    let memo_cookie = assert_opacity_anim(
        &memo_exit,
        memo_id,
        0.0,
        "case C memo->unscrolled table exit",
    );

    let mut fingers = Fingers::default();
    let now = std::time::Instant::now();
    let mut told = Vec::new();
    for input in [
        Input::Down {
            by: Finger::Pointer,
            x: 640.0,
            y: clearance + 18.0,
            keys: Modifiers::default(),
        },
        Input::Up {
            by: Finger::Pointer,
        },
    ] {
        fingers.take(
            driver.root_mut(),
            &input,
            now,
            now,
            &mut told,
            &mut Vec::new(),
        );
    }
    assert_eq!(
        told,
        [Some(crate::Sorted {
            column: 1,
            ascending: true,
        })],
        "column header sort click must remain responsive while old backdrop fades out"
    );
    driver.settle(memo_cookie);
    let _ = driver.step(make_table_tab_body(
        TableTab::Table("t3"),
        clearance,
        Some(false),
    ));

    find_scroll_mut(driver.root_mut())
        .expect("table scroll")
        .offset = 64.0;
    driver.root_mut().tell_laid_out(&mut Vec::new());
    let _ = driver.drain_messages();
    let auto_enter = driver.step(make_table_tab_body(TableTab::Table("t3"), clearance, None));
    let (auto_backdrop, _, _) =
        find_key(driver.root(), Key::of("table-header-backdrop")).expect("auto backdrop");
    let auto_id = group_id(auto_backdrop).expect("auto backdrop id");
    assert_opacity_anim(&auto_enter, auto_id, 1.0, "case C auto scroll enter");

    let auto_exit = driver.step(make_table_tab_body(TableTab::Grid, clearance, None));
    assert!(!is_destroyed(&auto_exit, auto_id));
    assert_opacity_anim(&auto_exit, auto_id, 0.0, "case C auto table->grid exit");
}

#[test]
fn case_d_sidebar_and_list_page_switches_fade_header_band_smoothly() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let style = Style::new(Choices {
        app: true,
        glass: true,
        glass_apps: true,
        ..Choices::default()
    });

    for is_list in [false, true] {
        assert_sidebar_or_list_static_switch(&style, is_list);
        assert_sidebar_or_list_auto_and_keyed_switch(&style, is_list);
    }
}

fn wrap_sidebar_or_list(page: Page<()>, is_list: bool) -> Body<()> {
    if is_list {
        Body::list(empty().expand(), Some(page), ())
    } else {
        Body::sidebar(empty().expand(), page)
    }
}

fn assert_sidebar_or_list_static_switch(style: &Style, is_list: bool) {
    let mut driver = FrameDriver::new(900.0, 600.0, style, Pace::default());

    let _ = driver.step(wrap_sidebar_or_list(
        Page::scrolled(empty::<()>().min_size(0.0, 1200.0))
            .title("Appearance")
            .scrolled_past_top(true),
        is_list,
    ));
    let (toolbar_before, _, _) =
        find_key(driver.root(), Key::of("toolbar")).expect("toolbar before");
    let toolbar_id = group_id(toolbar_before).expect("toolbar id");
    let (band, _, _) =
        find_key(driver.root(), Key::of("scrolled-header-band")).expect("scrolled band");
    let first_band_id = group_id(band).expect("band id");

    let exit_edits = driver.step(wrap_sidebar_or_list(
        Page::new(empty::<()>().expand()).title("About"),
        is_list,
    ));
    let (toolbar_static, _, _) =
        find_key(driver.root(), Key::of("toolbar")).expect("toolbar on Page::new");
    assert_eq!(
        group_id(toolbar_static),
        Some(toolbar_id),
        "is_list={is_list}: toolbar must stay persistent across Page::scrolled -> Page::new"
    );
    assert!(!is_destroyed(&exit_edits, first_band_id));
    let cookie = assert_opacity_anim(
        &exit_edits,
        first_band_id,
        0.0,
        "case D scrolled->static exit",
    );
    driver.settle(cookie);
    let _ = driver.step(wrap_sidebar_or_list(
        Page::new(empty::<()>().expand()).title("About"),
        is_list,
    ));

    let enter_edits = driver.step(wrap_sidebar_or_list(
        Page::scrolled(empty::<()>().min_size(0.0, 1200.0))
            .title("Display")
            .scrolled_past_top(true),
        is_list,
    ));
    let (display_band, _, _) =
        find_key(driver.root(), Key::of("scrolled-header-band")).expect("band on Display");
    let display_band_id = group_id(display_band).expect("display band id");
    assert_opacity_anim(
        &enter_edits,
        display_band_id,
        1.0,
        "case D static->scrolled enter",
    );
}

fn assert_sidebar_or_list_auto_and_keyed_switch(style: &Style, is_list: bool) {
    let mut driver = FrameDriver::new(900.0, 600.0, style, Pace::default());

    let _ = driver.step(wrap_sidebar_or_list(
        Page::scrolled(empty::<()>().min_size(0.0, 1200.0)).title("Sound"),
        is_list,
    ));
    find_scroll_mut(driver.root_mut())
        .expect("sound scroll")
        .offset = 96.0;
    driver.root_mut().tell_laid_out(&mut Vec::new());
    let _ = driver.drain_messages();
    let sound_enter = driver.step(wrap_sidebar_or_list(
        Page::scrolled(empty::<()>().min_size(0.0, 1200.0)).title("Sound"),
        is_list,
    ));
    let (sound_band, _, _) =
        find_key(driver.root(), Key::of("scrolled-header-band")).expect("sound band");
    let sound_id = group_id(sound_band).expect("sound band id");
    assert_opacity_anim(&sound_enter, sound_id, 1.0, "case D auto scroll enter");

    let switch_unscrolled = driver.step(wrap_sidebar_or_list(
        Page::scrolled(empty::<()>().min_size(0.0, 1200.0)).title("Power"),
        is_list,
    ));
    assert!(find_key(driver.root(), Key::of("scrolled-header-band")).is_none());
    assert!(!is_destroyed(&switch_unscrolled, sound_id));
    assert_opacity_anim(
        &switch_unscrolled,
        sound_id,
        0.0,
        "case D unkeyed scrolled->unscrolled page switch",
    );

    let _ = driver.step(wrap_sidebar_or_list(
        Page::scrolled(empty::<()>().min_size(0.0, 1200.0))
            .title("Network")
            .key("net")
            .scrolled_past_top(true),
        is_list,
    ));
    let (net_page, _, _) =
        find_key(driver.root(), Key::of(Key::of("net"))).expect("keyed page net");
    let net_id = group_id(net_page).expect("net page group");
    let keyed_switch = driver.step(wrap_sidebar_or_list(
        Page::scrolled(empty::<()>().min_size(0.0, 1200.0))
            .title("Bluetooth")
            .key("bt"),
        is_list,
    ));
    assert!(!is_destroyed(&keyed_switch, net_id));
    assert!(
        opacity_anims(&keyed_switch, net_id)
            .iter()
            .any(|(target, _, _)| target.abs() < 1e-4),
        "is_list={is_list}: keyed scrolled page must crossfade out smoothly"
    );
}
