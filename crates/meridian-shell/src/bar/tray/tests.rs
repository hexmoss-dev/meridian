use std::{collections::HashMap, path::PathBuf};

use zbus::zvariant::{OwnedValue, Value};

use super::{
    Caller, Described, Icon, Item, LARGEST_PIXMAP, MAX_ITEMS, MAX_ITEMS_PER_SENDER, MAX_MENU_DEPTH,
    MAX_MENU_ITEMS, MAX_TEXT_BYTES, Owner, Tray, described_items, icon_of, pixels_of, refusal,
    tooltip_of, without_mnemonics,
};

#[test]
fn icon_of_blocks_host_paths_and_theme_folders_for_sandboxed_callers() {
    let theme_dir = tempfile::tempdir().expect("theme dir");
    let icon_file = theme_dir.path().join("custom-tray-icon.png");
    std::fs::write(&icon_file, b"png").expect("icon file");
    let theme_path = theme_dir.path().to_string_lossy();
    let sample_pixmap = [(16, 16, vec![0xff; 16 * 16 * 4])];

    assert_eq!(
        icon_of("/etc/hostname", "", "hicolor", &[], false),
        Icon::None
    );
    assert!(matches!(
        icon_of("/etc/hostname", "", "hicolor", &sample_pixmap, false),
        Icon::Pixels(16, 16, _)
    ));
    assert_eq!(
        icon_of("../secret", &theme_path, "hicolor", &[], false),
        Icon::None
    );
    assert_eq!(
        icon_of("file:///etc/hostname", "", "hicolor", &[], false),
        Icon::None
    );
    assert_eq!(
        icon_of("custom-tray-icon", &theme_path, "hicolor", &[], false),
        Icon::Named("custom-tray-icon".to_owned())
    );
    assert!(matches!(
        icon_of(
            "custom-tray-icon",
            &theme_path,
            "hicolor",
            &sample_pixmap,
            false
        ),
        Icon::Pixels(16, 16, _)
    ));

    assert_eq!(
        icon_of("/tmp/host-icon.png", "", "hicolor", &[], true),
        Icon::File(PathBuf::from("/tmp/host-icon.png"))
    );
    assert_eq!(
        icon_of("custom-tray-icon", &theme_path, "hicolor", &[], true),
        Icon::File(icon_file)
    );
}

#[test]
fn a_picture_too_large_to_hand_over_is_passed_over() {
    let small = (16, 16, vec![0xff; 16 * 16 * 4]);
    for (width, height) in [
        (70_000, 70_000),
        ((1 << 30) + 1, 1),
        (LARGEST_PIXMAP + 1, 1),
    ] {
        assert!(
            pixels_of(&[(width, height, vec![0xff; 4])], 32).is_none(),
            "{width}x{height}"
        );
        assert!(matches!(
            pixels_of(&[(width, height, vec![0xff; 4]), small.clone()], 32),
            Some(Icon::Pixels(16, 16, _))
        ));
    }
}

#[test]
fn a_menu_shows_no_more_than_its_most_items() {
    let item = |id: i32| {
        let label = HashMap::from([("label".to_owned(), Value::from("Item"))]);
        let child = Value::from((id, label, Vec::<Value>::new()));
        OwnedValue::try_from(Value::Value(Box::new(child))).expect("an item")
    };
    let children: Vec<OwnedValue> = (0..).take(MAX_MENU_ITEMS + 100).map(item).collect();
    assert_eq!(described_items(&children).len(), MAX_MENU_ITEMS);
}

fn count_items(items: &[serde_json::Value]) -> usize {
    items
        .iter()
        .map(|item| {
            1 + item
                .get("submenu")
                .and_then(serde_json::Value::as_array)
                .map_or(0, |sub| count_items(sub))
        })
        .sum()
}

fn menu_depth(items: &[serde_json::Value]) -> usize {
    items
        .iter()
        .map(|item| {
            1 + item
                .get("submenu")
                .and_then(serde_json::Value::as_array)
                .map_or(0, |sub| menu_depth(sub))
        })
        .max()
        .unwrap_or(0)
}

