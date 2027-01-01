use meridian_canvas::{Color, Contrast, DropShadow, Filter, Point, Sine};
use meridian_motion::Spring;
use meridian_style::{Scheme, Style, Tier};

use super::Key;

/// What a view is painted in: a color; the foreground it is drawn in at
/// an opacity of its own, as CSS's `alpha(currentColor, …)`; or a paint
/// of the style, worked out from the style of the surface it shows on, so
/// that it follows light and dark and the accent. [`crate::paint`] names
/// the style's paints.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub enum Paint {
    Color(Color),
    Foreground(f32),
    /// The paint `of` makes of the style, at `opacity`.
    Styled {
        of: fn(&Style) -> Paint,
        opacity: f32,
    },
}

impl PartialEq for Paint {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Color(one), Self::Color(other)) => one == other,
            (Self::Foreground(one), Self::Foreground(other)) => one == other,
            (
                Self::Styled { of, opacity },
                Self::Styled {
                    of: other,
                    opacity: other_opacity,
                },
            ) => std::ptr::fn_addr_eq(*of, *other) && opacity == other_opacity,
            _ => false,
        }
    }
}

impl From<Color> for Paint {
    fn from(color: Color) -> Self {
        Self::Color(color)
    }
}

impl Paint {
    /// The paint `of` makes of the style of the surface it shows on.
    pub const fn styled(of: fn(&Style) -> Paint) -> Self {
        Self::Styled { of, opacity: 1.0 }
    }

    /// It at `opacity` of its own.
    #[must_use]
    pub const fn opacity(self, opacity: f32) -> Self {
        match self {
            Self::Color(color) => Self::Color(meridian_style::alpha(color, opacity)),
            Self::Foreground(alpha) => Self::Foreground(alpha * opacity),
            Self::Styled { of, opacity: own } => Self::Styled {
                of,
                opacity: own * opacity,
            },
        }
    }

    pub(crate) fn in_style(self, style: &Style) -> Self {
        match self {
            Self::Styled { of, opacity } => of(style).in_style(style).opacity(opacity),
            paint => paint,
        }
    }

    pub(crate) fn over(self, foreground: Color) -> Color {
        match self {
            Self::Color(color) => color,
            Self::Foreground(alpha) => meridian_style::alpha(foreground, alpha),
            Self::Styled { .. } => {
                unreachable!("a view's paints are worked out before it is laid out")
            }
        }
    }
}

/// What a view is filled with: a paint, or a gradient shading straight
/// down from its top color to its bottom one, as CSS's
/// `linear-gradient(top, bottom)`.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum Fill {
    Paint(Paint),
    Gradient { top: Color, bottom: Color },
}

impl From<Paint> for Fill {
    fn from(paint: Paint) -> Self {
        Self::Paint(paint)
    }
}

impl From<Color> for Fill {
    fn from(color: Color) -> Self {
        Self::Paint(Paint::Color(color))
    }
}

impl Fill {
    fn in_style(self, style: &Style) -> Self {
        match self {
            Self::Paint(paint) => Self::Paint(paint.in_style(style)),
            gradient @ Self::Gradient { .. } => gradient,
        }
    }

    pub(crate) fn over(self, foreground: Color) -> (Color, Option<Color>) {
        match self {
            Self::Paint(paint) => (paint.over(foreground), None),
            Self::Gradient { top, bottom } => (top, Some(bottom)),
        }
    }
}

/// What is behind a surface, seen blurred or refracted through a view.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glass {
    /// `0` for a clear refractive optical lens with no downsampled blur, or
    /// `1`..=[`meridian_canvas::limits::FROST`] for frosted glass.
    pub frost: u8,
    pub contrast: Contrast,
    pub opacity: f32,
    /// How far up from its bottom edge it fades out, so that what is under
    /// it shows sharp again below; 0 for a sharp edge.
    pub fade: f32,
    /// Top, right, bottom, left: sides attached to a window or bar edge
    /// where bevel refraction and the optical rim stop.
    pub at_edge: [bool; 4],
    /// Whether the glass samples what lies behind the whole window instead
    /// of earlier sibling views in the same canvas.
    pub behind_window: bool,
}

