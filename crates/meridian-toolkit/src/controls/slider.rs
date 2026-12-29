use std::rc::Rc;

use meridian_canvas::{Color, Point};
use meridian_motion::{MotionStyle, Spring};
use meridian_text::Font;

use super::WHITE;
use crate::Widget;
use crate::access::Role;
use crate::density;
use crate::haptics::Haptic;
use crate::paint;
use crate::view::{
    Align, BoxShadow, Insets, Paint, Phase, Touch, View, WidgetAccess, WidgetInput, WidgetLayout,
    WidgetLook, WidgetMaterial, WidgetMotion, empty, label, overlay,
};

pub(crate) const LEVEL_RADIUS: f32 = 10.0;
pub(crate) const LEVEL_SIDES: f32 = 10.0;
pub(crate) const LEVEL_SPACING: f32 = 8.0;
const LEVEL_VALUE_SHOWS: f32 = meridian_style::Glass::DIM_OPACITY;
const LEVEL_FONT: Font = Font::SMALL.bold();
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
pub(super) const LEVEL_LIGHT: Color = [1.0, 1.0, 1.0, 0.55];
pub(crate) const MARK: f32 = 6.0;
const KNOB_RING: (f32, f32) = (0.2, 0.35);
pub(crate) const PARK: f32 = 8.0;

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

fn finite_top(top: f32) -> f32 {
    if top.is_finite() {
        top.max(f32::EPSILON)
    } else {
        1.0
    }
}

fn finite_share(share: f32) -> f32 {
    if share.is_finite() {
        share.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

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
    let top = finite_top(top);
    track_and_knob(
        finite_share(value / top),
        Some(1.0 / top),
        Some(finite_share(level / top)),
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
    let top = finite_top(top);
    let share = finite_share(value / top);
    let shown_value = if value.is_finite() { value } else { 0.0 };
    let bar = level_fill(share, shown_value > 1.0, height).control(true);
    crate::overlay![
        sliding(bar, name.clone(), (share, top), slid),
        level_inside(symbol, Some(name), shown_value, end),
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
    let top = finite_top(top);
    let share = finite_share(value / top);
    let shown_value = if value.is_finite() { value } else { 0.0 };
    let bar = level_fill(share, shown_value > 1.0, height);
    crate::overlay![
        sliding(bar, name, (share, top), slid),
        level_inside(symbol, None, shown_value, None),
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
    let lens_h = (height - 14.0).clamp(14.0, 25.0);
    let lens_w = (lens_h * 1.28).clamp(24.0, 32.0);
    let mut lens = empty()
        .min_size(lens_w, lens_h)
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
    let value = finite_share(value);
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
                .width_fraction(finite_share(level))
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
    let knob = slider_knob(value, knob_size);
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

fn slider_knob<M>(value: f32, knob_size: f32) -> View<M> {
    let mut knob = empty()
        .min_size(knob_size, knob_size)
        .radius(meridian_style::control_radius(knob_size))
        .background(paint::KNOB)
        .hover_background(Paint::Color(WHITE))
        .color_transition(Spring::QUICK)
        .styled(|look, style| {
            let light = if style.glass {
                style.glass_dark_ink()
            } else {
                style.scheme == meridian_style::Scheme::Light
            };
            let (ring, drop) = if light {
                (KNOB_RING.0, 0.14)
            } else {
                (KNOB_RING.1, 0.3)
            };
            look.border = Some((1.0, [0.0, 0.0, 0.0, ring].into()));
            look.held_lens = crate::lens::HeldLens::slider_thumb(style);
            look.held_scale = Some(match style.motion_style {
                MotionStyle::DepthPeel => HELD_KNOB,
                MotionStyle::MagneticFan => 1.36,
                MotionStyle::StackLift => 1.26,
            });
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
    knob
}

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

pub(super) fn share_at(touch: &Touch, parks: Option<f32>, knob: f32) -> f32 {
    let ends = knob / 2.0;
    let along = (touch.width - 2.0 * ends).max(f32::EPSILON);
    let share = ((touch.x - ends) / along).clamp(0.0, 1.0);
    match parks {
        Some(park) if ((share - park) * along).abs() <= PARK => park,
        _ => share,
    }
}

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
