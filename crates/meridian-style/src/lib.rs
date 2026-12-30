//! Meridian's look as typed values, one set for each style: the cards,
//! controls, shadows and glass, and the named colors that parts
//! are drawn in, in the session's accent. The compositor and every
//! component take theirs from here.
//!
//! By default, [`Choices::default`] matches a Meridian session: light style,
//! teal accent, `1.5` (`Large`) continuous corners, app glass enabled at
//! `0.25` clarity, neutral untinted glass (`glass_tint = 0.0`), accent-tinted
//! surfaces at `0.25` strength, neutral window buttons, and surface shadows
//! off. Under another
//! compositor where the Settings portal does not serve
//! `org.hexmoss.meridian.appearance`, `Session::portal` and
//! `Session::portal_session` (with the `settings` feature) default to `1.0`
//! (`Default`) circular corners and read optional
//! `$XDG_CONFIG_HOME/meridian/standalone-appearance.toml` (falling back to
//! `~/.config/meridian/standalone-appearance.toml`).
//!
//! Colors are sRGB with straight alpha, each channel from 0 to 1, as the
//! canvas takes them.

mod density;
mod glass;
#[cfg(feature = "settings")]
mod settings;
mod shadows;

pub use density::{Density, DensityMetrics};
#[cfg(test)]
use glass::within_glass;
pub use glass::{
    BackdropPolarity, CrystalControl, DARK_GLASS_INK, GLASS_DARK_INK_THRESHOLD,
    GLASS_LIGHT_INK_THRESHOLD, Glass, Inset, LIGHT_GLASS_INK, Lens, PolarityChange, SWITCH_SETTLE,
    Tier, glass_polarity,
};
pub use meridian_motion::MotionStyle;
#[cfg(feature = "settings")]
pub use settings::{Rendering, Session, choices};
use shadows::shadow;
pub use shadows::{Shadow, ShadowLayer, Shadows, SurfaceRim, WindowRim, WindowShadow};

pub type Color = [f32; 4];

/// WCAG relative-luminance contrast ratio between two sRGB colors.
#[must_use]
pub fn contrast_ratio(a: Color, b: Color) -> f32 {
    meridian_accent::contrast_ratio([a[0], a[1], a[2]], [b[0], b[1], b[2]])
}

const fn rgb(color: u32, alpha: f32) -> Color {
    [
        channel(color >> 16),
        channel(color >> 8),
        channel(color),
        alpha,
    ]
}

const fn channel(color: u32) -> f32 {
    (color & 0xff) as f32 / 255.0
}

/// What an avatar with no picture is painted in: shading straight down
/// from `top` to `bottom`, its initials or figure in `ink`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Avatar {
    pub top: Color,
    pub bottom: Color,
    pub ink: Color,
}

const fn avatar(top: u32, bottom: u32, ink: u32) -> Avatar {
    Avatar {
        top: rgb(top, 1.0),
        bottom: rgb(bottom, 1.0),
        ink: rgb(ink, 1.0),
    }
}

/// The avatars' colors, in either scheme; a name picks one of them.
pub const AVATARS: [Avatar; 14] = [
    avatar(0x83b6ec, 0x337fdc, 0xcfe1f5),
    avatar(0x7ad9f1, 0x0f9ac8, 0xcaeaf2),
    avatar(0x8de6b1, 0x29ae74, 0xcef8d8),
    avatar(0xb5e98a, 0x6ab85b, 0xe6f9d7),
    avatar(0xf8e359, 0xd29d09, 0xf9f4e1),
    avatar(0xffcb62, 0xd68400, 0xffead1),
    avatar(0xffa95a, 0xed5b00, 0xffe5c5),
    avatar(0xf78773, 0xe62d42, 0xf8d2ce),
    avatar(0xe973ab, 0xe33b6a, 0xfac7de),
    avatar(0xcb78d4, 0x9945b5, 0xe7c2e8),
    avatar(0x9e91e8, 0x7a59ca, 0xd5d2f5),
    avatar(0xe3cf9c, 0xb08952, 0xf2eade),
    avatar(0xbe916d, 0x785336, 0xe5d6ca),
    avatar(0xc0bfbc, 0x6e6d71, 0xd8d7d3),
];

const WHITE: Color = [1.0; 4];

/// The flat color behind the login screen and the lock, and behind the
/// overview's cards without glass.
pub const LOGIN_BACKDROP: Color = rgb(0x1a1b1e, 1.0);

