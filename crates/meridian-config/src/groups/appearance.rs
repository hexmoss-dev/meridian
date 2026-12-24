use serde::{Deserialize, Serialize};

use super::Notifications;
use crate::{Choices, Group, Keys};

/// The desktop's wallpaper: a picture for each style, over colors.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Keys)]
#[serde(default, rename_all = "kebab-case")]
pub struct Wallpaper {
    /// The picture shown, by its URI; empty for none, the colors alone.
    pub picture: String,
    /// The picture shown with the dark style, by its URI; empty for the
    /// same as the light style's.
    pub dark_picture: String,
    /// How a picture is laid on a display.
    pub placement: Placement,
    /// What shows around a picture that does not cover a display, or in
    /// place of one, as "#rrggbb".
    pub color: String,
    /// Where the colors are shaded, the color this one meets.
    pub second_color: String,
    pub shading: Shading,
}

impl Wallpaper {
    /// Shows `light` with the light style and `dark` with the dark one; a
    /// picture shown where none was laid is laid zoomed.
    pub fn show(&mut self, light: &str, dark: &str) {
        light.clone_into(&mut self.picture);
        dark.clone_into(&mut self.dark_picture);
        if !light.is_empty() && self.placement == Placement::None {
            self.placement = Placement::Zoomed;
        }
    }
}

impl Default for Wallpaper {
    fn default() -> Self {
        Self {
            picture: String::new(),
            dark_picture: String::new(),
            placement: Placement::Zoomed,
            color: "#0d5c63".to_owned(),
            second_color: "#2e8b93".to_owned(),
            shading: Shading::Solid,
        }
    }
}

impl Group for Wallpaper {
    const NAME: &'static str = "wallpaper";
}

/// How a wallpaper's picture is laid on a display.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Choices)]
#[serde(rename_all = "kebab-case")]
pub enum Placement {
    /// Not shown.
    None,
    /// Repeated from the top left.
    Tiled,
    /// At its own size, in the middle.
    Centered,
    /// As large as fits whole.
    Scaled,
    /// Filling the display, out of proportion.
    Stretched,
    /// Filling the display, cropped.
    Zoomed,
    /// Filling the whole layout, cropped, each display showing its part.
    Spanned,
}

/// How a wallpaper's colors meet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Choices)]
#[serde(rename_all = "kebab-case")]
pub enum Shading {
    /// The first color alone.
    Solid,
    /// From the first color on the left to the second on the right.
    Horizontal,
    /// From the first color at the top to the second at the bottom.
    Vertical,
}

/// The fonts text is set in, each a description as "Sans 11": families,
/// styles and a size in points, and how glyphs are drawn.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Keys)]
#[serde(default, rename_all = "kebab-case")]
pub struct Fonts {
    /// Apps' and the desktop's own text.
    pub interface: String,
    /// What documents are read in.
    pub document: String,
    pub monospace: String,
    /// Windows' titles; empty for the interface font in bold.
    pub titlebar: String,
    /// How far glyphs are fitted to the pixels.
    pub hinting: Hinting,
    pub antialiasing: Antialiasing,
    /// How much larger than chosen all text is, from 0.5 to 3.
    #[key(range = Self::TEXT_SCALING)]
    pub text_scaling: f64,
}

impl Fonts {
    pub const TEXT_SCALING: std::ops::RangeInclusive<f64> = 0.5..=3.0;
}

impl Default for Fonts {
    fn default() -> Self {
        Self {
            interface: "Manrope, Roboto 11".to_owned(),
            document: "Sans 11".to_owned(),
            monospace: "Monospace 11".to_owned(),
            titlebar: String::new(),
            hinting: Hinting::Slight,
            antialiasing: Antialiasing::Grayscale,
            text_scaling: 1.0,
        }
    }
}

impl Group for Fonts {
    const NAME: &'static str = "fonts";
}

/// How far glyphs are fitted to the pixel grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Choices)]
#[serde(rename_all = "kebab-case")]
pub enum Hinting {
    None,
    Slight,
    Medium,
    Full,
}

impl Hinting {
    /// As toolkits name it.
    pub fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Slight => "slight",
            Self::Medium => "medium",
            Self::Full => "full",
        }
    }
}

/// How the edges of glyphs are smoothed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Choices)]
#[serde(rename_all = "kebab-case")]
pub enum Antialiasing {
    None,
    Grayscale,
    /// By the display's red, green and blue apart.
    Subpixel,
}

