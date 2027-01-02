use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{Choices, Group, Keys};

/// The workspaces.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Keys)]
#[serde(default, rename_all = "kebab-case")]
pub struct Workspaces {
    /// One empty workspace always waits after the others, and an empty
    /// one goes once it is left. Otherwise there are `count`.
    pub dynamic: bool,
    /// How many workspaces there are while they are not dynamic.
    #[key(range = Self::COUNTS)]
    pub count: u32,
}

impl Default for Workspaces {
    fn default() -> Self {
        Self {
            dynamic: true,
            count: 4,
        }
    }
}

impl Workspaces {
    pub const COUNTS: std::ops::RangeInclusive<u32> = 1..=36;
}

impl Group for Workspaces {
    const NAME: &'static str = "workspaces";
}

/// Streaming this computer to a device, and another computer here.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Keys)]
#[serde(default, rename_all = "kebab-case")]
pub struct Stream {
    /// On top of pairing and the password, someone at this computer allows
    /// each device that connects. While the session is already with a stream
    /// nobody can, so reconnecting then needs unlocking here first.
    pub confirm_connections: bool,
    /// The key of the paired computer a stream last played from, which the
    /// Control Center's Stream tile connects to.
    pub last_pc: String,
    /// A stream from a computer whose workspace is not the one shown goes on
    /// playing in its preview in the overview, a few pictures a second.
    /// Without a hardware decoder, they are decoded on the processor.
    pub live_previews: bool,
}

impl Group for Stream {
    const NAME: &'static str = "stream";
}

/// Encrypted peer discovery, file sharing, clipboard sync, and the
/// Connectivity Shelf.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Keys)]
#[serde(default, rename_all = "kebab-case")]
pub struct Connectivity {
    /// Starts the local network listener and peer discovery; off by default so
    /// no port opens until turned on.
    pub enabled: bool,
    /// Display name announced to nearby and paired devices; empty uses the
    /// system host name.
    pub device_name: String,
    /// Destination directory for received files and folders; empty uses the
    /// Meridian subfolder inside the user's Downloads folder.
    pub receive_dir: String,
    /// Includes PNG images when syncing clipboard contents with paired devices.
    pub clipboard_images: bool,
    /// Maximum clipboard payload size synced in MiB, from 1 to 64.
    #[key(range = Self::CLIPBOARD_MAX_MIBS)]
    pub clipboard_max_mib: u32,
    /// Reveals the Connectivity Shelf when the pointer rests on the top-center
    /// screen edge.
    pub shelf_hover_edge: bool,
    /// Automatically reveals the Connectivity Shelf when files, folders, or
    /// links arrive.
    pub shelf_auto_show: bool,
    /// Milliseconds the pointer must rest on the top-center edge before the
    /// Connectivity Shelf reveals, from 0 to 2000.
    #[key(range = Self::SHELF_DWELL_MS)]
    pub shelf_dwell_ms: u32,
}

impl Connectivity {
    pub const CLIPBOARD_MAX_MIBS: std::ops::RangeInclusive<u32> = 1..=64;
    pub const SHELF_DWELL_MS: std::ops::RangeInclusive<u32> = 0..=2000;
}

impl Default for Connectivity {
    fn default() -> Self {
        Self {
            enabled: false,
            device_name: String::new(),
            receive_dir: String::new(),
            clipboard_images: true,
            clipboard_max_mib: 16,
            shelf_hover_edge: true,
            shelf_auto_show: true,
            shelf_dwell_ms: 250,
        }
    }
}

impl Group for Connectivity {
    const NAME: &'static str = "connectivity";
}

