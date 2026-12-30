use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{Choices, Group, Keys};

/// When the pointer hides, and how the mouse and the touchpad move it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Keys)]
#[serde(default, rename_all = "kebab-case")]
pub struct Mouse {
    /// A key typing into a window hides the pointer until the mouse, the
    /// touchpad or a pen moves it.
    pub pointer_hides_while_typing: bool,
    /// The seconds the pointer lies still before it hides; 0 never hides
    /// it.
    pub pointer_hides_when_still: u32,
    /// The right button clicks, on the mouse and on a touchpad that
    /// follows it.
    pub left_handed: bool,
    /// From -1 to 1, as libinput takes it.
    #[key(range = -1.0..=1.0)]
    pub speed: f64,
    pub accel_profile: AccelProfile,
    /// The content moves the way the wheel turns.
    pub natural_scroll: bool,
    pub touchpad_send_events: SendEvents,
    pub touchpad_disable_while_typing: bool,
    /// From -1 to 1, as libinput takes it.
    #[key(range = -1.0..=1.0)]
    pub touchpad_speed: f64,
    pub touchpad_accel_profile: AccelProfile,
    pub touchpad_tap_to_click: bool,
    /// The content moves the way the fingers do.
    pub touchpad_natural_scroll: bool,
    pub touchpad_scrolling: ScrollMethod,
    pub touchpad_click_method: ClickMethod,
    pub touchpad_hand: TouchpadHand,
}

impl Default for Mouse {
    fn default() -> Self {
        Self {
            pointer_hides_while_typing: false,
            pointer_hides_when_still: 0,
            left_handed: false,
            speed: 0.0,
            accel_profile: AccelProfile::Flat,
            natural_scroll: false,
            touchpad_send_events: SendEvents::Enabled,
            touchpad_disable_while_typing: true,
            touchpad_speed: 0.0,
            touchpad_accel_profile: AccelProfile::Default,
            touchpad_tap_to_click: true,
            touchpad_natural_scroll: true,
            touchpad_scrolling: ScrollMethod::TwoFingers,
            touchpad_click_method: ClickMethod::Fingers,
            touchpad_hand: TouchpadHand::Mouse,
        }
    }
}

impl Group for Mouse {
    const NAME: &'static str = "mouse";
}

/// How pointer motion speeds up; `Default` is the device's own.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Choices)]
#[serde(rename_all = "kebab-case")]
pub enum AccelProfile {
    #[default]
    Default,
    Flat,
    Adaptive,
}

/// Whether a touchpad is used at all.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Choices)]
#[serde(rename_all = "kebab-case")]
pub enum SendEvents {
    #[default]
    Enabled,
    Disabled,
    DisabledOnExternalMouse,
}

/// How a touchpad scrolls.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Choices)]
#[serde(rename_all = "kebab-case")]
pub enum ScrollMethod {
    #[default]
    TwoFingers,
    Edge,
    None,
}

/// Which button a touchpad click is: `Default` is the device's own.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Choices)]
#[serde(rename_all = "kebab-case")]
pub enum ClickMethod {
    Default,
    None,
    /// Where on the pad it is pressed.
    Areas,
    /// How many fingers press it.
    #[default]
    Fingers,
}

/// The hand a touchpad is used with.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Choices)]
#[serde(rename_all = "kebab-case")]
pub enum TouchpadHand {
    /// As the mouse's primary button says.
    #[default]
    Mouse,
    Left,
    Right,
}

/// A side of the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Choices)]
#[serde(rename_all = "kebab-case")]
pub enum Side {
    Left,
    Right,
}