/// How much of its color text that matters less is drawn in.
pub const DIM: f32 = 0.62;
/// How much of the text's color a hairline is, between groups and round
/// a card or an overlay.
pub const LINE: f32 = 0.1;
/// How faint what cannot be used is.
pub const DISABLED: f32 = 0.5;

const fn black(alpha: f32) -> Color {
    [0.0, 0.0, 0.0, alpha]
}

const fn white(alpha: f32) -> Color {
    [1.0, 1.0, 1.0, alpha]
}

/// `color` at `alpha` of its own, as CSS's `alpha()`.
pub const fn alpha(color: Color, alpha: f32) -> Color {
    [color[0], color[1], color[2], color[3] * alpha]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Scheme {
    #[default]
    Light,
    Dark,
}

/// What the session's settings choose the look by.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Choices {
    pub scheme: Scheme,
    /// `0xRRGGBB`.
    pub accent: u32,
    /// Whether parts are glass, where the compositor draws it.
    pub glass: bool,
    /// Whether toolkit apps draw glass on floating controls, scrolled headers,
    /// wide sidebars, drawers, popovers, and interactive drag lenses while
    /// `glass` is on.
    pub glass_apps: bool,
    /// Whether app glass renders only on the focused window to reduce GPU and
    /// memory usage on slower devices.
    pub glass_apps_active_only: bool,
    /// Whether it is an app's: shell glass is off, with what floats over its
    /// pages in its sidebar's shade when glass is disabled.
    pub app: bool,
    /// How far glass' tints are mixed with the accent, 0 for not at all.
    pub glass_tint: f32,
    /// How far plain surfaces are mixed with the accent, 0 for not at
    /// all: windows, sidebars, cards and menus, whether or not there is
    /// glass.
    pub surface_tint: f32,
    /// How clear glass is, from 0, frosted, to 1, as clear as keeps what is
    /// over it readable.
    pub glass_clarity: f32,
    /// How clear app glass is, from 0, frosted, to 1, as clear as keeps what
    /// is over it readable.
    pub glass_apps_clarity: f32,
    /// Whether the shell stays in the dark style whichever the session's
    /// is.
    pub shell_dark: bool,
    /// What every radius is multiplied by, 1 for the radii parts are made
    /// with.
    pub corner_scale: f32,
    /// Corners are circular arcs, not continuous curves.
    pub simple_corners: bool,
    /// Whether floating elements and boxed cards cast a soft shadow.
    pub shadows: bool,
    /// Static spacing and control sizing tier.
    pub density: Density,
    /// Whether submenus slide in inside the same menu card instead of cascading.
    pub inline_submenus: bool,
    /// Whether window titlebar buttons use red, yellow, and green fills
    /// (`true`) or neutral circles (`false`).
    pub colored_window_buttons: bool,
    /// Desktop-wide spring and spatial choreography preset.
    pub motion_style: MotionStyle,
}

impl Choices {
    /// The choices the shell's parts are drawn in: these, dark while
    /// `shell_dark` is set.
    #[must_use]
    pub fn for_shell(self) -> Self {
        Self {
            scheme: if self.shell_dark {
                Scheme::Dark
            } else {
                self.scheme
            },
            ..self
        }
    }

    /// The login screen's choices, and its on-screen keys': dark, in its
    /// accent, slate, for everyone, whatever the user it runs as asks for.
    #[must_use]
    pub fn for_login_screen(self) -> Self {
        Self {
            scheme: Scheme::Dark,
            accent: meridian_accent::named("slate"),
            corner_scale: 1.0,
            simple_corners: false,
            density: Density::Default,
            inline_submenus: false,
            colored_window_buttons: false,
            ..self
        }
    }
}

impl Default for Choices {
    fn default() -> Self {
        Self {
            scheme: Scheme::Light,
            accent: meridian_accent::NAMED[0].color,
            glass: true,
            glass_apps: true,
            glass_apps_active_only: false,
            app: false,
            glass_tint: 0.0,
            surface_tint: meridian_accent::surface_tint(0.25),
            glass_clarity: 0.25,
            glass_apps_clarity: 0.25,
            shell_dark: false,
            corner_scale: 1.5,
            simple_corners: false,
            shadows: false,
            density: Density::Default,
            inline_submenus: false,
            colored_window_buttons: true,
            motion_style: MotionStyle::DepthPeel,
        }
    }
}

