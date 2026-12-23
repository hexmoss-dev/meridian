use crate::{Color, Scheme, Shadow, Signal, Style, WHITE, alpha, black, rgb, shadow, white};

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

impl Glass {
    /// Foreground opacity for secondary labels drawn over translucent glass.
    pub const DIM_OPACITY: f32 = 0.72;

    /// Secondary foreground color for muted labels over this glass tier.
    #[must_use]
    pub const fn dimmed_foreground(&self) -> Color {
        alpha(self.foreground, Self::DIM_OPACITY)
    }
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

impl Style {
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
            (_, false) => rgb(0x0c0d10, 0.10 - 0.08 * clarity - 0.01 * crystal),
            (_, true) => rgb(0xf9fafc, 0.10 - 0.08 * clarity - 0.01 * crystal),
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
            rgb(0xf9fafc, 0.16 - 0.10 * clarity)
        } else {
            rgb(0x4e5055, 0.22 - 0.12 * clarity)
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
        let opacity = 0.84 - 0.04 * self.glass_apps_clarity;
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
pub(crate) fn within_glass(accent: Color, light: bool) -> Color {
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