/// Hardware keyboard layouts, XKB options, and key repeat, alongside
/// on-screen keyboard layout and typing preferences.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Keys)]
#[serde(default, rename_all = "kebab-case")]
pub struct Keyboard {
    /// The layouts of a hardware keyboard, in the order the layout
    /// shortcut goes through them, each an xkb layout or "layout+variant",
    /// as "us" or "de+nodeadkeys"; none for the system's keymap.
    pub layouts: Vec<String>,
    /// xkb options, as "ctrl:nocaps".
    pub xkb_options: Vec<String>,
    /// A held key types again after `repeat_delay` milliseconds, and then
    /// every `repeat_interval`.
    pub repeat: bool,
    pub repeat_delay: u32,
    pub repeat_interval: u32,
    pub mode_landscape: KeysMode,
    pub mode_portrait: KeysMode,
    /// How tall the keys along the bottom are, docked, centered, split or
    /// one-handed, of the height that suits the display, from 0.7 to 1.5.
    #[key(range = Self::HEIGHTS)]
    pub height_landscape: f64,
    #[key(range = Self::HEIGHTS)]
    pub height_portrait: f64,
    /// How wide the centered keys are, in pixels, until resized the width
    /// that suits the display.
    pub centred_width_landscape: Option<u32>,
    pub centred_width_portrait: Option<u32>,
    pub floating_landscape: FloatingKeys,
    pub floating_portrait: FloatingKeys,
    /// The side the one-handed keys are narrowed to.
    pub one_handed_side: Side,
    /// Escape, Tab, Control, Alt and the arrows, as terminals and shortcuts
    /// need them, over every page but the one of control keys.
    pub extra_keys: bool,
    /// Digits over the letters. Without it, a long press on a key of the
    /// top row of letters types the digit its corner shows.
    pub number_row: bool,
    /// Plays a short tactile pop when tapping on-screen keys.
    pub key_sound: bool,
    /// Volume of on-screen keyboard key-press sounds, from 0 to 1.
    #[key(range = 0.0..=1.0)]
    pub key_sound_volume: f64,
    /// A finger moving from letter to letter without lifting types the word
    /// it traced, from the words of the layout's language.
    pub glide: bool,
    /// A line in the accent color follows the finger as it glides,
    /// thinning and fading behind it.
    pub glide_trail: bool,
    /// Over the keys while a word is tapped out, the words it may go on to
    /// or have been meant as, to tap in its place.
    pub completions: bool,
    /// Space after a word the lists do not have types the likeliest one
    /// meant in its place; Backspace right after puts it back.
    pub autocorrect: bool,
    /// Words held on the strip over the keys to keep them, glided and
    /// offered beside the lists' words in every language.
    pub words: Vec<String>,
}

impl Keyboard {
    pub const HEIGHTS: std::ops::RangeInclusive<f64> = 0.7..=1.5;
}

impl Default for Keyboard {
    fn default() -> Self {
        Self {
            layouts: Vec::new(),
            xkb_options: Vec::new(),
            repeat: true,
            repeat_delay: 500,
            repeat_interval: 30,
            mode_landscape: KeysMode::Floating,
            mode_portrait: KeysMode::Floating,
            height_landscape: 1.0,
            height_portrait: 1.0,
            centred_width_landscape: None,
            centred_width_portrait: None,
            floating_landscape: FloatingKeys::default(),
            floating_portrait: FloatingKeys::default(),
            one_handed_side: Side::Right,
            extra_keys: false,
            number_row: false,
            key_sound: true,
            key_sound_volume: 0.5,
            glide: false,
            glide_trail: true,
            completions: false,
            autocorrect: false,
            words: Vec::new(),
        }
    }
}

impl Group for Keyboard {
    const NAME: &'static str = "keyboard";
}

/// Where the on-screen keys are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Choices)]
#[serde(rename_all = "kebab-case")]
pub enum KeysMode {
    /// Along the bottom of the display.
    Docked,
    /// Along the bottom, the keys a block in its middle.
    Centred,
    /// Where they were dragged.
    Floating,
    /// Along the bottom, in two halves for the thumbs.
    Split,
    /// Along the bottom, narrowed to one side for one hand.
    OneHanded,
}

