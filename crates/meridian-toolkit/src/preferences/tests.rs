use std::rc::Rc;

use meridian_text::Typesetter;

use super::*;
use crate::tree::{Node, Place};
use crate::view::Key;

fn pages_height(shown: usize) -> f32 {
    fn stack(node: &Node<()>) -> Option<f32> {
        let pages = [Key::of("Short"), Key::of("Long")];
        if node
            .children
            .iter()
            .any(|child| child.key.is_some_and(|key| pages.contains(&key)))
        {
            return Some(node.place.height);
        }
        node.children.iter().find_map(stack)
    }
    let page = |rows: usize| {
        sections([section("Group").rows(
            (0..rows)
                .map(|_| crate::view::label::<()>("Row").min_size(0.0, 40.0).into())
                .collect::<Vec<View<()>>>(),
        )])
        .scrolled()
    };
    let view: View<()> = settings_dialog("Settings", ())
        .page_scroll("Short", page(1))
        .page_scroll("Long", page(6))
        .shown(shown, |_| ())
        .no_scrim()
        .into();
    let mut node = Node::new(view);
    node.allocate(
        Place {
            x: 0.0,
            y: 0.0,
            width: 1000.0,
            height: 1000.0,
        },
        &mut Typesetter::default(),
    );
    stack(&node).expect("the pages")
}

#[test]
fn a_settings_dialog_is_as_tall_whichever_page_is_shown() {
    let short = pages_height(0);
    assert!(short > 6.0 * 40.0, "as tall as the long page: {short}");
    assert!(
        (short - pages_height(1)).abs() < 0.5,
        "the same with the long one shown"
    );
}

#[test]
fn settings_dialog_switches_tabs_uncontrolled_and_filters_by_search() {
    use crate::{
        Context,
        rows::list_row,
        surface::{Component, Surface, WindowOptions, window},
        testing::Driver,
    };

    struct Host {
        query: String,
    }

    impl Component for Host {
        type Message = Option<String>;

        fn update(&mut self, msg: Option<String>) {
            if let Some(q) = msg {
                self.query = q;
            }
        }

        fn view(&self, _: &Context) -> Vec<Surface<Option<String>>> {
            let dlg = settings_dialog("Preferences", None)
                .page("General", [section("Appearance").rows([list_row("Theme")])])
                .page("Network", [section("Proxy").rows([list_row("HTTP Proxy")])])
                .search(self.query.clone(), Some);
            vec![window("prefs", WindowOptions::default(), dlg)]
        }
    }

    let mut driver = Driver::new(|_| Host {
        query: String::new(),
    });
    assert!(driver.shows("Theme"));
    assert!(!driver.shows("HTTP Proxy"));
    driver.press("Network");
    assert!(driver.shows("HTTP Proxy"));
    assert!(!driver.shows("Theme"));

    driver.send(Some("theme".to_owned()));
    assert!(driver.shows("Theme"));
    assert!(!driver.shows("HTTP Proxy"));

    driver.send(Some("nonexistent-setting".to_owned()));
    assert!(!driver.shows("Theme"));
    assert!(!driver.shows("HTTP Proxy"));
}

#[test]
fn settings_dialog_escape_clears_search_before_closing_and_names_search_field() {
    use crate::{
        Context,
        rows::list_row,
        surface::{Component, Surface, WindowOptions, window},
        testing::Driver,
    };

    #[derive(Clone)]
    enum Msg {
        Search(String),
        Close,
    }

    struct Host {
        query: String,
        closed: bool,
    }

    impl Component for Host {
        type Message = Msg;

        fn update(&mut self, msg: Msg) {
            match msg {
                Msg::Search(q) => self.query = q,
                Msg::Close => self.closed = true,
            }
        }

        fn view(&self, _: &Context) -> Vec<Surface<Msg>> {
            let dlg = settings_dialog("Preferences", Msg::Close)
                .page("General", [section("Appearance").rows([list_row("Theme")])])
                .search(self.query.clone(), Msg::Search);
            vec![window("prefs", WindowOptions::default(), dlg)]
        }
    }

    let mut driver = Driver::new(|_| Host {
        query: "theme".to_owned(),
        closed: false,
    });
    assert!(driver.shows(&crate::i18n::tr!("search")));

    driver.shortcut("Escape");
    assert!(driver.with(|host| host.query.is_empty() && !host.closed));

    driver.shortcut("Escape");
    assert!(driver.with(|host| host.closed));
}

