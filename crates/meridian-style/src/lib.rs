//! Meridian's look as typed values, one set for each style: the cards,
//! controls, shadows and glass, and the named colors that parts
//! are drawn in, in the session's accent. The compositor and every
//! component take theirs from here.
//!
//! By default, [`Choices::default`] matches a Meridian session: light style,
//! teal accent, `1.5` (`Large`) continuous corners, app glass enabled at
//! `0.25` clarity, neutral untinted glass (`glass_tint = 0.0`), accent-tinted
//! surfaces at `0.5` strength, neutral window buttons, and surface shadows
//! off. Under another
//! compositor where the Settings portal does not serve
//! `io.github.meridian_de.appearance`, `Session::portal` and
//! `Session::portal_session` (with the `settings` feature) default to `1.0`
//! (`Default`) circular corners and read optional
//! `$XDG_CONFIG_HOME/meridian/standalone-appearance.toml` (falling back to
//! `~/.config/meridian/standalone-appearance.toml`).
//!
//! Colors are sRGB with straight alpha, each channel from 0 to 1, as the
//! canvas takes them.

#[cfg(feature = "settings")]
mod settings;

#[cfg(feature = "settings")]
pub use settings::{Rendering, Session, choices};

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

/// Static spacing and control sizing tier across apps and shell surfaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Density {
    Compact,
    #[default]
    Default,
    Comfortable,
}

/// Control, toolbar, row, and menu dimensions for one [`Density`] tier.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DensityMetrics {
    pub regular_button: f32,
    pub regular_button_radius: f32,
    pub small_button: f32,
    pub small_button_radius: f32,
    pub large_button: f32,
    pub large_button_radius: f32,
    pub capsule_height: f32,
    pub capsule_radius: f32,
    pub row_height: f32,
    pub row_ends: f32,
    pub sidebar_row: f32,
    pub table_row: f32,
    pub menu_item: f32,
    pub switch_width: f32,
    pub switch_height: f32,
    pub switch_knob_off: f32,
    pub switch_knob_on: f32,
    pub slider_height: f32,
    pub slider_track: f32,
    pub slider_knob: f32,
}

impl Density {
    pub const ALL: [Self; 3] = [Self::Compact, Self::Default, Self::Comfortable];

    /// Control and row dimensions for this density tier.
    #[must_use]
    pub const fn metrics(self) -> DensityMetrics {
        match self {
            Self::Compact => DensityMetrics {
                regular_button: 30.0,
                regular_button_radius: 8.0,
                small_button: 24.0,
                small_button_radius: 6.0,
                large_button: 40.0,
                large_button_radius: 11.0,
                capsule_height: 30.0,
                capsule_radius: 8.0,
                row_height: 38.0,
                row_ends: 5.0,
                sidebar_row: 36.0,
                table_row: 30.0,
                menu_item: 28.0,
                switch_width: 36.0,
                switch_height: 22.0,
                switch_knob_off: 9.0,
                switch_knob_on: 16.0,
                slider_height: 28.0,
                slider_track: 4.0,
                slider_knob: 18.0,
            },
            Self::Default => DensityMetrics {
                regular_button: 34.0,
                regular_button_radius: 9.0,
                small_button: 28.0,
                small_button_radius: 7.0,
                large_button: 44.0,
                large_button_radius: 12.0,
                capsule_height: 34.0,
                capsule_radius: 9.0,
                row_height: 44.0,
                row_ends: 6.0,
                sidebar_row: 40.0,
                table_row: 36.0,
                menu_item: 32.0,
                switch_width: 40.0,
                switch_height: 24.0,
                switch_knob_off: 10.0,
                switch_knob_on: 18.0,
                slider_height: 32.0,
                slider_track: 4.0,
                slider_knob: 20.0,
            },
            Self::Comfortable => DensityMetrics {
                regular_button: 38.0,
                regular_button_radius: 10.0,
                small_button: 32.0,
                small_button_radius: 8.0,
                large_button: 48.0,
                large_button_radius: 13.0,
                capsule_height: 38.0,
                capsule_radius: 10.0,
                row_height: 50.0,
                row_ends: 8.0,
                sidebar_row: 44.0,
                table_row: 42.0,
                menu_item: 36.0,
                switch_width: 44.0,
                switch_height: 26.0,
                switch_knob_off: 11.0,
                switch_knob_on: 20.0,
                slider_height: 36.0,
                slider_track: 5.0,
                slider_knob: 22.0,
            },
        }
    }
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
    /// How far the edges of glass bend what is behind, from 0 for not at
    /// all to 1.
    pub glass_refraction: f32,
    /// How clear app glass is, from 0, frosted, to 1, as clear as keeps what
    /// is over it readable.
    pub glass_apps_clarity: f32,
    /// How far the edges of app glass bend what is behind, from 0 for not at
    /// all to 1.
    pub glass_apps_refraction: f32,
    /// The edges of glass show what lies just outside them, not what lies
    /// further in.
    pub glass_refraction_outward: bool,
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
}

impl Choices {
    /// The choices the shell's parts are drawn in: these, dark while the
    /// shell is kept dark.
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
            surface_tint: meridian_accent::surface_tint(0.5),
            glass_clarity: 0.5,
            glass_refraction: 0.5,
            glass_apps_clarity: 0.25,
            glass_apps_refraction: 0.5,
            glass_refraction_outward: false,
            shell_dark: false,
            corner_scale: 1.5,
            simple_corners: false,
            shadows: false,
            density: Density::Default,
            inline_submenus: false,
            colored_window_buttons: false,
        }
    }
}

/// A shadow of a rounded rectangle, as CSS's `box-shadow` has it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shadow {
    pub x: f32,
    pub y: f32,
    pub blur: f32,
    pub spread: f32,
    pub color: Color,
}

const fn shadow(y: f32, blur: f32, color: Color) -> Shadow {
    Shadow {
        x: 0.0,
        y,
        blur,
        spread: 0.0,
        color,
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

/// What each tier casts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shadows {
    /// Under a bar, and under what floats as one does: a pill, a menu, a
    /// popover, a tooltip, a toast.
    pub bar: Shadow,
    pub card: Shadow,
    pub dialog: Shadow,
}

impl Shadows {
    /// What a bar casts in every style.
    pub const BAR: Shadow = shadow(2.0, 8.0, black(0.11));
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

/// A window's shadow: two blurred copies of its rounded shape, and a sharp
/// line one pixel wide round it that keeps its edge clear on a light
/// background. Meridian casts it round the windows it frames, and an app
/// that frames its own window casts the same.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindowShadow {
    pub layers: [ShadowLayer; 2],
    /// The line's black, from 0 to 1.
    pub outline: f32,
}

/// One blurred copy of a window's shape: grown by `spread` on every side,
/// its radius with it, then blurred by a Gaussian of `deviation`, in black
/// at `alpha`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShadowLayer {
    pub spread: f32,
    pub deviation: f32,
    pub alpha: f32,
}

