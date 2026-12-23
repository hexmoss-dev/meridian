//! The kind of device Meridian runs on, which the settings' defaults
//! follow.

use std::{
    fs,
    sync::{Mutex, OnceLock, PoisonError},
};

pub use meridian_config::Device;
use meridian_config::{Store, groups::DeviceSettings};

/// The device `settings` name, else what this machine's chassis is.
pub fn of(settings: &DeviceSettings) -> Device {
    settings
        .device_type
        .device()
        .unwrap_or_else(of_this_machine)
}

static CURRENT: Mutex<Option<Device>> = Mutex::new(None);

/// The device the session runs on, as its settings file says. It is kept
/// as read, since some processes ask for it on every setting they look
/// up, until `forget` is called as the file is seen to change.
pub fn current() -> Device {
    let mut current = CURRENT.lock().unwrap_or_else(PoisonError::into_inner);
    *current.get_or_insert_with(|| of(&Store::desktop().get()))
}

/// Has `current` read the device's settings again, as their file changed.
pub fn forget() {
    *CURRENT.lock().unwrap_or_else(PoisonError::into_inner) = None;
}

/// What this machine's chassis is, read once from local system metadata.
pub fn of_this_machine() -> Device {
    static OF_THIS_MACHINE: OnceLock<Device> = OnceLock::new();
    *OF_THIS_MACHINE
        .get_or_init(|| chassis().map_or(Device::Desktop, |chassis| Device::of_chassis(&chassis)))
}

fn chassis() -> Option<String> {
    resolve_chassis(
        fs::read_to_string("/etc/machine-info").ok().as_deref(),
        fs::read_to_string("/sys/class/dmi/id/chassis_type")
            .ok()
            .as_deref(),
        fs::read_to_string("/sys/firmware/devicetree/base/chassis-type")
            .ok()
            .as_deref(),
        fs::read_to_string("/sys/firmware/acpi/pm_profile")
            .ok()
            .as_deref(),
    )
}

fn resolve_chassis(
    machine_info: Option<&str>,
    smbios: Option<&str>,
    devicetree: Option<&str>,
    acpi_pm_profile: Option<&str>,
) -> Option<String> {
    if let Some(chassis) = machine_info.and_then(parse_machine_info_chassis) {
        return Some(chassis);
    }
    let acpi = acpi_pm_profile.and_then(parse_acpi_pm_profile);
    if let Some(chassis) = smbios.and_then(parse_smbios_chassis) {
        if smbios.is_some_and(smbios_is_generic_desktop) && acpi == Some("tablet") {
            return Some("tablet".to_owned());
        }
        return Some(chassis.to_owned());
    }
    if let Some(chassis) = devicetree.and_then(parse_devicetree_chassis) {
        return Some(chassis.to_owned());
    }
    acpi.map(str::to_owned)
}

fn parse_machine_info_chassis(content: &str) -> Option<String> {
    content.lines().find_map(|line| {
        let value = line.trim().strip_prefix("CHASSIS=")?.trim();
        let unquoted = value
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .or_else(|| value.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
            .unwrap_or(value);
        (!unquoted.is_empty()).then(|| unquoted.to_owned())
    })
}

fn smbios_is_generic_desktop(content: &str) -> bool {
    content.trim().parse::<u32>() == Ok(0x03)
}

fn parse_smbios_chassis(content: &str) -> Option<&'static str> {
    let code: u32 = content.trim().parse().ok()?;
    match code {
        0x03 | 0x04 | 0x05 | 0x06 | 0x07 | 0x0d | 0x0f | 0x10 | 0x18 | 0x23 | 0x24 => {
            Some("desktop")
        }
        0x08 | 0x09 | 0x0a | 0x0e => Some("laptop"),
        0x0b => Some("handset"),
        0x11 | 0x17 | 0x1c | 0x1d => Some("server"),
        0x1e | 0x20 => Some("tablet"),
        0x1f => Some("convertible"),
        0x21 | 0x22 => Some("embedded"),
        _ => None,
    }
}

fn parse_devicetree_chassis(content: &str) -> Option<&str> {
    let trimmed = content.trim_end_matches('\0').trim();
    (!trimmed.is_empty()
        && !trimmed.eq_ignore_ascii_case("unknown")
        && !trimmed.eq_ignore_ascii_case("other"))
    .then_some(trimmed)
}

fn parse_acpi_pm_profile(content: &str) -> Option<&'static str> {
    match content.trim().parse::<u32>().ok()? {
        1 | 3 | 6 => Some("desktop"),
        2 => Some("laptop"),
        4 | 5 | 7 => Some("server"),
        8 => Some("tablet"),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
