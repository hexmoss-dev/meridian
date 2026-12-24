use super::*;
use crate::{
    Context,
    access::{self, Role},
    draw::drawn_in_style,
    surface::{Component, Surface, WindowOptions, window},
    testing::Driver,
    tree::{Node, Place, Shown},
    view::Key,
};
use meridian_style::{Choices, Style};
use meridian_text::Typesetter;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Msg {
    Close,
    Open(String),
}

struct AboutHost {
    info: About,
    events: Vec<Msg>,
}

impl AboutHost {
    fn new(info: About) -> Self {
        Self {
            info,
            events: Vec::new(),
        }
    }
}

impl Component for AboutHost {
    type Message = Msg;

    fn update(&mut self, msg: Msg) {
        self.events.push(msg);
    }

    fn view(&self, _: &Context) -> Vec<Surface<Msg>> {
        vec![window(
            "about",
            WindowOptions::default(),
            about_dialog(&self.info, Msg::Close, Msg::Open),
        )]
    }
}

fn find_key<M>(node: &Node<M>, target: Key) -> Option<&Node<M>> {
    if node.key == Some(target) {
        return Some(node);
    }
    node.children
        .iter()
        .filter(|child| node.shown.shows(child))
        .find_map(|child| find_key(child, target))
}

fn icon_names_in<M>(node: &Node<M>, out: &mut Vec<String>) {
    if let Shown::Icon(icon) = &node.shown {
        out.extend(icon.names.iter().cloned());
    }
    for child in node.children.iter().filter(|child| node.shown.shows(child)) {
        icon_names_in(child, out);
    }
}

fn label_texts_in<M>(node: &Node<M>, out: &mut Vec<String>) {
    if let Shown::Label(text) = &node.shown {
        out.push(text.label.text.clone());
    }
    for child in node.children.iter().filter(|child| node.shown.shows(child)) {
        label_texts_in(child, out);
    }
}

fn find_pill_containing<'a, M>(node: &'a Node<M>, needle: &str) -> Option<&'a Node<M>> {
    let has_direct_label = node
        .children
        .iter()
        .any(|child| matches!(&child.shown, Shown::Label(text) if text.label.text == needle));
    if has_direct_label && node.look.fill.is_some() && node.look.radii[0] > 0.0 {
        return Some(node);
    }
    node.children
        .iter()
        .filter(|child| node.shown.shows(child))
        .find_map(|child| find_pill_containing(child, needle))
}

#[test]
fn about_dialog_hides_comments_and_translators() {
    let info = About::default()
        .name("Demo")
        .version("2.0")
        .comments("A concise description of the app.")
        .translators("Ada Lovelace\nGrace Hopper")
        .website("https://example.org")
        .issues("https://example.org/issues")
        .license("GPL-3.0-or-later");
    let mut view = about_dialog(&info, (), |_| ());
    view.in_style(&Style::new(Choices::default()));
    let mut node = Node::new(view);
    let mut typesetter = Typesetter::default();
    node.allocate_root(
        Place {
            x: 0.0,
            y: 0.0,
            width: 480.0,
            height: 600.0,
        },
        &mut typesetter,
    );
    crate::draw::unseen(&mut node, &mut typesetter, &mut crate::draw::Ids::default());
    let update = access::tree(&node, (Role::Window, ""), None, &[]);
    let texts: Vec<_> = update.nodes.iter().filter_map(|(_, n)| n.value()).collect();
    assert!(!texts.contains(&"A concise description of the app."));
    assert!(!texts.contains(&"Translators"));
    assert!(!texts.contains(&"Ada Lovelace\nGrace Hopper"));
    assert!(texts.contains(&"Website"));
    assert!(texts.contains(&"Report an Issue"));
    assert!(texts.contains(&"Legal"));
}