#[test]
fn a_button_layout_reads_the_buttons_on_each_side_of_its_colon() {
    assert_eq!(
        ButtonLayout::parse("close,minimize:appmenu"),
        ButtonLayout {
            start: vec![WindowButton::Close, WindowButton::Minimize],
            end: Vec::new(),
        }
    );
    assert_eq!(
        ButtonLayout::parse("appmenu:maximize, close"),
        ButtonLayout {
            start: Vec::new(),
            end: vec![WindowButton::Maximize, WindowButton::Close],
        }
    );
    assert_eq!(ButtonLayout::parse("close").end, [WindowButton::Close]);
    assert_eq!(
        ButtonLayout::parse("appmenu:close"),
        ButtonLayout {
            start: Vec::new(),
            end: vec![WindowButton::Close],
        }
    );
    assert_eq!(
        ButtonLayout::default(),
        ButtonLayout::parse("appmenu:minimize,maximize,close")
    );
}

#[test]
fn initial_and_follow_reads_session_layout_synchronously_and_tracks_updates() {
    use std::cell::RefCell;

    let mut running = meridian_loop::Loop::new().expect("loop");
    let dir = tempfile::tempdir().expect("tempdir");
    let store = meridian_config::Store::at(dir.path());
    store
        .update::<meridian_config::groups::Windows>(|windows| {
            windows.button_layout = "appmenu:minimize,maximize,close".to_owned();
        })
        .expect("write initial windows.toml");

    let seen = Rc::new(RefCell::new(Vec::new()));
    let seen_cb = Rc::clone(&seen);
    let (initial, _following) = ButtonLayout::initial_and_follow_in(&store, move |layout| {
        seen_cb.borrow_mut().push(layout);
    });
    assert_eq!(
        initial,
        ButtonLayout::parse("appmenu:minimize,maximize,close"),
        "initial layout must reflect windows.toml synchronously before any event loop turn"
    );
    assert!(seen.borrow().is_empty());

    store
        .update::<meridian_config::groups::Windows>(|windows| {
            windows.button_layout = "close,minimize:appmenu".to_owned();
        })
        .expect("update windows.toml");
    running.turn_until(|| {
        seen.borrow()
            .last()
            .is_some_and(|layout| *layout == ButtonLayout::parse("close,minimize:appmenu"))
    });
}

#[test]
fn settings_dialog_subpage_slides_in_and_returns_on_back() {
    use crate::{
        Context,
        rows::list_row,
        surface::{Component, Surface, WindowOptions, window},
        testing::Driver,
    };

    #[derive(Clone)]
    enum Msg {
        OpenSub,
        Back,
        Close,
    }

    struct Host {
        sub: bool,
    }

    impl Component for Host {
        type Message = Msg;

        fn update(&mut self, msg: Msg) {
            match msg {
                Msg::OpenSub => self.sub = true,
                Msg::Back => self.sub = false,
                Msg::Close => {}
            }
        }

        fn view(&self, _: &Context) -> Vec<Surface<Msg>> {
            let mut dlg = settings_dialog("Preferences", Msg::Close).page(
                "General",
                [section("Advanced").rows([list_row("Proxy").on_press(Msg::OpenSub)])],
            );
            if self.sub {
                dlg = dlg.subpage("Proxy", Msg::Back, label("Proxy details"));
            }
            vec![window("prefs", WindowOptions::default(), dlg)]
        }
    }

    let mut driver = Driver::new(|_| Host { sub: false });
    assert!(driver.shows("Proxy"));
    assert!(!driver.shows("Proxy details"));
    driver.press("Proxy");
    assert!(driver.shows("Proxy details"));
    driver.press(&crate::i18n::tr!("back"));
    assert!(!driver.shows("Proxy details"));
}

