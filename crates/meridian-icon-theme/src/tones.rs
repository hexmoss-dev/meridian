//! The colors the theme draws in: one hue's tones for folders, screens
//! and file types, a graphite for devices.

use meridian_accent::{IconTones, app_icon_tones, icon_tones, named};

/// One hue's tones as SVG colors.
pub struct Tones {
    pub deep: String,
    pub base: String,
    pub light: String,
    pub page: String,
    pub fold: String,
    pub pale: String,
    pub ink: String,
}

impl Tones {
    fn from_icon_tones(tones: IconTones) -> Self {
        let hex = |colour: u32| format!("#{colour:06x}");
        Self {
            deep: hex(tones.deep),
            base: hex(tones.base),
            light: hex(tones.light),
            page: hex(tones.page),
            fold: hex(tones.fold),
            pale: hex(tones.pale),
            ink: hex(tones.ink),
        }
    }

    /// The mid-rich satin tones of the named accent's hue (places, lit
    /// screens, and file-type sheets).
    pub fn of(name: &str) -> Self {
        Self::from_icon_tones(icon_tones(named(name)))
    }

    /// The full rich satin tones of the named accent's hue (app icons and
    /// file-type marks).
    pub fn app(name: &str) -> Self {
        Self::from_icon_tones(app_icon_tones(named(name)))
    }
}

/// The tone classes the session recolors to follow the accent; a stroke
/// takes `-stroke` and a gradient stop takes `-stop`.
pub mod class {
    pub const BASE: &str = "accent";
    pub const DEEP: &str = "accent-deep";
    pub const LIGHT: &str = "accent-light";
    pub const PAGE: &str = "accent-page";
    pub const FOLD: &str = "accent-fold";
    pub const PALE: &str = "accent-pale";
    pub const INK: &str = "accent-ink";
}

/// Devices' graphite, a hue leaning blue at 250 degrees with hardly any
/// chroma, from dark to light.
pub mod graphite {
    pub const INK: &str = "#292e34";
    pub const MID_DARK: &str = "#474d54";
    pub const DEEP: &str = "#5e646a";
    pub const BASE: &str = "#81878d";
    pub const LIGHT: &str = "#adb1b6";
    pub const PAGE: &str = "#c8cbce";
    pub const HI: &str = "#d7dade";
}
