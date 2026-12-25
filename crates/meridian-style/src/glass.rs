use std::time::{Duration, Instant};

use crate::{Color, Scheme, Shadow, Signal, Style, WHITE, alpha, black, rgb, shadow, white};

/// Backdrop lightness (`0..=255`, ~0.65) at or above which dynamic glass
/// flips to dark ink (`#121212`) over bright backdrops.
pub const GLASS_DARK_INK_THRESHOLD: u8 = 166;
/// Backdrop lightness (`0..=255`, ~0.54) at or below which dynamic glass
/// flips to white ink (`#ffffff`) over dark, mid, or vivid backdrops.
pub const GLASS_LIGHT_INK_THRESHOLD: u8 = 138;
/// Minimum settle interval after a polarity switch before another live flip
/// commits, preventing rapid back-and-forth flicker when scrolling or dragging
/// windows behind glass.
pub const SWITCH_SETTLE: Duration = Duration::from_millis(500);

const LIGHT_GLASS_INK: Color = rgb(0x121212, 1.0);

/// Result of updating [`BackdropPolarity`] with a new backdrop sample or timer tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PolarityChange {
    /// Resolved glass ink polarity did not change.
    Unchanged,
    /// Resolved glass ink polarity changed; `snap` is `true` for a surface's
    /// initial reading (apply immediately without flashing) and `false` for
    /// live transitions (smoothly crossfade).
    Changed { snap: bool },
}

impl PolarityChange {
    #[must_use]
    pub const fn changed(self) -> bool {
        matches!(self, Self::Changed { .. })
    }

    #[must_use]
    pub const fn snaps(self) -> bool {
        matches!(self, Self::Changed { snap: true })
    }
}

/// Resolves whether a dynamic glass surface uses dark ink (`true`) or
/// white ink (`false`) for a measured backdrop `light` (`0..=255`).
///
/// Inside `139..=165`, `previous` is held so moving windows or animations do
/// not flicker across the midpoint; before any reading (`previous == None`),
/// `default_dark_ink` seeds the band.
#[must_use]
pub const fn glass_polarity(previous: Option<bool>, light: u8, default_dark_ink: bool) -> bool {
    if light >= GLASS_DARK_INK_THRESHOLD {
        true
    } else if light <= GLASS_LIGHT_INK_THRESHOLD {
        false
    } else {
        match previous {
            Some(dark_ink) => dark_ink,
            None => default_dark_ink,
        }
    }
}

/// Per-surface hysteresis and settle-cooldown tracker for dynamic glass ink
/// polarity across shell surfaces and floating app glass.
///
/// Before the first backdrop reading arrives, surfaces follow their active
/// theme polarity; the first reading applies immediately (`snap: true`) so
/// opening never flashes, and subsequent live flips enforce [`SWITCH_SETTLE`]
/// and request a smooth crossfade (`snap: false`). When both `style.glass` and
/// `style.app_glass()` are `false`, dynamic polarity is bypassed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BackdropPolarity {
    dark_ink: Option<bool>,
    last_flip: Option<Instant>,
    pending: Option<bool>,
    revealed: bool,
}