#[test]
fn a_menu_bounds_total_items_across_submenus_and_nesting_depth() {
    let leaf = |id: i32| -> Value<'static> {
        let label = HashMap::from([("label".to_owned(), Value::from("Item"))]);
        let child = Value::from((id, label, Vec::<Value<'static>>::new()));
        Value::Value(Box::new(child))
    };
    let branch = |id: i32, children: Vec<Value<'static>>| -> Value<'static> {
        let props = HashMap::from([
            ("label".to_owned(), Value::from("Sub")),
            ("children-display".to_owned(), Value::from("submenu")),
        ]);
        let child = Value::from((id, props, children));
        Value::Value(Box::new(child))
    };

    // 10 submenus with 60 leaves each = 610 items total -> capped at MAX_MENU_ITEMS.
    let spread: Vec<OwnedValue> = (0..10)
        .map(|group| {
            let leaves: Vec<Value> = (0..60).map(|i| leaf(group * 100 + i + 1)).collect();
            OwnedValue::try_from(branch(group * 100, leaves)).expect("a submenu")
        })
        .collect();
    assert_eq!(count_items(&described_items(&spread)), MAX_MENU_ITEMS);

    // A chain nested deeper than MAX_MENU_DEPTH is cut at MAX_MENU_DEPTH.
    let mut nested = leaf(100);
    for level in 0..(MAX_MENU_DEPTH + 4) {
        nested = branch(i32::try_from(level).unwrap(), vec![nested]);
    }
    let deep = [OwnedValue::try_from(nested).expect("a nested menu")];
    assert_eq!(menu_depth(&described_items(&deep)), MAX_MENU_DEPTH);
}

#[test]
fn a_label_shows_without_its_access_keys() {
    assert_eq!(without_mnemonics("_Quit"), "Quit");
    assert_eq!(without_mnemonics("Save __as_ file"), "Save _as file");
}

#[test]
fn a_tooltip_or_a_label_too_long_to_lay_out_is_cut() {
    let long = "é".repeat(512 * 1024);
    let tooltip = HashMap::from([(
        "ToolTip".to_owned(),
        OwnedValue::try_from(Value::from((
            String::new(),
            Vec::<(i32, i32, Vec<u8>)>::new(),
            long.clone(),
            String::new(),
        )))
        .expect("a tooltip"),
    )]);
    let shown = tooltip_of(&tooltip);
    assert!(
        shown.len() <= MAX_TEXT_BYTES && shown.len() > 1000,
        "{}",
        shown.len()
    );
    let title = HashMap::from([(
        "Title".to_owned(),
        OwnedValue::try_from(Value::from(long.clone())).expect("a title"),
    )]);
    assert!(tooltip_of(&title).len() <= MAX_TEXT_BYTES);

    let label = HashMap::from([("label".to_owned(), Value::from(long))]);
    let child = Value::from((1, label, Vec::<Value>::new()));
    let children = [OwnedValue::try_from(Value::Value(Box::new(child))).expect("an item")];
    let items = described_items(&children);
    let shown = items[0]["label"].as_str().expect("a label");
    assert!(shown.len() <= MAX_TEXT_BYTES, "{}", shown.len());
}

#[test]
fn no_more_icons_are_taken_than_the_tray_holds() {
    let registered: Vec<(String, String)> = (0..MAX_ITEMS)
        .map(|at| (format!(":1.{at}/item"), format!(":1.{at}")))
        .collect();
    assert!(refusal(&registered[..MAX_ITEMS - 1], ":1.999", "/item").is_none());
    assert!(refusal(&registered, ":1.999", "/item").is_some());
}

#[test]
fn one_sender_cannot_register_more_than_its_tray_icon_cap() {
    let sender = ":1.42";
    let registered: Vec<(String, String)> = (0..MAX_ITEMS_PER_SENDER)
        .map(|at| (format!("{sender}/item/{at}"), sender.to_owned()))
        .collect();
    assert!(refusal(&registered[..MAX_ITEMS_PER_SENDER - 1], sender, "/item/new").is_none());
    assert!(refusal(&registered, sender, "/item/extra").is_some());
    assert!(refusal(&registered, sender, "/item/0").is_none());
    assert!(refusal(&registered, ":1.43", "/item/0").is_none());
}

#[test]
fn tray_menu_request_generation_invalidates_stale_reads_on_close() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let mut tray = Tray {
        served: std::rc::Rc::default(),
        _serving: meridian_loop::Task::start(std::future::pending()),
        registered: std::rc::Rc::default(),
        items: Vec::new(),
        behind_shown: false,
        menu: None,
        menu_request: 0,
    };
    let first = tray.next_menu_request();
    assert!(tray.accepts_menu_request(first));
    tray.closed();
    assert!(
        !tray.accepts_menu_request(first),
        "closing or opening another menu must invalidate in-flight GetLayout requests"
    );
    let second = tray.next_menu_request();
    assert!(tray.accepts_menu_request(second));
    assert!(!tray.accepts_menu_request(first));
}

#[test]
fn owner_cache_invalidates_only_when_unique_owner_changes() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let mut item = Item {
        sender: ":1.42".to_owned(),
        service: "org.kde.StatusNotifierItem-1-1".to_owned(),
        path: "/StatusNotifierItem".to_owned(),
        owner: None,
        owner_generation: 0,
        app: Owner::Asked(Caller {
            pid: None,
            app: Some("app.desktop".to_owned()),
            scope: None,
            allow_host_paths: true,
        }),
        described: Described::default(),
        face: None,
        _following: meridian_toolkit::Task::start(std::future::pending()),
    };
    assert!(item.set_owner(":1.42".to_owned()));
    assert!(matches!(item.app, Owner::Unasked));
    item.app = Owner::Asked(Caller {
        pid: None,
        app: Some("app.desktop".to_owned()),
        scope: None,
        allow_host_paths: true,
    });
    assert!(!item.set_owner(":1.42".to_owned()));
    assert!(
        matches!(item.app, Owner::Asked(_)),
        "same unique owner must preserve cached caller metadata"
    );
    let stale_generation = item.owner_generation;
    assert!(item.set_owner(":1.99".to_owned()));
    assert!(
        matches!(item.app, Owner::Unasked),
        "owner change must invalidate cached caller metadata"
    );
    assert!(
        !item.apply_read(
            stale_generation,
            Caller {
                pid: None,
                app: Some("host.desktop".to_owned()),
                scope: None,
                allow_host_paths: true,
            },
            Described {
                id: "host".to_owned(),
                ..Described::default()
            },
            None,
        ),
        "stale read from previous owner must be ignored"
    );
    assert!(
        matches!(item.app, Owner::Unasked),
        "stale read must not re-cache previous owner's allow_host_paths"
    );
    assert!(item.apply_read(
        item.owner_generation,
        Caller {
            pid: None,
            app: Some("org.example.Sandbox".to_owned()),
            scope: None,
            allow_host_paths: false,
        },
        Described {
            id: "sandbox".to_owned(),
            ..Described::default()
        },
        None,
    ));
    assert!(matches!(
        item.app,
        Owner::Asked(Caller {
            allow_host_paths: false,
            ..
        })
    ));
}
