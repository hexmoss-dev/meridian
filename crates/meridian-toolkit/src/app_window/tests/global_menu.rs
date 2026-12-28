use meridian_protocols::app_menu::snapshot::{MenuItemKind, ToggleState};

use crate::{
    About, App, Body, Context, MenuItem, Page, Role, TopMenu, Widget, dialog,
    menu::menu,
    testing::AppDriver,
    tree::Node,
    view::{Key, label},
};

#[derive(Clone, Debug, PartialEq, Eq)]
enum Msg {
    Save,
    Delete,
    WrapToggle,
    ThemeDark(bool),
    Preferences,
    Updates,
    ShowModal(bool),
    Noop,
}

struct MenuApp {
    saves: usize,
    wrap: bool,
    dark: bool,
    prefs_opened: usize,
    updates_checked: usize,
    modal_open: bool,
    use_menu_bar: bool,
}

impl Default for MenuApp {
    fn default() -> Self {
        Self {
            saves: 0,
            wrap: true,
            dark: true,
            prefs_opened: 0,
            updates_checked: 0,
            modal_open: false,
            use_menu_bar: true,
        }
    }
}

impl App for MenuApp {
    type Message = Msg;

    fn update(&mut self, message: Msg) {
        match message {
            Msg::Save => self.saves += 1,
            Msg::Delete | Msg::Noop => {}
            Msg::WrapToggle => self.wrap = !self.wrap,
            Msg::ThemeDark(dark) => self.dark = dark,
            Msg::Preferences => self.prefs_opened += 1,
            Msg::Updates => self.updates_checked += 1,
            Msg::ShowModal(open) => self.modal_open = open,
        }
    }

    fn body(&self, _cx: &Context) -> Body<Msg> {
        let mut body = Body::page(
            Page::new(label("Document Body").key("doc-body"))
                .title("Document")
                .menu([MenuItem::new("Page Quick Action", Msg::Noop)]),
        );
        if self.use_menu_bar {
            body = body
                .app_menu_preferences(
                    MenuItem::new("Preferences", Msg::Preferences).shortcut("<Control>comma"),
                )
                .app_menu_section([MenuItem::new("Check for Updates", Msg::Updates)])
                .menu_bar([
                    TopMenu::new(
                        "File",
                        [
                            vec![
                                MenuItem::new("Save", Msg::Save)
                                    .mnemonic('S')
                                    .shortcut("<Control>s")
                                    .icon("document-save-symbolic"),
                                MenuItem::submenu(
                                    "Recent",
                                    [[MenuItem::new("Notes.md", Msg::Noop)]],
                                ),
                            ],
                            vec![MenuItem::new("Delete", Msg::Delete).destructive()],
                        ],
                    )
                    .mnemonic('F'),
                    TopMenu::new(
                        "View",
                        [
                            vec![
                                MenuItem::heading("Display"),
                                MenuItem::new("Word Wrap", Msg::WrapToggle).checked(self.wrap),
                            ],
                            vec![
                                MenuItem::new("Light Theme", Msg::ThemeDark(false))
                                    .radio(!self.dark),
                                MenuItem::new("Dark Theme", Msg::ThemeDark(true)).radio(self.dark),
                            ],
                        ],
                    )
                    .mnemonic('V'),
                ]);
        } else {
            body = body.menu([[MenuItem::new("Legacy Action", Msg::Save)]]);
        }
        if self.modal_open {
            body = body.over([dialog(
                "Confirm",
                Msg::ShowModal(false),
                label("Modal content"),
            )]);
        }
        body
    }
}

fn driver_for(app: MenuApp) -> AppDriver<MenuApp> {
    let about = About {
        name: "Editor".to_owned(),
        ..About::default()
    };
    AppDriver::with_about(about, 800.0, 600.0, |_| app)
}

fn find_item_id(
    snapshot: &meridian_protocols::app_menu::snapshot::MenuSnapshot,
    top_label: &str,
    item_label: &str,
) -> u32 {
    snapshot
        .menus
        .iter()
        .find(|top| top.label == top_label)
        .and_then(|top| {
            top.items
                .iter()
                .find(|item| item.label == item_label)
                .map(|item| item.id)
        })
        .unwrap_or_else(|| panic!("missing {top_label} -> {item_label}"))
}

