use serde::{Deserialize, Serialize};

use crate::{Choices, Device, Group, Keys};

/// When the computer suspends by itself, how low its battery may run, and
/// what the power button does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Keys)]
#[serde(default, rename_all = "kebab-case")]
pub struct Power {
    /// Seconds without input before the screen blanks, dimming for the
    /// last sixth of them; 0 never.
    pub blank_screen_delay: u32,
    /// Seconds without input before suspending while on battery; 0 never.
    /// Windows that keep the session awake, and anything playing, hold it
    /// off.
    pub idle_suspend_on_battery: u32,
    /// The same while plugged in, or with no battery.
    pub idle_suspend_plugged_in: u32,
    /// The percentage at or below which, on battery, a notification warns
    /// of it, and Power Saver turns on where `low-battery-power-saver`
    /// says. From 5 to 50.
    #[key(range = Self::LOW_LEVELS)]
    pub low_battery_level: u32,
    /// The percentage at or below which, on battery, a notification warns
    /// again that the computer is about to run out. From 1 to 20.
    #[key(range = Self::CRITICAL_LEVELS)]
    pub critical_battery_level: u32,
    /// Power Saver turns on as the battery gets to the low level, and the
    /// power mode before it comes back once the computer is plugged in,
    /// unless another was picked meanwhile.
    pub low_battery_power_saver: bool,
    /// The shell takes the button over from logind while it runs, and the
    /// compositor does on the login screen; logind's own setting applies
    /// otherwise. Should logind refuse, the displays go dark instead.
    pub power_button: PowerButton,
    /// What closing a laptop's lid does while no external display is plugged
    /// in. With an external display connected, closing the lid disables the
    /// built-in display instead.
    pub lid_close: LidClose,
    /// Turns off the screen when a tablet's magnetic cover closes while no
    /// external display is plugged in. Turning this off ignores cover-close
    /// switch events, which avoids false triggers from cases whose magnet
    /// reaches the sensor when folded behind the tablet.
    pub sleep_on_cover_close: bool,
    /// Step a display's refresh rate down seamlessly while the screen stays
    /// still, restoring it on input or a new frame. Off by default because
    /// some panels shift brightness across refresh rates.
    pub idle_refresh_step_down: bool,
}

impl Power {
    pub const LOW_LEVELS: std::ops::RangeInclusive<u32> = 5..=50;
    pub const CRITICAL_LEVELS: std::ops::RangeInclusive<u32> = 1..=20;
}

impl Default for Power {
    fn default() -> Self {
        Self {
            blank_screen_delay: 300,
            idle_suspend_on_battery: 900,
            idle_suspend_plugged_in: 0,
            low_battery_level: 20,
            critical_battery_level: 5,
            low_battery_power_saver: true,
            power_button: PowerButton::Suspend,
            lid_close: LidClose::Suspend,
            sleep_on_cover_close: true,
            idle_refresh_step_down: false,
        }
    }
}

impl Group for Power {
    const NAME: &'static str = "power";
}

/// What the power button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Choices)]
#[serde(rename_all = "kebab-case")]
pub enum PowerButton {
    Suspend,
    PowerOff,
}

/// What closing a laptop's lid does when no external display is connected.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Choices)]
#[serde(rename_all = "kebab-case")]
pub enum LidClose {
    #[default]
    Suspend,
    Lock,
    Nothing,
}

/// The kind of device the desktop runs on, and how it answers the
/// device's dark screen, keypad and edges.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Keys)]
#[serde(default, rename_all = "kebab-case")]
pub struct DeviceSettings {
    /// Picks the defaults that differ between tablets, laptops and
    /// desktops, such as Double Tap to Wake and screen lock delay; a setting
    /// changed by hand keeps its value.
    pub device_type: DeviceType,
    /// Two quick taps close together on the dark screen light it; a touch
    /// there otherwise goes to no app and leaves it dark.
    pub double_tap_to_wake: bool,
    /// On a touchscreen, flicking up from the bottom edge goes home (Show
    /// Desktop), pulling up and pausing opens the overview (or closes it while
    /// open), and swiping along the bottom edge moves between workspaces. With
    /// a hidden dock, a short swipe up still reveals the dock first.
    pub bottom_edge_gestures: bool,
    /// The keypad types numbers from the start of the session.
    pub num_lock_at_start: bool,
}

impl Default for DeviceSettings {
    fn default() -> Self {
        Self {
            device_type: DeviceType::Automatic,
            double_tap_to_wake: false,
            bottom_edge_gestures: false,
            num_lock_at_start: true,
        }
    }
}

impl Group for DeviceSettings {
    const NAME: &'static str = "device";

    fn default_on(device: Device) -> Self {
        Self {
            double_tap_to_wake: device.handheld(),
            ..Self::default()
        }
    }
}

