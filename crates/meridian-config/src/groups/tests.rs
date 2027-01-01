use super::{Connectivity, EdgeStyle, LidClose, Panel, Power};
use crate::{Device, read_table};

#[test]
fn panel_defaults_use_transparent_style_global_menu_and_split_status_layout() {
    let panel = Panel::default();
    assert_eq!(panel.style, EdgeStyle::Transparent);
    assert!(!panel.status_applets_placed);
    assert_eq!(
        panel.layouts,
        Panel::laid_out(&[
            ("start", "search"),
            ("start", "workspace-squares"),
            ("start", "global-menu"),
            ("end", "privacy"),
            ("end", "tray"),
            ("end", "keyboard-layout"),
            ("end", "network"),
            ("end", "bluetooth"),
            ("end", "volume"),
            ("end", "battery"),
            ("end", "control-center"),
            ("end", "clock"),
        ])
    );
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

#[test]
fn connectivity_defaults_and_bounds_match_spec() {
    let defaults = Connectivity::default();
    assert!(!defaults.enabled);
    assert_eq!(defaults.device_name, "");
    assert_eq!(defaults.receive_dir, "");
    assert!(defaults.clipboard_images);
    assert_eq!(defaults.clipboard_max_mib, 16);
    assert!(defaults.shelf_hover_edge);
    assert!(defaults.shelf_auto_show);
    assert_eq!(defaults.shelf_dwell_ms, 250);

    let table: toml::Table = toml::from_str(
        "enabled = true\ndevice-name = \"Studio\"\nreceive-dir = \"/tmp/recv\"\nclipboard-images = false\nclipboard-max-mib = 32\nshelf-hover-edge = false\nshelf-auto-show = false\nshelf-dwell-ms = 400\n",
    )
    .expect("valid connectivity table");
    let read = read_table::<Connectivity>(table, "test", Device::Desktop);
    assert!(read.faults.is_empty(), "{:?}", read.faults);
    assert!(read.value.enabled);
    assert_eq!(read.value.device_name, "Studio");
    assert_eq!(read.value.receive_dir, "/tmp/recv");
    assert!(!read.value.clipboard_images);
    assert_eq!(read.value.clipboard_max_mib, 32);
    assert!(!read.value.shelf_hover_edge);
    assert!(!read.value.shelf_auto_show);
    assert_eq!(read.value.shelf_dwell_ms, 400);

    let bad: toml::Table =
        toml::from_str("clipboard-max-mib = 0\nshelf-dwell-ms = 5000\n").expect("valid toml");
    let rejected = read_table::<Connectivity>(bad, "test", Device::Desktop);
    assert_eq!(rejected.faults.len(), 2);
    assert_eq!(rejected.value.clipboard_max_mib, 16);
    assert_eq!(rejected.value.shelf_dwell_ms, 250);
}
