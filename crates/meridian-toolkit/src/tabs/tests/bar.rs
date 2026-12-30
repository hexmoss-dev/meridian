use meridian_canvas::{Channel, Edit};
use meridian_text::Typesetter;

use super::super::{TabItem, tab_bar, tab_bar_items};
use super::{find_close, find_key, find_tabs, send_move, send_tap, sent_opacity};
use crate::{
    Context, MenuItem, Role, Widget, WidgetLayout, access,
    draw::{DrawMode, Ids, REVEAL_TOUCH_REST, drawn, drawn_with, drawn_with_mode},
    input::{Fingers, Frame, Secondary, middle, secondary},
    navigation::CAPSULE,
    seat::Input,
    surface::{Component, LayerOptions, Surface, layer},
    testing::Driver,
    tree::Node,
    view::{Axis, Finger, Key, Modifiers, ScrollSource, View, empty},
};

#[test]
fn tab_bar_items_supports_leading_accent_tooltip_non_closable_and_hooks() {
    let items = [
        TabItem::new("Pinned")
            .closable(false)
            .accent([0.2, 0.6, 0.9, 1.0])
            .tooltip("Pinned tab")
            .leading(empty().min_size(10.0, 10.0).key("spin")),
        TabItem::new("Scratch"),
    ];
    let bar: View<i32> = tab_bar_items(
        items,
        0,
        |i| i32::try_from(i).unwrap_or(0),
        |i| 10 + i32::try_from(i).unwrap_or(0),
    )
    .on_new_tab(99)
    .on_new_tab_menu(|_, _| 100)
    .on_wheel(|dx, dy| (dx + dy) as i32)
    .into();
    let node = Node::new(bar);
    assert!(node.handlers.get().is_some_and(|h| h.wheel.is_some()));
}

#[test]
fn tab_bar_measures_natural_width_fires_wheel_over_tabs_and_respects_focusable_false() {
    fn any_focusable<M>(node: &Node<M>) -> bool {
        node.focusable() || node.children.iter().any(any_focusable)
    }

    let make_bar = || -> View<i32> {
        tab_bar_items(
            [TabItem::new("One"), TabItem::new("Two")],
            0,
            |i| i32::try_from(i).unwrap_or(0),
            |i| 10 + i32::try_from(i).unwrap_or(0),
        )
        .on_new_tab(99)
        .on_wheel(|_, dy| if dy > 0.0 { 1 } else { -1 })
        .focusable(false)
        .into()
    };

    let mut measured = Node::new(make_bar());
    let mut typesetter = Typesetter::default();
    let (_, natural_w) = measured.measure(Axis::Across, None, &mut typesetter);
    assert!(
        natural_w > 200.0,
        "TabBar must measure wide enough for its tabs in Page::middle, got {natural_w}"
    );

    let mut node = drawn(make_bar(), 600.0, 60.0);
    let mut fingers = Fingers::default();
    let mut told = Vec::new();
    let mut lifts = Vec::new();
    let now = std::time::Instant::now();
    fingers.take(
        &mut node,
        &Input::Moved {
            by: Finger::Pointer,
            x: 60.0,
            y: 25.0,
        },
        now,
        now,
        &mut told,
        &mut lifts,
    );
    fingers.take(
        &mut node,
        &Input::Scroll {
            dx: 0.0,
            dy: 1.0,
            notches: true,
            keys: Modifiers::default(),
            source: ScrollSource::Wheel,
        },
        now,
        now,
        &mut told,
        &mut lifts,
    );
    assert_eq!(told, [1], "wheel over tabs should reach TabBar::on_wheel");

    assert!(
        !any_focusable(&node),
        "TabBar::focusable(false) must exclude tabs, close buttons, and new-tab button"
    );
}

