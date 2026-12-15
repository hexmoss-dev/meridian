//! Shared D-Bus service clients, constants, and network link presentation
//! shared across Meridian crates.

pub mod audio;
pub mod bluez;
pub mod login1;
pub mod nm;
pub mod secret;

pub mod upower {
    pub const SERVICE: &str = "org.freedesktop.UPower";
    pub const PATH: &str = "/org/freedesktop/UPower";
    pub const DEVICE: &str = "org.freedesktop.UPower.Device";
    pub const DISPLAY_DEVICE: &str = "/org/freedesktop/UPower/devices/DisplayDevice";
    pub const PROFILES: &str = "org.freedesktop.UPower.PowerProfiles";
    pub const PROFILES_PATH: &str = "/org/freedesktop/UPower/PowerProfiles";
}