/// The themes of apps, icons and the pointer, each by its folder's name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Keys)]
#[serde(default, rename_all = "kebab-case")]
pub struct Themes {
    /// GTK 3 apps' theme. One with a dark variant of its own, its name
    /// with "-dark" after it, shows that with the dark style.
    pub gtk: String,
    pub icons: String,
    /// The pointer's.
    pub cursor: String,
    /// The pointer's with the dark style; empty for the same as with the
    /// light one.
    pub dark_cursor: String,
    /// How large the pointer is, in logical pixels.
    pub cursor_size: u32,
}

impl Themes {
    /// The pointer's theme with the dark style or the light one.
    pub fn cursor_of(&self, dark: bool) -> &str {
        if dark && !self.dark_cursor.is_empty() {
            &self.dark_cursor
        } else {
            &self.cursor
        }
    }
}

impl Default for Themes {
    fn default() -> Self {
        Self {
            gtk: "Adwaita".to_owned(),
            icons: "Meridian".to_owned(),
            cursor: "Meridian".to_owned(),
            dark_cursor: String::new(),
            cursor_size: 24,
        }
    }
}

impl Group for Themes {
    const NAME: &'static str = "themes";
}

/// The border round windows with round corners: floating ones, and tiled
/// and maximized ones while window gaps are on. Fullscreen and square
/// windows get none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Keys)]
#[serde(default, rename_all = "kebab-case")]
pub struct WindowBorders {
    pub enabled: bool,
    /// A neutral border that follows the style, the same on every window;
    /// off, `focused` and `others` color it.
    pub default_colors: bool,
    /// In pixels, from 1 to 4. Tiled and maximized windows are made
    /// smaller by it, for the border to fit their place.
    #[key(range = Self::WIDTH)]
    pub width: u32,
    pub focused: BorderGradient,
    /// Every window's but the focused one.
    pub others: BorderGradient,
}

impl WindowBorders {
    pub const WIDTH: std::ops::RangeInclusive<u32> = 1..=4;
}

impl Default for WindowBorders {
    fn default() -> Self {
        Self {
            enabled: true,
            default_colors: true,
            width: 1,
            focused: BorderGradient {
                start: "#3584e4".to_owned(),
                end: "#9141ac".to_owned(),
                angle: 45,
            },
            others: BorderGradient::default(),
        }
    }
}

impl Group for WindowBorders {
    const NAME: &'static str = "window-borders";
}

/// A gradient from `start` to `end`, each `#rrggbb`, at `angle` degrees: 0
/// runs left to right, 90 top to bottom. The same color twice is a plain
/// border.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Keys)]
#[serde(default)]
pub struct BorderGradient {
    pub start: String,
    pub end: String,
    pub angle: u32,
}

impl Default for BorderGradient {
    fn default() -> Self {
        Self {
            start: "#77767b".to_owned(),
            end: "#77767b".to_owned(),
            angle: 0,
        }
    }
}

/// How the desktop moves.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Keys)]
#[serde(default, rename_all = "kebab-case")]
pub struct Motion {
    /// Windows open, close and change size with short animations, as the
    /// dock, the top bar and its menus come and go.
    pub animations: bool,
    /// A multiple of the animations' usual speed, from 0.25 to 4.
    #[key(range = Self::SPEED)]
    pub speed: f64,
    pub minimize_effect: MinimizeEffect,
    /// Less motion: windows stay where they are, and only fade. Apps are
    /// told the same.
    pub reduced_motion: bool,
}

impl Motion {
    pub const SPEED: std::ops::RangeInclusive<f64> = 0.25..=4.0;
}

impl Default for Motion {
    fn default() -> Self {
        Self {
            animations: true,
            speed: 1.0,
            minimize_effect: MinimizeEffect::Scale,
            reduced_motion: false,
        }
    }
}

impl Group for Motion {
    const NAME: &'static str = "motion";
}

/// How a window goes into its dock icon and comes back.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Choices)]
#[serde(rename_all = "kebab-case")]
pub enum MinimizeEffect {
    /// Shrunk into it.
    #[default]
    Scale,
    /// Bent down into it, as through a funnel, when the icon is below.
    MagicLamp,
}