/// A card without glass.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Card {
    pub background: Color,
    pub foreground: Color,
    /// Drawn inside it all round, 1 pixel wide.
    pub rim: Color,
}

/// Rows boxed together as one card without glass, a line between each.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct List {
    pub background: Color,
    pub foreground: Color,
    pub separator: Color,
    pub shadow: Shadow,
}

/// What covers all of the screen without glass: the app grid, the overview.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Backdrop {
    pub background: Color,
    /// Under text right on it, in the dark style.
    pub text_shadow: Option<Shadow>,
}

/// How far along each side a continuous corner bends, as a share of the
/// radius of the circular corner it stands for, as the renderer draws it.
pub const CONTINUOUS: f32 = 1.4;

/// How round a window's corners are, in logical pixels.
pub const WINDOW_RADIUS: f32 = 15.0;

/// Default corner radius of a control `side` logical pixels across its
/// shorter side: a continuous squircle at Default that reaches full squircle
/// span at Large and Largest (or half the shorter side under Simple Corners).
pub const fn control_radius(side: f32) -> f32 {
    side * 0.265
}

/// The window's own buttons, alike in apps' toolbars and on the frames
/// Meridian draws: small circles in a row, each showing its symbol dimly
/// until the pointer is over it.
pub mod window_buttons {
    use super::{Color, rgb};

    /// A button: this wide, its symbol this large, and this far from the
    /// next.
    pub const CIRCLE: f32 = 14.0;
    pub const SYMBOL: f32 = 8.0;
    pub const SPACING: f32 = 9.0;
    /// How far past a button's edge it takes the pointer and presses:
    /// half the room to the next across, and enough down for a row this
    /// tall.
    pub const REACH_ACROSS: f32 = SPACING / 2.0;
    pub const ROW: f32 = 28.0;
    /// The symbol, as shares of the window's own color: at rest, and at
    /// rest in a window without the focus; whole under the pointer. The
    /// circle and the line round it, as shares of the symbol's.
    pub const AT_REST: f32 = 0.55;
    pub const UNFOCUSED: f32 = 0.3;
    pub const FILL: f32 = 0.2;
    pub const RIM: f32 = 0.15;

    /// Colors for one window control button in colored mode: its fill at rest
    /// and while pressed, its 1 px darkening edge rim, and its symbol ink at
    /// rest and under the pointer or pressed.
    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct ButtonColors {
        pub fill: Color,
        pub pressed: Color,
        pub rim: Color,
        pub ink_rest: Color,
        pub ink_hover: Color,
    }

    pub const CLOSE: ButtonColors = ButtonColors {
        fill: rgb(0xff5f57, 1.0),
        pressed: rgb(0xe0443e, 1.0),
        rim: rgb(0xb8251e, 0.45),
        ink_rest: rgb(0x4d0000, 0.52),
        ink_hover: rgb(0x4d0000, 0.90),
    };

    pub const MINIMIZE: ButtonColors = ButtonColors {
        fill: rgb(0xfebc2e, 1.0),
        pressed: rgb(0xe09f18, 1.0),
        rim: rgb(0xb87b06, 0.45),
        ink_rest: rgb(0x5a2d00, 0.52),
        ink_hover: rgb(0x5a2d00, 0.90),
    };

    pub const MAXIMIZE: ButtonColors = ButtonColors {
        fill: rgb(0x28c840, 1.0),
        pressed: rgb(0x1da933, 1.0),
        rim: rgb(0x128624, 0.45),
        ink_rest: rgb(0x003d0a, 0.52),
        ink_hover: rgb(0x003d0a, 0.90),
    };
}

/// One of the named colors: a fill, what goes on it, the color as it
/// stands on its own for text and symbols, the fill of a button white
/// text reads on, and a soft tint behind what is picked.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Signal {
    pub background: Color,
    pub foreground: Color,
    pub color: Color,
    pub button: Color,
    pub soft: Color,
}

impl Signal {
    fn new(fill: u32, foreground: Color, scheme: Scheme, (light, dark): (f32, f32)) -> Self {
        let lightness = meridian_accent::lightness(fill);
        let (standing, soft) = match scheme {
            Scheme::Light => (lightness.min(light), 0.14),
            Scheme::Dark => (dark, 0.24),
        };
        Self {
            background: rgb(fill, 1.0),
            foreground,
            color: rgb(meridian_accent::at_lightness(fill, standing), 1.0),
            button: rgb(meridian_accent::under_white(fill, 4.5), 1.0),
            soft: rgb(fill, soft),
        }
    }
}