impl WindowShadow {
    /// The focused window's: the shadow clients drawing their own frames
    /// draw, measured and fitted, so that frames drawn by Meridian and by
    /// clients look alike
    /// side by side.
    pub const ACTIVE: Self = Self {
        layers: [
            ShadowLayer {
                spread: 2.0,
                deviation: 2.2,
                alpha: 0.094,
            },
            ShadowLayer {
                spread: 7.0,
                deviation: 5.6,
                alpha: 0.12,
            },
        ],
        outline: 0.05,
    };
    /// Every other window's, fitted alike.
    pub const INACTIVE: Self = Self {
        layers: [
            ShadowLayer {
                spread: 7.6,
                deviation: 3.2,
                alpha: 0.039,
            },
            ShadowLayer {
                spread: -4.7,
                deviation: 6.6,
                alpha: 0.129,
            },
        ],
        outline: 0.048,
    };

    pub const fn of(active: bool) -> Self {
        if active { Self::ACTIVE } else { Self::INACTIVE }
    }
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
    const LIGHT: Self = Self {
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

/// What a part of glass is, which sets how far what is behind is blurred
/// and how the part is tinted and lifted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    /// A bar, a dock, a pill.
    Bar,
    /// A card of its own.
    Card,
    /// A menu's or a tooltip's card, around which the menu casts its
    /// shadow.
    Menu,
    /// A card body text goes over, tinted enough to read it over anything.
    Dialog,
    /// All of the screen.
    Backdrop,
}

/// How a part of glass is drawn: the compositor blurs what is behind as
/// far as `frost` says, keeps it apart from what goes over it and draws its
/// optical rim along free edges; the part lays its fill over that and casts
/// its depth.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glass {
    /// How many times what is behind is halved, from 1 to 6: each time
    /// about doubles how far the blur reaches.
    pub frost: u8,
    /// Whether what goes over it is dark, which what shows through is kept
    /// light enough for; light otherwise, kept dark enough.
    pub dark_content: bool,
    pub fill: Color,
    pub foreground: Color,
    pub depth: Option<Shadow>,
    /// Translucent accent overlay for selected controls so underlying glass shows through.
    pub accent: Color,
    pub destructive: Color,
}

/// Shared optical tokens for a clear refractive interactive drag lens over
/// controls such as slider thumbs, switch knobs, and draggable segmented tabs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lens {
    /// Always `0`, selecting clear refractive optics with no downsampled blur.
    pub frost: u8,
    /// Whether the underlying surface is light, tuning optical rim contrast.
    pub dark_content: bool,
    /// Subtle whisper sheen over the clear lens without clouding content under it.
    pub fill: Color,
    /// Lifted drop shadow cast by an active drag lens.
    pub depth: Shadow,
}

