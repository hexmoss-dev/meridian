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
