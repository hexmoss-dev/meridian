//! The desktop's parts and controls in the session's style: what every
//! component makes its cards and buttons of, so that none paints its own.

use meridian_text::Font;
use std::rc::Rc;

use meridian_canvas::{Color, Point};
use meridian_motion::Spring;
use meridian_style::{Card, Scheme, Shadow, Style, Tier};

use crate::access::Role;
use crate::density;
use crate::haptics::Haptic;
use crate::paint;
use crate::view::{
    Align, BoxShadow, Glass, Insets, Length, Look, Paint, Phase, Segment, Touch, Trace, View,
    WidgetAccess, WidgetInput, WidgetLayout, WidgetLook, WidgetMaterial, WidgetMotion, empty, icon,
    label, overlay, path, row, stack,
};
use crate::{IntoView, Widget};

pub(crate) const RADIO: f32 = 20.0;
pub(crate) const RADIO_DOT: f32 = 6.0;
pub(crate) const RING: f32 = 1.5;
pub(crate) const RADIO_RING: f32 = 0.12;
pub(crate) const CHECK_TICK: f32 = 14.0;
pub(crate) const CHECK_DASH_WIDTH: f32 = 10.0;
pub(crate) const CHECK_DASH_HEIGHT: f32 = 2.0;
const SWATCH_RING: Color = [1.0, 1.0, 1.0, 0.18];
pub(crate) const LEVEL: f32 = 6.0;
pub(crate) const LEVEL_TRACK: f32 = 0.15;
pub(crate) const LEVEL_RADIUS: f32 = 10.0;
pub(crate) const LEVEL_SIDES: f32 = 10.0;
pub(crate) const LEVEL_SPACING: f32 = 8.0;
const LEVEL_VALUE_SHOWS: f32 = 0.6;
const LEVEL_FONT: Font = Font::SMALL.bold();
const BATTERY_BODY: (f32, f32) = (1.45, 0.72);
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

/// A patch of `color`, ringed faintly so that it shows on a card of much
/// the same color. Its corners are its own.
#[track_caller]
pub fn swatch<M>(color: Color) -> View<M> {
    empty().background(color).border(1.0, SWATCH_RING)
}

/// The symbolic icon `name`, `size` pixels across, fading into another
/// put in its place.
#[track_caller]
pub fn symbol<M>(name: impl Into<String>, size: impl Into<Length>) -> View<M> {
    let name = name.into();
    stack(&name, [icon(&name, size).key(&name)])
        .crossfade(Spring::QUICK)
        .into()
}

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
    let level = charge.level.clamp(0.0, 1.0);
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
    let fraction = fraction.clamp(0.0, 1.0);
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

/// One choice among others: a faint ring, or, chosen, a disc in the
/// accent with a dot in it.
#[track_caller]
pub fn radio<M>(chosen: bool) -> View<M> {
    let disc = crate::overlay![
        empty()
            .min_size(RADIO_DOT, RADIO_DOT)
            .radius(RADIO_DOT / 2.0)
            .background(Paint::Foreground(1.0))
            .align(Align::Center, Align::Center)
            .scale(if chosen { 1.0 } else { 0.5 })
            .opacity(if chosen { 1.0 } else { 0.0 })
            .animate(Spring::QUICK)
    ]
    .min_size(RADIO, RADIO)
    .align(Align::Center, Align::Center)
    .radius(RADIO / 2.0)
    .color_transition(Spring::QUICK)
    .role(Role::RadioButton)
    .toggled(chosen);
    if chosen {
        disc.background(paint::ACCENT)
            .foreground(paint::ON_ACCENT)
            .into()
    } else {
        disc.border(RING, Paint::Foreground(RADIO_RING)).into()
    }
}

/// Visual and accessible state of a checkbox ([`check`] or [`check_state`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CheckState {
    #[default]
    Unchecked,
    Checked,
    Mixed,
}

impl CheckState {
    /// Whether the state is [`Self::Checked`].
    #[must_use]
    pub const fn is_checked(self) -> bool {
        matches!(self, Self::Checked)
    }

    /// Whether the state is [`Self::Mixed`].
    #[must_use]
    pub const fn is_mixed(self) -> bool {
        matches!(self, Self::Mixed)
    }

    pub(crate) const fn to_accesskit(self) -> accesskit::Toggled {
        match self {
            Self::Unchecked => accesskit::Toggled::False,
            Self::Checked => accesskit::Toggled::True,
            Self::Mixed => accesskit::Toggled::Mixed,
        }
    }

    #[cfg(any(test, feature = "testing"))]
    pub(crate) const fn from_accesskit(toggled: accesskit::Toggled) -> Self {
        match toggled {
            accesskit::Toggled::False => Self::Unchecked,
            accesskit::Toggled::True => Self::Checked,
            accesskit::Toggled::Mixed => Self::Mixed,
        }
    }
}