/// The floating keys' place and size, in pixels: how far from the left
/// and the bottom of the display, how wide the keys and how tall their
/// rows; each unset until moved or resized.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Keys)]
#[serde(default, rename_all = "kebab-case")]
pub struct FloatingKeys {
    pub left: Option<i32>,
    pub bottom: Option<i32>,
    pub width: Option<i32>,
    pub row: Option<i32>,
}

/// The shortcuts the desktop takes before the window in front sees the
/// keys.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Keys)]
#[serde(default, rename_all = "kebab-case")]
pub struct Shortcuts {
    /// The accelerators of each action set by hand, by its name, as
    /// `"<Super>Return"`; an action not listed has its defaults, one listed
    /// with none has no shortcut.
    pub actions: BTreeMap<String, Vec<String>>,
    /// Commands of one's own, each on its accelerator.
    pub custom: Vec<CustomShortcut>,
    /// The shortcuts apps were allowed, which they asked for through the
    /// portal.
    pub apps: Vec<AppShortcut>,
    /// Apps declined global shortcuts through the portal, kept from prompting
    /// again until cleared in Settings.
    pub denied_apps: Vec<String>,
}

impl Shortcuts {
    /// Each action's accelerators unless set by hand; an action not here
    /// has none.
    pub const DEFAULTS: &[(&str, &[&str])] = &[
        ("terminal", &["<Super>Return"]),
        ("home-folder", &["<Super>e"]),
        ("lock-screen", &["<Super>l"]),
        ("overview", &["<Super>s"]),
        ("show-desktop", &["<Super>d"]),
        ("scratchpad", &["<Super>Above_Tab"]),
        ("move-to-scratchpad", &["<Shift><Super>Above_Tab"]),
        ("tile-left", &["<Super>Left"]),
        ("tile-right", &["<Super>Right"]),
        ("toggle-fullscreen", &["<Super>f"]),
        ("show-apps", &["<Super>a"]),
        ("search", &["<Super>x"]),
        ("screenshot", &["Print"]),
        ("screenshot-screen", &["<Control>Print"]),
        ("screenshot-window", &["<Shift>Print"]),
        ("record-screen", &["<Control><Shift>Print"]),
        ("clipboard-history", &["<Super>v"]),
        ("emoji-picker", &["<Super>period"]),
        ("pick-color", &["<Shift><Super>c"]),
        ("restore-shortcuts", &["<Super>Escape", "<Super>Insert"]),
        ("performance-overlay", &["<Shift><Super>F12"]),
        ("toggle-style", &["<Control><Super>t"]),
        ("volume-up", &["XF86AudioRaiseVolume"]),
        ("volume-down", &["XF86AudioLowerVolume"]),
        ("volume-mute", &["XF86AudioMute"]),
        ("mic-mute", &["XF86AudioMicMute"]),
        ("brightness-up", &["XF86MonBrightnessUp"]),
        ("brightness-down", &["XF86MonBrightnessDown"]),
        ("play-pause", &["XF86AudioPlay", "XF86AudioMedia"]),
        ("media-pause", &["XF86AudioPause"]),
        ("media-stop", &["XF86AudioStop"]),
        ("next-track", &["XF86AudioNext"]),
        ("previous-track", &["XF86AudioPrev"]),
        ("close", &["<Alt>F4"]),
        ("switch-applications", &["<Super>Tab", "<Alt>Tab"]),
        (
            "switch-applications-backward",
            &["<Shift><Super>Tab", "<Shift><Alt>Tab"],
        ),
        ("switch-group", &["<Alt>Above_Tab"]),
        ("switch-group-backward", &["<Shift><Alt>Above_Tab"]),
        ("minimize", &["<Super>h"]),
        ("maximize", &["<Super>Up"]),
        ("unmaximize", &["<Super>Down", "<Alt>F5"]),
        ("toggle-maximized", &["<Alt>F10"]),
        ("switch-input-source", &["<Super>space", "XF86Keyboard"]),
        (
            "switch-input-source-backward",
            &["<Shift><Super>space", "<Shift>XF86Keyboard"],
        ),
        (
            "switch-to-workspace-left",
            &["<Super>Page_Up", "<Super><Alt>Left"],
        ),
        (
            "switch-to-workspace-right",
            &["<Super>Page_Down", "<Super><Alt>Right"],
        ),
        ("switch-to-workspace-last", &["<Super>End"]),
        (
            "move-to-workspace-left",
            &["<Shift><Super>Page_Up", "<Shift><Super><Alt>Left"],
        ),
        (
            "move-to-workspace-right",
            &["<Shift><Super>Page_Down", "<Shift><Super><Alt>Right"],
        ),
        ("move-to-workspace-last", &["<Shift><Super>End"]),
        ("switch-to-workspace-1", &["<Super>1", "<Super>Home"]),
        ("switch-to-workspace-2", &["<Super>2"]),
        ("switch-to-workspace-3", &["<Super>3"]),
        ("switch-to-workspace-4", &["<Super>4"]),
        ("switch-to-workspace-5", &["<Super>5"]),
        ("switch-to-workspace-6", &["<Super>6"]),
        ("switch-to-workspace-7", &["<Super>7"]),
        ("switch-to-workspace-8", &["<Super>8"]),
        ("switch-to-workspace-9", &["<Super>9"]),
        ("switch-to-workspace-10", &["<Super>0"]),
        (
            "move-to-workspace-1",
            &["<Shift><Super>1", "<Shift><Super>Home"],
        ),
        ("move-to-workspace-2", &["<Shift><Super>2"]),
        ("move-to-workspace-3", &["<Shift><Super>3"]),
        ("move-to-workspace-4", &["<Shift><Super>4"]),
        ("move-to-workspace-5", &["<Shift><Super>5"]),
        ("move-to-workspace-6", &["<Shift><Super>6"]),
        ("move-to-workspace-7", &["<Shift><Super>7"]),
        ("move-to-workspace-8", &["<Shift><Super>8"]),
        ("move-to-workspace-9", &["<Shift><Super>9"]),
        ("move-to-workspace-10", &["<Shift><Super>0"]),
    ];

