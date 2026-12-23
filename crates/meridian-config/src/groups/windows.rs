use serde::{Deserialize, Serialize};

use crate::{Choices, Device, Group, Keys};

/// How windows are moved, tiled and opened, and what the overview and the
/// top left corner do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Keys)]
#[serde(default, rename_all = "kebab-case")]
pub struct Windows {
    /// Super and the right button resize a window; otherwise Super and the
    /// middle button do. Super and the left button always move it.
    pub resize_with_right_button: bool,
    /// A window dragged against the left or right edge of a display covers
    /// that half of it, against a corner that quarter, and against the top
    /// all of it.
    pub edge_tiling: bool,
    /// Opens each new window offset down and across from the previous one
    /// instead of centering it on the display.
    pub cascade_windows: bool,
    /// A window opened by a program run from a terminal takes the
    /// terminal's tile or place, the terminal hidden until the window
    /// closes and gives the place back.
    pub swallow_terminals: bool,
    /// Tiled and maximized windows keep room apart from each other and from
    /// the edges of the screen, the top bar and the dock, with round
    /// corners and shadows. Off, they touch, square and without shadows.
    pub window_gaps: bool,
    /// In pixels, between windows tiled side by side, while `window-gaps`
    /// is on; from 1 to 48.
    #[key(range = Self::GAPS)]
    pub tile_gap_inner: u32,
    /// In pixels, between tiled and maximized windows and the edges of the
    /// screen, the top bar and the dock, while `window-gaps` is on; from 1
    /// to 48.
    #[key(range = Self::GAPS)]
    pub tile_gap_outer: u32,
    /// The pointer resting on a window's maximize button shows the ways the
    /// window can lie on the display, in halves, thirds and quarters.
    pub snap_layouts: bool,
    /// Pushing the pointer on into the top left corner of a display opens
    /// the overview, and closes it; not while a window is fullscreen there.
    pub hot_corner: bool,
    /// The top bar fades out while the overview is open.
    pub overview_hides_top_bar: bool,
    /// The dock fades out while the overview is open.
    pub overview_hides_dock: bool,
    /// The desktop's icons stay in the overview's workspace cards.
    pub overview_shows_desktop_icons: bool,
    /// The titlebar buttons at a window's left and right, by name, either
    /// side of a colon: "appmenu:minimize,maximize,close". `appmenu` is the
    /// app's menu, for apps that draw their own titlebar.
    pub button_layout: String,
}

impl Windows {
    pub const GAPS: std::ops::RangeInclusive<u32> = 1..=48;

    /// The room kept between tiled windows and around them: none while
    /// gaps are off.
    pub fn gaps(&self) -> (u32, u32) {
        if self.window_gaps {
            (self.tile_gap_inner, self.tile_gap_outer)
        } else {
            (0, 0)
        }
    }
}

impl Default for Windows {
    fn default() -> Self {
        Self {
            resize_with_right_button: true,
            edge_tiling: true,
            cascade_windows: true,
            swallow_terminals: false,
            window_gaps: true,
            tile_gap_inner: 8,
            tile_gap_outer: 8,
            snap_layouts: true,
            hot_corner: true,
            overview_hides_top_bar: false,
            overview_hides_dock: false,
            overview_shows_desktop_icons: true,
            // Read from the window's edge inwards on each side.
            button_layout: "appmenu:minimize,maximize,close".to_owned(),
        }
    }
}

impl Group for Windows {
    const NAME: &'static str = "windows";
}

/// What the desktop keeps of what was done, and when it locks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Keys)]
#[serde(default, rename_all = "kebab-case")]
pub struct Privacy {
    /// The session locks as the screen blanks, after `lock_delay`, and
    /// before the computer sleeps.
    pub automatic_screen_lock: bool,
    /// Seconds after the screen blanks that it locks.
    pub lock_delay: u32,
    /// The time the screen is in use and each app in front is counted,
    /// day by day; turned off, all of it is forgotten.
    pub screen_time: bool,
    /// The text copied since login is kept, in memory only.
    pub clipboard_history: bool,
    /// Switching to the login screen or another terminal locks the session.
    pub lock_on_switch_away: bool,
}

impl Default for Privacy {
    fn default() -> Self {
        Self {
            automatic_screen_lock: true,
            lock_delay: 0,
            screen_time: false,
            clipboard_history: false,
            lock_on_switch_away: true,
        }
    }
}

impl Group for Privacy {
    const NAME: &'static str = "privacy";

    fn default_on(device: Device) -> Self {
        let mut privacy = Self::default();
        if device.handheld() {
            privacy.lock_delay = 5;
        }
        privacy
    }
}

/// The apps that sent a notification, first to last, so that their
/// notification settings can be listed, kept as state.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Keys)]
#[serde(default, rename_all = "kebab-case")]
pub struct NotifyingApps {
    pub apps: Vec<NotifyingApp>,
}

impl Group for NotifyingApps {
    const NAME: &'static str = "notifying-apps";
    const STATE: bool = true;
}

/// An app that sent a notification.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Keys)]
#[serde(default, rename_all = "kebab-case")]
pub struct NotifyingApp {
    /// The name its notification settings go by.
    pub name: String,
    /// Its desktop entry's id, or the name it gave without one.
    pub id: String,
}

/// The emoji picked last, which the shell's picker and the on-screen
/// keyboard keep alike, kept as state.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Keys)]
#[serde(default, rename_all = "kebab-case")]
pub struct PickedEmoji {
    /// The latest first.
    pub recent: Vec<String>,
}

impl Group for PickedEmoji {
    const NAME: &'static str = "emoji";
    const STATE: bool = true;
}