impl From<bool> for CheckState {
    fn from(checked: bool) -> Self {
        if checked {
            Self::Checked
        } else {
            Self::Unchecked
        }
    }
}

/// One of a few that may each be chosen: a faint ring, or, checked, a
/// disc in the accent with a tick in it.
///
/// For a tri-state checkbox that also represents a partial selection, see
/// [`check_state`].
#[doc(alias = "checkbox")]
#[track_caller]
pub fn check<M>(checked: bool) -> View<M> {
    check_state(CheckState::from(checked))
}

/// A checkbox in `state`: a faint outline when [`CheckState::Unchecked`],
/// filled in the accent with a tick when [`CheckState::Checked`], or filled
/// in the accent with a centered horizontal bar when [`CheckState::Mixed`].
#[doc(alias = "checkbox")]
#[doc(alias = "indeterminate")]
#[track_caller]
pub fn check_state<M>(state: CheckState) -> View<M> {
    let filled = state != CheckState::Unchecked;
    let checked = state == CheckState::Checked;
    let mixed = state == CheckState::Mixed;
    let tick = icon("object-select-symbolic", CHECK_TICK)
        .align(Align::Center, Align::Center)
        .scale(if checked { 1.0 } else { 0.5 })
        .opacity(if checked { 1.0 } else { 0.0 })
        .animate(Spring::QUICK);
    let dash = empty()
        .min_size(CHECK_DASH_WIDTH, CHECK_DASH_HEIGHT)
        .radius(CHECK_DASH_HEIGHT / 2.0)
        .background(Paint::Foreground(1.0))
        .align(Align::Center, Align::Center)
        .scale(if mixed { 1.0 } else { 0.5 })
        .opacity(if mixed { 1.0 } else { 0.0 })
        .animate(Spring::QUICK);
    let disc = crate::overlay![tick, dash]
        .min_size(RADIO, RADIO)
        .align(Align::Center, Align::Center)
        .radius(meridian_style::control_radius(RADIO))
        .color_transition(Spring::QUICK)
        .role(Role::CheckBox)
        .toggled_state(state);
    if filled {
        disc.background(paint::ACCENT)
            .foreground(paint::ON_ACCENT)
            .into()
    } else {
        disc.border(RING, Paint::Foreground(RADIO_RING)).into()
    }
}

pub(crate) const TOOLTIP: f32 = 28.0;
pub(crate) const TOOLTIP_SIDES: f32 = 10.0;

#[track_caller]
pub(crate) fn tooltip<M>(text: &str) -> View<M> {
    crate::overlay![
        label(text)
            .margin(Insets {
                top: 0.0,
                right: TOOLTIP_SIDES,
                bottom: 0.0,
                left: TOOLTIP_SIDES,
            })
            .align(Align::Fill, Align::Center)
    ]
    .min_size(0.0, TOOLTIP)
    .radius(meridian_style::control_radius(TOOLTIP))
    .part(Tier::Menu)
    .into()
}

#[cfg(any(test, all(feature = "testing", feature = "own-drawing")))]
pub(crate) const SLIDER: f32 = meridian_style::Density::Default.metrics().slider_height;
#[cfg(all(feature = "testing", feature = "own-drawing"))]
pub(crate) const SLIDER_TRACK: f32 = meridian_style::Density::Default.metrics().slider_track;
#[cfg(any(test, all(feature = "testing", feature = "own-drawing")))]
pub(crate) const SLIDER_KNOB: f32 = meridian_style::Density::Default.metrics().slider_knob;
const SLIDER_TOUCH_SLOP: f32 = 8.0;
const TRACK_SHARE: f32 = 0.15;
const TRACK_HOVERED: f32 = 0.2;
pub(crate) const HELD_KNOB: f32 = 1.3;
const LEVEL_LIGHT: Color = [1.0, 1.0, 1.0, 0.55];
const WHITE: Color = [1.0, 1.0, 1.0, 1.0];

/// Where something is set along a slider, `value` from none to all of
/// it: a thin faint track filled in the accent up to a round knob, which
/// grows while it is held. It stretches across the room it is given. A
/// finger or the pointer landing on it sets it where it lands, and moving
/// slides it, each time telling `slid` the value it is set to and whether
/// it is still held.
#[track_caller]
pub fn slider<M: 'static>(value: f32, slid: impl Fn(f32, bool) -> M + 'static) -> View<M> {
    track_and_knob(value, Some(1.0), None, None, slid)
}

/// Where something is set between two ends, `value` from one to the
/// other, as [`slider`] is but with its track not filled and its middle
/// marked under it, as a balance between left and right is. Slid near its
/// middle, it rests there.
#[track_caller]
pub fn balance_slider<M: 'static>(value: f32, slid: impl Fn(f32, bool) -> M + 'static) -> View<M> {
    let middle = empty()
        .min_size(1.0, MARK)
        .background(Paint::Foreground(0.3))
        .align(Align::Center, Align::End);
    crate::overlay![track_and_knob(value, None, None, Some(0.5), slid), middle].into()
}