/// Which kind of device the desktop runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Choices)]
#[serde(rename_all = "kebab-case")]
pub enum DeviceType {
    /// What the chassis the system tells is; set another only where it
    /// tells it wrong.
    Automatic,
    Tablet,
    Laptop,
    Desktop,
}

impl DeviceType {
    pub const ALL: [Self; 4] = [Self::Automatic, Self::Tablet, Self::Laptop, Self::Desktop];

    /// The device named, or none for automatic.
    pub fn device(self) -> Option<Device> {
        match self {
            Self::Automatic => None,
            Self::Tablet => Some(Device::Tablet),
            Self::Laptop => Some(Device::Laptop),
            Self::Desktop => Some(Device::Desktop),
        }
    }
}

/// What the desktop shows of its own speed, and how it favors the app in
/// use.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Keys)]
#[serde(default, rename_all = "kebab-case")]
pub struct Performance {
    /// Frames a second, drawing time and input delay in a corner of every
    /// display.
    pub overlay: bool,
    /// While the CPU is fully busy, apps in the background wait longer.
    pub cpu_for_focused_app: bool,
    /// As VRAM runs out, apps in the background are moved to system
    /// memory first.
    pub vram_for_focused_app: bool,
}

impl Default for Performance {
    fn default() -> Self {
        Self {
            overlay: false,
            cpu_for_focused_app: true,
            vram_for_focused_app: true,
        }
    }
}

impl Group for Performance {
    const NAME: &'static str = "performance";
}

/// Switches flipped often that hold no preference, kept as state.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Keys)]
#[serde(default, rename_all = "kebab-case")]
pub struct Toggles {
    /// The built-in display keeps its orientation as the device turns.
    pub rotation_locked: bool,
    /// Only critical notifications show as banners and make a sound.
    pub do_not_disturb: bool,
    /// Wi-Fi, Bluetooth and the modems are off together while it is set;
    /// Wi-Fi or Bluetooth can be switched on again inside it.
    pub airplane_mode: bool,
    /// The radios switched back on as Airplane Mode ends: those that were
    /// on as it was set.
    pub airplane_mode_restores: Vec<Radio>,
}

impl Group for Toggles {
    const NAME: &'static str = "toggles";
    const STATE: bool = true;
}

/// What automatic brightness learned from the brightness set by hand,
/// kept as state.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Keys)]
#[serde(default, rename_all = "kebab-case")]
pub struct LearnedBrightness {
    /// Added to the lightness the light around calls for, from -1 to 1, as
    /// the brightness was last set by hand while automatic brightness was
    /// on.
    #[key(range = -1.0..=1.0)]
    pub offset: f64,
}

impl Group for LearnedBrightness {
    const NAME: &'static str = "learned-brightness";
    const STATE: bool = true;
}

/// A radio Airplane Mode switches off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Choices)]
#[serde(rename_all = "kebab-case")]
pub enum Radio {
    Wifi,
    Bluetooth,
}

/// Mobile data.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Keys)]
#[serde(default, rename_all = "kebab-case")]
pub struct MobileNetwork {
    /// The access points added in Settings. Those an operator gives out
    /// are read from the operator database and not kept here.
    pub access_points: Vec<AccessPoint>,
}

impl Group for MobileNetwork {
    const NAME: &'static str = "mobile-network";
    const PRIVATE: bool = true;
}

/// An access point added by hand.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Keys)]
#[serde(default, rename_all = "kebab-case")]
pub struct AccessPoint {
    /// The country and network code of the operator it is for.
    pub operator: String,
    /// What it is listed by.
    pub name: String,
    pub apn: String,
    /// Empty for none, as the password.
    pub username: String,
    pub password: String,
}

/// Volume keys, the desktop's sounds and vibration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Keys)]
#[serde(default, rename_all = "kebab-case")]
pub struct Sound {
    /// In percent, for each press of a volume key and again for each
    /// repeat while it is held, from 1 to 25.
    #[key(range = Self::VOLUME_STEPS)]
    pub volume_step: u32,
    /// The volume goes up to 150%, which can distort the sound.
    pub louder: bool,
    /// How loud alerts, notifications, the bell and the volume keys' sound
    /// are, from 0 to 1, under the output's own volume and on the same
    /// scale as its slider.
    #[key(range = 0.0..=1.0)]
    pub alert_volume: f64,
    /// The sound theme the desktop's sounds and apps' are found in, by the
    /// name of its folder.
    pub theme: String,
    /// Alerts, notifications and the volume keys make a sound; a call
    /// rings whatever this says.
    pub event_sounds: bool,
    /// Plays the theme's bell sound when an app rings the system bell.
    pub audible_bell: bool,
    /// On a device with a vibration motor: a tick as a finger held on an
    /// icon, a tile or a banner opens its menu or lifts it.
    pub vibrate_long_press: bool,
    /// A tick as a finger up from the bottom edge rests to open the app
    /// switcher, and as a pull of the Control Center or Search passes the
    /// point where letting go opens it.
    pub vibrate_edges: bool,
    /// A very short tick for every on-screen key pressed.
    pub vibrate_keys: bool,
    /// A tick as a tile or a switch turns on or off, and as a slider
    /// reaches its end.
    pub vibrate_controls: bool,
    /// How strong the ticks and buzzes are, of the most the motor does,
    /// from 0.2 to 1.
    #[key(range = Self::MIN_VIBRATION..=1.0)]
    pub vibration_strength: f64,
}