#[test]
fn about_dialog_uses_external_link_icons_hides_developer_and_renders_version_pill() {
    let style = Style::new(Choices::default());
    let info = About::default()
        .icon("org.example.Demo")
        .name("Demo")
        .version("2.4.0")
        .developer("Hidden Author")
        .website("https://example.org")
        .issues("https://example.org/issues")
        .copyright("© 2026 Example")
        .license("GPL-3.0-or-later");
    let root = drawn_in_style(
        about_dialog(&info, Msg::Close, Msg::Open),
        &style,
        480.0,
        600.0,
    );

    for uri in ["https://example.org", "https://example.org/issues"] {
        let row = find_key(&root, Key::of(uri)).expect("external link row");
        let mut icons = Vec::new();
        icon_names_in(row, &mut icons);
        assert!(
            icons.iter().any(|name| name == "external-link-symbolic"),
            "link row for {uri} must use external-link-symbolic, got {icons:?}"
        );
        assert!(
            !icons.iter().any(|name| name == "go-next-symbolic"),
            "link row for {uri} must not use go-next-symbolic, got {icons:?}"
        );
    }

    let mut texts = Vec::new();
    label_texts_in(&root, &mut texts);
    assert!(
        !texts.iter().any(|text| text == "Hidden Author"),
        "developer name must not be rendered on the About sheet: {texts:?}"
    );
    assert!(
        !texts.iter().any(|text| text == "© 2026 Example"),
        "copyright must move off the main About sheet into Legal: {texts:?}"
    );
    assert!(
        !texts.iter().any(|text| text == "GPL-3.0-or-later"),
        "license must move off the main About sheet into Legal: {texts:?}"
    );

    let pill = find_pill_containing(&root, "2.4.0")
        .expect("version must render inside an accent-tinted pill chip");
    assert_eq!(pill.look.fill, Some(style.accent.soft.into()));

    let legal_row = find_key(&root, Key::of("legal-row")).expect("Legal row on main About sheet");
    let mut legal_icons = Vec::new();
    icon_names_in(legal_row, &mut legal_icons);
    assert!(
        legal_icons.iter().any(|name| name == "go-next-symbolic"),
        "Legal row must use go-next-symbolic, got {legal_icons:?}"
    );
}

#[test]
fn about_dialog_legal_subpage_navigates_displays_copyright_warranty_and_opens_license_url() {
    let info = About::default()
        .name("Demo")
        .version("1.0")
        .developer("Hidden Author")
        .website("https://example.org")
        .copyright("© 2026 Example Contributors")
        .license("GPL-3.0-or-later");

    let mut driver = Driver::with_size(480.0, 600.0, move |_| AboutHost::new(info));
    assert!(driver.shows("Demo"));
    assert!(driver.shows("1.0"));
    assert!(driver.shows("Website"));
    assert!(driver.shows("Legal"));
    assert!(!driver.shows("Hidden Author"));
    assert!(!driver.shows("© 2026 Example Contributors"));

    driver.press("Legal");
    assert!(driver.shows("Legal"));
    assert!(driver.shows("© 2026 Example Contributors"));
    assert!(driver.shows("This application comes with absolutely no warranty."));
    assert!(!driver.shows("Website"));

    driver.press("GNU General Public License 3.0 or later");
    assert_eq!(
        driver.with(|host| host.events.clone()),
        vec![Msg::Open(
            "https://www.gnu.org/licenses/gpl-3.0.html".to_owned()
        )]
    );

    driver.press("Back");
    assert!(driver.shows("Website"));
    assert!(!driver.shows("© 2026 Example Contributors"));

    driver.press("Legal");
    assert!(driver.shows("© 2026 Example Contributors"));
    driver.shortcut("Escape");
    assert!(driver.shows("Website"));
    assert_eq!(
        driver.with(|host| host.events.clone()),
        vec![Msg::Open(
            "https://www.gnu.org/licenses/gpl-3.0.html".to_owned()
        )],
        "Escape on the Legal subpage must return to main without closing the dialog"
    );

    driver.shortcut("Escape");
    assert_eq!(
        driver.with(|host| host.events.clone()),
        vec![
            Msg::Open("https://www.gnu.org/licenses/gpl-3.0.html".to_owned()),
            Msg::Close,
        ],
        "Escape on the main About page must close the dialog"
    );
}

