use super::*;

#[test]
fn the_chassis_tells_the_device() {
    let told: Vec<Device> = [
        "handset",
        "tablet",
        "laptop",
        "convertible",
        "desktop",
        "server",
        "vm",
        "",
    ]
    .into_iter()
    .map(Device::of_chassis)
    .collect();
    assert_eq!(
        told,
        [
            Device::Tablet,
            Device::Tablet,
            Device::Laptop,
            Device::Laptop,
            Device::Desktop,
            Device::Desktop,
            Device::Desktop,
            Device::Desktop,
        ]
    );
}

#[test]
fn smbios_and_system_chassis_parsers_map_expected_devices() {
    assert_eq!(parse_smbios_chassis("3\n"), Some("desktop"));
    assert_eq!(parse_smbios_chassis("10\n"), Some("laptop"));
    assert_eq!(parse_smbios_chassis("11\n"), Some("handset"));
    assert_eq!(parse_smbios_chassis("30\n"), Some("tablet"));
    assert_eq!(parse_smbios_chassis("31\n"), Some("convertible"));
    assert_eq!(parse_smbios_chassis("32\n"), Some("tablet"));
    assert_eq!(parse_smbios_chassis("1\n"), None);
    assert_eq!(parse_smbios_chassis("2\n"), None);
    assert_eq!(parse_smbios_chassis("not-a-number"), None);

    assert_eq!(
        parse_machine_info_chassis("PRETTY_HOSTNAME=Pad\nCHASSIS=\"tablet\"\n"),
        Some("tablet".to_owned())
    );
    assert_eq!(
        parse_machine_info_chassis("CHASSIS=laptop\n"),
        Some("laptop".to_owned())
    );
    assert_eq!(parse_machine_info_chassis("CHASSIS=\n"), None);

    assert_eq!(parse_devicetree_chassis("tablet\0"), Some("tablet"));
    assert_eq!(parse_devicetree_chassis("unknown\0"), None);
    assert_eq!(parse_devicetree_chassis("other\0"), None);
    assert_eq!(parse_devicetree_chassis("\0"), None);

    assert_eq!(parse_acpi_pm_profile("2\n"), Some("laptop"));
    assert_eq!(parse_acpi_pm_profile("8\n"), Some("tablet"));
    assert_eq!(parse_acpi_pm_profile("0\n"), None);
}

#[test]
fn chassis_fallback_honors_detachable_and_acpi_slate_profile() {
    assert_eq!(
        resolve_chassis(None, Some("32\n"), None, Some("2\n")).as_deref(),
        Some("tablet")
    );
    assert_eq!(
        resolve_chassis(None, Some("31\n"), None, Some("8\n")).as_deref(),
        Some("convertible")
    );
    assert_eq!(
        resolve_chassis(None, Some("1\n"), None, Some("8\n")).as_deref(),
        Some("tablet")
    );
    assert_eq!(
        resolve_chassis(None, Some("2\n"), None, Some("8\n")).as_deref(),
        Some("tablet")
    );
    assert_eq!(
        resolve_chassis(None, Some("3\n"), None, Some("8\n")).as_deref(),
        Some("tablet")
    );
    assert_eq!(
        resolve_chassis(None, Some("3\n"), None, Some("2\n")).as_deref(),
        Some("desktop")
    );
    assert_eq!(
        resolve_chassis(None, Some("35\n"), None, Some("8\n")).as_deref(),
        Some("desktop")
    );
    assert_eq!(
        resolve_chassis(None, None, Some("unknown\0"), Some("8\n")).as_deref(),
        Some("tablet")
    );
    assert_eq!(
        resolve_chassis(Some("CHASSIS=desktop\n"), Some("32\n"), None, Some("8\n")).as_deref(),
        Some("desktop")
    );
}

#[test]
fn device_type_names_the_device_unless_automatic() {
    use meridian_config::groups::DeviceType;
    let named = |device_type| {
        of(&DeviceSettings {
            device_type,
            ..DeviceSettings::default()
        })
    };
    assert_eq!(named(DeviceType::Automatic), of_this_machine());
    assert_eq!(named(DeviceType::Tablet), Device::Tablet);
    assert_eq!(named(DeviceType::Desktop), Device::Desktop);
}
