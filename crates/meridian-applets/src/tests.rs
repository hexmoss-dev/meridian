use super::*;

#[test]
fn another_instance_takes_the_first_free_number() {
    assert_eq!(new_instance("clock", []), "clock");
    assert_eq!(new_instance("clock", ["clock"]), "clock#2");
    assert_eq!(new_instance("clock", ["clock", "clock#3"]), "clock#2");
    assert_eq!(kind("clock#2"), "clock");
    assert_eq!(kind("someone/weather#2"), "someone/weather");
}

#[test]
fn layouts_go_into_the_panel_s_settings_and_back() {
    let layouts = HashMap::from([
        (
            EVERY_DISPLAY.to_owned(),
            vec![
                Placement::new(Lane::Start, "search"),
                Placement::new(Lane::End, "clock#2"),
            ],
        ),
        (
            "DP-1".to_owned(),
            vec![Placement::new(Lane::Center, "clock")],
        ),
    ]);
    let panel = Panel {
        layouts: layouts_to(&layouts),
        ..Panel::default()
    };
    assert_eq!(super::layouts(&panel), layouts);
}

#[test]
fn a_placement_in_no_known_lane_is_left_out() {
    let mut panel = Panel::default();
    panel.layouts.insert(
        EVERY_DISPLAY.to_owned(),
        vec![
            ("middle".to_owned(), "clock".to_owned()),
            ("end".to_owned(), "tray".to_owned()),
        ],
    );
    assert_eq!(
        layout(&panel, EVERY_DISPLAY),
        [Placement::new(Lane::End, "tray")]
    );
}

#[test]
fn an_applet_taken_off_everywhere_leaves_every_bar_and_the_dock() {
    let mut panel = Panel::default();
    panel.layouts.insert(
        "DP-1".to_owned(),
        vec![("end".to_owned(), "someone/weather#2".to_owned())],
    );
    set_layout(
        &mut panel,
        EVERY_DISPLAY,
        &[Placement::new(Lane::Start, "someone/weather")],
    );
    let mut dock = Dock {
        applets: vec![("center".to_owned(), "someone/weather#3".to_owned())],
        ..Dock::default()
    };
    assert!(placed_anywhere(&panel, &dock, |instance| instance == "someone/weather#3"));
    let taken = take_off_everywhere(&mut panel, &mut dock, "someone/weather");
    assert_eq!(
        taken,
        ["someone/weather", "someone/weather#2", "someone/weather#3"]
    );
    assert_eq!(instances_anywhere(&panel, &dock), [""; 0]);
}

#[test]
fn global_menu_is_default_in_start_lane_and_window_remains_available() {
    let global_menu = BuiltIn::find("global-menu").expect("global-menu built-in");
    assert_eq!(global_menu.places, &[Place::Panel]);
    assert!(!global_menu.once);
    assert_ne!(global_menu.name(), "");
    assert_ne!(global_menu.description(), "");

    assert!(
        BuiltIn::find("window").is_some(),
        "window applet must remain available as an optional standalone applet"
    );

    let default = default_layout();
    let start_lane: Vec<&str> = default
        .iter()
        .filter(|placement| placement.lane == Lane::Start)
        .map(Placement::kind)
        .collect();
    assert_eq!(start_lane, ["search", "workspace-squares", "global-menu"]);
}

#[test]
fn workspace_squares_is_default_and_other_workspace_indicators_remain_optional() {
    let squares = BuiltIn::find("workspace-squares").expect("workspace-squares built-in");
    assert_eq!(squares.places, &[Place::Panel]);
    assert!(!squares.once);
    assert_eq!(squares.name(), "Workspace Squares");
    assert_ne!(squares.description(), "");

    let bars = BuiltIn::find("workspace-bars").expect("workspace-bars built-in");
    assert_eq!(bars.places, &[Place::Panel]);
    assert!(!bars.once);
    assert_eq!(bars.name(), "Workspace Bars");
    assert_ne!(bars.description(), "");

    let dots = BuiltIn::find("workspace-dots").expect("workspace-dots built-in");
    assert_eq!(dots.places, &[Place::Panel]);
    assert!(!dots.once);
    assert_eq!(dots.name(), "Workspace Dots");
    assert_ne!(dots.description(), "");

    let switcher = BuiltIn::find("workspaces").expect("workspaces built-in");
    assert_eq!(switcher.places, &[Place::Panel]);
    assert!(!switcher.once);

    for optional in ["workspace-bars", "workspace-dots", "workspaces"] {
        let custom = Panel {
            layouts: Panel::laid_out(&[("start", optional)]),
            ..Panel::default()
        };
        assert_eq!(
            layout(&custom, EVERY_DISPLAY),
            [Placement::new(Lane::Start, optional)]
        );
    }
}

#[test]
fn clock_is_single_instance_per_display_notification_center_without_timezone_setting() {
    let clock = BuiltIn::find("clock").expect("clock built-in");
    assert!(clock.once);
    assert_eq!(clock.name(), "Notification Center");
    assert_eq!(settings::built_in("clock"), []);

    let tray = BuiltIn::find("tray").expect("tray built-in");
    assert!(tray.once);

    let center = BuiltIn::find("control-center").expect("control-center built-in");
    assert!(center.once);
    assert_eq!(center.icon, "control-center-symbolic");

    for id in ["network", "bluetooth", "volume", "battery"] {
        let built_in = BuiltIn::find(id).expect("status built-in");
        assert!(built_in.once, "{id} should be once per display");
    }
}