#[test]
fn settings_dialog_subpage_escape_goes_back_even_when_header_close_is_focused() {
    use meridian_style::{Choices, Style};
    use meridian_text::Typesetter;

    use crate::{
        focus::Focus,
        view::{Keystroke, Keysym, Modifiers},
    };

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum Msg {
        Back,
        Close,
    }

    fn find_close(node: &crate::tree::Node<Msg>) -> Option<meridian_canvas::NodeId> {
        if node.key == Some(crate::view::Key::of("close")) {
            return crate::input::id_of(node);
        }
        node.children.iter().find_map(find_close)
    }

    let view: View<Msg> = settings_dialog("Preferences", Msg::Close)
        .page("General", [section("Advanced").rows([label("Item")])])
        .subpage("Proxy", Msg::Back, label("Proxy details"))
        .into();
    let mut root = crate::draw::drawn(
        view.styled_in(&Style::new(Choices::default())),
        640.0,
        480.0,
    );
    let close_id = find_close(&root).expect("dialog header close button drawn");
    let mut focus = Focus::default();
    focus.keyboard(true);
    focus.focus_on(close_id);
    let mut typesetter = Typesetter::default();
    let mut told = Vec::new();
    let escape = Keystroke {
        keysym: Keysym::Escape,
        plain: Keysym::Escape,
        text: String::new(),
        modifiers: Modifiers::default(),
        pressed: true,
        repeat: false,
        keycode: 0,
        latin_keysym: None,
    };
    focus.key(&mut root, &escape, &mut typesetter, &mut told);
    assert_eq!(told, vec![Msg::Back]);
}

#[test]
fn sidebar_and_card_list_scrollbars_clear_scaled_corners() {
    use meridian_style::{Choices, Style};

    for scale in [0.0, 0.5, 1.0, 1.5, 2.0] {
        let style = Style::new(Choices {
            corner_scale: scale,
            ..Choices::default()
        });
        let sb: View<()> = sidebar([(
            sidebar_title("Section"),
            vec![sidebar_item("user-home-symbolic", "Home", true, ())],
        )])
        .into();
        let sb_node = crate::draw::drawn(sb.styled_in(&style), 240.0, 300.0);
        let sb_scroll = crate::draw::find_scroll(&sb_node).expect("sidebar scroll");
        assert!(
            (sb_scroll.bar_ends.1 - crate::app_window::panel_radius(&style)).abs() < 1e-4,
            "scale={scale}: sidebar bar_ends {:?}",
            sb_scroll.bar_ends
        );

        let list: View<()> = crate::card_list([crate::list_row("Row")])
            .scrolled(120.0)
            .into();
        let list_node = crate::draw::drawn(list.styled_in(&style), 300.0, 200.0);
        let list_scroll = crate::draw::find_scroll(&list_node).expect("card list scroll");
        let expected = crate::controls::LIST_RADIUS * scale;
        assert!(
            (list_scroll.bar_ends.0 - expected).abs() < 1e-4
                && (list_scroll.bar_ends.1 - expected).abs() < 1e-4,
            "scale={scale}: card list bar_ends {:?} expected {expected}",
            list_scroll.bar_ends
        );
    }
}

#[test]
fn sidebar_reordered_keyed_items_glide_on_spring_swift() {
    use crate::draw::{Ids, drawn_with};
    use crate::tree::{Node, Place};
    use meridian_canvas::{Channel, Curve, Edit};
    use meridian_motion::Spring;
    use meridian_text::Typesetter;

    // Scroll -> column(sections) -> section column -> [title, item0, item1, item2]
    fn items_of(node: &Node<()>) -> &[Node<()>] {
        &node.children[0].children[0].children[1..]
    }

    let build = |names: &[&str]| -> View<()> {
        let rows = names
            .iter()
            .map(|&name| sidebar_item("folder-symbolic", name, false, ()).key(("bm", name)))
            .collect();
        sidebar([(sidebar_title("Bookmarks").key("sec-bookmarks"), rows)]).into()
    };

    let area = Place {
        x: 0.0,
        y: 0.0,
        width: 240.0,
        height: 300.0,
    };
    let mut typesetter = Typesetter::default();
    let mut ids = Ids::default();
    let mut root = Node::new(build(&["First", "Second", "Third"]));
    let mut edits = Vec::new();
    root.allocate(area, &mut typesetter);
    drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);

    let initial_groups: Vec<_> = items_of(&root)
        .iter()
        .map(|n| n.sent.group.as_ref().map(|(id, _)| *id))
        .collect();
    assert_eq!(initial_groups.len(), 3);

    let mut gone = Vec::new();
    root.update(build(&["Second", "First", "Third"]), &mut gone);
    edits.clear();
    root.allocate(area, &mut typesetter);
    drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);

    let moved = items_of(&root);
    assert_eq!(
        moved[0].sent.group.as_ref().map(|(id, _)| *id),
        initial_groups[1]
    );
    assert_eq!(
        moved[1].sent.group.as_ref().map(|(id, _)| *id),
        initial_groups[0]
    );

    let swift = Spring::SWIFT.response as f32;
    for group in [initial_groups[0].unwrap(), initial_groups[1].unwrap()] {
        assert!(
                edits.iter().any(|edit| matches!(
                    edit,
                    Edit::Animate(anim)
                        if anim.node == group
                            && anim.channel == Channel::Translation
                            && matches!(anim.curve, Curve::Spring { response } if (response - swift).abs() < 1e-4)
                )),
                "reordered sidebar row must glide on Spring::SWIFT Translation"
            );
    }
}

