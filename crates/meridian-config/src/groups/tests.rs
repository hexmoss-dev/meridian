use super::{LidClose, Panel, Power};
use crate::{Device, read_table};

#[test]
fn panel_default_places_global_menu_in_start_lane() {
    let panel = Panel::default();
    let default_layout = panel
        .layouts
        .get(Panel::EVERY_DISPLAY)
        .expect("default layout for every display");
    let start: Vec<&str> = default_layout
        .iter()
        .filter(|(lane, _)| lane == "start")
        .map(|(_, applet)| applet.as_str())
        .collect();
    assert_eq!(start, ["search", "workspace-dots", "global-menu"]);
}

#[test]
fn power_defaults_enable_cover_sleep_and_lid_suspend() {
    let power = Power::default();
    assert_eq!(power.lid_close, LidClose::Suspend);
    assert!(power.sleep_on_cover_close);
}

#[test]
fn power_lid_and_cover_keys_round_trip() {
    for (raw, expected) in [
        ("suspend", LidClose::Suspend),
        ("lock", LidClose::Lock),
        ("nothing", LidClose::Nothing),
    ] {
        let table: toml::Table = toml::from_str(&format!(
            "lid-close = \"{raw}\"\nsleep-on-cover-close = false\n"
        ))
        .expect("valid power table");
        let read = read_table::<Power>(table, "test", Device::Laptop);
        assert!(
            read.faults.is_empty(),
            "unexpected faults: {:?}",
            read.faults
        );
        assert_eq!(read.value.lid_close, expected);
        assert!(!read.value.sleep_on_cover_close);
    }
}

#[test]
fn invalid_lid_close_falls_back_to_suspend_with_fault() {
    let table: toml::Table = toml::from_str("lid-close = \"hibernate\"\n").expect("valid toml");
    let read = read_table::<Power>(table, "test", Device::Laptop);
    assert_eq!(read.faults.len(), 1);
    assert_eq!(read.faults[0].key.as_deref(), Some("lid-close"));
    assert_eq!(read.value.lid_close, LidClose::Suspend);
}