pub(crate) const MARK: f32 = 6.0;

/// A volume's slider, `value` from none to `top`: the track past 1 filled
/// in the destructive color, louder than normal, and lit over it up to
/// `level` of `top`, as loud as the sound heard is. The light glides to a
/// level it changes to. It tells `slid` values from none to `top`.
#[track_caller]
pub fn volume_slider<M: 'static>(
    value: f32,
    top: f32,
    level: f32,
    slid: impl Fn(f32, bool) -> M + 'static,
) -> View<M> {
    let top = top.max(f32::EPSILON);
    track_and_knob(
        value / top,
        Some(1.0 / top),
        Some(level / top),
        None,
        move |share, held| slid(share * top, held),
    )
}

/// A level in the shell, `value` from none to `top`: the whole bar is the
/// slider, and the value fills it with the accent's soft tint from its
/// start; past 1 the fill is the destructive color's, as a volume louder
/// than normal is. `symbol` and `name` show inside it at its start, the
/// value in percent at its end and `end` after that. A button among them takes its own presses. It is
/// `height` tall and tells `slid` values from none to `top`.
#[track_caller]
pub fn level_slider<M: 'static>(
    (symbol, name): (View<M>, String),
    end: Option<View<M>>,
    (value, top): (f32, f32),
    height: f32,
    slid: impl Fn(f32, bool) -> M + 'static,
) -> View<M> {
    let top = top.max(f32::EPSILON);
    let share = (value / top).clamp(0.0, 1.0);
    let bar = level_fill(share, value > 1.0, height).control(true);
    crate::overlay![
        sliding(bar, name.clone(), (share, top), slid),
        level_inside(symbol, Some(name), value, end),
    ]
    .into()
}

/// A level on what it is drawn on, as [`level_slider`] is but with only
/// `symbol` inside at its start and the value at its end: `name` is told
/// to assistive technologies alone.
#[track_caller]
pub fn level<M: 'static>(
    (symbol, name): (View<M>, String),
    (value, top): (f32, f32),
    height: f32,
    slid: impl Fn(f32, bool) -> M + 'static,
) -> View<M> {
    let top = top.max(f32::EPSILON);
    let share = (value / top).clamp(0.0, 1.0);
    let bar = level_fill(share, value > 1.0, height);
    crate::overlay![
        sliding(bar, name, (share, top), slid),
        level_inside(symbol, None, value, None),
    ]
    .into()
}

#[track_caller]
fn sliding<M: 'static>(
    bar: View<M>,
    name: String,
    (share, top): (f32, f32),
    slid: impl Fn(f32, bool) -> M + 'static,
) -> View<M> {
    let slid = Rc::new(slid);
    let set = Rc::clone(&slid);
    let bar = bar
        .on_touch(move |touch| {
            let held = matches!(touch.phase, Phase::Down | Phase::Moved);
            let value_share = if touch.phase == Phase::Canceled {
                touch.set_from.unwrap_or(share)
            } else {
                level_share(&touch)
            };
            Some(slid(value_share * top, held))
        })
        .touch_haptic(|touch| {
            let share = level_share(touch);
            let moves = touch.phase != Phase::Down || !touch.slides_along();
            (moves && (share <= 0.0 || share >= 1.0)).then_some(Haptic::Control)
        })
        .accessible_name(name);
    adjusted(bar, share, move |share| set(share * top, false))
}

fn level_fill<M: 'static>(share: f32, louder: bool, height: f32) -> View<M> {
    let soft = if louder {
        paint::DESTRUCTIVE_SOFT
    } else {
        paint::ACCENT_SOFT
    };
    let mut fill = empty()
        .width_fraction(share)
        .align(Align::Start, Align::Fill)
        .background(soft)
        .animate(Spring::QUICK);
    fill.look_mut().held_instant = true;
    let lens_h = (height - 10.0).clamp(14.0, 28.0);
    let mut lens = empty()
        .min_size(22.0, lens_h)
        .radius(meridian_style::control_radius(lens_h))
        .styled(|look, style| {
            look.lens_only = true;
            look.held_lens = crate::lens::HeldLens::level_pill(style);
        })
        .animate(Spring::QUICK)
        .align(Align::Fraction(share), Align::Center);
    lens.look_mut().held_instant = true;
    crate::overlay![fill, lens]
        .min_size(0.0, height)
        .radius(LEVEL_RADIUS.min(meridian_style::control_radius(height)))
        .clip()
        .into()
}

