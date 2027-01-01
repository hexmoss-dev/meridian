//! Arbitrary TOML documents parsed and validated across every Meridian settings
//! group and device profile.

#![no_main]

use libfuzzer_sys::fuzz_target;
use meridian_config::{Device, Group, group, groups, read_table};

fn check<G: Group>(table: &toml::Table, device: Device) {
    let _ = read_table::<G>(table.clone(), "fuzz.toml", device);
}

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };

    let _ = group(text.trim());

    let Ok(table) = toml::from_str::<toml::Table>(text) else {
        return;
    };

    let device = Device::ALL[data
        .first()
        .map_or(0, |byte| usize::from(*byte) % Device::ALL.len())];
    check::<groups::Appearance>(&table, device);
    check::<groups::Connectivity>(&table, device);
    check::<groups::ControlCenter>(&table, device);
    check::<groups::DeviceSettings>(&table, device);
    check::<groups::Displays>(&table, device);
    check::<groups::Dock>(&table, device);
    check::<groups::Fonts>(&table, device);
    check::<groups::Glass>(&table, device);
    check::<groups::Keyboard>(&table, device);
    check::<groups::MobileNetwork>(&table, device);
    check::<groups::Motion>(&table, device);
    check::<groups::Mouse>(&table, device);
    check::<groups::Notifications>(&table, device);
    check::<groups::Panel>(&table, device);
    check::<groups::Performance>(&table, device);
    check::<groups::Power>(&table, device);
    check::<groups::Privacy>(&table, device);
    check::<groups::Screenshots>(&table, device);
    check::<groups::Search>(&table, device);
    check::<groups::Shortcuts>(&table, device);
    check::<groups::Sound>(&table, device);
    check::<groups::StandaloneAppearance>(&table, device);
    check::<groups::Stream>(&table, device);
    check::<groups::Surfaces>(&table, device);
    check::<groups::Themes>(&table, device);
    check::<groups::Wallpaper>(&table, device);
    check::<groups::WindowBorders>(&table, device);
    check::<groups::WindowRules>(&table, device);
    check::<groups::Windows>(&table, device);
    check::<groups::Workspaces>(&table, device);
});
