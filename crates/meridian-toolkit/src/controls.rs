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
mod tests {
    use meridian_canvas::{Edit, NodeData};
    use meridian_style::{Choices, Scheme, Style, Tier, alpha};

    use crate::{
        WidgetLayout, WidgetLook,
        draw::drawn_edits,
        view::{View, WidgetMaterial, empty},
    };

    fn style(glass: bool) -> Style {
        Style::new(Choices {
            scheme: Scheme::Dark,
            glass,
            shadows: true,
            ..Choices::default()
        })
    }

    fn nodes(edits: &[Edit]) -> Vec<&NodeData> {
        edits
            .iter()
            .filter_map(|edit| match edit {
                Edit::Node { node, .. } => Some(node),
                _ => None,
            })
            .collect()
    }

    fn rectangles(edits: &[Edit]) -> Vec<meridian_canvas::Rectangle> {
        nodes(edits)
            .into_iter()
            .filter_map(|node| match node {
                NodeData::Rectangle(rectangle) => Some(*rectangle),
                _ => None,
            })
            .collect()
    }

    fn corners_drawn(
        (width, height): (f32, f32),
        radius: impl FnOnce(View<()>) -> View<()>,
        corner_scale: f32,
        simple: bool,
    ) -> [f32; 4] {
        let style = Style::new(Choices {
            corner_scale,
            simple_corners: simple,
            ..Choices::default()
        });
        let view = radius(empty::<()>().background([1.0; 4])).styled_in(&style);
        rectangles(&drawn_edits(view, width, height))[0].radii
    }

    #[test]
    fn corners_follow_the_corner_size_and_round_ones_keep_round() {
        let card = |scale| corners_drawn((100.0, 60.0), |view| view.radius(10.0), scale, false);
        let pill = |scale| corners_drawn((80.0, 20.0), |view| view.radius(10.0), scale, false);
        let circle = |scale| corners_drawn((20.0, 20.0), |view| view.radius(10.0), scale, false);
        for (scale, card_radius, pill_radius) in
            [(0.0, 0.0, 0.0), (0.5, 5.0, 5.0), (2.0, 20.0, 10.0)]
        {
            assert_eq!(card(scale), [card_radius; 4], "a card at {scale}");
            assert_eq!(pill(scale), [pill_radius; 4], "a pill at {scale}");
            assert_eq!(circle(scale), [10.0; 4], "a circle at {scale}");
        }
    }

    #[test]
    fn a_part_within_another_keeps_the_gap_between_them_even() {
        let within = |scale, simple| {
            corners_drawn(
                (100.0, 60.0),
                |view| view.radius_within(18.5, 12.0),
                scale,
                simple,
            )[0]
        };
        let continuous_gap = 12.0 / meridian_style::CONTINUOUS;
        assert!((within(1.0, false) - (18.5 - continuous_gap)).abs() < 1e-4);
        assert!((within(2.0, false) - 30.0 / meridian_style::CONTINUOUS).abs() < 1e-4);
        assert!((within(2.0, true) - 25.0).abs() < 1e-4);
        assert!(within(0.5, false) > 0.0);
        assert_eq!(within(0.0, false), 0.0);
    }

    #[test]
    fn a_balance_slid_near_its_middle_rests_there() {
        let at = |x: f32| {
            super::share_at(
                &crate::view::Touch {
                    finger: crate::view::Finger::Pointer,
                    phase: crate::view::Phase::Moved,
                    x,
                    y: 10.0,
                    from_x: x,
                    from_y: 10.0,
                    width: 220.0,
                    height: 20.0,
                    set_from: None,
                    modifiers: crate::view::Modifiers::default(),
                    clicks: 1,
                },
                Some(0.5),
                super::SLIDER_KNOB,
            )
        };
        assert_eq!(at(110.0 + super::PARK - 1.0), 0.5, "near the middle");
        assert_eq!(at(110.0 - super::PARK + 1.0), 0.5);
        assert!(at(110.0 + super::PARK + 2.0) > 0.5, "slid on past it");
        assert!(at(110.0 - super::PARK - 2.0) < 0.5);
    }

    #[test]
    fn a_battery_is_filled_as_far_as_it_is_charged_in_the_colour_of_its_tint() {
        let style = style(false);
        let charge = |level, tint, written| super::Charge {
            level,
            charging: false,
            tint,
            written,
        };
        let height = 20.0;
        let inner = |across: f32| across * height - 2.0 * super::BATTERY_INSET;
        let edits = drawn_edits(
            super::battery::<()>(&charge(0.3, super::Tint::Critical, false), height)
                .styled_in(&style),
            100.0,
            height,
        );
        let fill = rectangles(&edits)
            .into_iter()
            .find(|rectangle| rectangle.color == style.error.color)
            .expect("a fill in red");
        let plain = inner(super::BATTERY_BODY.0);
        assert!((fill.rect.width - 0.3 * plain).abs() < 0.01, "{fill:?}");

        let edits = drawn_edits(
            super::battery::<()>(&charge(0.8, super::Tint::Plugged, true), height)
                .styled_in(&style),
            100.0,
            height,
        );
        let faint = meridian_style::alpha(style.success.color, super::BATTERY_UNDER_WRITING);
        let fill = rectangles(&edits)
            .into_iter()
            .find(|rectangle| rectangle.color == faint)
            .expect("a faint green fill under the percentage");
        let written = inner(super::BATTERY_WRITTEN_ACROSS);
        assert!((fill.rect.width - 0.8 * written).abs() < 0.01, "{fill:?}");
        assert!(
            nodes(&edits)
                .iter()
                .any(|node| matches!(node, NodeData::Text(_)))
        );
    }

    #[test]
    fn a_battery_on_its_charger_is_green_and_otherwise_red_nearly_empty_and_amber_low() {
        use super::Tint;
        assert_eq!(Tint::of(3.0, true, true, 20.0, 5.0), Tint::Plugged);
        assert_eq!(Tint::of(5.0, false, false, 20.0, 5.0), Tint::Critical);
        assert_eq!(Tint::of(4.0, false, true, 20.0, 5.0), Tint::Critical);
        assert_eq!(Tint::of(20.0, false, false, 20.0, 5.0), Tint::Low);
        assert_eq!(Tint::of(70.0, false, true, 20.0, 5.0), Tint::Low);
        assert_eq!(Tint::of(21.0, false, false, 20.0, 5.0), Tint::Plain);
    }

    #[test]
    fn a_paint_of_the_style_is_the_style_s_own_in_each_style() {
        let window = |scheme| {
            let style = Style::new(Choices {
                scheme,
                ..Choices::default()
            });
            let edits = drawn_edits(
                empty::<()>()
                    .background(crate::paint::WINDOW)
                    .styled_in(&style),
                40.0,
                40.0,
            );
            (rectangles(&edits)[0].color, style.dialog.background)
        };
        for scheme in [Scheme::Light, Scheme::Dark] {
            let (drawn, styled) = window(scheme);
            assert_eq!(drawn, styled);
        }
        assert_ne!(window(Scheme::Light).0, window(Scheme::Dark).0);
    }

    #[test]
    fn a_paint_of_the_style_at_an_opacity_keeps_following_the_style() {
        let style = style(false);
        let edits = drawn_edits(
            empty::<()>()
                .background(crate::paint::ACCENT.opacity(0.5))
                .styled_in(&style),
            40.0,
            40.0,
        );
        let accent = style.accent.background;
        assert_eq!(rectangles(&edits)[0].color, alpha(accent, 0.5));
    }

    #[test]
    fn a_view_made_in_the_style_is_made_in_the_surface_s() {
        let light = [1.0, 1.0, 0.0, 1.0];
        let dark = [0.0, 0.0, 1.0, 1.0];
        let drawn = |scheme| {
            let style = Style::new(Choices {
                scheme,
                ..Choices::default()
            });
            let view = crate::with_style(move |style: &Style| {
                empty::<()>().background(match style.scheme {
                    Scheme::Light => light,
                    Scheme::Dark => dark,
                })
            });
            rectangles(&drawn_edits(view.styled_in(&style), 40.0, 40.0))[0].color
        };
        assert_eq!(drawn(Scheme::Light), light);
        assert_eq!(drawn(Scheme::Dark), dark);
    }

    #[test]
    fn what_is_said_of_a_part_after_it_wins_over_the_part_s_own() {
        let red = [1.0, 0.0, 0.0, 1.0];
        let edits = drawn_edits(
            empty::<()>()
                .part(Tier::Card)
                .background(red)
                .styled_in(&style(false)),
            100.0,
            40.0,
        );
        let fill = rectangles(&edits)[0];
        assert_eq!(fill.color, red);
        assert!(fill.border.is_some(), "the card's rim is kept");
    }

    #[test]
    fn a_part_is_glass_while_the_style_has_it_and_a_card_otherwise() {
        let glassy = style(true);
        let edits = drawn_edits(
            empty::<()>().part(Tier::Bar).styled_in(&glassy),
            100.0,
            40.0,
        );
        let nodes = nodes(&edits);
        let glass = nodes.iter().find_map(|node| match node {
            NodeData::Glass(glass) => Some(glass),
            _ => None,
        });
        assert_eq!(glass.map(|glass| glass.frost), Some(3));
        let fill = nodes.iter().find_map(|node| match node {
            NodeData::Rectangle(rectangle) => Some(rectangle),
            _ => None,
        });
        let fill = fill.expect("a fill");
        assert_eq!(fill.color, glassy.glass(Tier::Bar).fill);
        assert!(nodes.iter().any(|node| matches!(node, NodeData::Shadow(_))));

        let plain = style(false);
        let edits = drawn_edits(empty::<()>().part(Tier::Bar).styled_in(&plain), 100.0, 40.0);
        let nodes = self::nodes(&edits);
        assert!(!nodes.iter().any(|node| matches!(node, NodeData::Glass(_))));
        let fill = nodes.iter().find_map(|node| match node {
            NodeData::Rectangle(rectangle) => Some(rectangle),
            _ => None,
        });
        let fill = fill.expect("a fill");
        assert_eq!(fill.color, plain.overlay.background);
        assert_eq!(
            fill.border.map(|border| border.color),
            Some(plain.overlay.rim)
        );

        let edits = drawn_edits(empty::<()>().dialog().styled_in(&plain), 100.0, 40.0);
        let fill = self::nodes(&edits).into_iter().find_map(|node| match node {
            NodeData::Rectangle(rectangle) => Some(rectangle),
            _ => None,
        });
        assert_eq!(fill.map(|fill| fill.color), Some(plain.overlay.background));
    }