#[test]
fn settings_dialog_subpage_hides_main_page_from_focus_and_access() {
    use meridian_style::{Choices, Style};

    use crate::{
        access::{self, Role},
        button,
        rows::list_row,
    };

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum Msg {
        Main,
        Sub,
        Back,
        Close,
    }

    let view: View<Msg> = settings_dialog("Preferences", Msg::Close)
        .page(
            "General",
            [section("Advanced").rows([list_row("Main Row").on_press(Msg::Main)])],
        )
        .subpage("Proxy", Msg::Back, button("Sub Action").on_press(Msg::Sub))
        .into();
    let mut root = crate::draw::drawn(
        view.styled_in(&Style::new(Choices::default())),
        640.0,
        480.0,
    );
    let update = access::tree(&root, (Role::Window, ""), None, &[]);
    let labels: Vec<&str> = update.nodes.iter().filter_map(|(_, n)| n.label()).collect();
    assert!(labels.contains(&"Sub Action"));
    assert!(
        !labels.contains(&"Main Row"),
        "off-screen main settings page must be hidden from AccessKit: {labels:?}"
    );

    let told = crate::navigation::tab_and_activate(&mut root, 8);
    assert!(
        told.contains(&Msg::Sub),
        "subpage action must remain focusable"
    );
    assert!(
        !told.contains(&Msg::Main),
        "off-screen main settings page must not be Tab-focusable: {told:?}"
    );
}

#[test]
fn settings_dialog_search_traverses_wrap_box_and_styled_views() {
    use crate::{
        Context,
        surface::{Component, Surface, WindowOptions, window},
        testing::Driver,
    };

    struct Host {
        query: String,
    }

    impl Component for Host {
        type Message = Option<String>;

        fn update(&mut self, msg: Option<String>) {
            if let Some(q) = msg {
                self.query = q;
            }
        }

        fn view(&self, _: &Context) -> Vec<Surface<Option<String>>> {
            let dlg = settings_dialog("Preferences", None)
                .page(
                    "General",
                    [
                        section("Tags")
                            .content(crate::wrap_box![label("Alpha"), label("Experimental")]),
                        section("Badges").content(crate::with_style(|_| label("Styled Badge"))),
                        section("Nested").content(crate::with_style(|_| {
                            crate::wrap_box![crate::with_style(|_| label("Nested Pill"))]
                        })),
                        section("Other").content(label("Plain Row")),
                    ],
                )
                .search(self.query.clone(), Some);
            vec![window("prefs", WindowOptions::default(), dlg)]
        }
    }

    let mut driver = Driver::new(|_| Host {
        query: String::new(),
    });

    driver.send(Some("experimental".to_owned()));
    assert!(
        driver.shows("Experimental"),
        "SettingsDialog search must match labels inside wrap_box!"
    );
    assert!(!driver.shows("Plain Row"));

    driver.send(Some("styled badge".to_owned()));
    assert!(
        driver.shows("Styled Badge"),
        "SettingsDialog search must match labels inside with_style"
    );
    assert!(!driver.shows("Plain Row"));

    driver.send(Some("nested pill".to_owned()));
    assert!(
        driver.shows("Nested Pill"),
        "SettingsDialog search must match nested styled and wrap_box labels"
    );
    assert!(!driver.shows("Plain Row"));
}

