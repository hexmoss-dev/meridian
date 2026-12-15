//! Shared D-Bus service clients, constants, and network link presentation
//! shared across Meridian crates.

pub mod login1;
pub mod nm;
pub mod secret;

pub mod bluez {
    pub const SERVICE: &str = "org.bluez";
    pub const ADAPTER: &str = "org.bluez.Adapter1";
    pub const DEVICE: &str = "org.bluez.Device1";
    pub const BATTERY: &str = "org.bluez.Battery1";
}

pub mod upower {
    pub const SERVICE: &str = "org.freedesktop.UPower";
    pub const PATH: &str = "/org/freedesktop/UPower";
    pub const DEVICE: &str = "org.freedesktop.UPower.Device";
    pub const DISPLAY_DEVICE: &str = "/org/freedesktop/UPower/devices/DisplayDevice";
    pub const PROFILES: &str = "org.freedesktop.UPower.PowerProfiles";
    pub const PROFILES_PATH: &str = "/org/freedesktop/UPower/PowerProfiles";
}