/// A control set into another part's glass, as a tile into a card, which
/// keeps its own colors, with a rim of its own.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Inset {
    pub rim: Color,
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
    glass_apps: bool,
    glass_clarity: f32,
    glass_apps_clarity: f32,
    glass_tint: f32,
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
        let (danger, green, yellow) = if dark {
            (0xd73431, 0x26a269, 0xcd9309)
        } else {
            (0xd6362f, 0x2ec27e, 0xe5a50a)
        };
        // How light a color standing alone is at most in the light style,
        // and how light in the dark one: the accent's a little darker, to
        // read on its own soft tint and on the sidebar.
        let (accent_ink, signal_ink) = ((0.45, 0.85), (0.5, 0.78));
        let destructive = Signal::new(danger, WHITE, scheme, signal_ink);
        let app_glass = choices.app && choices.glass && choices.glass_apps;
        Self {
            scheme,
            glass: choices.glass && !choices.app,
            glass_apps: app_glass,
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
            accent: Signal {
                foreground: meridian_accent::foreground_rgba(accent),
                ..Signal::new(accent, WHITE, scheme, accent_ink)
            },
            destructive,
            success: Signal::new(green, WHITE, scheme, signal_ink),
            warning: Signal::new(yellow, black(0.8), scheme, signal_ink),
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

    /// How a tile that is on is tinted, in the accent as it reads alone: an
    /// accent's own color can be as dark as the glass, which is tinted with
    /// it too.
    pub fn tile_on(&self) -> TileOn {
        let (rest, rim) = match self.scheme {
            Scheme::Light => (0.32, black(0.1)),
            Scheme::Dark => (0.42, white(0.3)),
        };
        let shade = |more: f32| alpha(self.accent.color, rest + more);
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
        let on = match self.scheme {
            Scheme::Light => WHITE,
            Scheme::Dark => rgb(0x18191b, 1.0),
        };
        let shade = |shown: f32| alpha(self.accent.color, shown);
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

    /// The ring inside the edge of the view with the keyboard's focus: its
    /// color and width.
    pub fn focus_ring(&self) -> (Color, f32) {
        (self.accent.background, 2.0)
    }

    pub fn glass(&self, tier: Tier) -> Glass {
        let light = self.scheme == Scheme::Light;
        let clarity = self.glass_clarity;
        let u = ((clarity - 0.5) * 2.0).clamp(0.0, 1.0);
        let crystal = u * u * (3.0 - 2.0 * u);
        let background = match (tier, light) {
            (Tier::Dialog, false) => rgb(0x232427, 0.52),
            (Tier::Dialog, true) => rgb(0xf9fafc, 0.7),
            (Tier::Backdrop, false) => rgb(0x17181b, 0.22),
            (Tier::Backdrop, true) => rgb(0xf9fafc, 0.08),
            (_, false) => rgb(0x0c0d10, 0.16 - 0.12 * clarity - 0.015 * crystal),
            (_, true) => rgb(0xf9fafc, 0.16 - 0.13 * clarity - 0.01 * crystal),
        };
        Glass {
            frost: match tier {
                Tier::Bar => 3,
                Tier::Card | Tier::Menu | Tier::Dialog => 4,
                Tier::Backdrop => 6,
            },
            dark_content: light,
            fill: mixed(
                background,
                within_glass(self.accent.background, light),
                self.glass_tint,
            ),
            foreground: if light { rgb(0x101114, 1.0) } else { WHITE },
            depth: if self.shadows_enabled {
                match tier {
                    Tier::Bar | Tier::Menu => Some(self.shadows.bar),
                    Tier::Card => Some(self.shadows.card),
                    Tier::Dialog => Some(self.shadows.dialog),
                    Tier::Backdrop => None,
                }
            } else {
                None
            },
            accent: alpha(self.accent.background, 0.75),
            destructive: alpha(self.destructive.background, 0.75),
        }
    }

    /// Whether glass is enabled inside toolkit apps (floating controls,
    /// scrolled headers, wide sidebars, drawers, popovers, and interactive
    /// drag lenses).
    #[must_use]
    pub const fn app_glass(&self) -> bool {
        self.glass_apps
    }

    /// Frosted glass tokens for floating controls, capsules, menus, popovers,
    /// tooltips, toasts, banners, and narrow drawers inside toolkit apps.
    #[must_use]
    pub fn app_glass_surface(&self, tier: Tier) -> Glass {
        let mut glass = self.glass(tier);
        if matches!(tier, Tier::Dialog | Tier::Backdrop) {
            return glass;
        }
        let light = self.scheme == Scheme::Light;
        let clarity = self.glass_apps_clarity;
        let background = if light {
            rgb(0xf9fafc, 0.24 - 0.14 * clarity)
        } else {
            rgb(0x4e5055, 0.32 - 0.12 * clarity)
        };
        glass.fill = mixed(
            background,
            within_glass(self.accent.background, light),
            self.glass_tint,
        );
        glass
    }

    /// Frosted glass tokens for a docked scrolled app header band: a heavier
    /// window-matched translucent veil that softens scrolled controls passing
    /// underneath without pale fog blotches.
    #[must_use]
    pub fn app_header_glass(&self) -> Glass {
        let light = self.scheme == Scheme::Light;
        let clarity = self.glass_apps_clarity;
        let opacity = if light {
            0.68 - 0.16 * clarity
        } else {
            0.70 - 0.16 * clarity
        };
        Glass {
            frost: 3,
            dark_content: light,
            fill: alpha(self.dialog.background, opacity),
            foreground: if light { rgb(0x101114, 1.0) } else { WHITE },
            depth: None,
            accent: alpha(self.accent.background, 0.75),
            destructive: alpha(self.destructive.background, 0.75),
        }
    }

    /// Subdued behind-window frosted glass tokens for wide docked app sidebars,
    /// list panels, and info sidebars when app glass is enabled.
    #[must_use]
    pub fn app_sidebar_glass(&self) -> Glass {
        let light = self.scheme == Scheme::Light;
        let opacity = 0.86 - 0.08 * self.glass_apps_clarity;
        Glass {
            frost: 4,
            dark_content: light,
            fill: alpha(self.sidebar.background, opacity),
            foreground: if light { rgb(0x101114, 1.0) } else { WHITE },
            depth: None,
            accent: alpha(self.accent.background, 0.75),
            destructive: alpha(self.destructive.background, 0.75),
        }
    }

    /// Luminous tinted `Tier::Bar` glass tokens for confirmation or destructive
    /// controls when app glass is enabled (`dark_content: false` with white
    /// foreground so backdrops stay dark enough for WCAG AA contrast across
    /// `glass_apps_clarity` `0.0..=1.0`).
    #[must_use]
    pub fn app_glass_toned(&self, signal: Signal) -> Glass {
        let opacity = 0.84 - 0.08 * self.glass_apps_clarity;
        let tone = rgb(
            meridian_accent::under_white(pack_rgb(signal.button), 6.2),
            1.0,
        );
        Glass {
            frost: 3,
            dark_content: false,
            fill: alpha(tone, opacity),
            foreground: WHITE,
            depth: self.shadows_enabled.then_some(self.shadows.bar),
            accent: alpha(self.accent.background, 0.75),
            destructive: alpha(self.destructive.background, 0.75),
        }
    }

    /// Luminous accent-tinted `Tier::Bar` glass tokens for suggested primary
    /// actions when app glass is enabled.
    #[must_use]
    pub fn app_glass_suggested(&self) -> Glass {
        self.app_glass_toned(self.accent)
    }

    /// Luminous red-tinted `Tier::Bar` glass tokens for destructive actions
    /// when app glass is enabled.
    #[must_use]
    pub fn app_glass_destructive(&self) -> Glass {
        self.app_glass_toned(self.destructive)
    }

    /// Shared optical tokens for a crystal-clear interactive drag lens.
    #[must_use]
    pub fn lens(&self) -> Lens {
        let light = self.scheme == Scheme::Light;
        Lens {
            frost: 0,
            dark_content: light,
            fill: if light { white(0.06) } else { white(0.04) },
            depth: shadow(2.0, 10.0, black(if light { 0.16 } else { 0.28 })),
        }
    }

    pub fn inset(&self) -> Inset {
        Inset {
            rim: match self.scheme {
                Scheme::Light => black(0.08),
                Scheme::Dark => white(0.12),
            },
        }
    }
}

/// `accent` as it is laid over glass: kept within the encoded luminance bounds
/// dark and light glass allow so that text reads on tinted glass as it does on
/// plain glass. Darkened, it keeps its hue; lightened, it takes in white.
fn within_glass(accent: Color, light: bool) -> Color {
    const BRIGHTEST_UNDER_DARK: f32 = 0.44;
    const DARKEST_UNDER_LIGHT: f32 = 0.80;
    let [red, green, blue, opacity] = accent;
    let linear = [red, green, blue].map(|channel| channel.max(0.0).powf(2.2));
    let luminance = 0.2126 * linear[0] + 0.7152 * linear[1] + 0.0722 * linear[2];
    let linear = if light {
        let least = DARKEST_UNDER_LIGHT.powf(2.2);
        if luminance >= least {
            return accent;
        }
        let white = (least - luminance) / (1.0 - luminance);
        linear.map(|channel| channel + (1.0 - channel) * white)
    } else {
        let most = BRIGHTEST_UNDER_DARK.powf(2.2);
        if luminance <= most {
            return accent;
        }
        linear.map(|channel| channel * most / luminance)
    };
    let [red, green, blue] = linear.map(|channel| channel.powf(1.0 / 2.2));
    [red, green, blue, opacity]
}

fn pack_rgb(color: Color) -> u32 {
    let byte = |channel: f32| (channel.clamp(0.0, 1.0) * 255.0).round() as u32;
    byte(color[0]) << 16 | byte(color[1]) << 8 | byte(color[2])
}

fn mixed(base: Color, over: Color, amount: f32) -> Color {
    let alpha = base[3] * (1.0 - amount) + over[3] * amount;
    if alpha <= 0.0 {
        return [0.0; 4];
    }
    let channel =
        |at: usize| (base[at] * base[3] * (1.0 - amount) + over[at] * over[3] * amount) / alpha;
    [channel(0), channel(1), channel(2), alpha]
}

#[cfg(test)]
#[expect(
    clippy::allow_attributes,
    reason = "float_cmp in tests differs across clippy versions"
)]
#[allow(clippy::float_cmp, reason = "colours are compared as they were given")]
mod tests {
    use super::*;

    fn near(first: Color, second: Color) -> bool {
        first
            .iter()
            .zip(second)
            .all(|(first, second)| (first - second).abs() < 0.003)
    }

    fn hex(color: Color) -> u32 {
        color[..3].iter().fold(0, |hex, channel| {
            hex << 8 | (channel * 255.0).round() as u32
        })
    }

    fn near_hex(color: Color, wanted: u32) -> bool {
        hex(color)
            .to_be_bytes()
            .iter()
            .zip(wanted.to_be_bytes())
            .all(|(got, wanted)| got.abs_diff(wanted) <= 2)
    }

