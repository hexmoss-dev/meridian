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