/// The glass of the dock, the top bar, the menus, the shell's cards, and
/// toolkit apps.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Keys)]
#[serde(default, rename_all = "kebab-case")]
pub struct Glass {
    /// What is behind shows through them blurred; otherwise they are
    /// solid.
    pub enabled: bool,
    /// Floating controls, scrolled headers, wide sidebars, drawers, popovers,
    /// and interactive drag lenses inside toolkit apps use glass while glass
    /// is enabled.
    pub apps: bool,
    /// Renders app glass only on the focused window to reduce GPU and memory
    /// usage on slower devices.
    pub apps_active_only: bool,
    /// From 0, frosted, to 1, clear: app glass blurs what is behind less and
    /// tapers its fill so more shows through.
    #[key(range = 0.0..=1.0)]
    pub apps_clarity: f64,
    /// From 0, straight through, to 1: how far app glass bends what is behind
    /// it along its edges, 0.5 as far as a convex glass edge would.
    #[key(range = 0.0..=1.0)]
    pub apps_refraction: f64,
    /// From 0, frosted, to 1, clear: shell glass blurs what is behind less and
    /// tapers its fill so more shows through.
    #[key(range = 0.0..=1.0)]
    pub clarity: f64,
    /// From 0, straight through, to 1: how far glass bends what is behind
    /// it along its edges, 0.5 as far as a convex glass edge would.
    #[key(range = 0.0..=1.0)]
    pub refraction: f64,
    /// The edges show what lies just outside the glass, compressed into
    /// them; otherwise what lies further in, pulled smoothly across the bevel.
    pub refraction_outward: bool,
    /// Mixes the accent color slightly into shell, compositor, and app glass
    /// fills; text stays neutral while optical rims tint from the backdrop.
    pub tint: bool,
    /// From 0, just seen, to 1, the most glass is tinted, which is still
    /// slight.
    #[key(range = 0.0..=1.0)]
    pub tint_strength: f64,
}

impl Default for Glass {
    fn default() -> Self {
        Self {
            enabled: true,
            apps: true,
            apps_active_only: false,
            apps_clarity: 0.25,
            apps_refraction: 0.25,
            clarity: 0.25,
            refraction: 0.25,
            refraction_outward: false,
            tint: false,
            tint_strength: 0.25,
        }
    }
}

impl Group for Glass {
    const NAME: &'static str = "glass";
}

/// The plain surfaces apps are drawn on, and the shell's while it has no
/// glass: windows, their sidebars, cards and menus.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Keys)]
#[serde(default, rename_all = "kebab-case")]
pub struct Surfaces {
    /// They are mixed slightly with the accent color; text and lines are
    /// left as they are.
    pub tint: bool,
    /// From 0, just seen, to 1, the most surfaces are tinted, which is
    /// still slight.
    #[key(range = 0.0..=1.0)]
    pub tint_strength: f64,
    /// Floating elements and boxed cards cast a soft shadow; off keeps
    /// every part flat.
    pub shadows: bool,
}

impl Default for Surfaces {
    fn default() -> Self {
        Self {
            tint: true,
            tint_strength: 0.25,
            shadows: false,
        }
    }
}

impl Group for Surfaces {
    const NAME: &'static str = "surfaces";
}

/// The style apps and the desktop are drawn in, and its accent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Keys)]
#[serde(default, rename_all = "kebab-case")]
pub struct Appearance {
    pub style: Style,
    /// The dark style turns on each day at `dark_style_from` and back to
    /// the light one at `dark_style_until`, both minutes after midnight;
    /// either can still be chosen by hand in between.
    pub dark_style_scheduled: bool,
    #[key(range = 0..=Notifications::LAST_MINUTE)]
    pub dark_style_from: u32,
    #[key(range = 0..=Notifications::LAST_MINUTE)]
    pub dark_style_until: u32,
    pub accent: Accent,
    /// The accent is taken from the wallpaper, a color for each style,
    /// in place of `accent`.
    pub accent_from_wallpaper: bool,
    /// Keeps solid shell surfaces (the dock, the top bar, and their menus)
    /// dark in the light style when glass is off; with glass on, shell glass
    /// adapts to what is behind it.
    pub shell_dark: bool,
    /// How round corners are: windows, every part in them and the shell's.
    pub corners: Corners,
    /// Corners are circular arcs, not curves easing into their sides.
    pub simple_corners: bool,
    /// Spacing and sizing tier for controls, rows, toolbars, and menus.
    pub density: Density,
    /// How submenus open: cascading popups beside the parent or slide-in pages.
    pub submenus: Submenus,
    /// Window titlebar buttons use red, yellow, and green fills for close,
    /// minimize, and maximize; off keeps neutral circles.
    pub colored_window_buttons: bool,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            style: Style::Light,
            dark_style_scheduled: false,
            dark_style_from: 20 * 60,
            dark_style_until: 7 * 60,
            accent: Accent::Teal,
            accent_from_wallpaper: false,
            shell_dark: false,
            corners: Corners::Large,
            simple_corners: false,
            density: Density::Default,
            submenus: Submenus::Cascading,
            colored_window_buttons: false,
        }
    }
}

