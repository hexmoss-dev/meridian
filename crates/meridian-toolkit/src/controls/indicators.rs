use meridian_motion::Spring;
use meridian_text::Font;

use crate::access::Role;
use crate::paint;
use crate::view::{
    Align, Insets, Length, Paint, Segment, Trace, View, WidgetAccess, WidgetLayout, WidgetLook,
    WidgetMotion, empty, label, overlay, path, row,
};
use crate::{IntoView, Widget};

pub(crate) const LEVEL: f32 = 6.0;
pub(crate) const LEVEL_TRACK: f32 = 0.15;
pub(super) const BATTERY_BODY: (f32, f32) = (1.45, 0.72);
pub(crate) const BATTERY_WRITTEN_ACROSS: f32 = 2.0;
const BATTERY_NUB: (f32, f32) = (0.1, 0.3);
pub(crate) const BATTERY_INSET: f32 = 2.0;
pub(crate) const BATTERY_OUTLINE: f32 = 0.5;
pub(crate) const BATTERY_UNDER_WRITING: f32 = 0.45;
const BATTERY_FONT: Font = Font::HEADING.size(8.0);
/// How tall a progress bar is, how wide at least, and how much of the
/// color drawn on it its track is.
pub(crate) const PROGRESS: f32 = 8.0;
pub(crate) const PROGRESS_LEAST: f32 = 150.0;
pub(crate) const PROGRESS_TRACK: f32 = 0.15;

/// Semantic role of a compact [`badge`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BadgeKind {
    #[default]
    Neutral,
    Accent,
    Success,
    Warning,
    Error,
}

/// Compact rounded pill showing short status text (`text`) in the semantic
/// style of `kind`.
#[track_caller]
pub fn badge<M>(text: impl Into<String>, kind: BadgeKind) -> View<M> {
    let (bg, fg) = match kind {
        BadgeKind::Neutral => (Paint::Foreground(0.10), Paint::Foreground(0.85)),
        BadgeKind::Accent => (paint::ACCENT_SOFT, paint::ACCENT_TEXT),
        BadgeKind::Success => (paint::SUCCESS.opacity(0.16), paint::SUCCESS_TEXT),
        BadgeKind::Warning => (paint::WARNING.opacity(0.18), paint::WARNING_TEXT),
        BadgeKind::Error => (paint::ERROR.opacity(0.16), paint::ERROR_TEXT),
    };
    overlay([label(text)
        .font(Font::SMALL.bold())
        .color(fg)
        .align(Align::Center, Align::Center)
        .margin(Insets::xy(8.0, 2.0))])
    .min_size(0.0, 20.0)
    .radius(meridian_style::control_radius(20.0))
    .background(bg)
    .align(Align::Center, Align::Center)
    .into()
}

/// Numeric badge for unread or pending counts: hidden at `0`, capped at
/// `"99+"` past 99, using tabular digits in the accent color.
#[track_caller]
pub fn count_badge<M>(count: u32) -> Option<View<M>> {
    if count == 0 {
        return None;
    }
    let text = if count > 99 {
        "99+".to_owned()
    } else {
        count.to_string()
    };
    Some(
        overlay([label(text)
            .font(Font::SMALL.bold().tabular())
            .color(paint::ON_ACCENT)
            .align(Align::Center, Align::Center)
            .margin(Insets::x(6.0))])
        .min_size(20.0, 20.0)
        .radius(meridian_style::control_radius(20.0))
        .background(paint::ACCENT)
        .align(Align::Center, Align::Center)
        .into(),
    )
}

/// A level indicator, from [`level_bar`], with optional warning and danger
/// thresholds.
#[must_use]
pub struct LevelBar<M> {
    bar: View<M>,
    level: f32,
    top: f32,
    warn_at: Option<f32>,
    danger_at: Option<f32>,
}