fn level_inside<M: 'static>(
    symbol: View<M>,
    name: Option<String>,
    value: f32,
    end: Option<View<M>>,
) -> View<M> {
    let percent = (value * 100.0).round() as i32;
    let name = name.map_or_else(
        || empty().expand_width(),
        |name| {
            label(name)
                .font(LEVEL_FONT)
                .ellipsize()
                .expand_width()
                .align(Align::Start, Align::Center)
                .hidden_from_access()
                .into()
        },
    );
    let right_inset = if end.is_some() { 6.0 } else { LEVEL_SIDES };
    crate::row![
        symbol
            .foreground(paint::ACCENT_TEXT)
            .align(Align::Start, Align::Center),
        name,
        label(percent.to_string())
            .font(Font::SMALL.tabular())
            .opacity(LEVEL_VALUE_SHOWS)
            .align(Align::End, Align::Center)
            .hidden_from_access(),
        ..end.map(|end| end.align(Align::End, Align::Center)),
    ]
    .spacing(LEVEL_SPACING)
    .margin(Insets {
        left: LEVEL_SIDES,
        right: right_inset,
        ..Insets::default()
    })
    .into()
}

/// How far along a level a finger on it sets it, from none to all of it.
/// The pointer sets it where its fill would end under it. A finger on a
/// touchscreen moves it from where it was set by as far as the finger has
/// gone across it, so that coming down it covers what it touches without
/// setting it there.
fn level_share(touch: &Touch) -> f32 {
    let width = touch.width.max(f32::EPSILON);
    match touch.set_from {
        Some(from) if touch.slides_along() => {
            (from + (touch.x - touch.from_x) / width).clamp(0.0, 1.0)
        }
        _ => (touch.x / width).clamp(0.0, 1.0),
    }
}

/// A slider set `value` of the way: a thin track with a round knob on it,
/// filled up to the knob in the accent up to `normal` of the way and in
/// the destructive color past that, or not filled without `normal`; lit
/// up to `level` of its length, resting at `parks` of the way when slid
/// near it. The knob follows the value at once, so it stays at the fill's end
/// and under the finger that slides it.
#[track_caller]
fn track_and_knob<M: 'static>(
    value: f32,
    normal: Option<f32>,
    level: Option<f32>,
    parks: Option<f32>,
    slid: impl Fn(f32, bool) -> M + 'static,
) -> View<M> {
    let value = value.clamp(0.0, 1.0);
    let metrics = density::density_metrics();
    let (height, track, knob_size) = (
        metrics.slider_height,
        metrics.slider_track,
        metrics.slider_knob,
    );
    let mut filled = Vec::new();
    if let Some(normal) = normal {
        if value > normal {
            filled.extend(fill_to(
                value,
                paint::DESTRUCTIVE,
                (track, knob_size),
                "overdrive",
            ));
        }
        filled.extend(fill_to(
            value.min(normal),
            paint::ACCENT,
            (track, knob_size),
            "accent",
        ));
    }
    let track_round = meridian_style::control_radius(track);
    // The light tells the sound heard, not where the knob is: it runs
    // from the track's start, nothing of it showing in silence.
    if let Some(level) = level {
        filled.push(
            empty()
                .width_fraction(level.clamp(0.0, 1.0))
                .align(Align::Start, Align::Fill)
                .radius(track_round)
                .background(Paint::Color(LEVEL_LIGHT))
                .animate(Spring::QUICK)
                .key("level-light"),
        );
    }
    let track = overlay(filled)
        .min_size(0.0, track)
        .radius(track_round)
        .background(Paint::Foreground(TRACK_SHARE))
        .hover_background(Paint::Foreground(TRACK_HOVERED))
        .color_transition(Spring::QUICK)
        .align(Align::Fill, Align::Center);
    let mut knob = empty()
        .min_size(knob_size, knob_size)
        .radius(meridian_style::control_radius(knob_size))
        .background(paint::KNOB)
        .hover_background(Paint::Color(WHITE))
        .color_transition(Spring::QUICK)
        .styled(|look, style| {
            let (ring, drop) = match style.scheme {
                Scheme::Light => (KNOB_RING.0, 0.14),
                Scheme::Dark => (KNOB_RING.1, 0.3),
            };
            look.border = Some((1.0, [0.0, 0.0, 0.0, ring].into()));
            look.held_lens = crate::lens::HeldLens::slider_thumb(style);
            if style.shadows_enabled {
                look.box_shadow = Some(BoxShadow {
                    offset: Point { x: 0.0, y: 1.0 },
                    blur: 3.0,
                    spread: 0.0,
                    color: [0.0, 0.0, 0.0, drop],
                    inset: false,
                });
            }
        })
        .held_scale(HELD_KNOB)
        .animate(Spring::QUICK)
        .align(Align::Fraction(value), Align::Center);
    knob.look_mut().held_instant = true;
    let slid = Rc::new(slid);
    let set = Rc::clone(&slid);
    let slider = crate::overlay![track, knob]
        .min_size(0.0, height)
        .expand_width()
        .touch_hit_slop(Insets {
            top: SLIDER_TOUCH_SLOP,
            bottom: SLIDER_TOUCH_SLOP,
            ..Insets::default()
        })
        .on_touch(move |touch| {
            let held = matches!(touch.phase, Phase::Down | Phase::Moved);
            let share = if touch.phase == Phase::Canceled {
                touch.set_from.unwrap_or(value)
            } else {
                share_at(&touch, parks, knob_size)
            };
            Some(slid(share, held))
        })
        .touch_haptic(move |touch| {
            let share = share_at(touch, parks, knob_size);
            (share <= 0.0 || share >= 1.0 || Some(share) == parks).then_some(Haptic::Control)
        });
    adjusted(slider.into(), value, move |share| set(share, false))
}

