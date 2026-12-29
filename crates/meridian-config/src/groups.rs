//! The desktop's groups of settings, read by its parts and written by
//! Settings and `meridian settings`.

mod appearance;
mod desktop;
mod hardware;
mod input;
mod windows;

pub use appearance::{
    Accent, Antialiasing, Appearance, BorderGradient, Corners, Density, Fonts, Glass, Hinting,
    MinimizeEffect, Motion, MotionStyle, Placement, Shading, StandaloneAppearance, Style, Submenus,
    Surfaces, Themes, Wallpaper, WallpaperAccent, WindowBorders,
};
pub use desktop::{
    AppletSource, AppletSourceKind, AppletValue, BatteryPercentagePlace, Connectivity,
    ControlCenter, CustomTile, Dock, DockEdge, DockVisibility, EdgeStyle, EnabledApplet,
    HourFormat, Panel, Search, Stream, WindowLabel, Workspaces,
};
pub use hardware::{
    AccessPoint, DeviceSettings, DeviceType, DisplayIdentity, Displays, HdrPeak, KeptDisplay,
    LearnedBrightness, LidClose, MobileNetwork, Performance, Power, PowerButton, Radio, Sound,
    Toggles, VariableRefreshRate,
};
pub use input::{
    AccelProfile, AppShortcut, ClickMethod, CustomShortcut, FloatingKeys, Keyboard, KeysMode,
    Mouse, ScrollMethod, SendEvents, Shortcuts, Side, TouchpadHand,
};
pub use windows::{
    Compression, Notifications, NotifyingApp, NotifyingApps, PickedEmoji, Privacy,
    RecordingQuality, Screenshots, WindowRule, WindowRules, Windows,
};

#[cfg(test)]
mod tests;