/// The dock, and the order of the icons in Show Apps.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Keys)]
#[serde(default, rename_all = "kebab-case")]
pub struct Dock {
    /// Desktop file ids, in the order the dock shows them.
    /// "default:browser" and "default:terminal" stand for whichever app is
    /// the default browser or terminal at the time.
    pub favorite_apps: Vec<String>,
    pub visibility: DockVisibility,
    /// The edge it is along on a display wider than tall.
    pub edge_landscape: DockEdge,
    /// The edge it is along on a display taller than wide: a monitor
    /// turned upright, or a tablet held upright.
    pub edge_portrait: DockEdge,
    pub style: EdgeStyle,
    /// The color of a solid dock, as "#rrggbb". What is drawn on it is
    /// white or black, whichever shows better on it.
    pub solid_color: String,
    /// In pixels, from 16 to 128.
    #[key(range = Self::ICON_SIZES)]
    pub icon_size: u32,
    /// Only the apps with windows on the workspace shown; pinned apps stay,
    /// and the pictures of windows minimized on other workspaces go too.
    pub current_workspace_only: bool,
    /// Apps with windows open join the pinned apps. Off, the dock holds the
    /// pinned apps alone, a pinned app with windows open keeping its dot.
    pub show_running_apps: bool,
    /// Show Force Quit in each running app's dock menu to kill unresponsive
    /// windows immediately.
    pub show_force_quit: bool,
    /// An app that cannot open another window leaves the dock while all its
    /// windows are minimized, the pictures of its windows standing for it,
    /// while "minimized" is among the applets.
    pub hide_minimized_apps: bool,
    /// How Show Apps looks: an icon of the theme by name, or an image's URI.
    pub launcher_icon: String,
    /// Everything on the dock, in order: pairs of "start", "center" or
    /// "end" and what goes there. "show-apps" is Show Apps, "apps" the apps
    /// pinned and those with windows, "separator" (and "separator#2", and
    /// so on) a line, "minimized" the pictures of minimized windows,
    /// "folders" Downloads and the folders added, "transfers" active file
    /// transfers, "drives" the drives plugged in, "trash" the Trash; anything
    /// else is an applet's id.
    /// Without "minimized", a window minimizes into its app's icon. On a
    /// dock along its whole edge the start's are at its start, the end's at
    /// its end and the middle's in its middle; on a shorter one they come
    /// one after the other.
    pub applets: Vec<(String, String)>,
    /// In the floating bar, floating and attached styles, which otherwise
    /// make it only as long as what is on it, it spans its edge. Floating,
    /// it keeps as far from the display's ends, and from the top bar, as
    /// tiled windows do.
    pub whole_edge: bool,
    /// The Downloads folder is among the dock's folders.
    pub show_downloads: bool,
    /// More folders' URIs, in the order the dock shows them, each opening
    /// to what is newest in it.
    pub folders: Vec<String>,
    /// Minimized windows keep drawing in the dock, using more power;
    /// otherwise each shows as it was minimized.
    pub live_previews: bool,
    /// Icons grow under the pointer, by `magnification-scale` times their
    /// size at rest, from 1.25 to 2.5, never past 128 pixels.
    pub magnification: bool,
    #[key(range = Self::MAGNIFICATION_SCALES)]
    pub magnification_scale: f64,
}

impl Dock {
    pub const ICON_SIZES: std::ops::RangeInclusive<u32> = 16..=128;
    pub const MAGNIFICATION_SCALES: std::ops::RangeInclusive<f64> = 1.25..=2.5;
}

impl Default for Dock {
    fn default() -> Self {
        Self {
            favorite_apps: [
                "default:browser",
                "org.hexmoss.Spiral.desktop",
                "default:terminal",
            ]
            .map(ToOwned::to_owned)
            .to_vec(),
            visibility: DockVisibility::Always,
            edge_landscape: DockEdge::Bottom,
            edge_portrait: DockEdge::Bottom,
            style: EdgeStyle::Floating,
            solid_color: "#000000".to_owned(),
            icon_size: 48,
            current_workspace_only: false,
            show_running_apps: true,
            show_force_quit: false,
            hide_minimized_apps: true,
            launcher_icon: "meridian".to_owned(),
            applets: [
                "show-apps",
                "apps",
                "separator",
                "minimized",
                "separator#2",
                "now-playing",
                "separator#3",
                "transfers",
                "folders",
                "drives",
                "trash",
            ]
            .map(|applet| ("center".to_owned(), applet.to_owned()))
            .to_vec(),
            whole_edge: false,
            show_downloads: true,
            folders: Vec::new(),
            live_previews: false,
            magnification: false,
            magnification_scale: 1.75,
        }
    }
}