/// The System Monitor's readings, each in a color of its own.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Readings {
    pub cpu: Color,
    pub memory: Color,
    pub gpu: Color,
    pub vram: Color,
    pub temperature: Color,
    pub network: Color,
}

impl Readings {
    pub const LIGHT: Self = Self {
        cpu: rgb(0x1c71d8, 1.0),
        memory: rgb(0x9141ac, 1.0),
        gpu: rgb(0x26a269, 1.0),
        vram: rgb(0x2190a4, 1.0),
        temperature: rgb(0xe66100, 1.0),
        network: rgb(0xc88800, 1.0),
    };
    /// The dark style's, which the dock's always dark tile takes too.
    pub const DARK: Self = Self {
        cpu: rgb(0x62a0ea, 1.0),
        memory: rgb(0xdc8add, 1.0),
        gpu: rgb(0x57e389, 1.0),
        vram: rgb(0x5bc8af, 1.0),
        temperature: rgb(0xffa348, 1.0),
        network: rgb(0xf9f06b, 1.0),
    };
}

/// How much of the color drawn on a control its fill is, at rest, under
/// the pointer and pressed, as CSS's `alpha(currentColor, …)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shades {
    pub fill: f32,
    pub hover: f32,
    pub pressed: f32,
}

/// How a tile that is on or a part of it looks: its fill at rest, under the
/// pointer and pressed, and its rim.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TileOn {
    pub fill: Color,
    pub hover: Color,
    pub pressed: Color,
    pub rim: Color,
}

/// Meridian's look in one style and accent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Style {
    pub scheme: Scheme,
    /// Whether parts are glass, where the compositor draws it.
    pub glass: bool,
    /// A part raised from the window's ground.
    pub card: Card,
    /// A window's ground, which a dialog's body shares.
    pub dialog: Card,
    /// A window's sidebar, a shade apart from its ground, its rim the line
    /// along its side.
    pub sidebar: Card,
    /// What opens over the rest, opaque: dialogs, and in the shell what
    /// floats as well.
    pub overlay: Card,
    /// What floats over the rest without glass: menus, popovers, tooltips
    /// and toasts; in an app as its toolbar's pills, in the sidebar's
    /// shade, in the shell as an overlay.
    pub floating: Card,
    /// The raised thumb marking where one is among a segmented control's
    /// choices.
    pub thumb: Color,
    pub list: List,
    pub backdrop: Backdrop,
    pub shadows: Shadows,
    pub accent: Signal,
    pub destructive: Signal,
    pub success: Signal,
    pub warning: Signal,
    pub error: Signal,
    pub readings: Readings,
    /// What every radius is multiplied by.
    pub corner_scale: f32,
    /// Corners are circular arcs, not continuous curves.
    pub simple_corners: bool,
    /// Whether floating elements and boxed cards cast a soft shadow.
    pub shadows_enabled: bool,
    /// Static spacing and control sizing tier.
    pub density: Density,
    /// Whether submenus slide in inside the same menu card instead of cascading.
    pub inline_submenus: bool,
    /// Whether window titlebar buttons use red, yellow, and green fills
    /// (`true`) or neutral circles (`false`).
    pub colored_window_buttons: bool,
    /// Whether app glass renders only on the focused window.
    pub glass_apps_active_only: bool,
    /// Desktop-wide spring and spatial choreography preset.
    pub motion_style: MotionStyle,
    accent_rgb: u32,
    glass_apps: bool,
    glass_dark_ink: Option<bool>,
    glass_accent: Signal,
    glass_clarity: f32,
    glass_apps_clarity: f32,
    glass_tint: f32,
}

static STATUS_SIGNALS_DARK: std::sync::OnceLock<(Signal, Signal, Signal)> =
    std::sync::OnceLock::new();
static STATUS_SIGNALS_LIGHT: std::sync::OnceLock<(Signal, Signal, Signal)> =
    std::sync::OnceLock::new();
static GLASS_STATUS_SIGNALS_DARK: std::sync::OnceLock<(Signal, Signal, Signal)> =
    std::sync::OnceLock::new();