const KNOB_RING: (f32, f32) = (0.2, 0.35);

/// The pieces filling a slider's `track` thick track from its start to
/// `share` of the way in `paint`: where the middle of its `knob` wide knob
/// is then. The pieces do not overlap, so a fill that lets the track show
/// through is even.
fn fill_to<M>(
    share: f32,
    paint: Paint,
    (track, knob): (f32, f32),
    key: &'static str,
) -> [View<M>; 2] {
    // The knob's middle travels between these from either end.
    let ends = knob / 2.0;
    let round = meridian_style::control_radius(track);
    let start = empty()
        .min_size(ends, 0.0)
        .align(Align::Start, Align::Fill)
        .radii([round, 0.0, 0.0, round])
        .background(paint)
        .key((key, "start"));
    let mut fill = empty()
        .width_fraction(share)
        .align(Align::Start, Align::Fill)
        .background(paint)
        .animate(Spring::QUICK);
    fill.look_mut().held_instant = true;
    let along = crate::overlay![fill]
        .margin(Insets {
            left: ends,
            right: ends,
            ..Insets::default()
        })
        .key((key, "fill"));
    [start, along.into()]
}

fn share_at(touch: &Touch, parks: Option<f32>, knob: f32) -> f32 {
    let ends = knob / 2.0;
    let along = (touch.width - 2.0 * ends).max(f32::EPSILON);
    let share = ((touch.x - ends) / along).clamp(0.0, 1.0);
    match parks {
        Some(park) if ((share - park) * along).abs() <= PARK => park,
        _ => share,
    }
}

pub(crate) const PARK: f32 = 8.0;

#[track_caller]
fn adjusted<M: 'static>(slider: View<M>, value: f32, set: impl Fn(f32) -> M + 'static) -> View<M> {
    slider.role(Role::Slider).focusable(true).adjustable(
        f64::from(value) * 100.0,
        (0.0, 100.0),
        5.0,
        move |percent| {
            let share = (percent / 100.0) as f32;
            set(share)
        },
    )
}

#[cfg(any(test, all(feature = "testing", feature = "own-drawing")))]
pub(crate) const SWITCH: (f32, f32) = (
    meridian_style::Density::Default.metrics().switch_width,
    meridian_style::Density::Default.metrics().switch_height,
);
#[cfg(any(test, all(feature = "testing", feature = "own-drawing")))]
pub(crate) const SWITCH_KNOB_OFF: f32 = meridian_style::Density::Default.metrics().switch_knob_off;
#[cfg(any(test, all(feature = "testing", feature = "own-drawing")))]
pub(crate) const SWITCH_KNOB_ON: f32 = meridian_style::Density::Default.metrics().switch_knob_on;
pub(crate) const SWITCH_RING: f32 = 1.5;
const SWITCH_RING_SHARE: f32 = 0.5;
const SWITCH_KNOB_SHARE: f32 = 0.55;
pub(crate) const LIST_RADIUS: f32 = 12.0;

/// On or off. Off, a ringed track with a small dim knob at its start; on,
/// the track fills with the accent and the knob, white, grows to nearly
/// its height as it slides to the end, on [`Spring::SWIFT`].
#[doc(alias = "toggle")]
#[track_caller]
pub fn switch<M>(on: bool) -> View<M> {
    let metrics = density::density_metrics();
    let (width, height) = (metrics.switch_width, metrics.switch_height);
    let (off_size, on_size) = (metrics.switch_knob_off, metrics.switch_knob_on);
    let track_radius = meridian_style::control_radius(height);
    let inset = (height - on_size) / 2.0;
    // Scaling the full-size knob keeps its squircle corner ratio proportional
    // through the spring transition instead of snapping radii mid-flight.
    let knob = empty()
        .min_size(on_size, on_size)
        .radius_within(track_radius, inset)
        .scale(if on { 1.0 } else { off_size / on_size })
        .background(if on {
            Paint::Color(WHITE)
        } else {
            Paint::Foreground(SWITCH_KNOB_SHARE)
        })
        .margin(Insets::all(inset))
        .align(if on { Align::End } else { Align::Start }, Align::Center)
        .styled(move |look, style| {
            look.held_lens = crate::lens::HeldLens::switch_thumb(style, on);
        })
        .animate(Spring::SWIFT);
    let track: View<M> = crate::overlay![knob]
        .radius(track_radius)
        .min_size(width, height)
        .align(Align::Center, Align::Center)
        .color_transition(Spring::SWIFT)
        .role(Role::Switch)
        .toggled(on)
        .into();
    let shades = |look: &mut Look, style: &Style| {
        let shades = style.controls(false);
        look.hovered = Some(Paint::Foreground(shades.hover).into());
        look.pressed = Some(Paint::Foreground(shades.pressed).into());
    };
    if on {
        track.background(paint::ACCENT).foreground(paint::ON_ACCENT)
    } else {
        track
            .border(SWITCH_RING, Paint::Foreground(SWITCH_RING_SHARE))
            .styled(shades)
    }
}