#[test]
fn sidebar_item_and_list_row_scale_across_density_tiers() {
    for tier in meridian_style::Density::ALL {
        let expected = tier.metrics();
        crate::density::with_density(tier, || {
            let item = super::sidebar_item("user-home-symbolic", "Home", false, ());
            assert_eq!(item.layout.least[1], expected.sidebar_row);
            assert_eq!(crate::row_height(), expected.row_height);
            assert_eq!(crate::rows::row_ends(), expected.row_ends);
        });
    }
}

#[test]
fn settings_dialog_tab_switcher_clears_scrolled_content_by_eight_pixels() {
    fn find_switcher_pair(node: &Node<()>) -> Option<(Place, Place)> {
        if node.children.len() >= 2 && node.children[0].layout.is_switcher {
            return Some((node.children[0].place, node.children[1].place));
        }
        node.children.iter().find_map(find_switcher_pair)
    }

    let area = Place {
        x: 0.0,
        y: 0.0,
        width: 640.0,
        height: 520.0,
    };
    let mut typesetter = Typesetter::default();
    for controlled in [false, true] {
        let mut dlg = settings_dialog("Preferences", ())
            .page("General", [section("Appearance").rows([label("Row 1")])])
            .page("Network", [section("Proxy").rows([label("Row 2")])])
            .no_scrim();
        if controlled {
            dlg = dlg.shown(0, |_| ());
        }
        let mut root = Node::new(View::from(dlg));
        root.allocate(area, &mut typesetter);
        let (switcher, content) = find_switcher_pair(&root).expect("tab switcher and page content");
        let gap = content.y - (switcher.y + switcher.height);
        assert!(
            gap >= 7.5,
            "controlled={controlled}: tab page content must sit at least 8 px below tab switcher, got {gap} (switcher={switcher:?}, content={content:?})"
        );
    }
}

#[test]
fn sidebar_item_builder_supports_suffix_badge_and_dot_preserving_metrics() {
    use crate::view::{Boxed, Kind};

    fn row_children<M>(view: &View<M>) -> &[View<M>] {
        let Kind::Overlay(outer) = &view.kind else {
            panic!("expected outer overlay");
        };
        let Kind::Boxed(Boxed { children, .. }) = &outer[0].kind else {
            panic!("expected inner row");
        };
        children
    }

    fn badge_text<M>(view: &View<M>) -> Option<String> {
        let trailing = row_children(view).get(2)?;
        let Kind::Overlay(inner) = &trailing.kind else {
            return None;
        };
        match &inner.first()?.kind {
            Kind::Label(text) => Some(text.text.clone()),
            _ => None,
        }
    }

    let plain = super::sidebar_item("mail-unread-symbolic", "Inbox", false, ());
    assert_eq!(row_children(&plain).len(), 2);

    let with_badge: View<()> = super::SidebarItem::new("mail-unread-symbolic", "Inbox", true, ())
        .key("inbox")
        .badge(5)
        .into();
    assert_eq!(with_badge.key, Some(Key::of("inbox")));
    assert_eq!(row_children(&with_badge).len(), 3);
    assert_eq!(badge_text(&with_badge).as_deref(), Some("5"));
    assert_eq!(
        with_badge.layout.least[1].to_bits(),
        crate::density::density_metrics().sidebar_row.to_bits()
    );
    assert_eq!(
        with_badge.look.radii.map(f32::to_bits),
        [super::sidebar_item_radius().to_bits(); 4]
    );
    let access = with_badge
        .handlers
        .get()
        .and_then(|h| h.access.as_deref())
        .expect("sidebar item access");
    assert_eq!(access.role, Some(Role::Tab));
    assert_eq!(access.selected, Some(true));
    assert!(with_badge.look.fill.is_some());

    let capped: View<()> = super::SidebarItem::new("mail-unread-symbolic", "Inbox", false, ())
        .badge(120)
        .key("capped")
        .into();
    assert_eq!(capped.key, Some(Key::of("capped")));
    assert_eq!(badge_text(&capped).as_deref(), Some("99+"));

    let zero_badge: View<()> = super::SidebarItem::new("mail-unread-symbolic", "Inbox", false, ())
        .badge(3)
        .badge(0)
        .into();
    assert_eq!(row_children(&zero_badge).len(), 2);

    let with_dot: View<()> = super::SidebarItem::new("mail-unread-symbolic", "Inbox", false, ())
        .badge_dot(true)
        .into();
    let dot_children = row_children(&with_dot);
    assert_eq!(dot_children.len(), 3);
    assert_eq!(
        dot_children[2].layout.least.map(f32::to_bits),
        [super::SIDEBAR_BADGE_DOT.to_bits(); 2]
    );

    let cleared_dot: View<()> = super::SidebarItem::new("mail-unread-symbolic", "Inbox", false, ())
        .badge_dot(true)
        .badge_dot(false)
        .into();
    assert_eq!(row_children(&cleared_dot).len(), 2);

    let with_suffix: View<()> =
        super::SidebarItem::new("folder-remote-symbolic", "Sync", false, ())
            .suffix(icon("emblem-synchronizing-symbolic", 16.0))
            .into();
    assert_eq!(row_children(&with_suffix).len(), 3);

    for tier in meridian_style::Density::ALL {
        crate::density::with_density(tier, || {
            let expected = tier.metrics();
            let view: View<()> =
                super::SidebarItem::new("mail-unread-symbolic", "Inbox", false, ())
                    .badge(2)
                    .into();
            assert_eq!(
                view.layout.least[1].to_bits(),
                expected.sidebar_row.to_bits()
            );
            assert_eq!(
                view.look.radii.map(f32::to_bits),
                [(expected.small_button_radius + 1.0).to_bits(); 4]
            );
        });
    }
}