#[test]
fn inactive_tab_close_button_is_hidden_until_hovered_and_ignores_unhovered_presses() {
    let bar: View<usize> = tab_bar_items(
        [TabItem::new("Active"), TabItem::new("Inactive")],
        0,
        |i| i,
        |i| 10 + i,
    )
    .into();
    let mut root = drawn(bar, 500.0, 50.0);

    let mut tabs = Vec::new();
    find_tabs(&root, Frame::SURFACE, &mut tabs);
    assert_eq!(tabs.len(), 2);
    let (_, active_close) = find_close(tabs[0].1, tabs[0].0).expect("active close");
    let (inactive_close_frame, inactive_close) =
        find_close(tabs[1].1, tabs[1].0).expect("inactive close");
    assert!((sent_opacity(active_close) - 1.0).abs() < f32::EPSILON);
    assert!(sent_opacity(inactive_close).abs() < f32::EPSILON);
    let close_pt = (
        inactive_close_frame.x + inactive_close.place.width / 2.0,
        inactive_close_frame.y + inactive_close.place.height / 2.0,
    );
    let label_pt = (
        tabs[1].0.x + 12.0,
        tabs[1].0.y + tabs[1].1.place.height / 2.0,
    );

    let mut fingers = Fingers::default();
    let now = std::time::Instant::now();
    assert_eq!(
        send_tap(&mut fingers, &mut root, Finger::Pointer, close_pt, now),
        [1],
        "unhovered pointer click over inactive close button must activate tab instead of closing"
    );

    send_move(&mut fingers, &mut root, label_pt, now);
    let mut typesetter = Typesetter::default();
    let mut ids = Ids::default();
    let mut edits = Vec::new();
    drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
    let mut tabs = Vec::new();
    find_tabs(&root, Frame::SURFACE, &mut tabs);
    let (_, hovered_close) = find_close(tabs[1].1, tabs[1].0).expect("hovered close");
    assert!((sent_opacity(hovered_close) - 1.0).abs() < f32::EPSILON);
    assert!(
        edits.iter().any(|edit| matches!(
            edit,
            Edit::Animate(a)
                if a.channel == Channel::Opacity && (a.target[0] - 1.0).abs() < f32::EPSILON
        )),
        "revealing close button should fade smoothly"
    );

    send_move(&mut fingers, &mut root, close_pt, now);
    assert_eq!(
        send_tap(&mut fingers, &mut root, Finger::Pointer, close_pt, now),
        [11],
        "clicking revealed close button on hovered inactive tab must close it"
    );
}

#[test]
fn inactive_tab_close_button_shows_subtle_rest_opacity_and_closes_on_direct_touch() {
    let bar: View<usize> = tab_bar_items(
        [TabItem::new("Active"), TabItem::new("Inactive")],
        0,
        |i| i,
        |i| 10 + i,
    )
    .into();
    let mut root = drawn(bar, 500.0, 50.0);

    let mut tabs = Vec::new();
    find_tabs(&root, Frame::SURFACE, &mut tabs);
    let (inactive_close_frame, inactive_close) =
        find_close(tabs[1].1, tabs[1].0).expect("inactive close");
    let close_pt = (
        inactive_close_frame.x + inactive_close.place.width / 2.0,
        inactive_close_frame.y + inactive_close.place.height / 2.0,
    );

    let mut fingers = Fingers::default();
    let now = std::time::Instant::now();
    assert!(!fingers.touch_active());
    assert_eq!(
        send_tap(&mut fingers, &mut root, Finger::Touch(1), close_pt, now),
        [11],
        "direct touch tap on inactive close button must close the tab"
    );
    assert!(fingers.touch_active());

    let mut typesetter = Typesetter::default();
    let mut ids = Ids::default();
    let mut edits = Vec::new();
    drawn_with_mode(
        &mut root,
        &mut typesetter,
        &mut ids,
        &mut edits,
        DrawMode {
            touch_reveal: true,
            ..DrawMode::default()
        },
        false,
    );
    let mut tabs = Vec::new();
    find_tabs(&root, Frame::SURFACE, &mut tabs);
    let (_, active_close) = find_close(tabs[0].1, tabs[0].0).expect("active close");
    let (_, touch_rest_close) = find_close(tabs[1].1, tabs[1].0).expect("inactive close");
    assert!((sent_opacity(active_close) - 1.0).abs() < f32::EPSILON);
    assert!(
        (sent_opacity(touch_rest_close) - REVEAL_TOUCH_REST).abs() < f32::EPSILON,
        "expected subtle rest opacity {REVEAL_TOUCH_REST}, got {}",
        sent_opacity(touch_rest_close)
    );

    send_move(&mut fingers, &mut root, (0.0, 0.0), now);
    assert!(!fingers.touch_active());
    edits.clear();
    drawn_with_mode(
        &mut root,
        &mut typesetter,
        &mut ids,
        &mut edits,
        DrawMode {
            touch_reveal: false,
            ..DrawMode::default()
        },
        false,
    );
    let mut tabs = Vec::new();
    find_tabs(&root, Frame::SURFACE, &mut tabs);
    let (_, pointer_hidden_close) = find_close(tabs[1].1, tabs[1].0).expect("inactive close");
    assert!(sent_opacity(pointer_hidden_close).abs() < f32::EPSILON);
}