static GLASS_STATUS_SIGNALS_LIGHT: std::sync::OnceLock<(Signal, Signal, Signal)> =
    std::sync::OnceLock::new();

// How light a color standing alone is at most in the light style,
// and how light in the dark one: the accent's a little darker, to
// read on its own soft tint and on the sidebar.
const ACCENT_INK: (f32, f32) = (0.45, 0.85);
const SIGNAL_INK: (f32, f32) = (0.5, 0.78);
// Oklab lightness bounds for semantic ink over translucent glass so colored
// text meets >= 4.5:1 across the full protected glass luminance window.
const GLASS_INK: (f32, f32) = (0.33, 0.92);

pub(crate) const fn status_danger_rgb(scheme: Scheme) -> u32 {
    match scheme {
        Scheme::Dark => 0xd73431,
        Scheme::Light => 0xd6362f,
    }
}

pub(crate) fn accent_signal(accent: u32, scheme: Scheme) -> Signal {
    Signal {
        foreground: meridian_accent::foreground_rgba(accent),
        ..Signal::new(accent, WHITE, scheme, ACCENT_INK)
    }
}

pub(crate) fn glass_accent_signal(accent: u32, scheme: Scheme) -> Signal {
    Signal {
        foreground: meridian_accent::foreground_rgba(accent),
        ..Signal::new(accent, WHITE, scheme, GLASS_INK)
    }
}

pub(crate) fn status_signals(scheme: Scheme) -> (Signal, Signal, Signal) {
    let cache = match scheme {
        Scheme::Dark => &STATUS_SIGNALS_DARK,
        Scheme::Light => &STATUS_SIGNALS_LIGHT,
    };
    *cache.get_or_init(|| status_signals_with(scheme, SIGNAL_INK))
}

pub(crate) fn glass_status_signals(scheme: Scheme) -> (Signal, Signal, Signal) {
    let cache = match scheme {
        Scheme::Dark => &GLASS_STATUS_SIGNALS_DARK,
        Scheme::Light => &GLASS_STATUS_SIGNALS_LIGHT,
    };
    *cache.get_or_init(|| status_signals_with(scheme, GLASS_INK))
}

fn status_signals_with(scheme: Scheme, ink: (f32, f32)) -> (Signal, Signal, Signal) {
    let (green, yellow) = match scheme {
        Scheme::Dark => (0x26a269, 0xcd9309),
        Scheme::Light => (0x2ec27e, 0xe5a50a),
    };
    (
        Signal::new(status_danger_rgb(scheme), WHITE, scheme, ink),
        Signal::new(green, WHITE, scheme, ink),
        Signal::new(yellow, black(0.8), scheme, ink),
    )
}

const NEUTRAL_SURFACE_HUE: f64 = 263.0;

fn oklab_rgb(lightness: f32, a: f32, b: f32) -> Color {
    let [red, green, blue] =
        meridian_accent::oklab_to_srgb([f64::from(lightness), f64::from(a), f64::from(b)]);
    let byte = |channel: f64| (channel.clamp(0.0, 1.0) * 255.0).round() as f32 / 255.0;
    [byte(red), byte(green), byte(blue), 1.0]
}