impl Sound {
    pub const VOLUME_STEPS: std::ops::RangeInclusive<u32> = 1..=25;
    pub const MIN_VIBRATION: f64 = 0.2;
}

impl Default for Sound {
    fn default() -> Self {
        Self {
            volume_step: 5,
            louder: false,
            alert_volume: 1.0,
            theme: "Meridian".to_owned(),
            event_sounds: true,
            audible_bell: true,
            vibrate_long_press: true,
            vibrate_edges: true,
            vibrate_keys: true,
            vibrate_controls: true,
            vibration_strength: 1.0,
        }
    }
}

impl Group for Sound {
    const NAME: &'static str = "sound";
}

/// The displays: how each set plugged in together was laid out, what each
/// is held to, night light and brightness.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Keys)]
#[serde(default, rename_all = "kebab-case")]
pub struct Displays {
    /// One layout for each set of displays plugged in together, gone back
    /// to whenever that set is plugged in again.
    pub layouts: Vec<Vec<KeptDisplay>>,
    /// The displays held to 8 bits a color channel, the link to them too,
    /// though they could show 10, wherever they are plugged in.
    pub eight_bit: Vec<DisplayIdentity>,
    /// The peak each display in HDR is drawn up to in place of the one its
    /// EDID says, for displays whose EDID is wrong. What is brighter is
    /// eased into that peak.
    pub hdr_peak: Vec<HdrPeak>,
    /// How bright what is not made for high dynamic range is shown on a
    /// display in HDR, in cd/m², from 80 to 480: most windows and the
    /// desktop itself.
    #[key(range = Self::SDR_BRIGHTNESS)]
    pub sdr_brightness: f64,
    /// The displays are shown warmer, with less blue, all the time or from
    /// one hour to another.
    pub night_light: bool,
    /// In kelvin, from 1700 to 6500: 6500 is the displays as they are,
    /// lower is warmer.
    #[key(range = Self::NIGHT_LIGHT_TEMPERATURES)]
    pub night_light_temperature: u32,
    /// From `night-light-from` to `night-light-to`, hours from 0 to 23,
    /// fading in and out over half an hour; otherwise all the time.
    pub night_light_scheduled: bool,
    #[key(range = 0..=Self::LAST_HOUR)]
    pub night_light_from: u32,
    #[key(range = 0..=Self::LAST_HOUR)]
    pub night_light_to: u32,
    /// For the displays that have it turned on.
    pub variable_refresh_rate: VariableRefreshRate,
    /// While a display's refresh rate follows a fullscreen window, the
    /// pointer is shown with the window's frames. On, it is shown on its
    /// own as it moves, up to the display's top rate, which changes the
    /// rate as it moves and can make some displays flicker.
    pub full_rate_pointer: bool,
    /// A window with nothing over it, as a video or a game, is shown by the
    /// display from its own buffer, without being drawn into the rest.
    /// Off, every window is drawn, which can help a display that flickers.
    pub overlay_planes: bool,
    /// The brightness of external displays is set over DDC/CI, for those
    /// that take it. Off, their buses are never opened.
    pub external_brightness: bool,
    /// When the brightness of one display is set, every other display is
    /// set to the same level.
    pub same_brightness: bool,
    /// The lowest brightness, from 0 to 0.5, where sliders and keys stop.
    #[key(range = 0.0..=Self::MAX_LOWEST_BRIGHTNESS)]
    pub lowest_brightness: f64,
    /// On a computer with a light sensor, the built-in display grows
    /// brighter in bright light and dimmer in the dark. Setting the
    /// brightness while it is on moves where it settles, kept as
    /// [`LearnedBrightness`].
    pub auto_brightness: bool,
    /// The displays whose brightness is not set, by connector, such as
    /// DP-1.
    pub brightness_off: Vec<String>,
}

impl Displays {
    pub const SDR_BRIGHTNESS: std::ops::RangeInclusive<f64> = 80.0..=480.0;
    pub const NIGHT_LIGHT_TEMPERATURES: std::ops::RangeInclusive<u32> = 1700..=6500;
    pub const LAST_HOUR: u32 = 23;
    pub const MAX_LOWEST_BRIGHTNESS: f64 = 0.5;