#[test]
fn modified_pinned_subtitle_icon_and_middle_click_behavior() {
    let bar: View<usize> = tab_bar_items(
        [
            TabItem::new("main.rs")
                .subtitle("src/")
                .icon("text-x-generic-symbolic")
                .modified(true)
                .tooltip("/workspace/src/main.rs"),
            TabItem::new("README.md").pinned(true),
        ],
        0,
        |i| i,
        |i| 10 + i,
    )
    .on_context_menu(|i, _, _| 20 + i)
    .into();
    let root = drawn(bar, 500.0, 50.0);
    assert!(
        (root.place.height - CAPSULE).abs() < 0.01,
        "subtitle must not grow TabBar beyond CAPSULE ({CAPSULE}), got {}",
        root.place.height
    );

    let mut tabs = Vec::new();
    find_tabs(&root, Frame::SURFACE, &mut tabs);
    assert_eq!(tabs.len(), 2);
    assert!(find_key(tabs[0].1, Key::of("modified-dot")));
    assert!(!find_key(tabs[1].1, Key::of("modified-dot")));
    assert!(find_close(tabs[0].1, tabs[0].0).is_some());
    assert!(
        find_close(tabs[1].1, tabs[1].0).is_none(),
        "pinned tab must not render a close button"
    );

    let tree = access::tree(&root, (Role::Window, ""), None, &[]);
    let tab_list = tree
        .nodes
        .iter()
        .find(|(_, n)| n.role() == accesskit::Role::TabList);
    assert!(tab_list.is_some(), "TabBar must expose Role::TabList");
    let main_node = tree
        .nodes
        .iter()
        .find(|(_, n)| n.role() == accesskit::Role::Tab && n.label() == Some("main.rs"))
        .map(|(_, n)| n)
        .expect("main.rs tab");
    assert_eq!(main_node.is_selected(), Some(true));
    assert_eq!(main_node.description(), Some("Unsaved changes"));
    let readme_node = tree
        .nodes
        .iter()
        .find(|(_, n)| n.role() == accesskit::Role::Tab && n.label() == Some("README.md"))
        .map(|(_, n)| n)
        .expect("README.md tab");
    assert_eq!(readme_node.is_selected(), Some(false));
    assert_eq!(readme_node.description(), Some("Pinned"));

    let main_pt = (tabs[0].0.x + 20.0, tabs[0].0.y + 15.0);
    let pinned_pt = (tabs[1].0.x + 20.0, tabs[1].0.y + 15.0);
    assert_eq!(
        middle(&root, main_pt),
        Some(10),
        "middle-click on closable tab must emit close"
    );
    assert_eq!(
        middle(&root, pinned_pt),
        None,
        "middle-click on pinned tab must not emit close"
    );
    assert!(
        matches!(
            secondary(&root, main_pt.0, main_pt.1),
            Some(Secondary::Tell(20))
        ),
        "secondary click on tab must reach on_context_menu"
    );
}

