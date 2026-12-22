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
//! `org.hexmoss.meridian.appearance`, `Session::portal` and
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
mod tests;