    fn untinted(scheme: Scheme) -> Choices {
        Choices {
            scheme,
            glass_tint: 0.0,
            surface_tint: 0.0,
            shadows: true,
            ..Choices::default()
        }
    }

    fn dark() -> Style {
        Style::new(untinted(Scheme::Dark))
    }

    #[test]
    fn surfaces_are_neutral_when_untinted_and_tinted_perceptually_at_default() {
        let assert_cool_graphite = |color: Color, max_cool: f32| {
            let spread = (color[2] - color[0]) * 255.0;
            assert!(
                color[2] >= color[1] && color[1] >= color[0] && spread <= max_cool + 0.05,
                "expected cool-neutral graphite (spread <= {max_cool}), got {:06x} ({color:?})",
                hex(color)
            );
        };
        let light = Style::new(untinted(Scheme::Light));
        for (color, wanted) in [
            (light.dialog.background, 0xf6f7f8),
            (light.sidebar.background, 0xedeef0),
            (light.card.background, 0xffffff),
            (light.overlay.background, 0xffffff),
            (light.dialog.foreground, 0x151618),
        ] {
            assert!(
                near_hex(color, wanted),
                "{:06x} for {wanted:06x}",
                hex(color)
            );
            assert_cool_graphite(color, 4.0);
        }
        let dark = dark();
        for (color, wanted) in [
            (dark.dialog.background, 0x17181a),
            (dark.sidebar.background, 0x1e1f21),
            (dark.card.background, 0x262729),
            (dark.overlay.background, 0x2f3032),
            (dark.thumb, 0x3b3c3e),
            (dark.dialog.foreground, 0xf3f4f5),
        ] {
            assert!(
                near_hex(color, wanted),
                "{:06x} for {wanted:06x}",
                hex(color)
            );
            assert_cool_graphite(color, 4.0);
        }
        // Untinted grounds are accent-independent across warm and cool accents.
        let warm_untinted = Style::new(Choices {
            accent: 0xff7800,
            ..untinted(Scheme::Dark)
        });
        assert_eq!(warm_untinted.dialog.background, dark.dialog.background);
        assert_eq!(warm_untinted.sidebar.background, dark.sidebar.background);
        assert_eq!(warm_untinted.card.background, dark.card.background);
        assert_eq!(light.overlay.rim, alpha(light.overlay.foreground, LINE));

        let dark_teal = Style::new(Choices {
            scheme: Scheme::Dark,
            ..Choices::default()
        });
        for (color, wanted) in [
            (dark_teal.dialog.background, 0x131d1e),
            (dark_teal.sidebar.background, 0x192424),
            (dark_teal.card.background, 0x212c2d),
            (dark_teal.overlay.background, 0x2a3536),
            (dark_teal.thumb, 0x354142),
            (dark_teal.dialog.foreground, 0xf1f5f5),
        ] {
            assert!(
                near_hex(color, wanted),
                "{:06x} for {wanted:06x}",
                hex(color)
            );
        }
    }

    #[test]
    fn the_accent_comes_as_a_fill_a_button_a_soft_tint_and_an_ink() {
        let light = Style::new(Choices::default());
        assert_eq!(light.accent.background, rgb(0x0f8b8d, 1.0));
        assert_eq!(light.accent.foreground, WHITE);
        assert!(near_hex(light.accent.button, 0x008486));
        assert_eq!(light.accent.soft, rgb(0x0f8b8d, 0.14));
        assert!(near_hex(light.accent.color, 0x006567));
        let dark = dark();
        assert!(near_hex(dark.accent.color, 0x7be1e3));
        assert_eq!(dark.accent.soft, rgb(0x0f8b8d, 0.24));
        assert_eq!(dark.destructive.background, rgb(0xd73431, 1.0));
        let red = meridian_accent::lightness(hex(dark.destructive.color));
        assert!((red - 0.78).abs() < 0.01, "{red}");
        assert_eq!(light.warning.foreground, black(0.8));
        assert_eq!(dark.readings, Readings::DARK);
    }

    #[test]
    fn glass_is_tinted_with_the_accent_as_far_as_chosen() {
        let plain = Style::new(untinted(Scheme::Light)).glass(Tier::Card);
        assert!(near(plain.fill, rgb(0xf9fafc, 0.095)));
        assert!(plain.dark_content);
        assert_eq!(plain.depth, Some(shadow(4.0, 16.0, black(0.2))));
        let default_card = Style::new(Choices::default()).glass(Tier::Card);
        assert_eq!(default_card.depth, None);
        let tinted = Style::new(Choices {
            scheme: Scheme::Dark,
            accent: 0xff0000,
            glass_tint: 0.5,
            glass_clarity: 0.0,
            ..Choices::default()
        })
        .glass(Tier::Bar);
        // Half of #0c0d10 at 0.16 and half of red, premultiplied, the red
        // darkened as far as dark glass darkens what is behind it.
        let alpha = 0.58;
        let base = rgb(0x0c0d10, 1.0);
        let dim = |ch: f32| ch * 0.16 * 0.5;
        let red = (0.44_f32.powf(2.2) / 0.2126).powf(1.0 / 2.2);
        assert!(near(
            tinted.fill,
            [
                (dim(base[0]) + 0.5 * red) / alpha,
                dim(base[1]) / alpha,
                dim(base[2]) / alpha,
                alpha,
            ]
        ));
        assert_eq!(tinted.frost, 3);
        assert!(!tinted.dark_content);
    }

    #[test]
    fn an_accent_over_glass_is_kept_as_light_or_dark_as_the_glass_keeps_what_is_behind() {
        let luminance = |[red, green, blue, _]: Color| {
            0.2126 * red.powf(2.2) + 0.7152 * green.powf(2.2) + 0.0722 * blue.powf(2.2)
        };
        let yellow = rgb(0xffd60a, 1.0);
        let pale_yellow = rgb(0xfff080, 1.0);
        let navy = rgb(0x1a2a6c, 1.0);
        let darkened = within_glass(yellow, false);
        assert!((luminance(darkened) - 0.44_f32.powf(2.2)).abs() < 1e-4);
        // Its hue kept: red and green in the same proportion.
        assert!((darkened[0] / darkened[1] - yellow[0] / yellow[1]).abs() < 1e-3);
        assert!((luminance(within_glass(navy, true)) - 0.80_f32.powf(2.2)).abs() < 1e-4);
        // What already reads as the glass would have it is left as it is.
        assert_eq!(within_glass(navy, false), navy);
        assert_eq!(within_glass(pale_yellow, true), pale_yellow);
    }

