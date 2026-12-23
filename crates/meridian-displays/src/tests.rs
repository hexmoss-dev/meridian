use super::*;

#[test]
fn the_built_in_display_turns_else_the_only_one() {
    assert_eq!(turning(&["HDMI-A-1", "eDP-1"]), Some("eDP-1"));
    assert_eq!(turning(&["HDMI-A-1"]), Some("HDMI-A-1"));
    assert_eq!(turning(&["HDMI-A-1", "DP-1"]), None);
    assert_eq!(turning(&[]), None);
}

#[test]
fn panels_are_built_in_and_displays_plugged_in_are_not() {
    for connector in ["eDP-1", "DSI-1", "LVDS-1"] {
        assert!(is_built_in(connector), "{connector}");
    }
    for connector in ["HDMI-A-1", "DP-2", "HEADLESS-1", "Writeback-1"] {
        assert!(!is_built_in(connector), "{connector}");
    }
}