/// How full something is, `level` of `top`: a faint pill filled in the
/// color drawn on it, and in the destructive color past 1 where `top`
/// lets it go further, or tinted at custom [`LevelBar::warn_at`] /
/// [`LevelBar::danger_at`] thresholds. The fill glides to a level it
/// changes to.
#[track_caller]
pub fn level_bar<M>(level: f32, top: f32) -> LevelBar<M> {
    let round = meridian_style::control_radius(LEVEL);
    let max = if top.is_finite() && top > 0.0 {
        top
    } else {
        1.0
    };
    let value = if level.is_finite() {
        level.clamp(0.0, max)
    } else {
        0.0
    };
    LevelBar {
        bar: overlay(Vec::<View<M>>::new())
            .min_size(0.0, LEVEL)
            .radius(round)
            .background(Paint::Foreground(LEVEL_TRACK))
            .role(Role::ProgressIndicator)
            .accessible_progress(f64::from(value), (0.0, f64::from(max)))
            .into(),
        level,
        top,
        warn_at: None,
        danger_at: None,
    }
}

impl<M> LevelBar<M> {
    /// Tints the bar fill in the warning color at or above `threshold` (in
    /// the same units as `level`).
    pub fn warn_at(mut self, threshold: f32) -> Self {
        self.warn_at = Some(threshold);
        self
    }

    /// Tints the bar fill in the error/destructive color at or above
    /// `threshold` (in the same units as `level`).
    pub fn danger_at(mut self, threshold: f32) -> Self {
        self.danger_at = Some(threshold);
        self
    }
}

impl<M> From<LevelBar<M>> for View<M> {
    fn from(level_bar: LevelBar<M>) -> Self {
        let LevelBar {
            mut bar,
            level,
            top,
            warn_at,
            danger_at,
        } = level_bar;
        let share = |part: f32| part / top.max(f32::EPSILON);
        let round = meridian_style::control_radius(LEVEL);
        let mut parts = Vec::new();
        if warn_at.is_some() || danger_at.is_some() {
            let fill = if danger_at.is_some_and(|at| level >= at) {
                paint::DESTRUCTIVE
            } else if warn_at.is_some_and(|at| level >= at) {
                paint::WARNING
            } else {
                Paint::Foreground(1.0)
            };
            parts.push(
                empty()
                    .width_fraction(share(level.clamp(0.0, top.max(0.0))))
                    .radius(round)
                    .background(fill)
                    .animate(Spring::QUICK),
            );
        } else {
            let louder = level > 1.0;
            let normal = empty()
                .width_fraction(share(level.min(1.0)))
                .radii(if louder {
                    [round, 0.0, 0.0, round]
                } else {
                    [round; 4]
                })
                .background(Paint::Foreground(1.0))
                .animate(Spring::QUICK)
                .key("normal");
            if louder {
                parts.push(
                    empty()
                        .width_fraction(share(level))
                        .radius(round)
                        .background(paint::DESTRUCTIVE)
                        .animate(Spring::QUICK)
                        .key("overdrive"),
                );
            }
            parts.push(normal);
        }
        bar.kind = crate::view::Kind::Overlay(parts);
        bar
    }
}

impl<M> IntoView<M> for LevelBar<M> {}

impl<M> Widget for LevelBar<M> {
    type Message = M;

    fn with_view(self, change: impl FnOnce(View<M>) -> View<M>) -> Self {
        Self {
            bar: change(self.bar),
            ..self
        }
    }
}

/// What a battery's icon shows of it.
#[must_use]
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Charge {
    /// How full it is, from 0 to 1.
    pub level: f32,
    /// Charging, which a bolt after it shows.
    pub charging: bool,
    pub tint: Tint,
    /// Its percentage written inside it.
    pub written: bool,
}

impl Charge {
    /// A battery charge at `level` (clamped to `0.0..=1.0` when drawn).
    pub const fn new(level: f32) -> Self {
        Self {
            level,
            charging: false,
            tint: Tint::Plain,
            written: false,
        }
    }

    /// Whether to show the charging bolt beside the battery.
    pub const fn charging(mut self, charging: bool) -> Self {
        self.charging = charging;
        self
    }

    /// Semantic tint applied to the battery fill.
    pub const fn tint(mut self, tint: Tint) -> Self {
        self.tint = tint;
        self
    }

    /// Whether to write the numeric percentage inside the battery body.
    pub const fn written(mut self, written: bool) -> Self {
        self.written = written;
        self
    }
}

/// What colors a battery: green on its charger, amber saving power or
/// low, red nearly empty; otherwise the color around it.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tint {
    Plain,
    Plugged,
    Low,
    Critical,
}