impl Group for Dock {
    const NAME: &'static str = "dock";
}

/// When the dock is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Choices)]
#[serde(rename_all = "kebab-case")]
pub enum DockVisibility {
    /// Shown, and windows kept clear of it.
    Always,
    /// Hidden while the window in use, or a tiled group containing it, covers it.
    Dodge,
    /// Hidden until the pointer reaches its edge.
    Autohide,
}

/// The edge of a display the dock is along.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Choices)]
#[serde(rename_all = "kebab-case")]
pub enum DockEdge {
    Bottom,
    Left,
    Right,
}

/// How the panel or the dock looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Choices)]
#[serde(rename_all = "kebab-case")]
pub enum EdgeStyle {
    /// A bar along the whole edge, using adaptive shell glass when glass is on
    /// and following the light or dark style when glass is off.
    Scheme,
    /// Such a bar in its solid color.
    Solid,
    /// Each group between separators on an island of its own, clear of the
    /// edge.
    Floating,
    /// A rounded plate as long as what is on it, clear of the edge.
    FloatingBar,
    /// That plate hung from the edge, its corners curving out into it.
    Attached,
    /// No plate at all, what is on it drawn light or dark by what is under
    /// it.
    Transparent,
    /// The panel alone: a bar in the color of the app in use.
    AppColor,
}

impl EdgeStyle {
    /// As its settings name it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Scheme => "scheme",
            Self::Solid => "solid",
            Self::Floating => "floating",
            Self::FloatingBar => "floating-bar",
            Self::Attached => "attached",
            Self::Transparent => "transparent",
            Self::AppColor => "app-color",
        }
    }
}

/// The top bar: how it looks, the applets on it and what each is set to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Keys)]
#[serde(default, rename_all = "kebab-case")]
pub struct Panel {
    /// The panel alone takes [`EdgeStyle::AppColor`]: the color along the
    /// top of the window right under it, as transparent where none is.
    pub style: EdgeStyle,
    /// The color of a solid bar, as "#rrggbb". Its text is white or
    /// black, whichever reads better on it.
    pub solid_color: String,
    /// How wide a floating or attached bar is, in percent of the display,
    /// from 30 to 100, centered. At 100 its sides line up with tiled
    /// windows. The other styles always span the display.
    #[key(range = Self::WIDTHS)]
    pub width: u32,
    /// In pixels, from 32 to 64; a floating bar's islands as tall. Its
    /// icons and text stay their size, and its buttons grow with it.
    #[key(range = Self::HEIGHTS)]
    pub height: u32,
    /// By the connector a display is plugged in at, such as "DP-1", and ""
    /// for every display without a layout of its own: each applet placed,
    /// in order, with its lane ("start", "center" or "end"). An applet
    /// placed more than once is named "kind#2", "kind#3" and on.
    pub layouts: BTreeMap<String, Vec<(String, String)>>,
    /// The applets enabled to run, by id, "author/name". An applet runs
    /// only from where it was enabled, and from a repository only at the
    /// commit approved.
    pub enabled_applets: BTreeMap<String, EnabledApplet>,
    /// Where else applets are found, by name. Applets in the user's data
    /// folder are always found. Nothing is fetched from a repository but
    /// when a source is added or updated.
    pub applet_sources: BTreeMap<String, AppletSource>,
    /// What each applet placed is set to, by instance as the layouts name
    /// them: each setting its kind has, or those an applet's manifest lists.
    pub applet_settings: BTreeMap<String, BTreeMap<String, AppletValue>>,
    /// Network, Bluetooth, Volume and Battery were spliced ahead of Control
    /// Center on saved custom layouts once on upgrade; removed after that,
    /// they are not put back.
    pub status_applets_placed: bool,
    /// The focused window's icon is shown.
    pub window_icon: bool,
    /// What names the focused window; clicking it opens the app's menu.
    pub window_label: WindowLabel,
    /// The battery's percentage is written beside its icon.
    pub battery_percentage: bool,
    /// Where the battery's percentage is written, while it is.
    pub battery_percentage_place: BatteryPercentagePlace,
    /// Tray icons kept behind the chevron, by the ids their apps give
    /// them. Icons an app says are passive go there too.
    pub hidden_tray_items: Vec<String>,
    /// How the session's clocks write the hours: the panel's, the lock
    /// screen's and those in Settings.
    pub clock_format: HourFormat,
    /// The clock tells the date beside the time.
    pub clock_date: bool,
    /// The clock tells the weekday beside the date.
    pub clock_weekday: bool,
    /// The clock tells the seconds.
    pub clock_seconds: bool,
}