#[test]
fn settings_dialog_scroll_views_emit_vertical_edge_fade_while_plain_scroll_stays_crisp() {
    use meridian_canvas::{Edit, NodeData};

    use crate::draw::drawn_edits;

    fn scroll_cut_fades(edits: &[Edit]) -> Vec<f32> {
        edits
            .iter()
            .filter_map(|edit| match edit {
                Edit::Node {
                    node: NodeData::Group(group),
                    ..
                } => group
                    .clip
                    .filter(|clip| clip.fade.y > 0.0)
                    .map(|clip| clip.fade.y),
                _ => None,
            })
            .collect()
    }

    let plain: View<()> = scroll(Axis::Down, crate::empty().min_size(200.0, 900.0))
        .min_size(200.0, 200.0)
        .into();
    assert!(
        scroll_cut_fades(&drawn_edits(plain, 300.0, 240.0)).is_empty(),
        "general scroll views outside SettingsDialog must keep crisp 0 px edges"
    );

    let tall_rows = (0..12).map(|i| crate::list_row(format!("Setting {i}")));
    let tabbed: View<()> = settings_dialog("Preferences", ())
        .page("General", [section("Items").rows(tall_rows)])
        .page("Other", [section("Extra").content(label("Short"))])
        .max_height(260.0)
        .into();
    let tabbed_fades = scroll_cut_fades(&drawn_edits(tabbed, 640.0, 520.0));
    assert!(
        tabbed_fades.iter().any(|fade| (*fade - 16.0).abs() < 1e-4),
        "SettingsDialog page scroll must emit 16 px vertical edge fade: {tabbed_fades:?}"
    );

    let searched: View<()> = settings_dialog("Preferences", ())
        .page(
            "General",
            [section("Items").rows((0..12).map(|i| crate::list_row(format!("Match {i}"))))],
        )
        .search("Match", |_| ())
        .max_height(260.0)
        .into();
    let search_fades = scroll_cut_fades(&drawn_edits(searched, 640.0, 520.0));
    assert!(
        search_fades.iter().any(|fade| (*fade - 16.0).abs() < 1e-4),
        "SettingsDialog search scroll must emit 16 px vertical edge fade: {search_fades:?}"
    );

    let subpaged: View<()> = settings_dialog("Preferences", ())
        .page("General", [section("Items").content(label("Main"))])
        .subpage("Details", (), crate::empty().min_size(300.0, 900.0))
        .max_height(260.0)
        .into();
    let subpage_fades = scroll_cut_fades(&drawn_edits(subpaged, 640.0, 520.0));
    assert!(
        subpage_fades.iter().any(|fade| (*fade - 16.0).abs() < 1e-4),
        "SettingsDialog subpage scroll must emit 16 px vertical edge fade: {subpage_fades:?}"
    );
}