/// Rules for windows as they open; where two rules matching a window both
/// say, the later one wins.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Keys)]
#[serde(default, rename_all = "kebab-case")]
pub struct WindowRules {
    pub rules: Vec<WindowRule>,
}

impl Group for WindowRules {
    const NAME: &'static str = "window-rules";
}

/// Which windows a rule is for and what it does to them; a rule's file
/// holds only what it sets, and what it leaves out stays as it would be.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Keys)]
#[serde(default, rename_all = "kebab-case")]
pub struct WindowRule {
    /// Matched whole, whatever the case; empty for every app.
    #[serde(skip_serializing_if = "unset")]
    pub app_id: String,
    /// Found anywhere in the title; empty for every title.
    #[serde(skip_serializing_if = "unset")]
    pub title: String,
    /// Matched whole: the tag the app gives the window, which stays as its
    /// title changes; empty for every window.
    #[serde(skip_serializing_if = "unset")]
    pub tag: String,
    /// Counted from one.
    pub workspace: Option<u32>,
    /// The size of what the app draws, the titlebar aside; taken only with
    /// both.
    pub width: Option<i32>,
    pub height: Option<i32>,
    /// From the top left corner of what the display leaves windows; taken
    /// only with both.
    pub x: Option<i32>,
    pub y: Option<i32>,
    #[serde(skip_serializing_if = "unset")]
    pub maximized: bool,
    /// Kept above other windows.
    #[serde(skip_serializing_if = "unset")]
    pub above: bool,
    /// On every workspace.
    #[serde(skip_serializing_if = "unset")]
    pub sticky: bool,
    /// Below one; at least 0.1, so a window is never lost.
    pub opacity: Option<f64>,
    /// The desktop's titlebar on the window, or none, whatever the app
    /// asks for.
    pub titlebar: Option<bool>,
    /// The desktop's shadow and corners on the window, or none, whatever
    /// it looks like.
    pub shadow: Option<bool>,
    /// Black in screenshots, recordings and screen sharing.
    #[serde(skip_serializing_if = "unset")]
    pub hidden_from_captures: bool,
    /// Seamless refresh-rate cap in hertz while this window is active.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refresh_cap: Option<u32>,
}

fn unset<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

/// Where screenshots and recordings go, and how they are made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Keys)]
#[serde(default, rename_all = "kebab-case")]
pub struct Screenshots {
    /// A folder's path; empty for Screenshots in the Pictures folder.
    pub folder: String,
    /// Screenshots show the pointer. Set from the screenshot tool, for the
    /// shots after too.
    pub pointer: bool,
    pub compression: Compression,
    /// Recordings take in what the computer plays. Set from the screenshot
    /// tool, for the recordings after too.
    pub recording_system_sound: bool,
    /// Recordings take in the microphone. Set from the screenshot tool,
    /// for the recordings after too.
    pub recording_microphone: bool,
    pub recording_quality: RecordingQuality,
    /// A folder's path; empty for Screencasts in the Videos folder.
    pub recording_folder: String,
}

impl Default for Screenshots {
    fn default() -> Self {
        Self {
            folder: String::new(),
            pointer: false,
            compression: Compression::Fast,
            recording_system_sound: false,
            recording_microphone: false,
            recording_quality: RecordingQuality::Standard,
            recording_folder: String::new(),
        }
    }
}

impl Group for Screenshots {
    const NAME: &'static str = "screenshots";
}

/// How screenshots are compressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Choices)]
#[serde(rename_all = "kebab-case")]
pub enum Compression {
    /// Saved at once, in larger files.
    Fast,
    /// Takes longer, for smaller files.
    Small,
}

/// How good recordings look.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Choices)]
#[serde(rename_all = "kebab-case")]
pub enum RecordingQuality {
    Standard,
    /// More detail, in larger files.
    High,
}

/// Notifications.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Keys)]
#[serde(default, rename_all = "kebab-case")]
pub struct Notifications {
    /// The lock screen tells how many notifications wait from each app,
    /// but for the apps in `apps_hidden_when_locked`.
    pub on_lock_screen: bool,
    pub apps_hidden_when_locked: Vec<String>,
    /// The apps whose notifications are kept from sight, by the name their
    /// notification settings go by.
    pub apps_off: Vec<String>,
    /// The apps whose notifications are listed but not shown as banners.
    pub apps_without_banners: Vec<String>,
    /// The apps whose notifications make no sound.
    pub apps_without_sound: Vec<String>,
    /// Do Not Disturb turns on at `do_not_disturb_from` each day and off
    /// at `do_not_disturb_until`, both minutes after midnight; the hours
    /// may run past midnight.
    pub do_not_disturb_scheduled: bool,
    #[key(range = 0..=Self::LAST_MINUTE)]
    pub do_not_disturb_from: u32,
    #[key(range = 0..=Self::LAST_MINUTE)]
    pub do_not_disturb_until: u32,
    /// The apps whose notifications do not vibrate.
    pub apps_without_vibration: Vec<String>,
}

impl Notifications {
    /// The last minute of a day, for the hours of Do Not Disturb.
    pub const LAST_MINUTE: u32 = 24 * 60 - 1;
}

impl Default for Notifications {
    fn default() -> Self {
        Self {
            on_lock_screen: true,
            apps_hidden_when_locked: Vec::new(),
            apps_off: Vec::new(),
            apps_without_banners: Vec::new(),
            apps_without_sound: Vec::new(),
            do_not_disturb_scheduled: false,
            do_not_disturb_from: 22 * 60,
            do_not_disturb_until: 7 * 60,
            apps_without_vibration: Vec::new(),
        }
    }
}

impl Group for Notifications {
    const NAME: &'static str = "notifications";
}