    #[test]
    fn cross_polarity_glass_keeps_primary_text_readable_across_clarity_range() {
        let over = |fg: Color, a: f32, bg: Color| -> Color {
            [
                fg[0] * a + bg[0] * (1.0 - a),
                fg[1] * a + bg[1] * (1.0 - a),
                fg[2] * a + bg[2] * (1.0 - a),
                1.0,
            ]
        };
        // Worst-case shader outputs over #ffffff / #000000 at 0% (frosted)
        // and 50% (balanced default) keep primary text >= 4.5:1 (and muted
        // >= 4.5:1 at 0% frosted).
        for (clarity, dark_sh, light_sh, check_muted) in [
            (0.0_f32, 0.320_f32, 0.800_f32, true),
            (0.5, 0.388, 0.665, false),
        ] {
            for glass_tint in [0.0, meridian_accent::glass_tint(0.5)] {
                let dark = Style::new(Choices {
                    scheme: Scheme::Dark,
                    glass_clarity: clarity,
                    glass_tint,
                    ..Choices::default()
                })
                .glass(Tier::Card);
                let dark_bg = over(dark.fill, dark.fill[3], [dark_sh, dark_sh, dark_sh, 1.0]);
                let dark_muted = over(dark.foreground, DIM, dark_bg);
                assert!(
                    contrast_ratio(dark.foreground, dark_bg) >= 4.5,
                    "dark cl={clarity} tint={glass_tint}: primary contrast {}",
                    contrast_ratio(dark.foreground, dark_bg)
                );
                if check_muted {
                    assert!(
                        contrast_ratio(dark_muted, dark_bg) >= 4.5,
                        "dark cl={clarity} tint={glass_tint}: muted contrast {}",
                        contrast_ratio(dark_muted, dark_bg)
                    );
                }

                let light = Style::new(Choices {
                    scheme: Scheme::Light,
                    glass_clarity: clarity,
                    glass_tint,
                    ..Choices::default()
                })
                .glass(Tier::Card);
                let light_bg = over(
                    light.fill,
                    light.fill[3],
                    [light_sh, light_sh, light_sh, 1.0],
                );
                let light_muted = over(light.foreground, DIM, light_bg);
                assert!(
                    contrast_ratio(light.foreground, light_bg) >= 4.5,
                    "light cl={clarity} tint={glass_tint}: primary contrast {}",
                    contrast_ratio(light.foreground, light_bg)
                );
                if check_muted {
                    assert!(
                        contrast_ratio(light_muted, light_bg) >= 4.5,
                        "light cl={clarity} tint={glass_tint}: muted contrast {}",
                        contrast_ratio(light_muted, light_bg)
                    );
                }
            }
        }
        // Clarity 1.0 tapers shell glass fill alpha into 0.02..=0.04 so crystal
        // glass stays clear while 0% and 50% stay balanced.
        for scheme in [Scheme::Light, Scheme::Dark] {
            let frosted = Style::new(Choices {
                scheme,
                glass_clarity: 0.0,
                glass_tint: 0.0,
                ..Choices::default()
            })
            .glass(Tier::Card);
            let balanced = Style::new(Choices {
                scheme,
                glass_clarity: 0.5,
                glass_tint: 0.0,
                ..Choices::default()
            })
            .glass(Tier::Card);
            let crystal = Style::new(Choices {
                scheme,
                glass_clarity: 1.0,
                glass_tint: 0.0,
                ..Choices::default()
            })
            .glass(Tier::Card);
            assert!(
                crystal.fill[3] < balanced.fill[3]
                    && balanced.fill[3] < frosted.fill[3]
                    && (0.02..=0.04).contains(&crystal.fill[3]),
                "{scheme:?}: crystal fill alpha {} should taper smoothly below {}",
                crystal.fill[3],
                balanced.fill[3]
            );
        }
    }