#[test]
fn about_dialog_resolves_compound_and_common_spdx_licenses_and_omits_empty_legal() {
    let compound = About::default()
        .name("Dual")
        .version("0.7.0")
        .license("MIT OR Apache-2.0");
    let mut driver = Driver::with_size(480.0, 600.0, move |_| AboutHost::new(compound));
    driver.press("Legal");
    driver.press("MIT License");
    driver.press("Apache License 2.0");
    assert_eq!(
        driver.with(|host| host.events.clone()),
        vec![
            Msg::Open("https://opensource.org/license/mit".to_owned()),
            Msg::Open("https://www.apache.org/licenses/LICENSE-2.0".to_owned()),
        ]
    );

    for (spdx, expected_title, expected_url) in [
        (
            "GPL-3.0-only",
            "GNU General Public License 3.0",
            "https://www.gnu.org/licenses/gpl-3.0.html",
        ),
        (
            "LGPL-3.0-or-later",
            "GNU Lesser General Public License 3.0 or later",
            "https://www.gnu.org/licenses/lgpl-3.0.html",
        ),
        (
            "MPL-2.0",
            "Mozilla Public License 2.0",
            "https://www.mozilla.org/en-US/MPL/2.0/",
        ),
        (
            "BSD-3-Clause",
            "BSD 3-Clause License",
            "https://opensource.org/license/bsd-3-clause",
        ),
    ] {
        let info = About::default().name("App").license(spdx);
        let mut driver = Driver::with_size(480.0, 600.0, move |_| AboutHost::new(info));
        driver.press("Legal");
        driver.press(expected_title);
        assert_eq!(
            driver.with(|host| host.events.clone()),
            vec![Msg::Open(expected_url.to_owned())],
            "failed SPDX resolution for {spdx}"
        );
    }

    let custom = About::default().name("Custom").license("Proprietary-1.0");
    let mut custom_driver = Driver::with_size(480.0, 600.0, move |_| AboutHost::new(custom));
    custom_driver.press("Legal");
    assert!(custom_driver.shows("Proprietary-1.0"));

    let empty_legal = About::default().name("Minimal").version("1.0");
    let empty_driver = Driver::with_size(480.0, 600.0, move |_| AboutHost::new(empty_legal));
    assert!(!empty_driver.shows("Legal"));
}

#[test]
fn about_dialog_omits_legal_for_whitespace_only_copyright_and_license() {
    for (copyright, license) in [("   \t\n  ", ""), ("", "   \t\n  "), ("  \n ", "\t  ")] {
        let info = About::default()
            .name("Whitespace")
            .version("1.0")
            .copyright(copyright)
            .license(license);
        let driver = Driver::with_size(480.0, 600.0, move |_| AboutHost::new(info));
        assert!(
            !driver.shows("Legal"),
            "whitespace-only legal fields ({copyright:?}, {license:?}) must omit Legal"
        );
    }

    let license_only = About::default()
        .name("LicenseOnly")
        .copyright("   \n\t ")
        .license("MIT");
    let mut driver = Driver::with_size(480.0, 600.0, move |_| AboutHost::new(license_only));
    assert!(driver.shows("Legal"));
    driver.press("Legal");
    assert!(driver.shows("MIT License"));
}

#[test]
fn app_window_about_dialog_navigates_legal_subpage_and_opens_license() {
    use crate::{
        app_window::{AppWindow, AppWindowMessage, Body, Page},
        view::empty,
    };

    #[derive(Clone)]
    enum WinMsg {
        Window(AppWindowMessage),
    }

    struct WinHost {
        window: AppWindow,
        opened: Vec<String>,
    }

    impl Component for WinHost {
        type Message = WinMsg;

        fn update(&mut self, msg: WinMsg) {
            let WinMsg::Window(msg) = msg;
            if let AppWindowMessage::Open(uri) = &msg {
                self.opened.push(uri.clone());
            }
            self.window.update(msg);
        }

        fn view(&self, _: &Context) -> Vec<Surface<WinMsg>> {
            vec![self.window.window(
                "main",
                WindowOptions::default(),
                Body::page(Page::new(empty().expand()).title("Home")),
                WinMsg::Window,
                WinMsg::Window(AppWindowMessage::Dismissed),
                1.0,
            )]
        }
    }

    let mut driver = Driver::with_size(600.0, 600.0, |sender| {
        let info = About::default()
            .name("Demo App")
            .version("0.8.0")
            .developer("Hidden")
            .copyright("© 2026 Demo")
            .license("MIT");
        let mut window = AppWindow::new(None, info, &sender, WinMsg::Window);
        window.update(AppWindowMessage::About);
        WinHost {
            window,
            opened: Vec::new(),
        }
    });

    assert!(driver.shows("Demo App"));
    assert!(driver.shows("0.8.0"));
    assert!(!driver.shows("Hidden"));
    driver.press("Legal");
    assert!(driver.shows("© 2026 Demo"));
    driver.press("MIT License");
    assert_eq!(
        driver.with(|host| host.opened.clone()),
        vec!["https://opensource.org/license/mit".to_owned()]
    );
    driver.press("Back");
    assert!(driver.shows("Demo App"));
}