impl BackdropPolarity {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            dark_ink: None,
            last_flip: None,
            pending: None,
            revealed: false,
        }
    }

    /// Clears the last measured polarity, revealed state, and any pending
    /// settle flip so the surface falls back to the static theme until a fresh
    /// reading arrives.
    pub fn reset(&mut self) {
        self.dark_ink = None;
        self.last_flip = None;
        self.pending = None;
        self.revealed = false;
    }

    /// Marks that the surface has already displayed a visible frame so a late
    /// first backdrop reading crossfades (`snap: false`) instead of popping.
    pub fn mark_revealed(&mut self) {
        self.revealed = true;
    }

    /// Last measured ink polarity, if any reading has arrived while glass was on.
    #[must_use]
    pub const fn measured(self) -> Option<bool> {
        self.dark_ink
    }

    /// Deadline when a deferred polarity flip finishes its [`SWITCH_SETTLE`]
    /// cooldown, or `None` when settled at idle.
    #[must_use]
    pub fn next_wake(self) -> Option<Instant> {
        self.pending
            .and_then(|_| self.last_flip.map(|at| at + SWITCH_SETTLE))
    }

    /// Resolved ink polarity for `style` (`true` for dark `#121212` ink,
    /// `false` for white ink).
    #[must_use]
    pub const fn dark_ink(self, style: &Style) -> bool {
        let theme_dark_ink = matches!(style.scheme, Scheme::Light);
        if !(style.glass || style.app_glass()) {
            return theme_dark_ink;
        }
        match self.dark_ink {
            Some(dark_ink) => dark_ink,
            None => theme_dark_ink,
        }
    }

    /// Feeds a compositor `behind(light)` reading (`0..=255`) at `now`.
    pub fn update_at(&mut self, style: &Style, light: u8, now: Instant) -> PolarityChange {
        if !(style.glass || style.app_glass()) {
            self.reset();
            return PolarityChange::Unchanged;
        }
        let theme_dark_ink = matches!(style.scheme, Scheme::Light);
        let Some(current) = self.dark_ink else {
            let next = glass_polarity(None, light, theme_dark_ink);
            self.dark_ink = Some(next);
            self.pending = None;
            if next != theme_dark_ink {
                self.last_flip = Some(now);
                return PolarityChange::Changed {
                    snap: !self.revealed,
                };
            }
            self.last_flip = None;
            return PolarityChange::Unchanged;
        };
        let wanted = glass_polarity(Some(current), light, theme_dark_ink);
        if wanted == current {
            self.pending = None;
            return PolarityChange::Unchanged;
        }
        if self
            .last_flip
            .is_some_and(|at| now.saturating_duration_since(at) < SWITCH_SETTLE)
        {
            self.pending = Some(wanted);
            return PolarityChange::Unchanged;
        }
        self.dark_ink = Some(wanted);
        self.last_flip = Some(now);
        self.pending = None;
        PolarityChange::Changed { snap: false }
    }

    /// Commits a deferred polarity flip once [`SWITCH_SETTLE`] has elapsed at
    /// `now`, returning [`PolarityChange::Unchanged`] while still cooling down
    /// or idle.
    pub fn tick_at(&mut self, style: &Style, now: Instant) -> PolarityChange {
        if !(style.glass || style.app_glass()) {
            self.reset();
            return PolarityChange::Unchanged;
        }
        let Some(wanted) = self.pending else {
            return PolarityChange::Unchanged;
        };
        if self
            .last_flip
            .is_some_and(|at| now.saturating_duration_since(at) < SWITCH_SETTLE)
        {
            return PolarityChange::Unchanged;
        }
        self.pending = None;
        if self.dark_ink == Some(wanted) {
            return PolarityChange::Unchanged;
        }
        self.dark_ink = Some(wanted);
        self.last_flip = Some(now);
        PolarityChange::Changed { snap: false }
    }

    /// Feeds a compositor `behind(light)` reading (`0..=255`), returning `true`
    /// when the resolved ink polarity for `style` changed.
    pub fn update(&mut self, style: &Style, light: u8) -> bool {
        self.update_at(style, light, Instant::now()).changed()
    }

    /// Returns `style` adapted to this surface's resolved backdrop polarity.
    #[must_use]
    pub fn style_for(self, style: &Style) -> Style {
        if !(style.glass || style.app_glass()) {
            return *style;
        }
        match self.dark_ink {
            Some(dark_ink) => style.for_glass_polarity(dark_ink),
            None => *style,
        }
    }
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
    /// Whether floating and shell glass surfaces resolve dark `#121212` ink
    /// (`true`) or white ink (`false`), falling back to the active scheme when
    /// no backdrop override is set.
    #[must_use]
    pub const fn glass_dark_ink(&self) -> bool {
        match self.glass_dark_ink {
            Some(dark_ink) => dark_ink,
            None => matches!(self.scheme, Scheme::Light),
        }
    }

    /// Adapts glass ink polarity to `dark_ink` (`true` for dark `#121212` ink
    /// over bright backdrops, `false` for white ink over dark/mid/vivid
    /// backdrops) without altering `self.scheme` or opaque window, card,
    /// dialog, and sidebar tokens.
    ///
    /// On shell glass (`self.glass == true`), semantic accent and status
    /// signals also match `dark_ink`. On in-app glass (`self.app_glass()`),
    /// regular page signals stay matched to `self.scheme` while
    /// [`Self::glass_accent`], [`Self::glass_destructive`], [`Self::lit`], and
    /// [`Self::tile_on`] follow `dark_ink`.
    ///
    /// Returns `*self` unchanged when both `self.glass` and `self.app_glass()`
    /// are `false`.
    #[must_use]
    pub fn for_glass_polarity(&self, dark_ink: bool) -> Self {
        if !(self.glass || self.glass_apps) {
            return *self;
        }
        let theme_dark_ink = matches!(self.scheme, Scheme::Light);
        let glass_dark_ink = (dark_ink != theme_dark_ink).then_some(dark_ink);
        if !self.glass {
            return Self {
                glass_dark_ink,
                ..*self
            };
        }
        let polarity_scheme = if dark_ink {
            Scheme::Light
        } else {
            Scheme::Dark
        };
        let (destructive, success, warning) = crate::status_signals(polarity_scheme);
        Self {
            glass_dark_ink,
            accent: crate::accent_signal(self.accent_rgb, polarity_scheme),
            destructive,
            success,
            warning,
            error: destructive,
            ..*self
        }
    }

    pub fn glass(&self, tier: Tier) -> Glass {
        let light = self.glass_dark_ink();
        let fill = match tier {
            Tier::Dialog => {
                let background = if light {
                    rgb(0xf9fafc, 0.7)
                } else {
                    rgb(0x232427, 0.52)
                };
                mixed(
                    background,
                    within_glass(self.accent.background, light),
                    self.glass_tint,
                )
            }
            Tier::Backdrop => {
                let background = if light {
                    rgb(0xf9fafc, 0.08)
                } else {
                    rgb(0x17181b, 0.22)
                };
                tinted(
                    background,
                    within_glass(self.accent.background, light),
                    self.glass_tint * 1.5,
                )
            }
            Tier::Bar | Tier::Card | Tier::Menu => {
                unified_glass_fill(tier, self.glass_clarity, self.accent_rgb, self.glass_tint)
            }
        };
        Glass {
            frost: match tier {
                Tier::Bar => 2,
                Tier::Card | Tier::Menu | Tier::Dialog => 4,
                Tier::Backdrop => 6,
            },
            dark_content: light,
            fill,
            foreground: if light { LIGHT_GLASS_INK } else { WHITE },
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
        glass.fill = unified_glass_fill(
            tier,
            self.glass_apps_clarity,
            self.accent_rgb,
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
            foreground: if light { LIGHT_GLASS_INK } else { WHITE },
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
            foreground: if light { LIGHT_GLASS_INK } else { WHITE },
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
        let light = self.glass_dark_ink();
        Lens {
            frost: 0,
            dark_content: light,
            fill: white(0.05),
            depth: shadow(2.0, 10.0, black(if light { 0.16 } else { 0.28 })),
        }
    }

    pub fn inset(&self) -> Inset {
        Inset {
            rim: if self.glass_dark_ink() {
                black(0.10)
            } else {
                white(0.14)
            },
        }
    }
}

/// `accent` as it is laid over glass: kept within the encoded luminance bounds
/// dark and light glass allow so that text reads on tinted glass as it does on
/// plain glass. Darkened, it keeps its hue; lightened, it takes in white.
pub(crate) fn within_glass(accent: Color, light: bool) -> Color {
    const BRIGHTEST_UNDER_DARK: f32 = 0.40;
    const DARKEST_UNDER_LIGHT: f32 = 0.60;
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
    let amount = amount.clamp(0.0, 1.0);
    let alpha = base[3];
    if alpha <= 0.0 {
        return [0.0; 4];
    }
    let channel = |at: usize| base[at] * (1.0 - amount) + over[at] * amount;
    [channel(0), channel(1), channel(2), alpha]
}

fn unified_glass_fill(tier: Tier, clarity: f32, accent_rgb: u32, glass_tint: f32) -> Color {
    let alpha = match tier {
        Tier::Bar | Tier::Dialog | Tier::Backdrop => 0.08 - 0.05 * clarity,
        Tier::Card | Tier::Menu => 0.11 - 0.08 * clarity,
    };
    let base = rgb(0xf2f4f8, alpha);
    tinted(base, rgb(accent_rgb, 1.0), glass_tint * 1.25)
}

fn tinted(base: Color, tint: Color, wash: f32) -> Color {
    let wash = wash.clamp(0.0, 1.0);
    if wash <= 0.0 {
        return base;
    }
    let base_alpha = base[3].clamp(0.0, 1.0);
    let out_alpha = wash + base_alpha * (1.0 - wash);
    if out_alpha <= 0.0 {
        return [0.0; 4];
    }
    let base_weight = base_alpha * (1.0 - wash);
    let channel = |at: usize| (tint[at] * wash + base[at] * base_weight) / out_alpha;
    [channel(0), channel(1), channel(2), out_alpha]
}