    /// The accelerators `action` has by default.
    pub fn defaults_of(action: &str) -> Vec<String> {
        Self::DEFAULTS
            .iter()
            .find(|(name, _)| *name == action)
            .map(|(_, defaults)| defaults.iter().map(|&text| text.to_owned()).collect())
            .unwrap_or_default()
    }

    /// The accelerators of `action`: as set by hand, else its defaults.
    pub fn of(&self, action: &str) -> Vec<String> {
        self.actions
            .get(action)
            .cloned()
            .unwrap_or_else(|| Self::defaults_of(action))
    }

    /// Whether `action` has accelerators set by hand.
    pub fn is_set(&self, action: &str) -> bool {
        self.actions.contains_key(action)
    }

    /// Gives `action` `accelerators`, by hand unless they are its defaults.
    pub fn set(&mut self, action: &str, accelerators: Vec<String>) {
        if accelerators == Self::defaults_of(action) {
            self.actions.remove(action);
        } else {
            self.actions.insert(action.to_owned(), accelerators);
        }
    }
}

impl Group for Shortcuts {
    const NAME: &'static str = "shortcuts";
}

/// A command of one's own on a shortcut; without a command or an
/// accelerator it is off.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Keys)]
#[serde(default, rename_all = "kebab-case")]
pub struct CustomShortcut {
    pub name: String,
    pub command: String,
    pub accelerator: String,
}

impl CustomShortcut {
    /// Its name, else its command.
    pub fn title(&self) -> &str {
        if self.name.is_empty() {
            &self.command
        } else {
            &self.name
        }
    }
}

/// A shortcut an app was allowed: the app's id, the shortcut's own, what
/// it does, and its accelerator, empty when it has none.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Keys)]
#[serde(default, rename_all = "kebab-case")]
pub struct AppShortcut {
    pub app_id: String,
    pub id: String,
    pub description: String,
    pub accelerator: String,
}