impl Glass {
    /// Frosted glass with `frost` blur level and `contrast` polarity.
    #[must_use]
    pub const fn frosted(frost: u8, contrast: Contrast) -> Self {
        Self {
            frost,
            contrast,
            opacity: 1.0,
            fade: 0.0,
            at_edge: [false; 4],
            behind_window: false,
        }
    }

    /// Clear refractive optical lens (`frost == 0`) with no downsampled blur
    /// and no frosted contrast veiling.
    #[must_use]
    pub const fn lens(contrast: Contrast) -> Self {
        Self {
            frost: 0,
            contrast,
            opacity: 1.0,
            fade: 0.0,
            at_edge: [false; 4],
            behind_window: false,
        }
    }

    /// Glass for `tier` using the session's shared `style` tokens:
    /// `Tier::Bar` uses adaptive physical crystal (`Contrast::AdaptiveDark`
    /// in Dark mode, `Contrast::Adaptive` in Light mode, `frost = 2`) on shell
    /// surfaces, scheme-anchored physical crystal (`Contrast::Dark` in Dark
    /// mode, `Contrast::Light` in Light mode, `frost = 3`) on standard app
    /// pages, background-luminance-anchored crystal on custom-background app
    /// pages, and dark-anchored physical crystal (`Contrast::Dark`,
    /// `frost = 3`) inside dark-scrim lightboxes and video controls;
    /// `Tier::Card` and `Tier::Menu` use theme-toned frosted glass
    /// (`Contrast::None`, zero bevel refraction).
    #[must_use]
    pub fn for_tier(style: &Style, tier: Tier) -> Self {
        let glass = crate::view::widget::material::surface_glass(style, tier);
        match tier {
            Tier::Card | Tier::Menu => {
                Self::frosted(glass.frost, Contrast::None).at_edge([true; 4])
            }
            Tier::Bar => {
                let contrast = match crate::view::making::active_glass_scope() {
                    Some(GlassScope::Dark) => Contrast::Dark,
                    Some(GlassScope::Light) => Contrast::Light,
                    Some(GlassScope::Scheme) => Self::scheme_contrast(style),
                    Some(GlassScope::Adaptive) => Self::adaptive_contrast(style),
                    None => {
                        if style.glass {
                            Self::adaptive_contrast(style)
                        } else {
                            Self::scheme_contrast(style)
                        }
                    }
                };
                Self::frosted(glass.frost, contrast)
            }
            Tier::Dialog | Tier::Backdrop => Self::frosted(
                glass.frost,
                if glass.dark_content {
                    Contrast::Light
                } else {
                    Contrast::Dark
                },
            ),
        }
    }

    const fn scheme_contrast(style: &Style) -> Contrast {
        if matches!(style.scheme, Scheme::Dark) {
            Contrast::Dark
        } else {
            Contrast::Light
        }
    }

    const fn adaptive_contrast(style: &Style) -> Contrast {
        if matches!(style.scheme, Scheme::Dark) {
            Contrast::AdaptiveDark
        } else {
            Contrast::Adaptive
        }
    }

    /// Adaptive physical crystal bar glass (`Contrast::AdaptiveDark` in Dark
    /// mode, `Contrast::Adaptive` in Light mode) for shell bar surfaces.
    #[must_use]
    pub fn for_adaptive_bar(style: &Style) -> Self {
        let contrast = match crate::view::making::active_glass_scope() {
            Some(GlassScope::Dark) => Contrast::Dark,
            Some(GlassScope::Light) => Contrast::Light,
            _ => Self::adaptive_contrast(style),
        };
        Self::frosted(
            crate::view::widget::material::surface_glass(style, Tier::Bar).frost,
            contrast,
        )
    }

    /// Physical refractive crystal glass mounted over a theme-toned frosted
    /// shell frame, sharing `frost` and `behind_window: true` so frame and
    /// mounted controls coalesce into one blur pyramid.
    #[must_use]
    pub(crate) fn for_mounted_crystal(style: &Style, dark_content: bool) -> Self {
        Self::frosted(
            style.crystal_control().frost,
            if dark_content {
                Contrast::Light
            } else {
                Contrast::Dark
            },
        )
        .behind_window(true)
    }

    /// Clear refractive optical drag lens using the session's shared `style`
    /// lens tokens.
    #[must_use]
    pub fn for_lens(style: &Style) -> Self {
        Self::frosted(style.lens().frost, Contrast::Clear)
    }

