use std::{collections::HashMap, path::PathBuf};

use zbus::{OwnedVariant, Variant};

use super::{
    Caller, Described, Icon, Item, LARGEST_PIXMAP, MAX_ITEMS, MAX_ITEMS_PER_SENDER, MAX_MENU_DEPTH,
    MAX_MENU_ITEMS, MAX_TEXT_BYTES, Owner, Tray, adapt_pixmap, described_items, has_symbolic_stem,
    icon_of, item_owner_matches, pixels_of, refusal, reserve_registration, tooltip_of,
    without_mnemonics,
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
        let label = HashMap::from([("label".to_owned(), Variant::from("Item"))]);
        let child = Variant::from((id, label, Vec::<Variant>::new()));
        OwnedVariant::try_from(Variant::Variant(Box::new(child))).expect("an item")
    };
    let children: Vec<OwnedVariant> = (0..).take(MAX_MENU_ITEMS + 100).map(item).collect();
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
    let leaf = |id: i32| -> Variant<'static> {
        let label = HashMap::from([("label".to_owned(), Variant::from("Item"))]);
        let child = Variant::from((id, label, Vec::<Variant<'static>>::new()));
        Variant::Variant(Box::new(child))
    };
    let branch = |id: i32, children: Vec<Variant<'static>>| -> Variant<'static> {
        let props = HashMap::from([
            ("label".to_owned(), Variant::from("Sub")),
            ("children-display".to_owned(), Variant::from("submenu")),
        ]);
        let child = Variant::from((id, props, children));
        Variant::Variant(Box::new(child))
    };

    // 10 submenus with 60 leaves each = 610 items total -> capped at MAX_MENU_ITEMS.
    let spread: Vec<OwnedVariant> = (0..10)
        .map(|group| {
            let leaves: Vec<Variant> = (0..60).map(|i| leaf(group * 100 + i + 1)).collect();
            OwnedVariant::try_from(branch(group * 100, leaves)).expect("a submenu")
        })
        .collect();
    assert_eq!(count_items(&described_items(&spread)), MAX_MENU_ITEMS);

    // A chain nested deeper than MAX_MENU_DEPTH is cut at MAX_MENU_DEPTH.
    let mut nested = leaf(100);
    for level in 0..(MAX_MENU_DEPTH + 4) {
        nested = branch(i32::try_from(level).unwrap(), vec![nested]);
    }
    let deep = [OwnedVariant::try_from(nested).expect("a nested menu")];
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
        OwnedVariant::try_from(Variant::from((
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
        OwnedVariant::try_from(Variant::from(long.clone())).expect("a title"),
    )]);
    assert!(tooltip_of(&title).len() <= MAX_TEXT_BYTES);

    let label = HashMap::from([("label".to_owned(), Variant::from(long))]);
    let child = Variant::from((1, label, Vec::<Variant>::new()));
    let children = [OwnedVariant::try_from(Variant::Variant(Box::new(child))).expect("an item")];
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
fn refusal_rejects_invalid_bus_name_path_and_control_characters() {
    let oversized = format!("/{}", "a".repeat(600));
    for invalid in [
        "bad\nspawn\u{1f}sh",
        "/bad\npath",
        "/bad\rpath",
        "/bad\0path",
        "/bad\u{1f}path",
        "",
        "not a bus name",
        "//bad",
        oversized.as_str(),
    ] {
        assert!(
            refusal(&[], ":1.42", invalid).is_some(),
            "invalid tray item {invalid:?} must be refused"
        );
    }
    assert!(
        refusal(&[], "", "/StatusNotifierItem").is_some(),
        "missing sender must be refused"
    );
    assert!(refusal(&[], ":1.42", "/StatusNotifierItem").is_none());
    assert!(refusal(&[], ":1.42", ":1.42").is_none());
    assert!(refusal(&[], ":1.42", "org.kde.StatusNotifierItem-1-1").is_none());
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
fn watcher_rejects_pipelined_registrations_past_per_sender_limit() {
    let mut registered = Vec::new();
    for at in 0..MAX_ITEMS_PER_SENDER {
        assert!(reserve_registration(&mut registered, ":1.42", &format!("/item/{at}")).is_ok());
    }
    assert!(
        reserve_registration(&mut registered, ":1.42", "/item/overflow").is_err(),
        "synchronous reservation must block pipelined 9th item before UI loop drains"
    );
    assert!(
        reserve_registration(&mut registered, ":1.42", "/item/0").is_ok(),
        "re-registering an existing item remains idempotent"
    );
    assert_eq!(registered.len(), MAX_ITEMS_PER_SENDER);

    for slot in MAX_ITEMS_PER_SENDER..MAX_ITEMS {
        let caller = format!(":1.{}", 100 + slot);
        assert!(reserve_registration(&mut registered, &caller, "/StatusNotifierItem").is_ok());
    }
    assert!(
        reserve_registration(&mut registered, ":1.999", "/StatusNotifierItem").is_err(),
        "synchronous reservation must enforce global MAX_ITEMS cap"
    );
}

#[test]
fn verify_item_owner_rejects_cross_pid_bus_name() {
    assert!(item_owner_matches(":1.42", Some(":1.42"), None, None));
    assert!(item_owner_matches(
        ":1.42",
        Some(":1.43"),
        Some(1234),
        Some(1234)
    ));
    assert!(!item_owner_matches(
        ":1.42",
        Some(":1.43"),
        Some(1234),
        Some(5678)
    ));
    assert!(!item_owner_matches(
        ":1.42",
        Some(":1.43"),
        Some(1234),
        None
    ));
    assert!(!item_owner_matches(
        ":1.42",
        Some(":1.43"),
        None,
        Some(1234)
    ));
    assert!(!item_owner_matches(":1.42", None, Some(1234), Some(1234)));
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
        read_generation: 0,
        reading: false,
        reread: false,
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
    let (stale_owner_gen, first_read_gen) = item.begin_read().expect("first read starts");
    assert!(item.set_owner(":1.99".to_owned()));
    assert!(
        matches!(item.app, Owner::Unasked),
        "owner change must invalidate cached caller metadata"
    );
    assert!(
        !item.apply_read(
            stale_owner_gen,
            first_read_gen,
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
    assert!(!item.finish_read(first_read_gen));
    let (current_owner_gen, second_read_gen) = item.begin_read().expect("second read starts");
    assert!(item.apply_read(
        current_owner_gen,
        second_read_gen,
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

#[test]
fn item_read_coalesces_concurrent_requests_and_drops_stale_generation() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let mut item = Item {
        sender: ":1.42".to_owned(),
        service: ":1.42".to_owned(),
        path: "/StatusNotifierItem".to_owned(),
        owner: Some(":1.42".to_owned()),
        owner_generation: 0,
        read_generation: 0,
        reading: false,
        reread: false,
        app: Owner::Unasked,
        described: Described::default(),
        face: None,
        _following: meridian_toolkit::Task::start(std::future::pending()),
    };

    let (first_owner, first_read) = item.begin_read().expect("initial read starts");
    assert!(item.begin_read().is_none(), "second read coalesces");
    assert!(item.begin_read().is_none(), "third read coalesces");

    let caller = Caller {
        pid: Some(42),
        app: Some("app.desktop".to_owned()),
        scope: None,
        allow_host_paths: false,
    };
    assert!(item.apply_read(
        first_owner,
        first_read,
        caller.clone(),
        Described {
            id: "v1".to_owned(),
            ..Described::default()
        },
        None,
    ));
    assert!(
        item.finish_read(first_read),
        "coalesced signals must request a single follow-up read"
    );

    let (second_owner, second_read) = item.begin_read().expect("follow-up read starts");
    assert_eq!(second_owner, first_owner);
    assert_ne!(second_read, first_read);
    assert!(
        !item.apply_read(
            first_owner,
            first_read,
            caller.clone(),
            Described {
                id: "stale".to_owned(),
                ..Described::default()
            },
            None,
        ),
        "stale read generation must not overwrite newer state"
    );
    assert!(
        !item.finish_read(first_read),
        "stale finish must not clear active read"
    );
    assert!(item.reading);

    assert!(item.apply_read(
        second_owner,
        second_read,
        caller,
        Described {
            id: "v2".to_owned(),
            ..Described::default()
        },
        None,
    ));
    assert!(!item.finish_read(second_read));
    assert_eq!(item.described.id, "v2");
}

#[test]
fn adapt_pixmap_classifies_monochrome_badged_and_color_tray_pixmaps() {
    let mut mono = vec![0u8; 16 * 16 * 4];
    for y in 2..14 {
        for x in 2..14 {
            let at = (y * 16 + x) * 4;
            mono[at..at + 4].copy_from_slice(&[255, 222, 222, 222]);
        }
    }
    assert!(matches!(
        adapt_pixmap(&[(16, 16, mono)], 32, false),
        Some(Icon::Monochrome {
            width: 16,
            height: 16,
            overlay: None,
            ..
        })
    ));

    let mut color = vec![0u8; 16 * 16 * 4];
    for y in 2..14 {
        for x in 2..14 {
            let at = (y * 16 + x) * 4;
            color[at..at + 4].copy_from_slice(&[255, 40, 140, 230]);
        }
    }
    assert!(adapt_pixmap(&[(16, 16, color)], 32, false).is_none());

    let mut badged = vec![0u8; 24 * 24 * 4];
    for y in 2..20 {
        for x in 2..20 {
            let at = (y * 24 + x) * 4;
            badged[at..at + 4].copy_from_slice(&[255, 240, 240, 240]);
        }
    }
    for y in 15..22 {
        for x in 15..22 {
            let at = (y * 24 + x) * 4;
            badged[at..at + 4].copy_from_slice(&[255, 46, 194, 126]);
        }
    }
    assert!(matches!(
        adapt_pixmap(&[(24, 24, badged)], 32, false),
        Some(Icon::Monochrome {
            width: 24,
            height: 24,
            overlay: Some(_),
            ..
        })
    ));
}

#[test]
fn has_symbolic_stem_detects_standard_and_encoded_symbolic_filenames() {
    use std::path::Path;

    assert!(has_symbolic_stem(Path::new("/tmp/app-tray-symbolic.svg")));
    assert!(has_symbolic_stem(Path::new("/tmp/app-tray-symbolic.png")));
    assert!(has_symbolic_stem(Path::new(
        "/tmp/app-tray-symbolic.symbolic.png"
    )));
    assert!(!has_symbolic_stem(Path::new("/tmp/app_tray_mono.png")));
    assert!(!has_symbolic_stem(Path::new("/tmp/app.svg")));
}