/// How a clock writes the hours.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Choices)]
pub enum HourFormat {
    #[serde(rename = "24h")]
    TwentyFourHour,
    #[serde(rename = "12h")]
    TwelveHour,
}

impl Panel {
    pub const WIDTHS: std::ops::RangeInclusive<u32> = 30..=100;
    pub const HEIGHTS: std::ops::RangeInclusive<u32> = 32..=64;
    /// The layout of every display without one of its own.
    pub const EVERY_DISPLAY: &'static str = "";

    /// Every display laid out alike, with `placed`'s lanes and applets.
    pub fn laid_out(placed: &[(&str, &str)]) -> BTreeMap<String, Vec<(String, String)>> {
        let placed = (placed.iter())
            .map(|&(lane, applet)| (lane.to_owned(), applet.to_owned()))
            .collect();
        BTreeMap::from([(Self::EVERY_DISPLAY.to_owned(), placed)])
    }
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            style: EdgeStyle::Transparent,
            solid_color: "#000000".to_owned(),
            width: 100,
            height: 32,
            layouts: Self::laid_out(&[
                ("start", "search"),
                ("start", "workspace-squares"),
                ("start", "global-menu"),
                ("end", "privacy"),
                ("end", "tray"),
                ("end", "keyboard-layout"),
                ("end", "network"),
                ("end", "bluetooth"),
                ("end", "volume"),
                ("end", "battery"),
                ("end", "control-center"),
                ("end", "clock"),
            ]),
            enabled_applets: BTreeMap::new(),
            applet_sources: BTreeMap::new(),
            applet_settings: BTreeMap::new(),
            status_applets_placed: false,
            window_icon: true,
            window_label: WindowLabel::Title,
            battery_percentage: false,
            battery_percentage_place: BatteryPercentagePlace::Beside,
            hidden_tray_items: Vec::new(),
            clock_format: HourFormat::TwentyFourHour,
            clock_date: true,
            clock_weekday: false,
            clock_seconds: false,
        }
    }
}

impl Group for Panel {
    const NAME: &'static str = "panel";
}

/// Where an applet enabled to run was enabled from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Keys)]
#[serde(rename_all = "kebab-case")]
pub struct EnabledApplet {
    /// The source's name, "local" for the user's data folder.
    pub source: String,
    /// The commit approved; empty for a folder.
    pub commit: String,
}

/// Where else applets are found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Keys)]
#[serde(rename_all = "kebab-case")]
pub struct AppletSource {
    pub kind: AppletSourceKind,
    /// A repository's address, or a folder's path.
    pub location: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Choices)]
#[serde(rename_all = "kebab-case")]
pub enum AppletSourceKind {
    Git,
    Folder,
}

/// What an applet's setting is set to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Choices)]
#[serde(untagged)]
pub enum AppletValue {
    Switch(bool),
    Number(i32),
    Text(String),
}

impl AppletValue {
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Switch(value) => Some(*value),
            _ => None,
        }
    }

    pub fn as_number(&self) -> Option<i32> {
        match self {
            Self::Number(value) => Some(*value),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Text(value) => Some(value),
            _ => None,
        }
    }
}

/// What names the focused window on the bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Choices)]
#[serde(rename_all = "kebab-case")]
pub enum WindowLabel {
    Title,
    AppName,
    None,
}