impl Tint {
    /// The tint of a battery `percentage` full, on its charger or not and
    /// with Power Saver on or not, at the percentages it is `low` and
    /// `critical` at.
    pub fn of(percentage: f64, plugged: bool, saving: bool, low: f64, critical: f64) -> Self {
        if plugged {
            Self::Plugged
        } else if percentage <= critical {
            Self::Critical
        } else if saving || percentage <= low {
            Self::Low
        } else {
            Self::Plain
        }
    }
}

/// A battery lying on its side, `height` pixels tall at most: an outline
/// with a nub at its right end, filled from the left as far as it is
/// charged, in the color its tint gives it or that around it; its
/// percentage written in it when asked, the fill faint under it; and a bolt
/// after it while it charges.
#[track_caller]
pub fn battery<M>(charge: &Charge, height: impl Into<Length>) -> View<M> {
    let height = height.into().0;
    let tinted = match charge.tint {
        Tint::Plain => None,
        Tint::Plugged => Some(paint::SUCCESS_TEXT),
        Tint::Low => Some(paint::WARNING_TEXT),
        Tint::Critical => Some(paint::ERROR_TEXT),
    };
    let tint = |view: View<M>| match tinted {
        Some(tint) => view.foreground(tint),
        None => view,
    };
    let across = if charge.written {
        BATTERY_WRITTEN_ACROSS
    } else {
        BATTERY_BODY.0
    } * height;
    let down = BATTERY_BODY.1 * height;
    let round = down / 4.0;
    let level = if charge.level.is_finite() {
        charge.level.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let fill = tint(
        empty()
            .width_fraction(level)
            .radius((round - BATTERY_INSET / 2.0).max(1.0))
            .background(Paint::Foreground(if charge.written {
                BATTERY_UNDER_WRITING
            } else {
                1.0
            }))
            .animate(Spring::QUICK),
    );
    let mut inside: Vec<View<M>> = vec![
        crate::overlay![fill]
            .margin(Insets::all(BATTERY_INSET))
            .into(),
    ];
    if charge.written {
        inside.push(
            label(format!("{}", (level * 100.0).round()))
                .font(BATTERY_FONT)
                .align(Align::Center, Align::Center)
                .into(),
        );
    }
    let body: View<M> = overlay(inside)
        .min_size(across, down)
        .radius(round)
        .border(1.0, Paint::Foreground(BATTERY_OUTLINE))
        .into();
    let nub = empty()
        .min_size(BATTERY_NUB.0 * height, BATTERY_NUB.1 * height)
        .radii([0.0, round, round, 0.0])
        .background(Paint::Foreground(BATTERY_OUTLINE))
        .align(Align::Start, Align::Center);
    let mut parts = vec![body.align(Align::Start, Align::Center), nub];
    if charge.charging {
        parts.push(tint(
            path(
                vec![
                    Segment::Move(0.62, 0.0),
                    Segment::Line(0.08, 0.58),
                    Segment::Line(0.46, 0.58),
                    Segment::Line(0.34, 1.0),
                    Segment::Line(0.92, 0.4),
                    Segment::Line(0.54, 0.4),
                    Segment::Close,
                ],
                Trace::Fill(Paint::Foreground(1.0)),
            )
            .min_size(down * 0.6, down)
            .align(Align::Start, Align::Center)
            .into(),
        ));
    }
    row(parts).spacing(1.0).into()
}

/// How far something has got, `fraction` of the way: a faint pill filled
/// in `fill`, as the accent's or a signal's background, up to there.
#[track_caller]
pub fn progress<M>(fill: impl Into<Paint>, fraction: f32) -> View<M> {
    let round = meridian_style::control_radius(PROGRESS);
    let fraction = if fraction.is_finite() {
        fraction.clamp(0.0, 1.0)
    } else {
        0.0
    };
    crate::overlay![
        empty()
            .width_fraction(fraction)
            .radius(round)
            .background(fill.into())
            .animate(Spring::QUICK)
    ]
    .min_size(PROGRESS_LEAST, PROGRESS)
    .radius(round)
    .background(Paint::Foreground(PROGRESS_TRACK))
    .role(Role::ProgressIndicator)
    .accessible_progress(f64::from(fraction) * 100.0, (0.0, 100.0))
    .into()
}
