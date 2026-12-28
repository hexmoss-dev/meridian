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
    assert_eq!(start_lane, ["search", "workspace-dots", "global-menu"]);
}

#[test]
fn clock_is_single_instance_per_display_notification_center_without_timezone_setting() {
    let clock = BuiltIn::find("clock").expect("clock built-in");
    assert!(clock.once);
    assert!(!clock.single_display());
    assert_eq!(clock.name(), "Notification Center");
    assert_eq!(settings::built_in("clock"), []);

    let tray = BuiltIn::find("tray").expect("tray built-in");
    assert!(tray.once);
    assert!(tray.single_display());

    let center = BuiltIn::find("control-center").expect("control-center built-in");
    assert!(center.once);
    assert!(!center.single_display());
}