/// Rows of a list, from [`card_list`]: grouped in a flat, low-contrast block
/// on window ground with inset row dividers, set into glass with
/// [`CardList::on_glass`], or left directly on the background with
/// [`CardList::unboxed`].
#[must_use]
pub struct CardList<M> {
    column: View<M>,
    rows: Vec<View<M>>,
    on_glass: bool,
    unboxed: bool,
    animated: bool,
    radius: f32,
    max_height: Option<f32>,
}

/// `rows` grouped in a flat, low-contrast rounded block with full-bleed
/// dividers between rows. Boxed groups are the default, including inside
/// dialogs; call [`CardList::unboxed`] only for specific surfaces such as a
/// sidebar panel.
#[doc(alias = "grouped_list")]
#[track_caller]
pub fn card_list<M>(rows: impl IntoIterator<Item = impl IntoView<M>>) -> CardList<M> {
    CardList {
        column: crate::column(Vec::<View<M>>::new()).into(),
        rows: rows.into_iter().map(Into::into).collect(),
        on_glass: false,
        unboxed: false,
        animated: false,
        radius: LIST_RADIUS,
        max_height: None,
    }
}

impl<M> CardList<M> {
    /// Set into the glass of the part it is on, when the style has glass,
    /// a line between each row.
    pub fn on_glass(mut self) -> Self {
        self.on_glass = true;
        self
    }

    /// Leaves rows directly on the background without a block fill, rim, or
    /// row dividers. Boxed groups are preferred by default, including inside
    /// dialogs; use `unboxed` only for specific surfaces such as a sidebar
    /// panel.
    pub fn unboxed(mut self) -> Self {
        self.unboxed = true;
        self
    }

    /// Glides row insertions, removals, and reordering on [`Spring::SWIFT`]
    /// using fold/unfold clip transitions. Give dynamic rows stable keys so
    /// the toolkit matches surviving rows across updates.
    pub fn animated(mut self) -> Self {
        self.animated = true;
        self
    }

    /// How round its corners and the outer corners of its first and last
    /// rows are, or each row when unboxed.
    pub fn radius(mut self, radius: impl Into<Length>) -> Self {
        self.radius = radius.into().0;
        self
    }

    /// At most `max_height` tall, its rows scrolling inside its corners past
    /// that: a row half out of sight is cut as round as the list.
    pub fn scrolled(mut self, max_height: impl Into<Length>) -> Self {
        self.max_height = Some(max_height.into().0);
        self
    }
}

impl<M> From<CardList<M>> for View<M> {
    fn from(card_list: CardList<M>) -> Self {
        let CardList {
            mut column,
            rows,
            on_glass,
            unboxed,
            animated,
            radius,
            max_height,
        } = card_list;
        let boxed = !unboxed;
        let has_rows = !rows.is_empty();
        let bottom_row = rows.len().saturating_sub(1);
        let mut lined = Vec::new();
        for (at, mut row) in rows.into_iter().enumerate() {
            if !boxed && !on_glass {
                let mut item = row.radius(radius);
                if animated {
                    item = item.clip().animate(Spring::SWIFT).collapse_transition();
                }
                lined.push(item);
                continue;
            }
            let top = if at == 0 { radius } else { 0.0 };
            let bottom = if at == bottom_row { radius } else { 0.0 };
            if animated {
                let row_key = row.key.take();
                let mut parts: Vec<View<M>> = Vec::with_capacity(2);
                if at > 0 {
                    parts.push(
                        empty()
                            .min_size(0.0, 1.0)
                            .background(paint::LIST_SEPARATOR)
                            .hidden_from_access()
                            .key("sep"),
                    );
                }
                parts.push(row.radii([top, top, bottom, bottom]).key("row"));
                let mut item: View<M> = crate::column(parts)
                    .clip()
                    .animate(Spring::SWIFT)
                    .collapse_transition()
                    .into();
                item.key = row_key;
                lined.push(item);
                continue;
            }
            if at > 0 {
                lined.push(
                    empty()
                        .min_size(0.0, 1.0)
                        .background(paint::LIST_SEPARATOR)
                        .hidden_from_access(),
                );
            }
            // Each row's corners match the outer block for hover fills and focus rings.
            lined.push(row.radii([top, top, bottom, bottom]));
        }
        let rows = View::from(crate::column(lined));
        column.kind = match max_height {
            Some(most) => {
                let corner = crate::view::CornerClearance::Scaled(radius);
                View::from(crate::column([crate::scroll(crate::Axis::Down, rows)
                    .bar_ends_with_corners((0.0, corner), (0.0, corner))
                    .max_content_size(most)]))
                .kind
            }
            None => rows.kind,
        };
        column.radius(radius).clip().styled(move |look, style| {
            if on_glass && style.glass {
                set_in(look, style, true, style.controls(true).fill);
            } else if boxed && has_rows {
                look.fill = Some(style.list.background.into());
                look.border = Some((1.0, style.card.rim.into()));
                if style.shadows_enabled {
                    look.box_shadow = Some(cast(style.list.shadow));
                }
            }
        })
    }
}