    #[test]
    fn a_menu_floats_as_an_overlay_in_both_apps_and_the_shell() {
        let fill_and_shadow = |style: &Style| {
            let edits = drawn_edits(empty::<()>().part(Tier::Menu).styled_in(style), 100.0, 40.0);
            let nodes = self::nodes(&edits);
            let fill = nodes.iter().find_map(|node| match node {
                NodeData::Rectangle(rectangle) => Some(rectangle.color),
                _ => None,
            });
            let blur = nodes.iter().find_map(|node| match node {
                NodeData::Shadow(shadow) => Some(shadow.blur),
                _ => None,
            });
            (fill, blur)
        };
        let app = Style::new(Choices {
            scheme: Scheme::Dark,
            app: true,
            shadows: true,
            ..Choices::default()
        });
        assert!(!app.glass);
        assert_eq!(app.floating.background, app.overlay.background);
        assert_eq!(
            fill_and_shadow(&app),
            (Some(app.floating.background), Some(app.shadows.bar.blur))
        );
        let shell = style(false);
        assert_eq!(
            fill_and_shadow(&shell),
            (Some(shell.overlay.background), Some(shell.shadows.bar.blur))
        );
    }

    #[test]
    fn a_control_is_shaded_in_what_is_drawn_on_it() {
        let edits = drawn_edits(
            empty::<()>()
                .foreground([1.0; 4])
                .control(true)
                .styled_in(&style(false)),
            100.0,
            40.0,
        );
        let fill = nodes(&edits).into_iter().find_map(|node| match node {
            NodeData::Rectangle(rectangle) => Some(rectangle.color),
            _ => None,
        });
        // Without glass, a control set into a part is filled as any other.
        let shades = style(false).controls(false);
        assert_eq!(fill, Some([1.0, 1.0, 1.0, shades.fill]));
    }

    #[test]
    fn an_icon_control_is_lit_only_while_chosen_or_under_the_pointer() {
        let drawn = |glass, chosen| {
            let edits = drawn_edits(
                empty::<()>()
                    .foreground([1.0; 4])
                    .icon_control(chosen)
                    .styled_in(&style(glass)),
                100.0,
                40.0,
            );
            let nodes = nodes(&edits);
            let fill = nodes.iter().find_map(|node| match node {
                NodeData::Rectangle(rectangle) => Some(rectangle.color),
                _ => None,
            });
            let rimmed = nodes.iter().any(
                |node| matches!(node, NodeData::Rectangle(rectangle) if rectangle.border.is_some()),
            );
            (fill, rimmed)
        };
        assert_eq!(drawn(false, false), (None, false));
        let pressed = style(false).controls(false).pressed;
        assert_eq!(drawn(false, true), (Some([1.0, 1.0, 1.0, pressed]), false));
        assert!(!drawn(true, false).1, "set into the glass at rest");
        assert!(drawn(true, true).1, "chosen, not set into the glass");
    }

    #[test]
    fn a_held_control_is_filled_pressed_as_its_component_says() {
        let fill = |pressed| {
            let edits = drawn_edits(
                empty::<()>()
                    .foreground([1.0; 4])
                    .held_control(true, pressed)
                    .styled_in(&style(false)),
                100.0,
                40.0,
            );
            nodes(&edits).into_iter().find_map(|node| match node {
                NodeData::Rectangle(rectangle) => Some(rectangle.color),
                _ => None,
            })
        };
        let shades = style(false).controls(false);
        assert_eq!(fill(false), Some([1.0, 1.0, 1.0, shades.fill]));
        assert_eq!(fill(true), Some([1.0, 1.0, 1.0, shades.pressed]));
    }