fn collect_roles<M>(node: &Node<M>, out: &mut Vec<(String, Option<Role>, Option<bool>)>) {
    if let Some(handlers) = node.handlers.get()
        && let Some(access) = &handlers.access
        && let Some(name) = &access.name
    {
        let toggled = access
            .toggled
            .map(|state| state == accesskit::Toggled::True);
        out.push((name.clone(), access.role, toggled));
    }
    for child in &node.children {
        collect_roles(child, out);
    }
}

#[test]
fn synthesizes_app_menu_in_standard_order_and_encodes_radio_and_mnemonics() {
    let driver = driver_for(MenuApp::default());
    let snapshot = driver
        .app_menu_snapshot()
        .expect("menu_bar app exports snapshot");

    let top_labels: Vec<&str> = snapshot.menus.iter().map(|m| m.label.as_str()).collect();
    assert_eq!(top_labels, vec!["Editor", "File", "View"]);
    assert_eq!(snapshot.menus[1].mnemonic, Some('F'));
    assert_eq!(snapshot.menus[2].mnemonic, Some('V'));

    let app_entries: Vec<(&str, bool)> = snapshot.menus[0]
        .items
        .iter()
        .map(|item| {
            let is_sep = matches!(item.kind, MenuItemKind::Separator);
            (if is_sep { "---" } else { item.label.as_str() }, is_sep)
        })
        .collect();
    assert_eq!(
        app_entries,
        vec![
            ("About Editor", false),
            ("---", true),
            ("Preferences", false),
            ("Keyboard Shortcuts", false),
            ("---", true),
            ("Check for Updates", false),
            ("---", true),
            ("Quit", false),
        ]
    );

    let save = &snapshot.menus[1].items[0];
    assert_eq!(save.label, "Save");
    assert_eq!(save.mnemonic, Some('S'));
    assert_eq!(save.icon.as_deref(), Some("document-save-symbolic"));
    assert_eq!(save.accelerator.as_deref(), Some("Ctrl+S"));
    let delete = snapshot.menus[1]
        .items
        .iter()
        .find(|item| item.label == "Delete")
        .expect("Delete item");
    assert!(delete.destructive);

    let view_items = &snapshot.menus[2].items;
    assert!(matches!(view_items[0].kind, MenuItemKind::Heading));
    assert_eq!(view_items[1].toggle, ToggleState::Checkbox(true));
    let light = view_items
        .iter()
        .find(|item| item.label == "Light Theme")
        .expect("Light Theme");
    let dark = view_items
        .iter()
        .find(|item| item.label == "Dark Theme")
        .expect("Dark Theme");
    assert_eq!(light.toggle, ToggleState::Radio(false));
    assert_eq!(dark.toggle, ToggleState::Radio(true));
}

#[test]
fn snapshot_bytes_are_stable_across_unchanged_rebuilds_and_diff_on_state_change() {
    let mut driver = driver_for(MenuApp::default());
    let before_bytes = driver
        .app_menu_snapshot_bytes()
        .expect("initial bytes")
        .to_vec();
    let before_snap = driver.app_menu_snapshot().expect("initial snapshot");
    let save_id_before = find_item_id(&before_snap, "File", "Save");
    let dark_id_before = find_item_id(&before_snap, "View", "Dark Theme");

    driver.send(Msg::Noop);
    assert_eq!(
        driver.app_menu_snapshot_bytes(),
        Some(before_bytes.as_slice()),
        "unchanged state must produce byte-identical snapshot for diffing"
    );

    driver.send(Msg::ThemeDark(false));
    let after_bytes = driver.app_menu_snapshot_bytes().expect("updated bytes");
    assert_ne!(
        after_bytes,
        before_bytes.as_slice(),
        "toggling radio selection must update snapshot bytes"
    );
    let after_snap = driver.app_menu_snapshot().expect("updated snapshot");
    assert_eq!(find_item_id(&after_snap, "File", "Save"), save_id_before);
    assert_eq!(
        find_item_id(&after_snap, "View", "Dark Theme"),
        dark_id_before
    );
}

#[test]
fn radio_menu_items_expose_menu_item_radio_role_and_toggled_state() {
    let view = menu([[
        MenuItem::new("Compact", ()).radio(false),
        MenuItem::new("Comfortable", ()).radio(true),
    ]]);
    let root = Node::new(view);
    let mut roles = Vec::new();
    collect_roles(&root, &mut roles);
    assert!(roles.contains(&("Compact".to_owned(), Some(Role::MenuItemRadio), Some(false))));
    assert!(roles.contains(&(
        "Comfortable".to_owned(),
        Some(Role::MenuItemRadio),
        Some(true)
    )));
}