impl<M> IntoView<M> for CardList<M> {}

impl<M> Widget for CardList<M> {
    type Message = M;

    fn with_view(self, change: impl FnOnce(View<M>) -> View<M>) -> Self {
        Self {
            column: change(self.column),
            ..self
        }
    }
}

pub(crate) fn cast(shadow: Shadow) -> BoxShadow {
    BoxShadow {
        offset: Point {
            x: shadow.x,
            y: shadow.y,
        },
        blur: shadow.blur,
        spread: shadow.spread,
        color: shadow.color,
        inset: false,
    }
}

pub(crate) fn part(look: &mut Look, style: &Style, tier: Tier, plain: Card) {
    if style.glass {
        let glass = style.glass(tier);
        look.glass = Some(Glass::for_tier(style, tier));
        look.fill = Some(glass.fill.into());
        look.foreground = Some(glass.foreground.into());
    } else if tier == Tier::Backdrop {
        look.fill = Some(style.backdrop.background.into());
        look.foreground = Some(style.card.foreground.into());
    } else {
        look.fill = Some(plain.background.into());
        look.foreground = Some(plain.foreground.into());
        look.border = Some((1.0, plain.rim.into()));
    }
    // A part casts its tier's shadow, glass or not.
    if let Some(depth) = style.glass(tier).depth {
        look.box_shadow = Some(cast(depth));
    }
}

pub(crate) fn shaded(look: &mut Look, fill: Option<f32>, hover: f32, pressed: f32) {
    if let Some(fill) = fill {
        look.fill = Some(Paint::Foreground(fill).into());
    }
    look.hovered = Some(Paint::Foreground(hover).into());
    look.pressed = Some(Paint::Foreground(pressed).into());
}

pub(crate) fn inset(look: &mut Look, style: &Style) {
    if style.glass {
        look.border = Some((1.0, style.inset().rim.into()));
    }
}

pub(crate) fn set_in(look: &mut Look, style: &Style, on_glass: bool, fill: f32) {
    look.fill = Some(Paint::Foreground(fill).into());
    if on_glass {
        inset(look, style);
    }
}

pub(crate) fn control(look: &mut Look, style: &Style, on_glass: bool) {
    let shades = style.controls(on_glass && style.glass);
    shaded(look, None, shades.hover, shades.pressed);
    set_in(look, style, on_glass, shades.fill);
}

pub(crate) fn signal(look: &mut Look, fill: Color, on: Color) {
    look.fill = Some(fill.into());
    look.hovered = Some(mixed(fill, on, SIGNAL_HOVER).into());
    look.pressed = Some(mixed(fill, [0.0, 0.0, 0.0, 1.0], SIGNAL_PRESSED).into());
    look.foreground = Some(on.into());
}

pub(crate) const SIGNAL_HOVER: f32 = 0.1;
pub(crate) const SIGNAL_PRESSED: f32 = 0.15;

pub(crate) fn mixed(color: Color, toward: Color, share: f32) -> Color {
    let [red, green, blue, alpha] = color;
    let mix = |from: f32, to: f32| from + (to - from) * share;
    [
        mix(red, toward[0]),
        mix(green, toward[1]),
        mix(blue, toward[2]),
        alpha,
    ]
}

pub(crate) fn flat(look: &mut Look, style: &Style) {
    let shades = style.controls(false);
    shaded(look, None, shades.hover, shades.pressed);
}

/// In the destructive red, a tint of it on glass when `on_glass`;
/// otherwise as dark as white text on it needs.
pub(crate) fn destructive(look: &mut Look, style: &Style, on_glass: bool) {
    if on_glass && style.glass {
        signal(
            look,
            style.glass(Tier::Card).destructive,
            style.destructive.foreground,
        );
    } else {
        signal(look, style.destructive.button, WHITE);
    }
}

pub(crate) fn suggested(look: &mut Look, style: &Style, on_glass: bool) {
    if on_glass && style.glass {
        chosen(look, style, true);
    } else {
        signal(look, style.accent.button, WHITE);
    }
}

pub(crate) const WASH_HOVER: f32 = 0.5;
pub(crate) const WASH_CHOSEN_HOVER: f32 = 1.4;
pub(crate) const ACTIVE_PRESSED: f32 = 1.8;