/// Where the battery's percentage is written on the bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Choices)]
#[serde(rename_all = "kebab-case")]
pub enum BatteryPercentagePlace {
    Beside,
    Inside,
}

/// What Search finds besides the apps, and how launcher apps are ordered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Keys)]
#[serde(default, rename_all = "kebab-case")]
pub struct Search {
    /// Calculator expressions are evaluated as they are typed, and Enter
    /// copies the result.
    pub sums: bool,
    /// Open windows are found by their titles, and brought forward.
    pub open_windows: bool,
    /// The Settings app's pages, opened where they are found.
    pub settings_pages: bool,
    /// Orders launcher apps by launch frequency with alphabetical tie-breaking;
    /// turning off stops recording and clears stored counts.
    pub sort_by_most_used: bool,
}

impl Default for Search {
    fn default() -> Self {
        Self {
            sums: true,
            open_windows: true,
            settings_pages: true,
            sort_by_most_used: false,
        }
    }
}

impl Group for Search {
    const NAME: &'static str = "search";
}

/// The Control Center.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Keys)]
#[serde(default, rename_all = "kebab-case")]
pub struct ControlCenter {
    /// Each control's id and size: "small" takes one of the card's four
    /// columns, "medium" two, "large" two across and two down, "wide" all
    /// four. They go in this order, each into the first room it fits in.
    /// Custom tiles are named "custom:" and their id.
    pub layout: Vec<(String, String)>,
    /// How many rows of tiles a page has, from 2 to 6; tiles that do not
    /// fit go on to the next page.
    #[key(range = Self::FEWEST_ROWS..=Self::MAX_ROWS)]
    pub visible_rows: u32,
    /// A big tile is tinted while it is on; otherwise only its round icon
    /// lights up.
    pub tint_tiles: bool,
    /// The top row's buttons and battery have a background.
    pub top_row_glass: bool,
    /// Automatic Brightness, Mobile Data and Airplane Mode were put on the
    /// layout once a light sensor or a modem was first seen; taken off
    /// after that, they are not put back.
    pub auto_brightness_placed: bool,
    pub mobile_data_placed: bool,
    pub airplane_mode_placed: bool,
    pub custom_tiles: Vec<CustomTile>,
}

impl ControlCenter {
    pub const FEWEST_ROWS: u32 = 2;
    pub const MAX_ROWS: u32 = 6;

    fn laid_out(tiles: &[(&str, &str)]) -> Vec<(String, String)> {
        (tiles.iter())
            .map(|&(id, size)| (id.to_owned(), size.to_owned()))
            .collect()
    }
}

impl Default for ControlCenter {
    fn default() -> Self {
        Self {
            layout: Self::laid_out(&[
                ("network", "medium"),
                ("media", "large"),
                ("bluetooth", "medium"),
                ("dark-style", "small"),
                ("keep-awake", "small"),
                ("power-mode", "small"),
                ("night-light", "small"),
                ("display", "medium"),
                ("sound", "medium"),
                ("mobile-data", "medium"),
                ("do-not-disturb", "medium"),
                ("glass", "medium"),
                ("auto-brightness", "medium"),
                ("rotation-lock", "medium"),
                ("stream", "medium"),
            ]),
            visible_rows: 4,
            tint_tiles: true,
            top_row_glass: true,
            auto_brightness_placed: false,
            mobile_data_placed: false,
            airplane_mode_placed: false,
            custom_tiles: Vec::new(),
        }
    }
}

impl Group for ControlCenter {
    const NAME: &'static str = "control-center";
}

/// A custom Control Center tile, which runs commands.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Keys)]
#[serde(default, rename_all = "kebab-case")]
pub struct CustomTile {
    pub id: String,
    pub title: String,
    pub icon: String,
    /// "button" or "toggle".
    pub kind: String,
    pub command: String,
    /// What switches a toggle off.
    pub off_command: String,
    /// What tells whether a toggle is on: it is while this exits with 0,
    /// and the first line it prints shows under the title.
    pub check: String,
}