#[test]
fn active_transitions_collapse_into_window_menu_without_layout_jump() {
    let mut driver = driver_for(MenuApp::default());
    let (_, body_y_inactive) = driver
        .key_origin(Key::of("doc-body"))
        .expect("doc body laid out");
    assert!(driver.shows("Window Menu"));

    driver.press("Window Menu");
    assert!(driver.shows("File"));
    assert!(driver.shows("View"));
    assert!(driver.shows("Preferences"));
    assert!(driver.shows("Check for Updates"));
    assert!(driver.shows("Page Quick Action"));
    driver.shortcut("Escape");

    driver.set_global_menu_active(true);
    let (_, body_y_active) = driver
        .key_origin(Key::of("doc-body"))
        .expect("doc body laid out");
    assert!(
        (body_y_active - body_y_inactive).abs() < 0.01,
        "layout jumped across active(0)->active(1): {body_y_inactive} vs {body_y_active}"
    );
    assert!(driver.shows("Window Menu"));
    driver.press("Window Menu");
    assert!(!driver.shows("File"));
    assert!(!driver.shows("View"));
    assert!(driver.shows("Page Quick Action"));
    driver.shortcut("Escape");

    driver.set_global_menu_active(false);
    let (_, body_y_fallback) = driver
        .key_origin(Key::of("doc-body"))
        .expect("doc body laid out");
    assert!(
        (body_y_fallback - body_y_inactive).abs() < 0.01,
        "layout jumped across active(1)->active(0): {body_y_inactive} vs {body_y_fallback}"
    );
    driver.press("Window Menu");
    assert!(driver.shows("File"));
    assert!(driver.shows("View"));
}

#[test]
fn dispatches_activations_and_suppresses_while_modal_sheet_is_open() {
    let mut driver = driver_for(MenuApp::default());
    driver.set_global_menu_active(true);
    let snap = driver.app_menu_snapshot().expect("snapshot");
    let save_id = find_item_id(&snap, "File", "Save");
    let prefs_id = find_item_id(&snap, "Editor", "Preferences");
    let updates_id = find_item_id(&snap, "Editor", "Check for Updates");

    assert!(driver.activate_global_menu_item(save_id));
    assert!(driver.activate_global_menu_item(prefs_id));
    assert!(driver.activate_global_menu_item(updates_id));
    driver.with(|app| {
        assert_eq!(app.saves, 1);
        assert_eq!(app.prefs_opened, 1);
        assert_eq!(app.updates_checked, 1);
    });

    driver.send(Msg::ShowModal(true));
    assert!(!driver.activate_global_menu_item(save_id));
    driver.with(|app| assert_eq!(app.saves, 1));

    driver.send(Msg::ShowModal(false));
    assert!(driver.activate_global_menu_item(save_id));
    driver.with(|app| assert_eq!(app.saves, 2));
}

#[test]
fn delegates_unhandled_f10_and_alt_mnemonic_only_when_active() {
    let mut driver = driver_for(MenuApp::default());
    let snap = driver.app_menu_snapshot().expect("snapshot");
    let file_id = snap.menus[1].id;
    let view_id = snap.menus[2].id;

    driver.shortcut("<Alt>f");
    assert_eq!(driver.take_global_menu_open(), None);

    driver.set_global_menu_active(true);
    driver.shortcut("F10");
    assert_eq!(driver.take_global_menu_open(), Some(0));

    driver.shortcut("<Alt>f");
    assert_eq!(driver.take_global_menu_open(), Some(file_id));

    driver.shortcut("<Alt>v");
    assert_eq!(driver.take_global_menu_open(), Some(view_id));
}

#[test]
fn legacy_body_menu_apps_do_not_export_global_menu_and_stay_unchanged() {
    let mut driver = driver_for(MenuApp {
        use_menu_bar: false,
        ..MenuApp::default()
    });
    assert!(driver.app_menu_snapshot().is_none());

    driver.set_global_menu_active(true);
    assert!(driver.app_menu_snapshot().is_none());

    driver.press("Window Menu");
    assert!(driver.shows("Legacy Action"));
    assert!(driver.shows("Page Quick Action"));
}