fn surface_palette(accent: u32, dark: bool, surface_tint: f32) -> (Color, [Color; 6]) {
    let max_tint = meridian_accent::surface_tint(1.0);
    let tint_scale = if surface_tint.is_finite() && surface_tint > 0.0 {
        (surface_tint / max_tint).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let [red, green, blue, _] = rgb(accent, 1.0);
    let (_, accent_chroma, accent_hue_deg) =
        meridian_accent::srgb_to_oklch([f64::from(red), f64::from(green), f64::from(blue)]);
    let accent_factor = if accent_chroma > 1e-4 {
        ((accent_chroma as f32) / 0.13).powf(0.55).min(1.0)
    } else {
        0.0
    };
    let weight = tint_scale * accent_factor;
    let neutral_rad = NEUTRAL_SURFACE_HUE.to_radians();
    let (neutral_sin, neutral_cos) = (neutral_rad.sin() as f32, neutral_rad.cos() as f32);
    let accent_rad = accent_hue_deg.to_radians();
    let (accent_sin, accent_cos) = (accent_rad.sin() as f32, accent_rad.cos() as f32);
    let tone = |lightness: f32, lift: f32, neutral_chroma: f32, max_chroma: f32| {
        let a = neutral_chroma * neutral_cos * (1.0 - weight) + max_chroma * accent_cos * weight;
        let b = neutral_chroma * neutral_sin * (1.0 - weight) + max_chroma * accent_sin * weight;
        oklab_rgb(lightness + lift * weight, a, b)
    };
    if dark {
        let ink = tone(0.966, 0.0, 0.0020, 0.006);
        let surfaces = [
            tone(0.208, 0.024, 0.0036, 0.025),
            tone(0.238, 0.022, 0.0040, 0.028),
            tone(0.238, 0.022, 0.0040, 0.028),
            tone(0.273, 0.020, 0.0040, 0.029),
            tone(0.309, 0.018, 0.0040, 0.029),
            tone(0.355, 0.016, 0.0042, 0.030),
        ];
        (ink, surfaces)
    } else {
        let ink = tone(0.199, 0.0, 0.0040, 0.012);
        let elevated = if weight == 0.0 {
            WHITE
        } else {
            rgb(
                meridian_accent::grey(accent, 1.0 - 0.004 * weight, 0.004 * weight),
                1.0,
            )
        };
        let surfaces = [
            tone(0.976, -0.012, 0.0020, 0.017),
            tone(0.950, -0.014, 0.0030, 0.022),
            tone(0.963, -0.013, 0.0025, 0.019),
            elevated,
            elevated,
            elevated,
        ];
        (ink, surfaces)
    }
}

impl Style {
    pub fn new(choices: Choices) -> Self {
        let (scheme, accent) = (choices.scheme, choices.accent);
        let dark = scheme == Scheme::Dark;
        let (ink, [ground, sidebar, list_bg, raised, overlay, thumb]) =
            surface_palette(accent, dark, choices.surface_tint);
        let surface = |background: Color| Card {
            background,
            foreground: ink,
            rim: alpha(ink, LINE),
        };
        let (destructive, success, warning) = status_signals(scheme);
        let app_glass = choices.app && choices.glass && choices.glass_apps;
        Self {
            scheme,
            glass: choices.glass && !choices.app,
            accent_rgb: accent,
            glass_apps: app_glass,
            glass_dark_ink: None,
            glass_accent: glass_accent_signal(accent, scheme),
            floating: surface(overlay),
            card: surface(raised),
            dialog: surface(ground),
            sidebar: surface(sidebar),
            overlay: surface(overlay),
            thumb,
            list: List {
                background: list_bg,
                foreground: ink,
                separator: alpha(ink, LINE),
                shadow: shadow(2.0, 8.0, black(if dark { 0.2 } else { 0.12 })),
            },
            backdrop: if dark {
                Backdrop {
                    background: rgb(0x111214, 1.0),
                    text_shadow: Some(shadow(1.0, 3.0, black(0.5))),
                }
            } else {
                Backdrop {
                    background: rgb(0xf8f9fb, 1.0),
                    text_shadow: None,
                }
            },
            shadows: Shadows {
                bar: Shadows::BAR,
                card: shadow(4.0, 16.0, black(0.2)),
                dialog: shadow(16.0, 48.0, black(0.3)),
            },
            accent: accent_signal(accent, scheme),
            destructive,
            success,
            warning,
            error: destructive,
            readings: if dark {
                Readings::DARK
            } else {
                Readings::LIGHT
            },
            glass_clarity: choices.glass_clarity.clamp(0.0, 1.0),
            glass_apps_clarity: choices.glass_apps_clarity.clamp(0.0, 1.0),
            glass_tint: choices.glass_tint,
            corner_scale: choices.corner_scale,
            simple_corners: choices.simple_corners,
            shadows_enabled: choices.shadows,
            density: choices.density,
            inline_submenus: choices.inline_submenus,
            colored_window_buttons: choices.colored_window_buttons,
            glass_apps_active_only: choices.glass_apps_active_only,
            motion_style: choices.motion_style,
        }
    }

    /// Control and row dimensions for this style's density tier.
    #[must_use]
    pub const fn metrics(&self) -> DensityMetrics {
        self.density.metrics()
    }

    /// A control's shades; one `on_glass`, set into glass and filled at
    /// rest, is filled lightly enough for the glass to show through.
    pub fn controls(&self, on_glass: bool) -> Shades {
        if on_glass {
            Shades {
                fill: 0.04,
                hover: 0.1,
                pressed: 0.16,
            }
        } else {
            match self.scheme {
                Scheme::Light => Shades {
                    fill: 0.06,
                    hover: 0.12,
                    pressed: 0.18,
                },
                Scheme::Dark => Shades {
                    fill: 0.09,
                    hover: 0.15,
                    pressed: 0.21,
                },
            }
        }
    }

    /// How much of its text's color a row under the pointer is filled
    /// with.
    pub fn row_hover(&self) -> f32 {
        0.06
    }

    /// The shades of a row in a card list that does something pressed.
    pub fn list_row(&self) -> Shades {
        Shades {
            fill: 0.0,
            hover: 0.04,
            pressed: 0.08,
        }
    }

    /// A switch's knob, a little darker than white in the dark style.
    pub fn knob(&self) -> Color {
        match self.scheme {
            Scheme::Light => WHITE,
            Scheme::Dark => rgb(0xd1d2d4, 1.0),
        }
    }

    const fn glass_polarity_scheme(&self) -> Scheme {
        if self.glass_dark_ink() {
            Scheme::Light
        } else {
            Scheme::Dark
        }
    }

    /// Accent signal tuned for WCAG AA contrast over the resolved glass polarity.
    #[must_use]
    pub const fn glass_accent(&self) -> Signal {
        self.glass_accent
    }

    /// Destructive and error signal tuned for WCAG AA contrast over the resolved glass polarity.
    #[must_use]
    pub fn glass_destructive(&self) -> Signal {
        glass_status_signals(self.glass_polarity_scheme()).0
    }

    /// Success signal tuned for WCAG AA contrast over the resolved glass polarity.
    #[must_use]
    pub fn glass_success(&self) -> Signal {
        glass_status_signals(self.glass_polarity_scheme()).1
    }

    /// Warning signal tuned for WCAG AA contrast over the resolved glass polarity.
    #[must_use]
    pub fn glass_warning(&self) -> Signal {
        glass_status_signals(self.glass_polarity_scheme()).2
    }

    /// Switch or slider knob fill tuned for the resolved glass ink polarity.
    #[must_use]
    pub const fn glass_knob(&self) -> Color {
        if self.glass_dark_ink() {
            WHITE
        } else {
            rgb(0xd1d2d4, 1.0)
        }
    }

    /// System Monitor reading colors tuned for the resolved glass ink polarity.
    #[must_use]
    pub const fn glass_readings(&self) -> Readings {
        if self.glass_dark_ink() {
            Readings::LIGHT
        } else {
            Readings::DARK
        }
    }

    /// How a tile that is on is tinted, keeping primary ink at WCAG AA contrast
    /// across the protected glass luminance window in either polarity.
    pub fn tile_on(&self) -> TileOn {
        let (rest, rim, accent) = if self.glass_dark_ink() {
            (0.32, black(0.1), self.accent.background)
        } else {
            (0.42, white(0.3), self.accent.button)
        };
        let shade = |more: f32| alpha(accent, rest + more);
        TileOn {
            fill: shade(0.0),
            hover: shade(0.08),
            pressed: shade(0.16),
            rim,
        }
    }

    /// What is on, lit on glass: how, and the color on it. A little of the
    /// glass shows through, little enough for what is on it to read over
    /// any backdrop.
    pub fn lit(&self) -> (TileOn, Color) {
        let on = if self.glass_dark_ink() {
            WHITE
        } else {
            rgb(0x18191b, 1.0)
        };
        let accent = self.glass_accent().color;
        let shade = |shown: f32| alpha(accent, shown);
        (
            TileOn {
                fill: shade(0.85),
                hover: shade(0.92),
                pressed: shade(1.0),
                rim: self.tile_on().rim,
            },
            on,
        )
    }

    /// What selected text is drawn over.
    pub fn selection(&self) -> Color {
        alpha(self.accent.color, 0.3)
    }

    /// Double-hairline rim around floating cards and menus in this style's
    /// scheme.
    #[must_use]
    pub const fn floating_rim(&self) -> SurfaceRim {
        SurfaceRim::floating(matches!(self.scheme, Scheme::Dark))
    }

    /// The ring inside the edge of the view with the keyboard's focus: its
    /// color and width.
    pub fn focus_ring(&self) -> (Color, f32) {
        (self.accent.background, 2.0)
    }
}

#[cfg(test)]
mod tests;