impl Group for Appearance {
    const NAME: &'static str = "appearance";
}

/// Corner shape for toolkit apps running under another compositor, where
/// the Settings portal does not serve `org.hexmoss.meridian.appearance`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Keys)]
#[serde(default, rename_all = "kebab-case")]
pub struct StandaloneAppearance {
    /// How round corners are: windows and every part in them.
    pub corners: Corners,
    /// Corners are circular arcs, not curves easing into their sides.
    pub simple_corners: bool,
}

impl Default for StandaloneAppearance {
    fn default() -> Self {
        Self {
            corners: Corners::Default,
            simple_corners: true,
        }
    }
}

impl Group for StandaloneAppearance {
    const NAME: &'static str = "standalone-appearance";
}

/// How round corners are, each step a share of the radii parts are drawn
/// with by default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Choices)]
#[serde(rename_all = "kebab-case")]
pub enum Corners {
    None,
    Small,
    #[default]
    Default,
    Large,
    Largest,
}

impl Corners {
    pub const ALL: [Self; 5] = [
        Self::None,
        Self::Small,
        Self::Default,
        Self::Large,
        Self::Largest,
    ];

    /// As its settings name it.
    pub fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Small => "small",
            Self::Default => "default",
            Self::Large => "large",
            Self::Largest => "largest",
        }
    }

    /// What every radius is multiplied by.
    pub fn scale(self) -> f32 {
        match self {
            Self::None => 0.0,
            Self::Small => 0.5,
            Self::Default => 1.0,
            Self::Large => 1.5,
            Self::Largest => 2.0,
        }
    }
}

/// Static spacing and control sizing tier across apps and shell surfaces.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Choices)]
#[serde(rename_all = "kebab-case")]
pub enum Density {
    Compact,
    #[default]
    Default,
    Comfortable,
}

impl Density {
    pub const ALL: [Self; 3] = [Self::Compact, Self::Default, Self::Comfortable];

    /// As its settings name it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Compact => "compact",
            Self::Default => "default",
            Self::Comfortable => "comfortable",
        }
    }
}

/// How submenus open inside menus.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Choices)]
#[serde(rename_all = "kebab-case")]
pub enum Submenus {
    #[default]
    Cascading,
    Inline,
}

impl Submenus {
    pub const ALL: [Self; 2] = [Self::Cascading, Self::Inline];

    /// As its settings name it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Cascading => "cascading",
            Self::Inline => "inline",
        }
    }
}

/// The light style or the dark one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Choices)]
#[serde(rename_all = "kebab-case")]
pub enum Style {
    #[default]
    Light,
    Dark,
}

/// One of the named accents.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Choices)]
#[serde(rename_all = "kebab-case")]
pub enum Accent {
    #[default]
    Teal,
    Blue,
    Violet,
    Pink,
    Orange,
    Amber,
    Green,
    Slate,
}

impl Accent {
    pub const ALL: [Self; 8] = [
        Self::Teal,
        Self::Blue,
        Self::Violet,
        Self::Pink,
        Self::Orange,
        Self::Amber,
        Self::Green,
        Self::Slate,
    ];

    /// As its settings name it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Teal => "teal",
            Self::Blue => "blue",
            Self::Violet => "violet",
            Self::Pink => "pink",
            Self::Orange => "orange",
            Self::Amber => "amber",
            Self::Green => "green",
            Self::Slate => "slate",
        }
    }

    /// The accent of that name, if there is one.
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|accent| accent.name() == name)
    }
}

/// The accents the shell took from the wallpaper, as `#rrggbb`: one for
/// the light style and one for the dark, each empty where the picture has
/// next to no color or there is none.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Keys)]
#[serde(default, rename_all = "kebab-case")]
pub struct WallpaperAccent {
    pub light: String,
    pub dark: String,
}

impl Group for WallpaperAccent {
    const NAME: &'static str = "wallpaper-accent";
    const STATE: bool = true;
}