    /// Subdued docked sidebar glass sampling what lies behind the window using
    /// `style.app_sidebar_glass()`.
    #[must_use]
    pub fn for_sidebar(style: &Style) -> Self {
        Self::frosted(style.app_sidebar_glass().frost, Contrast::None)
            .at_edge([true; 4])
            .behind_window(true)
    }

    /// Sets the glass opacity (`0.0`..=`1.0`).
    #[must_use]
    pub const fn opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity;
        self
    }

    /// Sets how far up from the bottom edge the glass fades out.
    #[must_use]
    pub const fn fade(mut self, fade: f32) -> Self {
        self.fade = fade;
        self
    }

    /// Marks sides (`[top, right, bottom, left]`) attached to a window or
    /// bar edge where bevel refraction and the optical rim stop.
    #[must_use]
    pub const fn at_edge(mut self, at_edge: [bool; 4]) -> Self {
        self.at_edge = at_edge;
        self
    }

    /// Samples what lies behind the window surface instead of earlier
    /// sibling views in the same canvas.
    #[must_use]
    pub const fn behind_window(mut self, behind_window: bool) -> Self {
        self.behind_window = behind_window;
        self
    }
}

/// A shadow of a view's rounded rectangle, as CSS's box-shadow has it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoxShadow {
    pub offset: Point,
    pub blur: f32,
    pub spread: f32,
    pub color: Color,
    pub inset: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GlassScope {
    Scheme,
    Light,
    Dark,
    Adaptive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum SurfaceAdapt {
    #[default]
    None,
    AccentFill,
    SubtleOutline,
    SubtleTrack,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Look {
    pub(crate) foreground: Option<Paint>,
    pub(crate) fill: Option<Fill>,
    pub(crate) hovered: Option<Fill>,
    pub(crate) pressed: Option<Fill>,
    pub(crate) drop_fill: Option<Fill>,
    pub(crate) hovered_foreground: Option<Paint>,
    pub(crate) focused: Option<Fill>,
    pub(crate) focus_within: bool,
    pub(crate) ringless: bool,
    pub(crate) touched_only: bool,
    pub(crate) hover_scope: bool,
    pub(crate) reveal_on_hover: bool,
    pub(crate) radii: [f32; 4],
    pub(crate) corner_scale: Option<CornerScaling>,
    pub(crate) border: Option<(f32, Paint)>,
    pub(crate) surface_rim: Option<meridian_style::SurfaceRim>,
    pub(crate) hovered_border: Option<(f32, Paint)>,
    pub(crate) drop_border: Option<(f32, Paint)>,
    pub(crate) surface_adapt: SurfaceAdapt,
    pub(crate) opacity: f32,
    pub(crate) keep_opacity_when_disabled: bool,
    pub(crate) glass: Option<Glass>,
    pub(crate) glass_scope: Option<GlassScope>,
    pub(crate) box_shadow: Option<BoxShadow>,
    pub(crate) drop_shadows: Vec<DropShadow>,
    pub(crate) clip: bool,
    pub(crate) filter: Option<Filter>,
    pub(crate) pressed_filter: Option<Filter>,
    pub(crate) sinks: bool,
    pub(crate) sticky: bool,
    pub(crate) offset: Point,
    pub(crate) offset_velocity: Option<Point>,
    pub(crate) drawn_at: Option<Point>,
    pub(crate) scale: f32,
    pub(crate) spatial_pose: Option<(f32, Point)>,
    pub(crate) turn: f32,
    pub(crate) owned_turn: Option<(bool, f32)>,
    pub(crate) held_scale: Option<f32>,
    pub(crate) held_lens: Option<crate::lens::HeldLens>,
    pub(crate) lens_only: bool,
    pub(crate) spring: Option<Spring>,
    pub(crate) held_instant: bool,
    pub(crate) transition: Option<(Spring, Key)>,
    pub(crate) transition_on_resize: bool,
    pub(crate) recolor: Option<Spring>,
    pub(crate) refusals: u32,
    pub(crate) leap: Option<Leap>,
    pub(crate) wave: Option<Wave>,
    pub(crate) pulse: bool,
    pub(crate) pulse_phase: Option<f32>,
    pub(crate) attention: u32,
    pub(crate) arrival: Option<Arrival>,
    pub(crate) folds: bool,
    pub(crate) fade: Option<FadeTransition>,
    pub(crate) fade_reversible: bool,
    pub(crate) fade_across_remount: bool,
    pub(crate) fade_on_load: Option<Spring>,
    pub(crate) held: Option<Point>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Arrival {
    pub(crate) from: Point,
    pub(crate) scale: f32,
    pub(crate) turn: Option<f32>,
    pub(crate) lift: f32,
    pub(crate) opacity: Option<f32>,
    pub(crate) key: Key,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct FadePose {
    pub(crate) scale: Option<f32>,
    pub(crate) offset: Point,
    pub(crate) turn: f32,
    pub(crate) lift: f32,
}

impl FadePose {
    pub(crate) fn is_active(self) -> bool {
        self.scale.is_some()
            || self.offset != Point::default()
            || self.turn != 0.0
            || self.lift > 0.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct FadeTransition {
    pub(crate) spring: Spring,
    pub(crate) scale: Option<f32>,
    pub(crate) offset: Point,
    pub(crate) turn: f32,
    pub(crate) lift: f32,
    pub(crate) children_only: bool,
}

impl FadeTransition {
    pub(crate) const fn pose(self) -> FadePose {
        FadePose {
            scale: self.scale,
            offset: self.offset,
            turn: self.turn,
            lift: self.lift,
        }
    }
}

impl Look {
    const DEFAULT: Self = Self {
        foreground: None,
        fill: None,
        hovered: None,
        hovered_foreground: None,
        pressed: None,
        drop_fill: None,
        focused: None,
        focus_within: false,
        ringless: false,
        touched_only: false,
        hover_scope: false,
        reveal_on_hover: false,
        radii: [0.0; 4],
        corner_scale: None,
        border: None,
        surface_rim: None,
        hovered_border: None,
        drop_border: None,
        surface_adapt: SurfaceAdapt::None,
        opacity: 1.0,
        keep_opacity_when_disabled: false,
        glass: None,
        glass_scope: None,
        box_shadow: None,
        drop_shadows: Vec::new(),
        clip: false,
        filter: None,
        pressed_filter: None,
        sinks: false,
        sticky: false,
        offset: Point { x: 0.0, y: 0.0 },
        offset_velocity: None,
        drawn_at: None,
        scale: 1.0,
        spatial_pose: None,
        turn: 0.0,
        owned_turn: None,
        held_scale: None,
        held_lens: None,
        lens_only: false,
        spring: None,
        held_instant: false,
        transition: None,
        transition_on_resize: false,
        recolor: None,
        refusals: 0,
        leap: None,
        wave: None,
        pulse: false,
        pulse_phase: None,
        attention: 0,
        folds: false,
        fade: None,
        fade_reversible: false,
        fade_across_remount: false,
        fade_on_load: None,
        arrival: None,
        held: None,
    };

    pub(super) fn in_style(&mut self, style: &Style) {
        self.foreground = self.foreground.map(|paint| paint.in_style(style));
        self.hovered_foreground = self.hovered_foreground.map(|paint| paint.in_style(style));
        for fill in [
            &mut self.fill,
            &mut self.hovered,
            &mut self.pressed,
            &mut self.drop_fill,
            &mut self.focused,
        ] {
            *fill = fill.map(|fill| fill.in_style(style));
        }
        self.border = self
            .border
            .map(|(width, paint)| (width, paint.in_style(style)));
        self.hovered_border = self
            .hovered_border
            .map(|(width, paint)| (width, paint.in_style(style)));
        self.drop_border = self
            .drop_border
            .map(|(width, paint)| (width, paint.in_style(style)));
        self.corner_scale.get_or_insert(CornerScaling::Scaled {
            scale: style.corner_scale,
            simple: style.simple_corners,
        });
    }

    pub(crate) fn drawn_radii(&self, width: f32, height: f32) -> [f32; 4] {
        let Some(scaling) = self.corner_scale else {
            return self.radii;
        };
        let half = width.min(height) / 2.0;
        let cap = |radius: f32, simple: bool| {
            if half <= 0.0 {
                radius
            } else if simple {
                radius.min(half)
            } else {
                radius.min(half / meridian_style::CONTINUOUS)
            }
        };
        match scaling {
            CornerScaling::Exact => self.radii,
            CornerScaling::Concentric { simple } => self.radii.map(|radius| cap(radius, simple)),
            CornerScaling::Scaled { scale, simple } => {
                let circle = (width - height).abs() < 0.5;
                self.radii.map(|radius| {
                    if half > 0.0 && radius >= half - 0.01 {
                        if circle {
                            radius
                        } else {
                            half * scale.min(1.0)
                        }
                    } else {
                        cap(radius * scale, simple)
                    }
                })
            }
        }
    }
}

impl Default for Look {
    fn default() -> Self {
        Self::DEFAULT
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct LookBox(Option<Box<Look>>);

impl LookBox {
    pub(crate) fn get_mut(&mut self) -> Option<&mut Look> {
        self.0.as_deref_mut()
    }

    pub(crate) fn get_or_insert(&mut self) -> &mut Look {
        self.0.get_or_insert_with(Box::default)
    }

    pub(crate) fn into_look(self) -> Look {
        self.0.map_or_else(Look::default, |look| *look)
    }
}

impl std::ops::Deref for LookBox {
    type Target = Look;

    fn deref(&self) -> &Look {
        static DEFAULT: Look = Look::DEFAULT;
        self.0.as_deref().unwrap_or(&DEFAULT)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Leap {
    pub(crate) by: (f32, f32),
    pub(crate) period: f32,
    pub(crate) leaps: u32,
}

impl Leap {
    pub(crate) fn curve(self) -> meridian_canvas::Curve {
        meridian_canvas::Curve::Leap {
            height: [self.by.0, self.by.1, 0.0, 0.0],
            period: self.period,
            leaps: self.leaps,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Wave {
    pub(crate) swing: f32,
    pub(crate) sines: [Sine; 3],
}

impl Wave {
    pub(crate) fn curve(self) -> meridian_canvas::Curve {
        meridian_canvas::Curve::Wave {
            swing: [0.0, -self.swing / 2.0, 0.0, self.swing],
            sines: self.sines,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Slide {
    pub(crate) span: f32,
    pub(crate) travel: f32,
}

impl Slide {
    pub(crate) fn curve(self, wait: f32) -> meridian_canvas::Curve {
        meridian_canvas::Curve::Sweep {
            span: [-self.span, 0.0, 0.0, 0.0],
            travel: self.travel,
            wait,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) enum CornerClearance {
    #[default]
    None,
    Scaled(f32),
    Panel,
    Menu,
}

impl CornerClearance {
    fn in_style(self, style: &Style) -> f32 {
        match self {
            Self::None => 0.0,
            Self::Scaled(base) => (base * style.corner_scale).max(0.0),
            Self::Panel => crate::app_window::panel_radius(style),
            Self::Menu => crate::menu::item_radius(style),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct BarEnds {
    pub(crate) start: f32,
    pub(crate) end: f32,
    pub(crate) start_corner: CornerClearance,
    pub(crate) end_corner: CornerClearance,
}

impl BarEnds {
    pub(crate) const fn fixed(start: f32, end: f32) -> Self {
        Self {
            start,
            end,
            start_corner: CornerClearance::None,
            end_corner: CornerClearance::None,
        }
    }

    pub(crate) const fn corners(start: CornerClearance, end: CornerClearance) -> Self {
        Self {
            start: 0.0,
            end: 0.0,
            start_corner: start,
            end_corner: end,
        }
    }

    pub(crate) fn resolve(&mut self, style: &Style) {
        self.start = self.start.max(self.start_corner.in_style(style));
        self.end = self.end.max(self.end_corner.in_style(style));
        self.start_corner = CornerClearance::None;
        self.end_corner = CornerClearance::None;
    }

    pub(crate) fn effective(mut self) -> (f32, f32) {
        if self.start_corner != CornerClearance::None || self.end_corner != CornerClearance::None {
            let style = Style::new(meridian_style::Choices::default());
            self.resolve(&style);
        }
        (self.start, self.end)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum CornerScaling {
    Scaled {
        scale: f32,
        simple: bool,
    },
    /// Radii are already scaled concentrically against a parent or child, so
    /// they never snap into the semantic-circle path.
    Concentric {
        simple: bool,
    },
    /// Radii are already resolved in logical pixels and must not be scaled
    /// again by the session corner scale.
    Exact,
}