    #[test]
    fn a_radio_chosen_is_an_accent_disc_with_a_dot_and_otherwise_a_faint_ring() {
        let dark = style(false);
        let rectangles = |chosen| {
            let edits = drawn_edits(super::radio::<()>(chosen).styled_in(&dark), 20.0, 20.0);
            nodes(&edits)
                .into_iter()
                .filter_map(|node| match node {
                    NodeData::Rectangle(rectangle) => Some(*rectangle),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let chosen = rectangles(true);
        assert_eq!(chosen[0].color, dark.accent.background);
        assert_eq!(chosen[0].radii, [10.0; 4]);
        assert_eq!(chosen[1].color, dark.accent.foreground);
        assert_eq!(chosen[1].rect.width, 6.0);
        let ring = rectangles(false)[0];
        let border = ring.border.expect("a ring");
        assert_eq!(border.width, 1.5);
        assert_eq!(border.color[3], 0.12);
    }

    #[test]
    fn a_washed_item_chosen_is_the_accent_s_soft_tint_and_bare_at_rest() {
        let red = Style::new(Choices {
            scheme: Scheme::Dark,
            accent: 0xff0000,
            app: true,
            ..Choices::default()
        });
        let drawn = |chosen| {
            let view = empty::<()>().min_size(40.0, 20.0).washed_item(chosen);
            rectangles(&drawn_edits(view.styled_in(&red), 40.0, 20.0))
        };
        let chosen = drawn(true);
        assert_eq!(chosen[0].color, red.accent.soft);
        assert_eq!(chosen[0].color[..3], [1.0, 0.0, 0.0]);
        assert!(drawn(false).is_empty(), "no fill at rest");
    }

    #[test]
    fn a_check_box_uses_squircle_corners_and_a_radio_stays_round() {
        let dark = style(false);
        let first_check = |checked, corner_scale, simple_corners| {
            let styled = Style::new(Choices {
                scheme: Scheme::Dark,
                glass: false,
                corner_scale,
                simple_corners,
                ..Choices::default()
            });
            let edits = drawn_edits(super::check::<()>(checked).styled_in(&styled), 20.0, 20.0);
            rectangles(&edits)[0]
        };
        let expected = meridian_style::control_radius(super::RADIO);
        assert_eq!(first_check(true, 1.0, false).radii, [expected; 4]);
        assert_eq!(first_check(true, 1.0, false).color, dark.accent.background);
        let ring = first_check(false, 1.0, false);
        assert_eq!(ring.radii, [expected; 4]);
        assert_eq!(ring.border.expect("a ring").width, 1.5);
        assert_eq!(first_check(true, 0.0, false).radii, [0.0; 4]);
        let max_squircle = (super::RADIO / 2.0) / meridian_style::CONTINUOUS;
        assert!((first_check(true, 2.0, false).radii[0] - max_squircle).abs() < 1e-4);
        assert!((first_check(true, 2.0, true).radii[0] - super::RADIO / 2.0).abs() < 1e-4);

        let square = Style::new(Choices {
            corner_scale: 0.0,
            ..Choices::default()
        });
        let radio_rect = rectangles(&drawn_edits(
            super::radio::<()>(true).styled_in(&square),
            20.0,
            20.0,
        ))[0];
        assert_eq!(radio_rect.radii, [super::RADIO / 2.0; 4]);
    }

    #[test]
    fn a_level_fills_its_share_and_past_1_in_red() {
        let dark = style(false);
        let rectangles = |level, top| {
            let edits = drawn_edits(
                View::from(super::level_bar::<()>(level, top)).styled_in(&dark),
                100.0,
                6.0,
            );
            nodes(&edits)
                .into_iter()
                .filter_map(|node| match node {
                    NodeData::Rectangle(rectangle) => Some(*rectangle),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let expected = (meridian_style::control_radius(super::LEVEL) * dark.corner_scale)
            .min(super::LEVEL / (2.0 * meridian_style::CONTINUOUS));
        let normal = rectangles(0.5, 1.0);
        assert_eq!(normal.len(), 2);
        assert_eq!(normal[0].color[3], 0.15);
        assert_eq!(normal[1].rect.width, 50.0);
        assert_eq!(normal[1].radii, [expected; 4]);
        let louder = rectangles(1.5, 2.0);
        assert_eq!(louder[1].color, dark.destructive.background);
        assert_eq!(louder[1].rect.width, 75.0);
        assert_eq!(louder[2].rect.width, 50.0);
        assert_eq!(louder[2].radii, [expected, 0.0, 0.0, expected]);
    }

    #[test]
    fn a_level_fills_its_share_softly_and_red_past_normal() {
        let dark = style(false);
        let drawn = |value| {
            let level = super::level_slider(
                (empty(), "Volume".to_owned()),
                None,
                (value, 1.5),
                52.0,
                |_, _| (),
            );
            rectangles(&drawn_edits(level.styled_in(&dark), 150.0, 52.0))
        };
        let widths = |drawn: &[meridian_canvas::Rectangle], color: [f32; 4]| {
            drawn
                .iter()
                .filter(|rectangle| rectangle.color == color)
                .map(|rectangle| rectangle.rect.width)
                .collect::<Vec<_>>()
        };
        let quieter = drawn(0.75);
        assert_eq!(widths(&quieter, dark.accent.soft), [75.0]);
        assert_eq!(widths(&quieter, dark.destructive.soft), [] as [f32; 0]);
        assert!(
            quieter
                .iter()
                .all(|rectangle| rectangle.rect.height == 52.0),
            "the bar and its fill alone, no mark across it: {quieter:?}"
        );
        let louder = drawn(1.2);
        assert_eq!(widths(&louder, dark.destructive.soft), [120.0]);
        assert_eq!(widths(&louder, dark.accent.soft), [] as [f32; 0]);
        let silent: f32 = widths(&drawn(0.0), dark.accent.soft).iter().sum();
        assert_eq!(silent, 0.0, "nothing filled at none");
    }

    #[test]
    fn level_fill_keeps_squircle_radii_at_compact_heights() {
        for (scale, expected) in [
            (1.0_f32, meridian_style::control_radius(20.0)),
            (1.5_f32, 20.0 / (2.0 * meridian_style::CONTINUOUS)),
        ] {
            let styled = Style::new(Choices {
                corner_scale: scale,
                ..Choices::default()
            });
            let view = super::level_slider(
                (empty(), "Volume".to_owned()),
                None,
                (0.5, 1.0),
                20.0,
                |_, _| (),
            )
            .styled_in(&styled);
            let node = crate::draw::drawn(view, 150.0, 20.0);
            let bar = &node.children[0];
            let drawn_r = bar.look.drawn_radii(bar.place.width, bar.place.height)[0];
            assert!(
                (drawn_r - expected).abs() < 1e-4,
                "scale={scale}: expected squircle radius {expected}, got {drawn_r}"
            );
        }
    }

    #[test]
    fn a_slider_fills_its_thin_track_to_its_knob_and_a_volume_is_lit_as_loud_as_heard() {
        let dark = style(false);
        let drawn = |level| {
            rectangles(&drawn_edits(
                super::volume_slider::<()>(0.5, 1.0, level, |_, _| ()).styled_in(&dark),
                228.0,
                32.0,
            ))
        };
        let silent = drawn(0.0);
        let track = silent[0];
        assert_eq!((track.rect.width, track.rect.height), (228.0, 4.0));
        // The knob's middle travels 208 along, from 10 in.
        let filled: f32 = (silent.iter())
            .filter(|rectangle| rectangle.color == dark.accent.background)
            .map(|rectangle| rectangle.rect.width)
            .sum();
        assert_eq!(filled, 114.0);
        assert!(
            silent
                .iter()
                .any(|rectangle| (rectangle.rect.width, rectangle.rect.height) == (20.0, 20.0)),
            "a knob 20 across: {silent:?}"
        );
        let lit = |drawn: &[meridian_canvas::Rectangle]| {
            (drawn.iter())
                .filter(|rectangle| rectangle.color == super::LEVEL_LIGHT)
                .map(|rectangle| rectangle.rect.width)
                .collect::<Vec<_>>()
        };
        assert!(
            lit(&silent).iter().all(|&width| width == 0.0),
            "no light in silence: {silent:?}"
        );
        assert_eq!(lit(&drawn(0.25)), [57.0]);
    }

    #[test]
    fn a_switch_grows_its_knob_on_and_rings_its_track_off() {
        let dark = style(false);
        let drawn = |on, corner_scale, simple_corners| {
            let styled = Style::new(Choices {
                scheme: Scheme::Dark,
                glass: false,
                corner_scale,
                simple_corners,
                ..Choices::default()
            });
            drawn_edits(super::switch::<()>(on).styled_in(&styled), 40.0, 24.0)
        };
        let knob_group = |edits: &[Edit]| {
            nodes(edits)
                .into_iter()
                .filter_map(|node| match node {
                    NodeData::Group(group) => Some((group.translation.x, group.scale)),
                    _ => None,
                })
                .next_back()
                .expect("the knob's group")
        };
        let on_edits = drawn(true, 1.0, false);
        let on = rectangles(&on_edits);
        assert_eq!(on[0].color, dark.accent.background);
        assert_eq!(on[1].color, [1.0; 4]);
        assert_eq!(on[1].rect.width, super::SWITCH_KNOB_ON);
        let (on_x, on_scale) = knob_group(&on_edits);
        assert_eq!(on_x, 19.0);
        assert_eq!((on_scale.x, on_scale.y), (1.0, 1.0));

        let off_edits = drawn(false, 1.0, false);
        let off = rectangles(&off_edits);
        let ring = off[0].border.expect("a ring round the track");
        assert_eq!(ring.width, 1.5);
        assert_eq!(off[1].rect.width, super::SWITCH_KNOB_ON);
        assert_eq!(off[1].color[3], 0.55, "a dim knob");
        let (off_x, off_scale) = knob_group(&off_edits);
        assert_eq!(off_x, 7.0);
        let expected_scale = super::SWITCH_KNOB_OFF / super::SWITCH_KNOB_ON;
        assert!((off_scale.x - expected_scale).abs() < 1e-4);

        let track_base = meridian_style::control_radius(super::SWITCH.1);
        let expected_knob = track_base - 3.0 / meridian_style::CONTINUOUS;
        assert!((on[0].radii[0] - track_base).abs() < 1e-4);
        assert!((on[1].radii[0] - expected_knob).abs() < 1e-4);
        assert_eq!(on[1].radii, off[1].radii);

        let square = rectangles(&drawn(true, 0.0, false));
        assert_eq!(square[0].radii, [0.0; 4]);
        assert_eq!(square[1].radii, [0.0; 4]);
        let largest = rectangles(&drawn(true, 2.0, false));
        assert!(
            (largest[0].radii[0] - (super::SWITCH.1 / 2.0) / meridian_style::CONTINUOUS).abs()
                < 1e-4
        );
        assert!(
            (largest[1].radii[0] - (super::SWITCH_KNOB_ON / 2.0) / meridian_style::CONTINUOUS)
                .abs()
                < 1e-4
        );
        let simple_largest = rectangles(&drawn(true, 2.0, true));
        assert!((simple_largest[0].radii[0] - super::SWITCH.1 / 2.0).abs() < 1e-4);
        assert!((simple_largest[1].radii[0] - super::SWITCH_KNOB_ON / 2.0).abs() < 1e-4);
    }

    #[test]
    fn slider_knob_scales_with_corner_size_while_window_buttons_stay_circular() {
        let knob_radius = |corner_scale, simple_corners| {
            let styled = Style::new(Choices {
                corner_scale,
                simple_corners,
                ..Choices::default()
            });
            let edits = drawn_edits(
                super::slider(0.5, |_, _| ()).styled_in(&styled),
                200.0,
                super::SLIDER,
            );
            rectangles(&edits)
                .into_iter()
                .find(|rect| (rect.rect.width - super::SLIDER_KNOB).abs() < 0.5)
                .expect("slider knob")
                .radii[0]
        };
        let base = meridian_style::control_radius(super::SLIDER_KNOB);
        let max_squircle = (super::SLIDER_KNOB / 2.0) / meridian_style::CONTINUOUS;
        assert_eq!(knob_radius(0.0, false), 0.0);
        assert!((knob_radius(0.5, false) - base * 0.5).abs() < 1e-4);
        assert!((knob_radius(1.0, false) - base).abs() < 1e-4);
        assert!((knob_radius(1.5, false) - max_squircle).abs() < 1e-4);
        assert!((knob_radius(2.0, false) - max_squircle).abs() < 1e-4);
        assert!((knob_radius(2.0, true) - super::SLIDER_KNOB / 2.0).abs() < 1e-4);

        let square = Style::new(Choices {
            corner_scale: 0.0,
            ..Choices::default()
        });
        let close = crate::window_buttons::window_buttons(
            &[crate::WindowButton::Close],
            crate::WindowState::default(),
            &(),
        );
        let close_rect = rectangles(&drawn_edits(close.styled_in(&square), 40.0, 28.0))[0];
        assert_eq!(close_rect.radii, [crate::window_buttons::CIRCLE / 2.0; 4]);
    }

    #[test]
    fn exact_radius_passes_through_without_session_corner_scaling() {
        for (corner_scale, simple_corners) in [
            (0.0, false),
            (0.6, false),
            (1.5, false),
            (2.0, false),
            (2.0, true),
        ] {
            let styled = Style::new(Choices {
                corner_scale,
                simple_corners,
                ..Choices::default()
            });
            let view: View<()> = empty()
                .min_size(120.0, 80.0)
                .background([1.0; 4])
                .exact_radius(23.0)
                .styled_in(&styled);
            let rect = rectangles(&drawn_edits(view, 120.0, 80.0))[0];
            assert!(
                rect.radii.iter().all(|&r| (r - 23.0).abs() < 1e-4),
                "scale={corner_scale} simple={simple_corners}: got {:?}",
                rect.radii
            );
        }
    }

    #[test]
    fn a_list_renders_as_a_flat_block_with_inset_dividers_and_unboxed_drops_them() {
        let dark = style(false);
        let rows = || (0..3).map(|_| empty::<()>().min_size(0.0, 50.0));
        let edits = drawn_edits(
            View::from(super::card_list(rows())).styled_in(&dark),
            300.0,
            152.0,
        );
        let rects = rectangles(&edits);
        assert!(
            nodes(&edits)
                .iter()
                .any(|node| matches!(node, NodeData::Shadow(_))),
            "boxed card casts a soft shadow when shadows are enabled"
        );
        let flat = Style::new(Choices {
            scheme: Scheme::Dark,
            glass: false,
            shadows: false,
            ..Choices::default()
        });
        let flat_edits = drawn_edits(
            View::from(super::card_list(rows())).styled_in(&flat),
            300.0,
            152.0,
        );
        assert!(
            !nodes(&flat_edits)
                .iter()
                .any(|node| matches!(node, NodeData::Shadow(_))),
            "boxed card casts no shadow when surface shadows are off"
        );
        assert_eq!(rects[0].color, dark.sidebar.background);
        assert_eq!(rects[0].border.map(|b| b.color), Some(dark.card.rim));
        let dividers = rects
            .iter()
            .filter(|rect| rect.color == dark.list.separator)
            .count();
        assert_eq!(dividers, 2);

        let node = crate::draw::drawn(
            View::from(super::card_list(rows()).radius(20.0)).styled_in(&dark),
            300.0,
            152.0,
        );
        let radii: Vec<_> = node
            .children
            .iter()
            .step_by(2)
            .map(|row| row.look.radii)
            .collect();
        assert_eq!(
            radii,
            [[20.0, 20.0, 0.0, 0.0], [0.0; 4], [0.0, 0.0, 20.0, 20.0]]
        );

        let unboxed_edits = drawn_edits(
            View::from(super::card_list(rows()).unboxed()).styled_in(&dark),
            300.0,
            150.0,
        );
        assert!(
            !nodes(&unboxed_edits)
                .iter()
                .any(|node| matches!(node, NodeData::Rectangle(_) | NodeData::Shadow(_))),
            "unboxed list draws no card, divider, or shadow"
        );
    }

    #[test]
    fn a_scrolled_list_holds_its_height_and_cuts_its_rows_round() {
        let dark = style(false);
        let rows = (0..10).map(|_| empty::<()>().min_size(0.0, 50.0));
        let node = crate::draw::drawn(
            View::from(super::card_list(rows).radius(20.0).scrolled(120.0))
                .align(super::Align::Fill, super::Align::Start)
                .styled_in(&dark),
            300.0,
            600.0,
        );
        assert_eq!(node.place.height, 120.0);
        assert!(node.look.clip);
        assert_eq!(node.look.radii, [20.0; 4]);
        let scroll = &node.children[0];
        let children = &scroll.children[0].children;
        assert_eq!(children.len(), 19, "10 rows and 9 inset dividers");
        assert_eq!(children[0].look.radii, [20.0, 20.0, 0.0, 0.0]);
        assert_eq!(children[18].look.radii, [0.0, 0.0, 20.0, 20.0]);
    }

    #[test]
    fn a_list_on_glass_parts_its_rows_with_lines_and_rounds_only_its_ends() {
        let glass = style(true);
        let list = || super::card_list((0..3).map(|_| empty::<()>().min_size(0.0, 50.0)));
        let edits = drawn_edits(
            View::from(list().on_glass()).styled_in(&glass),
            300.0,
            152.0,
        );
        let lines = nodes(&edits)
            .into_iter()
            .filter(|node| {
                matches!(node, NodeData::Rectangle(line) if line.color == glass.list.separator)
            })
            .count();
        assert_eq!(lines, 2);
        let node = crate::draw::drawn(
            View::from(list().on_glass().radius(20.0)).styled_in(&glass),
            300.0,
            152.0,
        );
        let radii: Vec<_> = node
            .children
            .iter()
            .step_by(2)
            .map(|row| row.look.radii)
            .collect();
        assert_eq!(
            radii,
            [[20.0, 20.0, 0.0, 0.0], [0.0; 4], [0.0, 0.0, 20.0, 20.0]]
        );
    }

    #[test]
    fn animated_card_list_preserves_second_row_state_when_first_row_is_removed() {
        use crate::Widget;

        let style = style(false);
        let build = |keys: &[&str]| -> View<()> {
            View::from(super::card_list(keys.iter().map(|&k| crate::list_row(k).key(k))).animated())
                .styled_in(&style)
        };
        let mut root = crate::draw::drawn(build(&["a", "b"]), 300.0, 200.0);
        // Row "b" sits at index 1 in the card column, inside wrapper column [sep, row].
        let row_b = &mut root.children[1].children[1];
        let id_before = crate::input::id_of(row_b).expect("row b drawn");
        row_b.touched.focused = true;

        root.update(build(&["b"]), &mut Vec::new());
        // Row "b" moved to index 0 (no leading separator); its inner row node stays the same.
        let row_b_after = &root.children[0].children[0];
        assert_eq!(crate::input::id_of(row_b_after), Some(id_before));
        assert!(row_b_after.touched.focused, "row b keeps focus state");
    }

    #[test]
    fn level_bar_exposes_progress_indicator_role_and_value() {
        use crate::access::{self, Role};

        let dark = style(true);
        let root = crate::draw::drawn(
            View::from(super::level_bar::<()>(0.75, 1.5)).styled_in(&dark),
            200.0,
            20.0,
        );
        let tree = access::tree(&root, (Role::Window, ""), None, &[]);
        let bars: Vec<_> = tree
            .nodes
            .iter()
            .filter(|(_, node)| node.role() == accesskit::Role::ProgressIndicator)
            .map(|(_, node)| node)
            .collect();
        assert_eq!(bars.len(), 1, "LevelBar must expose ProgressIndicator role");
        assert_eq!(bars[0].numeric_value(), Some(0.75));
        assert_eq!(bars[0].min_numeric_value(), Some(0.0));
        assert_eq!(bars[0].max_numeric_value(), Some(1.5));

        let nan_root = crate::draw::drawn(
            View::from(super::level_bar::<()>(f32::NAN, 1.0)).styled_in(&dark),
            200.0,
            20.0,
        );
        let nan_tree = access::tree(&nan_root, (Role::Window, ""), None, &[]);
        let nan_bar = nan_tree
            .nodes
            .iter()
            .find_map(|(_, node)| {
                (node.role() == accesskit::Role::ProgressIndicator).then_some(node)
            })
            .expect("LevelBar ProgressIndicator");
        assert_eq!(nan_bar.numeric_value(), Some(0.0));
        assert_eq!(nan_bar.max_numeric_value(), Some(1.0));
    }

    #[test]
    fn check_state_renders_unchecked_checked_and_mixed_visuals() {
        let dark = style(false);
        let unchecked = crate::draw::drawn(
            super::check_state::<()>(super::CheckState::Unchecked).styled_in(&dark),
            40.0,
            40.0,
        );
        assert!(unchecked.look.fill.is_none());
        assert!(unchecked.look.border.is_some());
        assert_eq!(unchecked.children.len(), 2);
        assert_eq!(unchecked.children[0].look.opacity, 0.0);
        assert_eq!(unchecked.children[1].look.opacity, 0.0);

        let checked_edits = drawn_edits(
            super::check_state::<()>(super::CheckState::Checked).styled_in(&dark),
            40.0,
            40.0,
        );
        let checked_rects = rectangles(&checked_edits);
        assert_eq!(checked_rects[0].color, dark.accent.background);
        let checked = crate::draw::drawn(
            super::check_state::<()>(super::CheckState::Checked).styled_in(&dark),
            40.0,
            40.0,
        );
        assert_eq!(checked.look.border, None);
        assert_eq!(checked.children[0].look.opacity, 1.0);
        assert_eq!(checked.children[0].look.scale, 1.0);
        assert_eq!(checked.children[1].look.opacity, 0.0);

        let mixed_edits = drawn_edits(
            super::check_state::<()>(super::CheckState::Mixed).styled_in(&dark),
            40.0,
            40.0,
        );
        let mixed_rects = rectangles(&mixed_edits);
        assert_eq!(mixed_rects.len(), 2);
        assert_eq!(mixed_rects[0].color, dark.accent.background);
        assert_eq!(mixed_rects[1].color, dark.accent.foreground);
        assert_eq!(mixed_rects[1].rect.width, super::CHECK_DASH_WIDTH);
        assert_eq!(mixed_rects[1].rect.height, super::CHECK_DASH_HEIGHT);

        let mixed = crate::draw::drawn(
            super::check_state::<()>(super::CheckState::Mixed).styled_in(&dark),
            40.0,
            40.0,
        );
        assert_eq!(mixed.look.border, None);
        assert_eq!(mixed.children[0].look.opacity, 0.0);
        assert_eq!(mixed.children[1].look.opacity, 1.0);
        assert_eq!(mixed.children[1].look.scale, 1.0);

        assert_eq!(super::CheckState::from(false), super::CheckState::Unchecked);
        assert_eq!(super::CheckState::from(true), super::CheckState::Checked);
        assert!(!super::CheckState::Mixed.is_checked());
        assert!(super::CheckState::Mixed.is_mixed());
        assert!(super::CheckState::Checked.is_checked());
    }

    #[test]
    fn switch_and_slider_scale_by_density_and_slider_has_touch_only_hit_slop() {
        use crate::{
            WidgetLayout,
            draw::drawn,
            input::Fingers,
            seat::Input,
            view::{Align, Finger, Insets, Modifiers},
        };
        use std::time::Instant;

        for tier in meridian_style::Density::ALL {
            let expected = tier.metrics();
            crate::density::with_density(tier, || {
                let sw = super::switch::<()>(true);
                assert_eq!(
                    sw.layout.least,
                    [expected.switch_width, expected.switch_height]
                );

                let sl = super::slider(0.5, |v, _| v);
                assert_eq!(sl.layout.least[1], expected.slider_height);
            });
        }

        // Slider centered in a 60 px host (y = 14..46 at Default height 32):
        // y = 9 is 5 px above the visual slider, inside 8 px touch slop.
        let host = crate::overlay![
            super::slider(0.0, |v, _| v)
                .align(Align::Fill, Align::Center)
                .margin(Insets {
                    left: 10.0,
                    right: 10.0,
                    ..Insets::default()
                })
        ];
        let mut root = drawn(host, 200.0, 60.0);
        let mut fingers = Fingers::default();
        let now = Instant::now();
        let keys = Modifiers::default();

        let mut pointer_told = Vec::new();
        fingers.take(
            &mut root,
            &Input::Down {
                by: Finger::Pointer,
                x: 100.0,
                y: 9.0,
                keys,
            },
            now,
            now,
            &mut pointer_told,
            &mut Vec::new(),
        );
        assert!(
            pointer_told.is_empty(),
            "pointer press outside slider visual bounds must not hit touch-only slop"
        );

        let mut touch_told = Vec::new();
        fingers.take(
            &mut root,
            &Input::Down {
                by: Finger::Touch(0),
                x: 100.0,
                y: 9.0,
                keys,
            },
            now,
            now,
            &mut touch_told,
            &mut Vec::new(),
        );
        assert!(
            !touch_told.is_empty(),
            "touch press inside slider touch slop must engage the slider"
        );
    }

    fn app_style(app_glass: bool, scheme: Scheme) -> Style {
        Style::new(Choices {
            scheme,
            app: true,
            glass: true,
            glass_apps: app_glass,
            ..Choices::default()
        })
    }

    fn glass_nodes(edits: &[Edit]) -> Vec<meridian_canvas::Glass> {
        nodes(edits)
            .into_iter()
            .filter_map(|node| match node {
                NodeData::Glass(glass) => Some(*glass),
                _ => None,
            })
            .collect()
    }

    fn collect_live_glass<M>(node: &crate::tree::Node<M>, out: &mut Vec<meridian_canvas::Glass>) {
        if let Some((_, NodeData::Glass(glass))) = &node.sent.glass {
            out.push(*glass);
        }
        for child in &node.children {
            collect_live_glass(child, out);
        }
    }

    fn collect_scales<M>(node: &crate::tree::Node<M>, out: &mut Vec<(f32, f32)>) {
        if let Some((_, NodeData::Group(group))) = &node.sent.group {
            out.push((group.scale.x, group.scale.y));
        }
        for child in &node.children {
            collect_scales(child, out);
        }
    }

    fn live_glass_of<M>(node: &crate::tree::Node<M>) -> Vec<meridian_canvas::Glass> {
        let mut live = Vec::new();
        collect_live_glass(node, &mut live);
        live
    }

    fn feed_input<M: Clone>(
        fingers: &mut crate::input::Fingers,
        root: &mut crate::tree::Node<M>,
        input: &crate::seat::Input,
        when: std::time::Instant,
        told: &mut Vec<M>,
    ) {
        fingers.take(root, input, when, when, told, &mut Vec::new());
    }

    fn assert_lens_count<M>(root: &crate::tree::Node<M>, app_glass: bool, context: &str) {
        let live = live_glass_of(root);
        assert_eq!(live.len(), usize::from(app_glass), "{context}");
        if app_glass {
            assert_eq!(live[0].frost, 0, "{context}: frost must be 0");
        }
    }

    #[test]
    fn slider_emits_clear_optical_lens_only_while_held_with_app_glass() {
        use std::time::{Duration, Instant};

        use crate::{
            draw::{Ids, drawn_with},
            input::Fingers,
            seat::Input,
            tree::{Node, Place},
            view::{Finger, Modifiers},
        };

        let area = Place {
            x: 0.0,
            y: 0.0,
            width: 240.0,
            height: 44.0,
        };
        for app_glass in [true, false] {
            let styled = app_style(app_glass, Scheme::Light);
            let mut root = Node::new(super::slider(0.4, |v, held| (v, held)).styled_in(&styled));
            let mut typesetter = meridian_text::Typesetter::default();
            let mut ids = Ids::default();
            let mut edits = Vec::new();
            root.allocate(area, &mut typesetter);
            drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
            assert!(
                glass_nodes(&edits).is_empty(),
                "slider at rest must emit zero glass nodes (app_glass={app_glass})"
            );

            let mut fingers = Fingers::default();
            let t0 = Instant::now();
            let mut told = Vec::new();
            feed_input(
                &mut fingers,
                &mut root,
                &Input::Down {
                    by: Finger::Pointer,
                    x: 80.0,
                    y: 22.0,
                    keys: Modifiers::default(),
                },
                t0,
                &mut told,
            );
            feed_input(
                &mut fingers,
                &mut root,
                &Input::Moved {
                    by: Finger::Pointer,
                    x: 180.0,
                    y: 22.0,
                },
                t0 + Duration::from_millis(16),
                &mut told,
            );
            fingers.mark(&mut root);
            edits.clear();
            drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);

            let live = live_glass_of(&root);
            if app_glass {
                assert_eq!(live.len(), 1, "active slider drag must emit one clear lens");
                assert_eq!(live[0].frost, 0, "slider optical lens must have frost == 0");
                assert!(!live[0].behind_window);
                let mut scales = Vec::new();
                collect_scales(&root, &mut scales);
                assert!(
                    scales.iter().any(|&(sx, sy)| sx > sy + 0.02),
                    "fast horizontal slider drag must stretch lens horizontally: {scales:?}"
                );
            } else {
                assert_eq!(
                    live.len(),
                    0,
                    "slider with app_glass off must emit zero glass"
                );
            }

            feed_input(
                &mut fingers,
                &mut root,
                &Input::Up {
                    by: Finger::Pointer,
                },
                t0 + Duration::from_millis(32),
                &mut told,
            );
            fingers.mark(&mut root);
            edits.clear();
            drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
            assert_eq!(
                live_glass_of(&root).len(),
                0,
                "releasing slider must drop all glass nodes (app_glass={app_glass})"
            );
        }
    }

    #[test]
    fn level_slider_emits_clear_optical_lens_only_while_held_with_app_glass() {
        use std::time::{Duration, Instant};

        use crate::{
            draw::{Ids, drawn_with},
            input::Fingers,
            seat::Input,
            tree::{Node, Place},
            view::{Finger, Modifiers},
        };

        let area = Place {
            x: 0.0,
            y: 0.0,
            width: 240.0,
            height: 44.0,
        };
        for app_glass in [true, false] {
            let styled = app_style(app_glass, Scheme::Light);
            let mut root = Node::new(
                super::level_slider(
                    (empty(), "Volume".to_owned()),
                    None,
                    (0.5, 1.0),
                    44.0,
                    |v, held| (v, held),
                )
                .styled_in(&styled),
            );
            let mut typesetter = meridian_text::Typesetter::default();
            let mut ids = Ids::default();
            let mut edits = Vec::new();
            root.allocate(area, &mut typesetter);
            drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
            assert!(
                glass_nodes(&edits).is_empty(),
                "level_slider at rest must emit zero glass nodes"
            );

            let mut fingers = Fingers::default();
            let t0 = Instant::now();
            let mut told = Vec::new();
            feed_input(
                &mut fingers,
                &mut root,
                &Input::Down {
                    by: Finger::Touch(1),
                    x: 100.0,
                    y: 22.0,
                    keys: Modifiers::default(),
                },
                t0,
                &mut told,
            );
            feed_input(
                &mut fingers,
                &mut root,
                &Input::Moved {
                    by: Finger::Touch(1),
                    x: 165.0,
                    y: 22.0,
                },
                t0 + Duration::from_millis(16),
                &mut told,
            );
            fingers.mark(&mut root);
            edits.clear();
            drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
            let live = live_glass_of(&root);
            if app_glass {
                assert_eq!(
                    live.len(),
                    1,
                    "active level_slider touch drag must emit one lens"
                );
                assert_eq!(live[0].frost, 0);
            } else {
                assert_eq!(
                    live.len(),
                    0,
                    "level_slider with app_glass off must emit zero glass"
                );
            }

            feed_input(
                &mut fingers,
                &mut root,
                &Input::Up {
                    by: Finger::Touch(1),
                },
                t0 + Duration::from_millis(32),
                &mut told,
            );
            fingers.mark(&mut root);
            edits.clear();
            drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
            assert_eq!(
                live_glass_of(&root).len(),
                0,
                "releasing level_slider must drop all glass nodes"
            );
        }
    }

    #[test]
    fn shell_level_slider_and_osd_level_emit_zero_optical_lenses_when_glass_apps_on() {
        use std::time::{Duration, Instant};

        use crate::{
            WidgetInput,
            draw::{Ids, drawn_with},
            input::Fingers,
            seat::Input,
            tree::{Node, Place},
            view::{Finger, Modifiers},
        };

        let shell_style = Style::new(Choices {
            app: false,
            glass: true,
            glass_apps: true,
            ..Choices::default()
        });
        let area = Place {
            x: 0.0,
            y: 0.0,
            width: 240.0,
            height: 44.0,
        };
        let cases: [(&str, View<(f32, bool)>); 3] = [
            (
                "control-center level_slider",
                super::level_slider(
                    (empty(), "Volume".to_owned()),
                    None,
                    (0.5, 1.0),
                    44.0,
                    |v, held| (v, held),
                ),
            ),
            (
                "osd level",
                super::level(
                    (empty(), "Volume".to_owned()),
                    (0.5, 1.0),
                    44.0,
                    |v, held| (v, held),
                ),
            ),
            (
                "control-center switch",
                super::switch(false).on_press((0.0, false)),
            ),
        ];

        for (label, view) in cases {
            let mut root = Node::new(view.styled_in(&shell_style));
            let mut typesetter = meridian_text::Typesetter::default();
            let mut ids = Ids::default();
            let mut edits = Vec::new();
            root.allocate(area, &mut typesetter);
            drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
            assert!(
                live_glass_of(&root).is_empty(),
                "{label} at rest must emit zero glass nodes"
            );

            let mut fingers = Fingers::default();
            let t0 = Instant::now();
            let mut told = Vec::new();
            feed_input(
                &mut fingers,
                &mut root,
                &Input::Down {
                    by: Finger::Pointer,
                    x: 100.0,
                    y: 22.0,
                    keys: Modifiers::default(),
                },
                t0,
                &mut told,
            );
            feed_input(
                &mut fingers,
                &mut root,
                &Input::Moved {
                    by: Finger::Pointer,
                    x: 165.0,
                    y: 22.0,
                },
                t0 + Duration::from_millis(16),
                &mut told,
            );
            fingers.mark(&mut root);
            edits.clear();
            drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
            assert!(
                live_glass_of(&root).is_empty(),
                "{label} dragged in shell style must emit zero optical glass lenses"
            );
        }
    }

    #[test]
    fn switch_emits_clear_optical_lens_while_pressed_and_toggling_and_zero_at_rest() {
        use std::time::Instant;

        use crate::{
            WidgetInput,
            draw::{Ids, drawn_with},
            input::Fingers,
            seat::Input,
            tree::{Node, Place},
            view::{Finger, Modifiers},
        };

        let area = Place {
            x: 0.0,
            y: 0.0,
            width: 40.0,
            height: 24.0,
        };
        for app_glass in [true, false] {
            let styled = app_style(app_glass, Scheme::Dark);
            let make = |on: bool| super::switch(on).on_press(()).styled_in(&styled);
            let mut root = Node::new(make(false));
            let mut typesetter = meridian_text::Typesetter::default();
            let mut ids = Ids::default();
            let mut edits = Vec::new();
            root.allocate(area, &mut typesetter);
            drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
            assert!(glass_nodes(&edits).is_empty(), "switch rest must be solid");

            let mut fingers = Fingers::default();
            let now = Instant::now();
            let (mut told, mut gone) = (Vec::new(), Vec::new());
            let down = Input::Down {
                by: Finger::Pointer,
                x: 20.0,
                y: 12.0,
                keys: Modifiers::default(),
            };
            feed_input(&mut fingers, &mut root, &down, now, &mut told);
            fingers.mark(&mut root);
            edits.clear();
            drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
            assert_lens_count(&root, app_glass, "pressed switch");

            let up = Input::Up {
                by: Finger::Pointer,
            };
            feed_input(&mut fingers, &mut root, &up, now, &mut told);
            root.update(make(true), &mut gone);
            root.allocate(area, &mut typesetter);
            fingers.mark(&mut root);
            edits.clear();
            drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
            assert_lens_count(&root, app_glass, "toggling switch");

            if app_glass {
                let cookie = edits
                    .iter()
                    .find_map(|edit| match edit {
                        Edit::Animate(a)
                            if a.channel == meridian_canvas::Channel::Opacity && a.cookie != 0 =>
                        {
                            Some(a.cookie)
                        }
                        _ => None,
                    })
                    .expect("toggle lens flight must emit a settle cookie");
                root.settle(cookie, &mut gone, &mut told);
                edits.clear();
                drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
                assert_eq!(
                    live_glass_of(&root).len(),
                    0,
                    "settled switch must be solid"
                );
            }
        }
    }

    #[test]
    fn toggle_group_drags_across_segments_with_clear_optical_lens_and_zero_glass_at_rest() {
        use std::time::{Duration, Instant};

        use crate::{
            draw::{Ids, drawn_with},
            input::Fingers,
            rows::{Toggle, toggle_group},
            seat::Input,
            tree::{Node, Place},
            view::{Finger, Modifiers},
        };

        let area = Place {
            x: 0.0,
            y: 0.0,
            width: 300.0,
            height: 44.0,
        };
        for app_glass in [true, false] {
            let styled = app_style(app_glass, Scheme::Light);
            let make = |chosen: usize| {
                toggle_group(
                    [
                        Toggle::text("Day", 0_usize),
                        Toggle::text("Week", 1_usize),
                        Toggle::text("Month", 2_usize),
                    ],
                    Some(chosen),
                )
                .styled_in(&styled)
            };
            let mut chosen = 0_usize;
            let mut root = Node::new(make(chosen));
            let mut typesetter = meridian_text::Typesetter::default();
            let mut ids = Ids::default();
            let mut edits = Vec::new();
            root.allocate(area, &mut typesetter);
            drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
            assert!(glass_nodes(&edits).is_empty(), "toggle_group rest solid");

            let mut fingers = Fingers::default();
            let t0 = Instant::now();
            let (mut told, mut gone) = (Vec::new(), Vec::new());
            let (origin_x, seg_w) = (root.place.x, root.place.width / 3.0);
            let y = root.place.y + root.place.height / 2.0;

            let down = Input::Down {
                by: Finger::Pointer,
                x: origin_x + seg_w * 0.5,
                y,
                keys: Modifiers::default(),
            };
            let moved = Input::Moved {
                by: Finger::Pointer,
                x: origin_x + seg_w * 2.5,
                y,
            };
            feed_input(&mut fingers, &mut root, &down, t0, &mut told);
            feed_input(
                &mut fingers,
                &mut root,
                &moved,
                t0 + Duration::from_millis(16),
                &mut told,
            );
            if let Some(&next) = told.last() {
                chosen = next;
                root.update(make(chosen), &mut gone);
                root.allocate(area, &mut typesetter);
            }
            fingers.mark(&mut root);
            edits.clear();
            drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
            assert_eq!(chosen, 2, "dragging across segments must select target");
            assert_lens_count(&root, app_glass, "toggle_group drag");

            let up = Input::Up {
                by: Finger::Pointer,
            };
            feed_input(
                &mut fingers,
                &mut root,
                &up,
                t0 + Duration::from_millis(32),
                &mut told,
            );
            fingers.mark(&mut root);
            edits.clear();
            drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
            assert_eq!(live_glass_of(&root).len(), 0, "released toggle_group solid");
        }
    }

    fn scrolled_lens_page() -> (
        crate::tree::Node<u8>,
        crate::tree::Place,
        meridian_text::Typesetter,
        crate::draw::Ids,
    ) {
        use crate::{
            draw::{Ids, drawn_with},
            rows::{Toggle, switch_row, toggle_group},
            tree::{Node, Place},
            view::{Axis, scroll},
        };

        let styled = app_style(true, Scheme::Light);
        let page = crate::column![
            empty().min_size(320.0, 48.0),
            switch_row("Notifications", true, 1_u8).min_size(320.0, 44.0),
            super::slider(0.5, |_, _| 2_u8).min_size(320.0, 40.0),
            toggle_group(
                [
                    Toggle::text("Day", 3_u8),
                    Toggle::text("Week", 4_u8),
                    Toggle::text("Month", 5_u8),
                ],
                Some(0),
            )
            .min_size(320.0, 40.0),
            empty().min_size(320.0, 600.0),
        ]
        .spacing(8.0);
        let area = Place {
            x: 0.0,
            y: 0.0,
            width: 360.0,
            height: 260.0,
        };
        let mut root = Node::new(View::from(scroll(Axis::Down, page)).styled_in(&styled));
        let mut typesetter = meridian_text::Typesetter::default();
        let mut ids = Ids::default();
        let mut edits = Vec::new();
        root.allocate(area, &mut typesetter);
        drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
        assert_eq!(live_glass_of(&root).len(), 0, "page at rest must be solid");
        (root, area, typesetter, ids)
    }

    #[test]
    fn touch_scroll_in_scrolled_page_never_flashes_lenses() {
        use std::time::{Duration, Instant};

        use crate::{
            draw::drawn_with,
            input::Fingers,
            seat::Input,
            tree::Shown,
            view::{Finger, Modifiers},
        };

        let (mut root, area, mut typesetter, mut ids) = scrolled_lens_page();
        let mut edits = Vec::new();
        let mut fingers = Fingers::default();
        let mut now = Instant::now();
        let cases = [
            ("empty space", 1_i32, (160.0_f32, 220.0_f32)),
            ("switch row", 2, (160.0, 74.0)),
            ("slider", 3, (160.0, 124.0)),
            ("toggle_group", 4, (60.0, 172.0)),
        ];

        for (name, finger_id, (x, y)) in cases {
            if let Shown::Scroll(scrolled) = &mut root.shown {
                scrolled.offset = 0.0;
                scrolled.glide = None;
            }
            root.allocate(area, &mut typesetter);
            let mut told = Vec::new();
            feed_input(
                &mut fingers,
                &mut root,
                &Input::Down {
                    by: Finger::Touch(finger_id),
                    x,
                    y,
                    keys: Modifiers::default(),
                },
                now,
                &mut told,
            );
            fingers.mark(&mut root);
            edits.clear();
            drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
            assert_eq!(
                live_glass_of(&root).len(),
                0,
                "touch down on {name} inside Scroll must not flash any optical lens"
            );

            for dy in [16.0_f32, 60.0] {
                now += Duration::from_millis(16);
                feed_input(
                    &mut fingers,
                    &mut root,
                    &Input::Moved {
                        by: Finger::Touch(finger_id),
                        x,
                        y: y - dy,
                    },
                    now,
                    &mut told,
                );
                fingers.mark(&mut root);
                edits.clear();
                drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
                assert_eq!(
                    live_glass_of(&root).len(),
                    0,
                    "vertical touch scroll starting on {name} must emit zero optical lenses"
                );
            }
            let offset = match &root.shown {
                Shown::Scroll(scrolled) => scrolled.offset,
                _ => panic!("expected Scroll root"),
            };
            assert!(
                offset > 10.0,
                "vertical touch drag starting on {name} must scroll the page (offset={offset})"
            );

            now += Duration::from_millis(16);
            feed_input(
                &mut fingers,
                &mut root,
                &Input::Up {
                    by: Finger::Touch(finger_id),
                },
                now,
                &mut told,
            );
            fingers.mark(&mut root);
            edits.clear();
            drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
            assert_eq!(live_glass_of(&root).len(), 0);
        }
    }

    #[test]
    fn scrolled_page_controls_activate_lenses_on_horizontal_touch_and_pointer_press() {
        use std::time::{Duration, Instant};

        use crate::{
            draw::drawn_with,
            input::Fingers,
            seat::Input,
            view::{Finger, Modifiers},
        };

        let (mut root, _, mut typesetter, mut ids) = scrolled_lens_page();
        let mut edits = Vec::new();
        let mut fingers = Fingers::default();
        let mut now = Instant::now();
        let mut told = Vec::new();

        for (label, finger, start, moved_to) in [
            (
                "slider touch",
                Finger::Touch(5),
                (120.0, 124.0),
                Some((180.0, 124.0)),
            ),
            (
                "toggle_group touch",
                Finger::Touch(6),
                (50.0, 172.0),
                Some((170.0, 172.0)),
            ),
            ("switch pointer", Finger::Pointer, (160.0, 74.0), None),
        ] {
            now += Duration::from_millis(32);
            feed_input(
                &mut fingers,
                &mut root,
                &Input::Down {
                    by: finger,
                    x: start.0,
                    y: start.1,
                    keys: Modifiers::default(),
                },
                now,
                &mut told,
            );
            if let Some((mx, my)) = moved_to {
                now += Duration::from_millis(16);
                feed_input(
                    &mut fingers,
                    &mut root,
                    &Input::Moved {
                        by: finger,
                        x: mx,
                        y: my,
                    },
                    now,
                    &mut told,
                );
            }
            fingers.mark(&mut root);
            edits.clear();
            drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
            assert_eq!(
                live_glass_of(&root).len(),
                1,
                "{label} inside Scroll must activate its optical lens"
            );

            now += Duration::from_millis(16);
            feed_input(
                &mut fingers,
                &mut root,
                &Input::Up { by: finger },
                now,
                &mut told,
            );
            fingers.mark(&mut root);
            edits.clear();
            drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
            assert_eq!(live_glass_of(&root).len(), 0);
        }
    }

    fn scrolled_slider_page(
        initial: f32,
    ) -> (
        crate::tree::Node<(f32, bool)>,
        crate::tree::Place,
        meridian_text::Typesetter,
        crate::draw::Ids,
    ) {
        use crate::{
            draw::{Ids, drawn_with},
            tree::{Node, Place},
            view::{Axis, scroll},
        };

        let styled = app_style(true, Scheme::Light);
        let page = crate::column![
            empty().min_size(320.0, 100.0),
            super::slider(initial, |value, held| (value, held)).min_size(320.0, 40.0),
            empty().min_size(320.0, 600.0),
        ]
        .spacing(8.0);
        let area = Place {
            x: 0.0,
            y: 0.0,
            width: 360.0,
            height: 260.0,
        };
        let mut root = Node::new(View::from(scroll(Axis::Down, page)).styled_in(&styled));
        let mut typesetter = meridian_text::Typesetter::default();
        let mut ids = Ids::default();
        let mut edits = Vec::new();
        root.allocate(area, &mut typesetter);
        drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
        (root, area, typesetter, ids)
    }

    #[test]
    fn touch_scroll_starting_on_slider_leaves_value_unchanged() {
        use std::time::{Duration, Instant};

        use crate::{
            draw::drawn_with,
            input::Fingers,
            seat::Input,
            tree::Shown,
            view::{Finger, Modifiers},
        };

        let (mut root, _, mut typesetter, mut ids) = scrolled_slider_page(0.5);
        let mut edits = Vec::new();
        let mut fingers = Fingers::default();
        let mut now = Instant::now();
        let mut told = Vec::new();

        // Start touch far left of the 0.5 knob so any premature Down shifts the value.
        feed_input(
            &mut fingers,
            &mut root,
            &Input::Down {
                by: Finger::Touch(10),
                x: 80.0,
                y: 124.0,
                keys: Modifiers::default(),
            },
            now,
            &mut told,
        );
        fingers.mark(&mut root);
        edits.clear();
        drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
        assert!(
            told.is_empty(),
            "touch down on scrolled slider must defer before scroll disambiguates: {told:?}"
        );
        assert_eq!(live_glass_of(&root).len(), 0);

        for dy in [16.0_f32, 60.0] {
            now += Duration::from_millis(16);
            feed_input(
                &mut fingers,
                &mut root,
                &Input::Moved {
                    by: Finger::Touch(10),
                    x: 80.0,
                    y: 124.0 - dy,
                },
                now,
                &mut told,
            );
            fingers.mark(&mut root);
            edits.clear();
            drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
            assert!(
                told.is_empty(),
                "vertical touch scroll starting on slider must emit zero value changes: {told:?}"
            );
            assert_eq!(live_glass_of(&root).len(), 0);
        }

        let offset = match &root.shown {
            Shown::Scroll(scrolled) => scrolled.offset,
            _ => panic!("expected Scroll root"),
        };
        assert!(
            offset > 10.0,
            "expected vertical scroll offset > 10: {offset}"
        );

        now += Duration::from_millis(16);
        feed_input(
            &mut fingers,
            &mut root,
            &Input::Up {
                by: Finger::Touch(10),
            },
            now,
            &mut told,
        );
        assert!(
            told.is_empty(),
            "scroll release must not change slider: {told:?}"
        );

        // Cancelled deferred touch emits nothing.
        now += Duration::from_millis(32);
        feed_input(
            &mut fingers,
            &mut root,
            &Input::Down {
                by: Finger::Touch(11),
                x: 80.0,
                y: 124.0,
                keys: Modifiers::default(),
            },
            now,
            &mut told,
        );
        feed_input(&mut fingers, &mut root, &Input::Cancelled, now, &mut told);
        assert!(
            told.is_empty(),
            "cancelled deferred touch must emit nothing: {told:?}"
        );
    }

    #[test]
    fn scrolled_slider_touch_horizontal_drag_updates_and_activates_lens() {
        use std::time::{Duration, Instant};

        use crate::{
            draw::drawn_with,
            input::Fingers,
            seat::Input,
            view::{Finger, Modifiers},
        };

        let (mut root, _, mut typesetter, mut ids) = scrolled_slider_page(0.5);
        let mut edits = Vec::new();
        let mut fingers = Fingers::default();
        let mut now = Instant::now();
        let mut told = Vec::new();

        feed_input(
            &mut fingers,
            &mut root,
            &Input::Down {
                by: Finger::Touch(12),
                x: 120.0,
                y: 124.0,
                keys: Modifiers::default(),
            },
            now,
            &mut told,
        );
        assert_eq!(told, []);
        now += Duration::from_millis(16);
        feed_input(
            &mut fingers,
            &mut root,
            &Input::Moved {
                by: Finger::Touch(12),
                x: 240.0,
                y: 124.0,
            },
            now,
            &mut told,
        );
        fingers.mark(&mut root);
        edits.clear();
        drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
        assert_eq!(told.len(), 2, "expected Down then Moved: {told:?}");
        assert!(told[0].1 && told[1].1 && told[1].0 > told[0].0);
        assert_eq!(live_glass_of(&root).len(), 1);
        now += Duration::from_millis(16);
        feed_input(
            &mut fingers,
            &mut root,
            &Input::Up {
                by: Finger::Touch(12),
            },
            now,
            &mut told,
        );
        assert_eq!(told.len(), 3);
        assert!(!told[2].1);
        fingers.mark(&mut root);
        edits.clear();
        drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
        assert_eq!(live_glass_of(&root).len(), 0);
    }

    #[test]
    fn scrolled_slider_supports_clean_touch_tap_and_pointer_click() {
        use std::time::{Duration, Instant};

        use crate::{
            draw::drawn_with,
            input::Fingers,
            seat::Input,
            view::{Finger, Modifiers},
        };

        let (mut root, _, mut typesetter, mut ids) = scrolled_slider_page(0.5);
        let mut edits = Vec::new();
        let mut fingers = Fingers::default();
        let mut now = Instant::now();
        let mut told = Vec::new();

        feed_input(
            &mut fingers,
            &mut root,
            &Input::Down {
                by: Finger::Touch(13),
                x: 250.0,
                y: 124.0,
                keys: Modifiers::default(),
            },
            now,
            &mut told,
        );
        assert_eq!(told, []);
        now += Duration::from_millis(16);
        feed_input(
            &mut fingers,
            &mut root,
            &Input::Up {
                by: Finger::Touch(13),
            },
            now,
            &mut told,
        );
        assert_eq!(told.len(), 2, "tap must emit Down then Up: {told:?}");
        assert!(told[0].1 && !told[1].1);
        assert!(
            told[1].0 > 0.65,
            "tap near right side must jump slider value: {:?}",
            told[1]
        );

        told.clear();
        now += Duration::from_millis(32);
        feed_input(
            &mut fingers,
            &mut root,
            &Input::Down {
                by: Finger::Pointer,
                x: 250.0,
                y: 124.0,
                keys: Modifiers::default(),
            },
            now,
            &mut told,
        );
        fingers.mark(&mut root);
        edits.clear();
        drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
        assert_eq!(told.len(), 1, "pointer click must emit on Down: {told:?}");
        assert!(told[0].1 && told[0].0 > 0.65);
        assert_eq!(live_glass_of(&root).len(), 1);
        feed_input(
            &mut fingers,
            &mut root,
            &Input::Up {
                by: Finger::Pointer,
            },
            now,
            &mut told,
        );
    }

    #[test]
    fn canceled_slider_touch_restores_initial_value() {
        use std::time::Instant;

        use crate::{
            draw::{Ids, drawn_with},
            input::Fingers,
            seat::Input,
            tree::{Node, Place},
            view::{Finger, Modifiers},
        };

        let styled = app_style(true, Scheme::Light);
        let area = Place {
            x: 0.0,
            y: 0.0,
            width: 320.0,
            height: 40.0,
        };
        let mut root = Node::new(
            super::slider(0.5, |value, held| (value, held))
                .min_size(320.0, 40.0)
                .styled_in(&styled),
        );
        let mut typesetter = meridian_text::Typesetter::default();
        let mut ids = Ids::default();
        let mut edits = Vec::new();
        root.allocate(area, &mut typesetter);
        drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);

        let mut fingers = Fingers::default();
        let now = Instant::now();
        let mut told = Vec::new();
        feed_input(
            &mut fingers,
            &mut root,
            &Input::Down {
                by: Finger::Touch(14),
                x: 260.0,
                y: 20.0,
                keys: Modifiers::default(),
            },
            now,
            &mut told,
        );
        assert_eq!(told.len(), 1);
        assert!(told[0].0 > 0.7 && told[0].1);

        feed_input(&mut fingers, &mut root, &Input::Cancelled, now, &mut told);
        assert_eq!(told.len(), 2);
        assert!(!told[1].1, "cancel must clear held");
        assert!(
            (told[1].0 - 0.5).abs() < 1e-4,
            "cancel must restore initial value 0.5: {:?}",
            told[1]
        );
    }

    #[test]
    fn level_control_fill_tracks_drag_instantly_while_held() {
        use meridian_canvas::Channel;

        use crate::{
            draw::{Ids, drawn_with},
            tree::{Node, Place},
        };

        let styled = app_style(true, Scheme::Dark);
        let build = |value: f32| {
            super::level(
                (empty(), "Volume".to_owned()),
                (value, 1.0),
                40.0,
                |v, h| (v, h),
            )
            .min_size(200.0, 40.0)
            .styled_in(&styled)
        };
        let area = Place {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 40.0,
        };
        let mut root = Node::new(build(0.4));
        let mut typesetter = meridian_text::Typesetter::default();
        let mut ids = Ids::default();
        let mut gone = Vec::new();
        let mut edits = Vec::new();
        root.allocate(area, &mut typesetter);
        drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);

        // Held drag moves fill immediately without lagging on a Bounds spring.
        root.children[0].touched.held = true;
        root.update(build(0.75), &mut gone);
        root.allocate(area, &mut typesetter);
        edits.clear();
        drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
        assert!(
            !edits
                .iter()
                .any(|e| matches!(e, Edit::Animate(a) if a.channel == Channel::Bounds)),
            "held level fill must snap immediately without Bounds animation: {edits:?}"
        );

        // Programmatic update while not held keeps smooth Bounds animation.
        root.children[0].touched.held = false;
        root.update(build(0.25), &mut gone);
        root.allocate(area, &mut typesetter);
        edits.clear();
        drawn_with(&mut root, &mut typesetter, &mut ids, &mut edits);
        assert!(
            edits
                .iter()
                .any(|e| matches!(e, Edit::Animate(a) if a.channel == Channel::Bounds)),
            "unheld level update should animate fill bounds"
        );
    }

    #[test]
    fn overdrive_slider_and_level_bar_preserve_normal_fill_identity_across_unity() {
        use crate::{
            draw::{Ids, drawn_with},
            tree::{Node, Place},
            view::Key,
        };

        fn keyed_id<M>(node: &Node<M>, key: Key) -> Option<meridian_canvas::NodeId> {
            if node.key == Some(key) {
                return node.sent.group.as_ref().map(|(id, _)| *id);
            }
            node.children.iter().find_map(|child| keyed_id(child, key))
        }

        let styled = app_style(false, Scheme::Dark);
        let area = Place {
            x: 0.0,
            y: 0.0,
            width: 240.0,
            height: 40.0,
        };
        let mut typesetter = meridian_text::Typesetter::default();
        let mut ids = Ids::default();
        let mut gone = Vec::new();
        let mut edits = Vec::new();

        let mut bar = Node::new(View::from(super::level_bar::<()>(0.8, 1.5)).styled_in(&styled));
        bar.allocate(area, &mut typesetter);
        drawn_with(&mut bar, &mut typesetter, &mut ids, &mut edits);
        let normal_before = keyed_id(&bar, Key::of("normal")).expect("level_bar normal fill");
        bar.update(
            View::from(super::level_bar::<()>(1.2, 1.5)).styled_in(&styled),
            &mut gone,
        );
        bar.allocate(area, &mut typesetter);
        edits.clear();
        drawn_with(&mut bar, &mut typesetter, &mut ids, &mut edits);
        assert_eq!(
            keyed_id(&bar, Key::of("normal")),
            Some(normal_before),
            "level_bar normal fill must keep its NodeId when overdrive mounts"
        );
        assert!(keyed_id(&bar, Key::of("overdrive")).is_some());

        let mut slider =
            Node::new(super::volume_slider(0.8, 1.5, 0.3, |_, _| ()).styled_in(&styled));
        slider.allocate(area, &mut typesetter);
        edits.clear();
        drawn_with(&mut slider, &mut typesetter, &mut ids, &mut edits);
        let accent_before =
            keyed_id(&slider, Key::of(("accent", "fill"))).expect("slider accent fill");
        slider.update(
            super::volume_slider(1.2, 1.5, 0.3, |_, _| ()).styled_in(&styled),
            &mut gone,
        );
        slider.allocate(area, &mut typesetter);
        edits.clear();
        drawn_with(&mut slider, &mut typesetter, &mut ids, &mut edits);
        assert_eq!(
            keyed_id(&slider, Key::of(("accent", "fill"))),
            Some(accent_before),
            "volume_slider accent fill must keep its NodeId when overdrive mounts"
        );
        assert!(keyed_id(&slider, Key::of(("overdrive", "fill"))).is_some());
    }

    #[test]
    fn app_glass_surfaces_preserve_custom_foreground_and_destructive_dialog_ink() {
        use crate::{
            Answer,
            draw::{Ids, drawn_with},
            tree::{Node, Place},
            view::Look,
        };

        let red = [0.9, 0.1, 0.1, 1.0];
        let narrow = Place {
            x: 0.0,
            y: 0.0,
            width: 360.0,
            height: 480.0,
        };
        for scheme in [Scheme::Light, Scheme::Dark] {
            let glass = app_style(true, scheme);

            let mut plate = Look {
                foreground: Some(red.into()),
                ..Look::default()
            };
            super::app_glass_plate(&mut plate, &glass);
            assert_eq!(plate.foreground, Some(red.into()));

            let mut interactive = Look {
                foreground: Some(red.into()),
                ..Look::default()
            };
            super::app_glass_interactive(&mut interactive, &glass);
            assert_eq!(interactive.foreground, Some(red.into()));

            let mut default_interactive = Look::default();
            super::app_glass_interactive(&mut default_interactive, &glass);
            assert_eq!(
                default_interactive.foreground,
                Some(glass.app_glass_surface(Tier::Bar).foreground.into())
            );

            // Stacked narrow Alert and FormDialog keep destructive red text ink.
            let mut typesetter = meridian_text::Typesetter::default();
            for (kind, view) in [
                (
                    "Alert",
                    View::<u8>::from(
                        crate::alert("Delete Item?")
                            .answer("Cancel", Answer::Plain, 0)
                            .answer("Delete", Answer::Destructive, 1)
                            .no_scrim(),
                    ),
                ),
                (
                    "FormDialog",
                    View::<u8>::from(
                        crate::form_dialog("Delete Account", empty())
                            .cancel("Cancel", 0)
                            .destructive_confirm("Delete", Some(1))
                            .no_scrim(),
                    ),
                ),
            ] {
                let mut root = Node::new(view.styled_in(&glass));
                root.allocate_root(narrow, &mut typesetter);
                let mut edits = Vec::new();
                drawn_with(&mut root, &mut typesetter, &mut Ids::default(), &mut edits);
                assert!(
                    nodes(&edits).iter().any(|node| matches!(
                        node,
                        NodeData::Text(text) if text.color == glass.destructive.color
                    )),
                    "{scheme:?}: stacked {kind} destructive button must keep destructive.color ink"
                );
            }
        }
    }

    #[test]
    fn slider_knob_ring_and_shadow_are_pure_neutral_in_light_and_dark() {
        for scheme in [Scheme::Light, Scheme::Dark] {
            let style = Style::new(Choices {
                scheme,
                shadows: true,
                ..Choices::default()
            });
            let view = super::slider(0.5, |_, _| ()).styled_in(&style);
            let root = crate::draw::drawn_in_style(view, &style, 280.0, 40.0);
            let mut knobs = Vec::new();
            collect_styled_knobs(&root, &mut knobs);
            assert!(!knobs.is_empty(), "{scheme:?}: expected slider knob node");
            for (border, shadow) in knobs {
                assert_eq!(
                    &border[..3],
                    &[0.0, 0.0, 0.0],
                    "{scheme:?}: slider knob border must be pure neutral: {border:?}"
                );
                assert_eq!(
                    &shadow[..3],
                    &[0.0, 0.0, 0.0],
                    "{scheme:?}: slider knob shadow must be pure neutral: {shadow:?}"
                );
            }
        }
    }

    fn collect_styled_knobs<M>(node: &crate::tree::Node<M>, found: &mut Vec<([f32; 4], [f32; 4])>) {
        if let (Some((_, crate::view::Paint::Color(border))), Some(shadow)) =
            (node.look.border, node.look.box_shadow)
        {
            found.push((border, shadow.color));
        }
        for child in &node.children {
            collect_styled_knobs(child, found);
        }
    }
}