#[test]
fn auto_hide_collapses_single_tab_bar_and_shows_multiple_tabs() {
    let single: View<usize> = tab_bar(["Only"], 0, |i| i, |i| 10 + i)
        .auto_hide(true)
        .on_new_tab(99)
        .into();
    let single_root = drawn(single, 400.0, 50.0);
    assert!(
        single_root.place.height.abs() < f32::EPSILON,
        "auto_hide with 1 tab must collapse height to 0, got {}",
        single_root.place.height
    );
    let single_tree = access::tree(&single_root, (Role::Window, ""), None, &[]);
    assert!(
        !single_tree
            .nodes
            .iter()
            .any(|(_, n)| n.role() == accesskit::Role::TabList),
        "auto-hidden tab bar must be hidden from accessibility"
    );

    let multi: View<usize> = tab_bar(["First", "Second"], 0, |i| i, |i| 10 + i)
        .auto_hide(true)
        .into();
    let multi_root = drawn(multi, 400.0, 50.0);
    assert!(
        (multi_root.place.height - CAPSULE).abs() < 0.01,
        "auto_hide with 2 tabs must show at CAPSULE height"
    );
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum DocAction {
    Select(usize),
    Close(usize),
    CloseOthers(usize),
    MoveToNewWindow(usize),
    NewTab,
}

struct DocTabs {
    docs: Vec<(String, bool, bool)>,
    active: usize,
    auto_hide: bool,
    events: Vec<DocAction>,
}

impl Component for DocTabs {
    type Message = DocAction;

    fn update(&mut self, msg: DocAction) {
        self.events.push(msg.clone());
        match msg {
            DocAction::Select(at) => {
                if at < self.docs.len() {
                    self.active = at;
                }
            }
            DocAction::Close(at) => {
                if at < self.docs.len() {
                    self.docs.remove(at);
                    if self.active >= self.docs.len() {
                        self.active = self.docs.len().saturating_sub(1);
                    }
                }
            }
            DocAction::CloseOthers(keep) => {
                if keep < self.docs.len() {
                    let kept = self.docs.remove(keep);
                    self.docs = vec![kept];
                    self.active = 0;
                }
            }
            DocAction::MoveToNewWindow(_) => {}
            DocAction::NewTab => {
                let next = self.docs.len() + 1;
                self.docs.push((format!("Untitled {next}"), false, false));
                self.active = self.docs.len() - 1;
            }
        }
    }

    fn view(&self, _: &Context) -> Vec<Surface<DocAction>> {
        let items = self
            .docs
            .iter()
            .enumerate()
            .map(|(at, (title, modified, pinned))| {
                TabItem::new(title.clone())
                    .key(at)
                    .modified(*modified)
                    .pinned(*pinned)
            });
        let bar = tab_bar_items(items, self.active, DocAction::Select, DocAction::Close)
            .on_new_tab(DocAction::NewTab)
            .auto_hide(self.auto_hide)
            .tab_menu(|at| {
                vec![
                    vec![MenuItem::new(
                        "Move Tab to New Window",
                        DocAction::MoveToNewWindow(at),
                    )],
                    vec![
                        MenuItem::new("Close Others", DocAction::CloseOthers(at)),
                        MenuItem::new("Close", DocAction::Close(at)),
                    ],
                ]
            });
        vec![layer("tabs", LayerOptions::default(), bar)]
    }
}

#[test]
fn driver_selects_closes_creates_and_runs_tab_context_menu_actions() {
    let mut driver = Driver::new(|_| DocTabs {
        docs: vec![
            ("lib.rs".to_owned(), true, false),
            ("main.rs".to_owned(), false, false),
            ("Cargo.toml".to_owned(), false, true),
        ],
        active: 0,
        auto_hide: false,
        events: Vec::new(),
    });

    driver.press_as(Role::Tab, "main.rs");
    assert_eq!(driver.with(|s| s.active), 1);

    driver.press("New Tab");
    assert_eq!(driver.with(|s| s.docs.len()), 4);
    assert_eq!(driver.with(|s| s.active), 3);
    assert!(driver.shows("Untitled 4"));

    // 4 tabs exist (Cargo.toml is pinned so only 3 Close buttons exist); close Untitled 4.
    driver.press_nth("Close", 2);
    assert_eq!(driver.with(|s| s.docs.len()), 3);
    assert!(!driver.shows("Untitled 4"));

    // Open native tab context menu and trigger Move Tab to New Window.
    driver.open_context_menu("lib.rs");
    assert!(driver.shows("Move Tab to New Window"));
    driver.press("Move Tab to New Window");
    assert_eq!(
        driver.with(|s| s.events.last().cloned()),
        Some(DocAction::MoveToNewWindow(0))
    );

    // Open context menu again and trigger Close Others.
    driver.open_context_menu("lib.rs");
    driver.press("Close Others");
    assert_eq!(driver.with(|s| s.docs.len()), 1);
    assert_eq!(driver.with(|s| s.docs[0].0.clone()), "lib.rs");
}

#[test]
fn tab_bar_arrow_keys_step_strictly_across_tabs_skipping_close_buttons() {
    let mut driver = Driver::new(|_| DocTabs {
        docs: vec![
            ("lib.rs".to_owned(), true, false),
            ("main.rs".to_owned(), false, false),
            ("Cargo.toml".to_owned(), false, true),
        ],
        active: 0,
        auto_hide: false,
        events: Vec::new(),
    });

    driver.focus("lib.rs");
    assert_eq!(driver.focused().as_deref(), Some("lib.rs"));

    driver.shortcut("Right");
    assert_eq!(driver.focused().as_deref(), Some("main.rs"));

    driver.shortcut("Right");
    assert_eq!(driver.focused().as_deref(), Some("Cargo.toml"));

    driver.shortcut("Home");
    assert_eq!(driver.focused().as_deref(), Some("lib.rs"));

    driver.shortcut("End");
    assert_eq!(driver.focused().as_deref(), Some("Cargo.toml"));

    driver.shortcut("Left");
    assert_eq!(driver.focused().as_deref(), Some("main.rs"));

    driver.shortcut("Return");
    assert_eq!(driver.with(|s| s.active), 1);
}

#[test]
fn tab_bar_uses_filled_active_pill_without_underline_indicator() {
    let make = |shown: usize| -> View<usize> {
        tab_bar_items(
            [
                TabItem::new("First").key(1_u64),
                TabItem::new("Second").key(2_u64),
                TabItem::new("Third").key(3_u64),
            ],
            shown,
            |i| i,
            |i| 10 + i,
        )
        .into()
    };

    let root = drawn(make(0), 600.0, 50.0);
    assert!(
        !find_key(&root, Key::of("tab-active-indicator")),
        "TabBar must not render an active-tab underline indicator"
    );
    let mut tabs = Vec::new();
    find_tabs(&root, Frame::SURFACE, &mut tabs);
    assert_eq!(tabs.len(), 3);
    assert!(
        tabs[0].1.look.fill.is_some(),
        "active tab must render its filled capsule surface"
    );
    assert!(
        tabs[1].1.look.fill.is_none() && tabs[2].1.look.fill.is_none(),
        "inactive tabs must stay unfilled at rest"
    );

    let root = drawn(make(1), 600.0, 50.0);
    assert!(!find_key(&root, Key::of("tab-active-indicator")));
    tabs.clear();
    find_tabs(&root, Frame::SURFACE, &mut tabs);
    assert!(tabs[0].1.look.fill.is_none());
    assert!(tabs[1].1.look.fill.is_some());
    assert!(tabs[2].1.look.fill.is_none());
}

#[test]
fn tab_close_button_trailing_padding_matches_vertical_inset_across_densities() {
    use meridian_style::Density;

    for density in [Density::Compact, Density::Default, Density::Comfortable] {
        let root = crate::density::with_density(density, || {
            let bar: View<usize> = tab_bar_items(
                [TabItem::new("First"), TabItem::new("Second")],
                0,
                |i| i,
                |i| 10 + i,
            )
            .into();
            drawn(bar, 600.0, 60.0)
        });
        let mut tabs = Vec::new();
        find_tabs(&root, Frame::SURFACE, &mut tabs);
        assert_eq!(tabs.len(), 2);
        let (_, tab) = tabs[0];
        let (close_frame, close) =
            find_close(tab, Frame::SURFACE).expect("active tab close button");
        let close_x = close_frame.x - tab.place.x;
        let close_y = close_frame.y - tab.place.y;
        let top_gap = close_y;
        let bottom_gap = tab.place.height - (close_y + close.place.height);
        let right_gap = tab.place.width - (close_x + close.place.width);
        assert!(
            (top_gap - bottom_gap).abs() <= 0.5,
            "{density:?}: close button must stay vertically centered (top={top_gap}, bottom={bottom_gap})"
        );
        assert!(
            (right_gap - top_gap).abs() <= 0.5,
            "{density:?}: close button right gap ({right_gap}) must match vertical gap ({top_gap}) for concentric padding"
        );
    }
}