    #[test]
    fn plain_surfaces_are_tinted_perceptually_with_constant_tier_lightness() {
        let oklab_l = |color: Color| {
            meridian_accent::srgb_to_oklab([
                f64::from(color[0]),
                f64::from(color[1]),
                f64::from(color[2]),
            ])[0] as f32
        };
        let plain = Style::new(Choices {
            accent: 0xff0000,
            surface_tint: 0.0,
            ..Choices::default()
        });
        assert_eq!(plain.card.background, WHITE);
        let tinted = Style::new(Choices {
            surface_tint: meridian_accent::surface_tint(1.0),
            accent: 0xff0000,
            ..Choices::default()
        });
        assert_ne!(tinted.card.background, plain.card.background);
        assert_ne!(tinted.list.background, plain.list.background);
        assert_ne!(plain.list.background, WHITE);
        assert_ne!(tinted.dialog.background, plain.dialog.background);
        assert!(oklab_l(tinted.card.background) >= 0.995);
        assert!(oklab_l(tinted.card.background) > oklab_l(tinted.dialog.background) + 0.018);
        assert_eq!(tinted.glass(Tier::Card).fill, plain.glass(Tier::Card).fill);

        // Perceptual chroma scales cleanly across 0%, 50%, and 100% strength,
        // tier lightness stays ordered, and ink stays WCAG AAA >= 7:1 across
        // every opaque surface tier and accent.
        let oklab_c = |color: Color| {
            let [_, a, b] = meridian_accent::srgb_to_oklab([
                f64::from(color[0]),
                f64::from(color[1]),
                f64::from(color[2]),
            ]);
            a.hypot(b) as f32
        };
        for scheme in [Scheme::Light, Scheme::Dark] {
            for preset in meridian_accent::NAMED {
                let make = |surface_tint| {
                    Style::new(Choices {
                        scheme,
                        accent: preset.color,
                        surface_tint,
                        ..Choices::default()
                    })
                };
                let [s0, s50, s100] = [
                    make(0.0),
                    make(meridian_accent::surface_tint(0.5)),
                    make(meridian_accent::surface_tint(1.0)),
                ];
                let (c0, c50, c100) = (
                    oklab_c(s0.dialog.background),
                    oklab_c(s50.dialog.background),
                    oklab_c(s100.dialog.background),
                );
                assert!(
                    c100 > c50 && c50 > c0,
                    "{scheme:?} {}: chroma must increase 0% < 50% < 100% ({c0}, {c50}, {c100})",
                    preset.name
                );
                if preset.name != "slate" {
                    let min_c100 = if scheme == Scheme::Dark { 0.018 } else { 0.012 };
                    assert!(
                        c100 >= min_c100,
                        "{scheme:?} {}: 100% ground chroma {c100} below {min_c100}",
                        preset.name
                    );
                }
                for style in [&s0, &s50, &s100] {
                    if scheme == Scheme::Dark {
                        assert!(
                            oklab_l(style.dialog.background) < oklab_l(style.sidebar.background)
                        );
                        assert!(oklab_l(style.sidebar.background) < oklab_l(style.card.background));
                        assert!(oklab_l(style.card.background) < oklab_l(style.overlay.background));
                        assert!(oklab_l(style.overlay.background) < oklab_l(style.thumb));
                    } else {
                        assert!(oklab_l(style.sidebar.background) < oklab_l(style.list.background));
                        assert!(oklab_l(style.list.background) < oklab_l(style.dialog.background));
                        assert!(oklab_l(style.dialog.background) < oklab_l(style.card.background));
                        assert!(oklab_l(style.card.background) >= 0.994);
                    }
                    for surface in [
                        style.dialog.background,
                        style.sidebar.background,
                        style.card.background,
                        style.overlay.background,
                    ] {
                        assert!(
                            contrast_ratio(style.dialog.foreground, surface) >= 7.0,
                            "{scheme:?} {}: AAA contrast {}",
                            preset.name,
                            contrast_ratio(style.dialog.foreground, surface)
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn thumb_is_tinted_with_surface_tint_in_light_and_dark_schemes() {
        let light_plain = Style::new(Choices {
            accent: 0xff0000,
            surface_tint: 0.0,
            ..Choices::default()
        });
        let light_tinted = Style::new(Choices {
            surface_tint: meridian_accent::surface_tint(1.0),
            accent: 0xff0000,
            ..Choices::default()
        });
        assert_eq!(light_plain.thumb, WHITE);
        assert_ne!(
            light_tinted.thumb, light_plain.thumb,
            "light thumb must follow surface_tint"
        );
        assert!(light_tinted.thumb[0] >= light_tinted.thumb[1]);

        let dark_plain = Style::new(Choices {
            scheme: Scheme::Dark,
            accent: 0xff0000,
            surface_tint: 0.0,
            ..Choices::default()
        });
        let dark_tinted = Style::new(Choices {
            scheme: Scheme::Dark,
            surface_tint: meridian_accent::surface_tint(1.0),
            accent: 0xff0000,
            ..Choices::default()
        });
        assert_ne!(
            dark_tinted.thumb, dark_plain.thumb,
            "dark thumb must follow surface_tint"
        );
        assert!(dark_tinted.thumb[0] > dark_plain.thumb[0]);
    }

    #[test]
    fn controls_set_into_glass_let_it_show() {
        let style = Style::new(Choices::default());
        assert_eq!(style.controls(true).fill, 0.04);
        assert_eq!(style.controls(false).pressed, 0.18);
        assert_eq!(dark().controls(false).fill, 0.09);
    }

    #[test]
    fn the_shell_kept_dark_is_dark_in_either_style() {
        let kept = Choices {
            shell_dark: true,
            ..Choices::default()
        };
        assert_eq!(kept.for_shell().scheme, Scheme::Dark);
        assert_eq!(Choices::default().for_shell().scheme, Scheme::Light);
        let dark = Choices {
            scheme: Scheme::Dark,
            ..Choices::default()
        };
        assert_eq!(dark.for_shell().scheme, Scheme::Dark);
    }

    #[test]
    fn density_metrics_scale_proportionally_and_match_capsule_invariants() {
        const CAPSULE_ROOM: f32 = 3.0;
        let compact = Density::Compact.metrics();
        let default = Density::Default.metrics();
        let comfortable = Density::Comfortable.metrics();

        for metrics in [compact, default, comfortable] {
            assert_eq!(
                metrics.capsule_height,
                metrics.small_button + 2.0 * CAPSULE_ROOM
            );
            assert_eq!(metrics.capsule_height, metrics.regular_button);
            assert_eq!(metrics.capsule_radius, metrics.regular_button_radius);
        }
        assert_eq!(
            (
                compact.regular_button,
                default.regular_button,
                comfortable.regular_button
            ),
            (30.0, 34.0, 38.0)
        );
        assert_eq!(
            (
                compact.small_button,
                default.small_button,
                comfortable.small_button
            ),
            (24.0, 28.0, 32.0)
        );
        assert_eq!(
            (
                compact.large_button,
                default.large_button,
                comfortable.large_button
            ),
            (40.0, 44.0, 48.0)
        );
        assert_eq!(
            (
                compact.row_height,
                default.row_height,
                comfortable.row_height
            ),
            (38.0, 44.0, 50.0)
        );
        assert_eq!(
            (
                compact.sidebar_row,
                default.sidebar_row,
                comfortable.sidebar_row
            ),
            (36.0, 40.0, 44.0)
        );
        assert_eq!(
            (compact.table_row, default.table_row, comfortable.table_row),
            (30.0, 36.0, 42.0)
        );
        assert_eq!(
            (compact.menu_item, default.menu_item, comfortable.menu_item),
            (28.0, 32.0, 36.0)
        );
        assert_eq!(
            (
                compact.switch_width,
                compact.switch_height,
                default.switch_width,
                default.switch_height,
                comfortable.switch_width,
                comfortable.switch_height,
            ),
            (36.0, 22.0, 40.0, 24.0, 44.0, 26.0)
        );
        assert_eq!(
            (
                compact.slider_height,
                default.slider_height,
                comfortable.slider_height
            ),
            (28.0, 32.0, 36.0)
        );
    }

    #[test]
    fn app_glass_gates_on_master_glass_and_exposes_lens_tokens() {
        let defaults = Choices::default();
        assert!(defaults.glass_apps);
        assert!(!defaults.glass_apps_active_only);
        assert_eq!(defaults.glass_apps_clarity, 0.25);
        assert_eq!(defaults.glass_apps_refraction, 0.5);
        assert_eq!(defaults.glass_tint, 0.0);
        assert_eq!(defaults.surface_tint, meridian_accent::surface_tint(0.5));
        assert!(!defaults.colored_window_buttons);

        let app_default = Style::new(Choices {
            app: true,
            ..Choices::default()
        });
        assert!(!app_default.glass);
        assert!(app_default.app_glass());
        assert!(!app_default.glass_apps_active_only);

        let app_active_only = Style::new(Choices {
            app: true,
            glass_apps_active_only: true,
            ..Choices::default()
        });
        assert!(app_active_only.app_glass());
        assert!(app_active_only.glass_apps_active_only);

        let app_glass_off = Style::new(Choices {
            app: true,
            glass_apps: false,
            ..Choices::default()
        });
        assert!(!app_glass_off.glass);
        assert!(!app_glass_off.app_glass());

        let master_off = Style::new(Choices {
            app: true,
            glass: false,
            glass_apps: true,
            ..Choices::default()
        });
        assert!(!master_off.glass);
        assert!(!master_off.app_glass());

        let light_lens = app_default.lens();
        assert_eq!(light_lens.frost, 0);
        assert!(light_lens.dark_content);
        assert!(light_lens.fill[3] > 0.0 && light_lens.fill[3] <= 0.1);
        assert!(light_lens.depth.blur > 0.0);

        let dark_lens = dark().lens();
        assert_eq!(dark_lens.frost, 0);
        assert!(!dark_lens.dark_content);
        assert!(dark_lens.fill[3] > 0.0 && dark_lens.fill[3] <= 0.1);
        assert!(dark_lens.depth.color[3] > light_lens.depth.color[3]);
    }

    #[test]
    fn shell_style_never_enables_app_glass_even_when_glass_apps_on() {
        assert!(Choices::default().glass_apps);
        let shell = Style::new(Choices {
            app: false,
            glass: true,
            glass_apps: true,
            ..Choices::default()
        });
        assert!(shell.glass);
        assert!(!shell.app_glass());
    }

    fn composite_over(fg: Color, bg: Color) -> Color {
        let a = fg[3];
        [
            fg[0] * a + bg[0] * (1.0 - a),
            fg[1] * a + bg[1] * (1.0 - a),
            fg[2] * a + bg[2] * (1.0 - a),
            1.0,
        ]
    }

    #[test]
    fn app_glass_surface_lifts_dark_controls_above_page_ground() {
        let dark_untinted = Style::new(Choices {
            scheme: Scheme::Dark,
            app: true,
            glass_apps: true,
            glass_tint: 0.0,
            surface_tint: 0.0,
            ..Choices::default()
        });
        let page = dark_untinted.dialog.background;
        let shell_on_page = composite_over(dark_untinted.glass(Tier::Bar).fill, page);
        let app_on_page = composite_over(dark_untinted.app_glass_surface(Tier::Bar).fill, page);
        assert!(
            app_on_page[0] > shell_on_page[0] + 0.04
                && app_on_page[1] > shell_on_page[1] + 0.04
                && app_on_page[2] > shell_on_page[2] + 0.04,
            "dark app glass {app_on_page:?} must lift visibly above shell glass {shell_on_page:?}"
        );
        assert_eq!(
            dark_untinted.app_glass_surface(Tier::Dialog),
            dark_untinted.glass(Tier::Dialog)
        );
        assert_eq!(
            dark_untinted.app_glass_surface(Tier::Backdrop),
            dark_untinted.glass(Tier::Backdrop)
        );
    }

    #[test]
    fn app_glass_surface_is_neutral_when_untinted_and_header_matches_ground() {
        for scheme in [Scheme::Light, Scheme::Dark] {
            for preset in meridian_accent::NAMED {
                let style = Style::new(Choices {
                    scheme,
                    accent: preset.color,
                    app: true,
                    ..Choices::default()
                });
                let pill = style.app_glass_surface(Tier::Bar);
                assert!(pill.fill[2] >= pill.fill[1] && pill.fill[1] >= pill.fill[0]);
                assert!((pill.fill[2] - pill.fill[0]) * 255.0 <= 7.5);

                let header = style.app_header_glass();
                assert_eq!(header.fill[0], style.dialog.background[0]);
                assert_eq!(header.fill[1], style.dialog.background[1]);
                assert_eq!(header.fill[2], style.dialog.background[2]);

                let sidebar = style.app_sidebar_glass();
                assert!((sidebar.fill[3] - 0.84).abs() < 1e-6);
                assert_eq!(sidebar.fill[0], style.sidebar.background[0]);
                assert_eq!(sidebar.fill[1], style.sidebar.background[1]);
                assert_eq!(sidebar.fill[2], style.sidebar.background[2]);
            }
        }
    }

    #[test]
    fn app_glass_surface_and_header_keep_aa_contrast_across_clarity_and_tint() {
        let cases = [
            (
                Scheme::Dark,
                0.53_f32..=0.71_f32,
                [0.320_f32, 0.354, 0.388],
                [1.0; 4],
            ),
            (
                Scheme::Light,
                0.51..=0.69,
                [0.800, 0.732, 0.665],
                [0.0, 0.0, 0.0, 1.0],
            ),
        ];
        for (scheme, header_alpha, shader_worst, raw_worst) in cases {
            for (clarity, worst) in [0.0_f32, 0.25, 0.5].into_iter().zip(shader_worst) {
                let backdrop = [worst, worst, worst, 1.0];
                for glass_tint in [
                    0.0,
                    meridian_accent::glass_tint(0.5),
                    meridian_accent::glass_tint(1.0),
                ] {
                    let style = Style::new(Choices {
                        scheme,
                        app: true,
                        glass_apps: true,
                        glass_apps_clarity: clarity,
                        glass_tint,
                        ..Choices::default()
                    });
                    let surface = style.app_glass_surface(Tier::Menu);
                    let surface_bg = composite_over(surface.fill, backdrop);
                    assert!(
                        contrast_ratio(surface.foreground, surface_bg) >= 4.5,
                        "{scheme:?} app surface cl={clarity} tint={glass_tint}: contrast {}",
                        contrast_ratio(surface.foreground, surface_bg)
                    );

                    let header = style.app_header_glass();
                    assert_eq!(header.frost, 3);
                    assert_eq!(header.depth, None);
                    assert!(header_alpha.contains(&header.fill[3]));
                    let header_bg = composite_over(header.fill, raw_worst);
                    assert!(
                        contrast_ratio(header.foreground, header_bg) >= 4.5,
                        "{scheme:?} header cl={clarity}: contrast {}",
                        contrast_ratio(header.foreground, header_bg)
                    );
                }
            }
        }
    }

    #[test]
    fn app_sidebar_glass_keeps_aa_contrast_over_extreme_backdrops() {
        let assert_contrast = |scheme: Scheme, clarity: f32, surface_tint: f32| {
            let style = Style::new(Choices {
                scheme,
                app: true,
                glass_apps: true,
                glass_apps_clarity: clarity,
                surface_tint,
                ..Choices::default()
            });
            let sidebar = style.app_sidebar_glass();
            assert_eq!(sidebar.frost, 4);
            assert_eq!(sidebar.dark_content, scheme == Scheme::Light);
            assert_eq!(sidebar.depth, None);
            assert_eq!(sidebar.accent, alpha(style.accent.background, 0.75));
            assert_eq!(
                sidebar.destructive,
                alpha(style.destructive.background, 0.75)
            );
            assert!((0.78..=0.86).contains(&sidebar.fill[3]));
            assert!((sidebar.fill[3] - (0.86 - 0.08 * clarity)).abs() < 1e-6);
            for backdrop in [WHITE, [0.0, 0.0, 0.0, 1.0]] {
                let composited = composite_over(sidebar.fill, backdrop);
                assert!(
                    contrast_ratio(sidebar.foreground, composited) >= 4.5,
                    "{scheme:?} cl={clarity} tint={surface_tint} over {backdrop:?}: contrast {}",
                    contrast_ratio(sidebar.foreground, composited)
                );
            }
            sidebar.fill[3]
        };
        let tints = [
            0.0,
            meridian_accent::surface_tint(0.5),
            meridian_accent::surface_tint(1.0),
        ];
        for scheme in [Scheme::Dark, Scheme::Light] {
            let mut prev_alpha = 1.0_f32;
            for clarity in [0.0_f32, 0.5, 1.0] {
                let alpha_at = tints.map(|tint| assert_contrast(scheme, clarity, tint))[0];
                assert!(alpha_at < prev_alpha);
                prev_alpha = alpha_at;
            }
        }
    }

    #[test]
    fn shell_and_app_clarity_scale_independently() {
        let base = Style::new(Choices {
            app: true,
            glass_apps: true,
            glass_clarity: 0.0,
            glass_apps_clarity: 1.0,
            glass_tint: 0.0,
            ..Choices::default()
        });
        let swapped = Style::new(Choices {
            app: true,
            glass_apps: true,
            glass_clarity: 1.0,
            glass_apps_clarity: 0.0,
            glass_tint: 0.0,
            ..Choices::default()
        });
        assert!(base.glass(Tier::Bar).fill[3] > swapped.glass(Tier::Bar).fill[3]);
        assert!(
            base.app_glass_surface(Tier::Bar).fill[3]
                < swapped.app_glass_surface(Tier::Bar).fill[3]
        );
        assert!(base.app_header_glass().fill[3] < swapped.app_header_glass().fill[3]);
        assert!(base.app_sidebar_glass().fill[3] < swapped.app_sidebar_glass().fill[3]);
        assert!(base.app_glass_suggested().fill[3] < swapped.app_glass_suggested().fill[3]);
    }

    #[test]
    fn app_glass_toned_keeps_aa_contrast_for_all_accents_and_destructive() {
        let check = |glass: Glass, clarity: f32, ceiling: f32, label: &str| {
            assert_eq!(glass.frost, 3);
            assert!(!glass.dark_content);
            assert_eq!(glass.foreground, WHITE);
            assert!((glass.fill[3] - (0.84 - 0.08 * clarity)).abs() < 1e-6);
            for backdrop in [[0.0, 0.0, 0.0, 1.0], [ceiling, ceiling, ceiling, 1.0]] {
                let composited = composite_over(glass.fill, backdrop);
                assert!(
                    contrast_ratio(glass.foreground, composited) >= 4.5,
                    "{label} cl={clarity} over {backdrop:?}: contrast {}",
                    contrast_ratio(glass.foreground, composited)
                );
            }
        };
        for scheme in [Scheme::Dark, Scheme::Light] {
            for (clarity, ceiling) in [(0.0_f32, 0.320_f32), (0.5, 0.388), (1.0, 0.680)] {
                for named in meridian_accent::NAMED {
                    let style = Style::new(Choices {
                        scheme,
                        accent: named.color,
                        app: true,
                        glass_apps: true,
                        glass_apps_clarity: clarity,
                        shadows: true,
                        ..Choices::default()
                    });
                    let suggested = style.app_glass_suggested();
                    assert_eq!(suggested.depth, Some(style.shadows.bar));
                    check(suggested, clarity, ceiling, named.name);
                    check(
                        style.app_glass_destructive(),
                        clarity,
                        ceiling,
                        "destructive",
                    );
                }
            }
        }
    }

    #[test]
    fn untinted_tokens_are_cool_graphite_and_opaque_app_floating_elevates_above_cards() {
        let assert_cool_neutral = |name: &str, color: Color| {
            let spread = (color[2] - color[0]) * 255.0;
            assert!(
                color[2] >= color[1] && color[1] >= color[0] && spread <= 5.05,
                "{name} is not cool-neutral graphite: {:06x} ({color:?})",
                hex(color)
            );
        };
        assert_cool_neutral("LOGIN_BACKDROP", LOGIN_BACKDROP);
        for scheme in [Scheme::Light, Scheme::Dark] {
            let style = Style::new(untinted(scheme));
            assert_cool_neutral("backdrop", style.backdrop.background);
            assert_cool_neutral("knob", style.knob());
            assert_cool_neutral("lit.on", style.lit().1);
            for tier in [
                Tier::Bar,
                Tier::Card,
                Tier::Menu,
                Tier::Dialog,
                Tier::Backdrop,
            ] {
                let glass = style.glass(tier);
                assert_cool_neutral("glass.fill", glass.fill);
                assert_cool_neutral("glass.foreground", glass.foreground);
            }
            assert_cool_neutral("app_header_glass.fg", style.app_header_glass().foreground);
            assert_cool_neutral("app_sidebar_glass.fg", style.app_sidebar_glass().foreground);

            let app_opaque = Style::new(Choices {
                app: true,
                glass: false,
                ..untinted(scheme)
            });
            assert_eq!(app_opaque.floating, app_opaque.overlay);
            if scheme == Scheme::Dark {
                assert!(app_opaque.floating.background[0] > app_opaque.card.background[0]);
            }
        }
    }

    #[test]
    fn colored_window_buttons_tokens_keep_legible_contrast_and_darkening_rims() {
        assert!(!Choices::default().colored_window_buttons);
        assert!(!Style::new(Choices::default()).colored_window_buttons);
        assert!(
            Style::new(Choices {
                colored_window_buttons: true,
                ..Choices::default()
            })
            .colored_window_buttons
        );

        let luminance = |c: Color| {
            let linear = |v: f32| {
                if v <= 0.04045 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * linear(c[0]) + 0.7152 * linear(c[1]) + 0.0722 * linear(c[2])
        };

        for (name, tokens) in [
            ("close", window_buttons::CLOSE),
            ("minimize", window_buttons::MINIMIZE),
            ("maximize", window_buttons::MAXIMIZE),
        ] {
            let rest_ink = composite_over(tokens.ink_rest, tokens.fill);
            let hover_ink = composite_over(tokens.ink_hover, tokens.fill);
            let press_ink = composite_over(tokens.ink_hover, tokens.pressed);
            let rim_over_fill = composite_over(tokens.rim, tokens.fill);
            let rim_over_pressed = composite_over(tokens.rim, tokens.pressed);

            assert!(
                tokens.ink_rest[3] >= 0.45 && tokens.ink_rest[3] <= 0.55,
                "{name}: rest ink alpha {}",
                tokens.ink_rest[3]
            );
            assert!(
                tokens.ink_hover[3] >= 0.85 && tokens.ink_hover[3] <= 0.92,
                "{name}: hover ink alpha {}",
                tokens.ink_hover[3]
            );
            assert!(
                contrast_ratio(rest_ink, tokens.fill) >= 2.0,
                "{name}: rest glyph contrast {}",
                contrast_ratio(rest_ink, tokens.fill)
            );
            assert!(
                contrast_ratio(hover_ink, tokens.fill) >= 4.5,
                "{name}: hover glyph contrast {}",
                contrast_ratio(hover_ink, tokens.fill)
            );
            assert!(
                contrast_ratio(press_ink, tokens.pressed) >= 3.0,
                "{name}: pressed glyph contrast {}",
                contrast_ratio(press_ink, tokens.pressed)
            );
            assert!(
                luminance(tokens.pressed) < luminance(tokens.fill),
                "{name}: pressed fill must deepen"
            );
            assert!(
                luminance(rim_over_fill) < luminance(tokens.fill),
                "{name}: rim must darken fill edge"
            );
            assert!(
                luminance(rim_over_pressed) < luminance(tokens.pressed),
                "{name}: rim must darken pressed edge"
            );
        }
    }
}