pub(crate) fn active(look: &mut Look, style: &Style, on_glass: bool) {
    let soft = style.accent.soft;
    look.fill = Some(soft.into());
    look.hovered = Some(meridian_style::alpha(soft, WASH_CHOSEN_HOVER).into());
    look.pressed = Some(meridian_style::alpha(soft, ACTIVE_PRESSED).into());
    look.foreground = Some(style.accent.color.into());
    if on_glass {
        inset(look, style);
    }
}

fn glass_for_token(token: meridian_style::Glass) -> Glass {
    let contrast = if token.dark_content {
        meridian_canvas::Contrast::Light
    } else {
        meridian_canvas::Contrast::Dark
    };
    Glass::frosted(token.frost, contrast)
}

pub(crate) fn over_glass_fill(base: Color, ink: Color, share: f32) -> Color {
    let alpha = share + base[3] * (1.0 - share);
    if alpha <= 0.0 {
        return [0.0; 4];
    }
    let keep = base[3] * (1.0 - share);
    [
        (ink[0] * share + base[0] * keep) / alpha,
        (ink[1] * share + base[1] * keep) / alpha,
        (ink[2] * share + base[2] * keep) / alpha,
        alpha,
    ]
}

pub(crate) fn app_glass_interaction_shares(scheme: Scheme) -> (f32, f32) {
    match scheme {
        Scheme::Dark => (0.08, 0.15),
        Scheme::Light => (0.06, 0.12),
    }
}

pub(crate) fn app_glass_plate(look: &mut Look, style: &Style) {
    let glass = style.app_glass_surface(Tier::Bar);
    look.glass = Some(glass_for_token(glass));
    look.fill = Some(glass.fill.into());
    look.foreground
        .get_or_insert_with(|| glass.foreground.into());
    look.border = None;
    look.box_shadow = glass.depth.map(cast);
}

pub(crate) fn app_glass_interactive(look: &mut Look, style: &Style) {
    let glass = style.app_glass_surface(Tier::Bar);
    let (hover, pressed) = app_glass_interaction_shares(style.scheme);
    look.glass = Some(glass_for_token(glass));
    look.fill = Some(glass.fill.into());
    look.hovered = Some(over_glass_fill(glass.fill, glass.foreground, hover).into());
    look.pressed = Some(over_glass_fill(glass.fill, glass.foreground, pressed).into());
    look.foreground
        .get_or_insert_with(|| glass.foreground.into());
    look.border = None;
    look.box_shadow = glass.depth.map(cast);
}

pub(crate) fn app_glass_toned(look: &mut Look, token: meridian_style::Glass) {
    look.glass = Some(glass_for_token(token));
    signal(look, token.fill, token.foreground);
    look.border = None;
    look.box_shadow = token.depth.map(cast);
}

pub(crate) fn app_glass_active_toggle(look: &mut Look, style: &Style) {
    let glass = style.app_glass_surface(Tier::Bar);
    let soft = style.accent.soft;
    let fill = over_glass_fill(glass.fill, soft, soft[3]);
    let hover = over_glass_fill(glass.fill, soft, (soft[3] * WASH_CHOSEN_HOVER).min(0.6));
    let pressed = over_glass_fill(glass.fill, soft, (soft[3] * ACTIVE_PRESSED).min(0.75));
    look.glass = Some(glass_for_token(glass));
    look.fill = Some(fill.into());
    look.hovered = Some(hover.into());
    look.pressed = Some(pressed.into());
    look.foreground = Some(style.accent.color.into());
    look.border = None;
    look.box_shadow = glass.depth.map(cast);
}

pub(crate) fn strip_glass_surface(look: &mut Look) {
    look.fill = None;
    look.hovered = None;
    look.pressed = None;
    look.focused = None;
    look.border = None;
    look.box_shadow = None;
    look.glass = None;
    look.focus_within = false;
    look.clip = false;
}

pub(crate) fn strip_nested_glass(look: &mut Look) {
    look.glass = None;
    look.box_shadow = None;
}

pub(crate) fn washed(look: &mut Look, style: &Style, chosen: bool) {
    let soft = style.accent.soft;
    if chosen {
        look.fill = Some(soft.into());
        look.hovered = Some(meridian_style::alpha(soft, WASH_CHOSEN_HOVER).into());
    } else {
        look.hovered = Some(meridian_style::alpha(soft, WASH_HOVER).into());
    }
    look.ringless = true;
}

pub(crate) fn chosen(look: &mut Look, style: &Style, on_glass: bool) {
    let fill = if on_glass && style.glass {
        style.glass(Tier::Card).accent
    } else {
        style.accent.background
    };
    signal(look, fill, style.accent.foreground);
}

#[cfg(test)]
#[expect(
    clippy::allow_attributes,
    reason = "float_cmp in tests differs across clippy versions"
)]
#[allow(clippy::float_cmp, reason = "colours are compared as they were given")]
mod tests;
