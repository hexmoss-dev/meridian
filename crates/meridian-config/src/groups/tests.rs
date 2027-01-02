use super::{Connectivity, DisplayIdentity, Displays, EdgeStyle, LidClose, Panel, Power};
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

#[test]
fn display_identity_treats_empty_and_unknown_serial_as_missing() {
    let id = |connector: &str, serial: &str| DisplayIdentity {
        connector: connector.to_owned(),
        make: "Acme".to_owned(),
        model: "Monitor 27".to_owned(),
        serial: serial.to_owned(),
    };
    let legacy_dp1 = id("DP-1", "Unknown");
    let legacy_dp2 = id("DP-2", "Unknown");
    let empty_dp1 = id("DP-1", "");
    let empty_dp2 = id("DP-2", "");
    let real_dp1 = id("DP-1", "SN42");
    let real_dp2 = id("DP-2", "SN42");

    assert!(!legacy_dp1.same_as(&legacy_dp2));
    assert!(!empty_dp1.same_as(&empty_dp2));
    assert!(legacy_dp1.same_as(&empty_dp1));
    assert!(empty_dp1.same_as(&legacy_dp1));
    assert!(!legacy_dp1.same_as(&empty_dp2));
    assert!(real_dp1.same_as(&real_dp2));
    assert!(!real_dp1.same_as(&empty_dp1));
    assert!(!real_dp1.same_as(&legacy_dp1));

    let mut displays = Displays::default();
    displays.set_hdr_peak(&legacy_dp1, Some(400.0));
    displays.set_hdr_peak(&empty_dp2, Some(600.0));
    displays.set_hdr_peak(&empty_dp1, Some(450.0));
    assert_eq!(displays.hdr_peak.len(), 2);
    assert_eq!(displays.hdr_peak[0].identity, empty_dp2);
    assert_eq!(displays.hdr_peak[0].peak, 600.0);
    assert_eq!(displays.hdr_peak[1].identity, empty_dp1);
    assert_eq!(displays.hdr_peak[1].peak, 450.0);
}

#[test]
fn settings_descriptions_match_device_defaults_and_ui_terms() {
    use super::{ControlCenter, DeviceSettings, Search, Stream};
    use crate::Keys;

    let describe = |keys: Vec<crate::Key>, name: &str| {
        keys.into_iter()
            .find(|key| key.name == name)
            .expect("key present")
            .description
            .to_owned()
    };

    let device_type = describe(DeviceSettings::keys(), "device-type");
    assert!(
        !device_type.contains("bar's height"),
        "stale panel default claim: {device_type}"
    );
    assert!(
        device_type.contains("Double Tap to Wake") && device_type.contains("lock delay"),
        "device-type description should cite actual device-specific defaults: {device_type}"
    );

    for key in ["confirm-connections", "last-pc", "live-previews"] {
        let text = describe(Stream::keys(), key);
        assert!(!text.contains("PC"), "stream.{key} still uses PC: {text}");
        assert!(
            text.contains("computer"),
            "stream.{key} should use computer: {text}"
        );
    }

    let sums = describe(Search::keys(), "sums");
    assert!(
        !sums.contains("Sums"),
        "search.sums still uses Sums: {sums}"
    );
    assert!(
        sums.contains("Calculator"),
        "search.sums should use Calculator: {sums}"
    );

    let layout = describe(ControlCenter::keys(), "layout");
    assert!(
        !layout.contains("Tiles of one's own"),
        "control-center.layout still uses old phrasing: {layout}"
    );
    assert!(
        layout.contains("Custom tiles"),
        "control-center.layout should use Custom tiles: {layout}"
    );
}