    /// Sets or clears a display's custom HDR peak brightness entry.
    pub fn set_hdr_peak(&mut self, identity: &DisplayIdentity, peak: Option<f64>) {
        self.hdr_peak
            .retain(|kept| !kept.identity.same_as(identity));
        if let Some(peak) = peak {
            self.hdr_peak.push(HdrPeak {
                identity: identity.clone(),
                peak,
            });
        }
    }

    /// Replaces the saved layout for the same set of connected displays and
    /// updates 8-bit hold overrides for displays whose 10-bit state is recorded.
    pub fn save_layout(&mut self, layout: Vec<KeptDisplay>, ten_bit: &[(DisplayIdentity, bool)]) {
        let identities: Vec<DisplayIdentity> =
            layout.iter().map(|kept| kept.identity.clone()).collect();
        self.layouts
            .retain(|kept| !same_display_set(&identities, kept));
        self.layouts.push(layout);
        for (identity, on) in ten_bit {
            self.eight_bit.retain(|kept| !kept.same_as(identity));
            if !on {
                self.eight_bit.push(identity.clone());
            }
        }
    }

    /// Returns the connector name marked primary in the saved layout matching
    /// `connected`, if any.
    #[must_use]
    pub fn primary_connector(&self, connected: &[DisplayIdentity]) -> Option<String> {
        let layout = self
            .layouts
            .iter()
            .find(|layout| same_display_set(connected, layout))?;
        connected
            .iter()
            .find(|identity| {
                let mut alike = layout.iter().filter(|kept| kept.identity.same_as(identity));
                let Some(first) = alike.next() else {
                    return false;
                };
                let matched = std::iter::once(first)
                    .chain(alike)
                    .find(|kept| kept.identity.connector == identity.connector)
                    .unwrap_or(first);
                matched.primary
            })
            .map(|identity| identity.connector.clone())
    }
}

fn same_display_set(connected: &[DisplayIdentity], layout: &[KeptDisplay]) -> bool {
    layout.len() == connected.len()
        && connected
            .iter()
            .all(|identity| layout.iter().any(|kept| kept.identity.same_as(identity)))
        && layout.iter().all(|kept| {
            connected
                .iter()
                .any(|identity| kept.identity.same_as(identity))
        })
}

impl Default for Displays {
    fn default() -> Self {
        Self {
            layouts: Vec::new(),
            eight_bit: Vec::new(),
            hdr_peak: Vec::new(),
            sdr_brightness: 203.0,
            night_light: false,
            night_light_temperature: 4000,
            night_light_scheduled: false,
            night_light_from: 20,
            night_light_to: 6,
            variable_refresh_rate: VariableRefreshRate::Fullscreen,
            full_rate_pointer: false,
            overlay_planes: true,
            external_brightness: true,
            same_brightness: false,
            lowest_brightness: 0.0,
            auto_brightness: false,
            brightness_off: Vec::new(),
        }
    }
}

impl Group for Displays {
    const NAME: &'static str = "displays";
}

/// When a display's refresh rate follows what it shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Choices)]
#[serde(rename_all = "kebab-case")]
pub enum VariableRefreshRate {
    /// Only while a fullscreen window is on the display, so the desktop
    /// itself refreshes at a steady rate.
    Fullscreen,
    Always,
}

/// Which display is which, across restarts and replugging.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Keys)]
#[serde(default)]
pub struct DisplayIdentity {
    pub connector: String,
    pub make: String,
    pub model: String,
    pub serial: String,
}

impl DisplayIdentity {
    fn known_serial(&self) -> Option<&str> {
        (!self.serial.is_empty() && self.serial != "Unknown").then_some(self.serial.as_str())
    }

    /// Displays of one model tell apart by serial number, or else by where
    /// they are plugged in.
    pub fn same_as(&self, other: &Self) -> bool {
        let own_serial = self.known_serial();
        self.make == other.make
            && self.model == other.model
            && own_serial == other.known_serial()
            && (own_serial.is_some() || self.connector == other.connector)
    }
}

/// A display as it was kept in a layout.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Keys)]
#[serde(rename_all = "kebab-case")]
pub struct KeptDisplay {
    pub identity: DisplayIdentity,
    pub enabled: bool,
    /// 0 by 0 for the mode it comes in.
    pub width: i32,
    pub height: i32,
    /// In mHz; 0 for whatever the display does at that size.
    pub refresh: i32,
    pub x: i32,
    pub y: i32,
    /// A `wl_output` transform.
    pub transform: u32,
    pub scale: f64,
    pub primary: bool,
    pub variable_refresh_rate: bool,
    pub hdr: bool,
}

/// A display's peak in HDR, in cd/m².
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Keys)]
pub struct HdrPeak {
    pub identity: DisplayIdentity,
    pub peak: f64,
}