#[test]
fn status_applet_migration_splices_once_and_drops_secondary_clocks() {
    // Untouched default layout already carries the status applets.
    let mut default_panel = Panel::default();
    assert!(!migrate_status_applets(&mut default_panel));
    assert!(!default_panel.status_applets_placed);

    // Pre-0.10.0 custom layout with control-center and a secondary clock.
    let mut panel = Panel {
        layouts: BTreeMap::from([
            (
                EVERY_DISPLAY.to_owned(),
                vec![
                    ("start".to_owned(), "search".to_owned()),
                    ("center".to_owned(), "clock".to_owned()),
                    ("center".to_owned(), "clock#2".to_owned()),
                    ("end".to_owned(), "tray".to_owned()),
                    ("end".to_owned(), "control-center".to_owned()),
                ],
            ),
            (
                "DP-1".to_owned(),
                vec![
                    ("start".to_owned(), "control-center".to_owned()),
                    ("end".to_owned(), "clock".to_owned()),
                ],
            ),
        ]),
        ..Panel::default()
    };
    settings::set(
        &mut panel,
        "clock#2",
        "timezone",
        &settings::AppletValue::Text("Asia/Tokyo".to_owned()),
    );

    assert!(migrate_status_applets(&mut panel));
    assert!(panel.status_applets_placed);
    assert!(!panel.applet_settings.contains_key("clock#2"));
    assert_eq!(
        layout(&panel, EVERY_DISPLAY),
        [
            Placement::new(Lane::Start, "search"),
            Placement::new(Lane::Center, "clock"),
            Placement::new(Lane::End, "tray"),
            Placement::new(Lane::End, "network"),
            Placement::new(Lane::End, "bluetooth"),
            Placement::new(Lane::End, "volume"),
            Placement::new(Lane::End, "battery"),
            Placement::new(Lane::End, "control-center"),
        ]
    );
    assert_eq!(
        layout(&panel, "DP-1"),
        [
            Placement::new(Lane::Start, "network"),
            Placement::new(Lane::Start, "bluetooth"),
            Placement::new(Lane::Start, "volume"),
            Placement::new(Lane::Start, "battery"),
            Placement::new(Lane::Start, "control-center"),
            Placement::new(Lane::End, "clock"),
        ]
    );

    // Removing the status applets after migration must not re-add them.
    set_layout(
        &mut panel,
        EVERY_DISPLAY,
        &[Placement::new(Lane::End, "control-center")],
    );
    assert!(!migrate_status_applets(&mut panel));
    assert_eq!(
        layout(&panel, EVERY_DISPLAY),
        [Placement::new(Lane::End, "control-center")]
    );

    // A custom layout already carrying one status applet is not spliced.
    let mut partial = Panel {
        layouts: Panel::laid_out(&[("end", "volume"), ("end", "control-center")]),
        ..Panel::default()
    };
    assert!(!migrate_status_applets(&mut partial));
    assert_eq!(
        layout(&partial, EVERY_DISPLAY),
        [
            Placement::new(Lane::End, "volume"),
            Placement::new(Lane::End, "control-center"),
        ]
    );
}

#[test]
fn status_applet_migration_normalizes_sole_numbered_clock_and_clears_timezone() {
    let mut panel = Panel {
        layouts: BTreeMap::from([
            (
                EVERY_DISPLAY.to_owned(),
                vec![
                    ("center".to_owned(), "clock#2".to_owned()),
                    ("end".to_owned(), "clock#3".to_owned()),
                    ("end".to_owned(), "control-center".to_owned()),
                ],
            ),
            (
                "DP-1".to_owned(),
                vec![("end".to_owned(), "clock#2".to_owned())],
            ),
        ]),
        ..Panel::default()
    };
    settings::set(
        &mut panel,
        "clock",
        "timezone",
        &settings::AppletValue::Text("UTC".to_owned()),
    );
    settings::set(
        &mut panel,
        "clock#2",
        "timezone",
        &settings::AppletValue::Text("Asia/Tokyo".to_owned()),
    );
    settings::set(
        &mut panel,
        "clock#3",
        "timezone",
        &settings::AppletValue::Text("Europe/London".to_owned()),
    );

    assert!(migrate_status_applets(&mut panel));
    assert!(panel.status_applets_placed);
    assert!(!panel.applet_settings.contains_key("clock"));
    assert!(!panel.applet_settings.contains_key("clock#2"));
    assert!(!panel.applet_settings.contains_key("clock#3"));
    assert_eq!(
        layout(&panel, EVERY_DISPLAY),
        [
            Placement::new(Lane::Center, "clock"),
            Placement::new(Lane::End, "network"),
            Placement::new(Lane::End, "bluetooth"),
            Placement::new(Lane::End, "volume"),
            Placement::new(Lane::End, "battery"),
            Placement::new(Lane::End, "control-center"),
        ]
    );
    assert_eq!(layout(&panel, "DP-1"), [Placement::new(Lane::End, "clock")]);
}

#[test]
fn take_off_panel_and_take_off_dock_filter_independently() {
    let mut panel = Panel::default();
    set_layout(
        &mut panel,
        EVERY_DISPLAY,
        &[
            Placement::new(Lane::Start, "someone/weather"),
            Placement::new(Lane::End, "clock"),
        ],
    );
    let mut dock = Dock {
        applets: vec![
            ("center".to_owned(), "someone/weather#2".to_owned()),
            ("end".to_owned(), "trash".to_owned()),
        ],
        ..Dock::default()
    };
    assert_eq!(
        take_off_panel(&mut panel, "someone/weather"),
        ["someone/weather"]
    );
    assert_eq!(
        take_off_dock(&mut dock, "someone/weather"),
        ["someone/weather#2"]
    );
    assert_eq!(
        layout(&panel, EVERY_DISPLAY),
        [Placement::new(Lane::End, "clock")]
    );
    assert_eq!(dock_applets(&dock), ["trash"]);
}
