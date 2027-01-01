//! The desktop's parts and controls in the session's style: what every
//! component makes its cards and buttons of, so that none paints its own.

mod card_list;
mod indicators;
mod slider;

pub(crate) use card_list::LIST_RADIUS;
pub use card_list::{CardList, card_list};
#[cfg(any(test, all(feature = "testing", feature = "own-drawing")))]
pub(crate) use indicators::LEVEL;
#[cfg(all(feature = "testing", feature = "own-drawing"))]
pub(crate) use indicators::PROGRESS;
#[cfg(test)]
use indicators::{BATTERY_BODY, BATTERY_INSET, BATTERY_UNDER_WRITING, BATTERY_WRITTEN_ACROSS};
pub use indicators::{
    BadgeKind, Charge, LevelBar, Tint, badge, battery, count_badge, level_bar, progress,
};
#[cfg(all(feature = "testing", feature = "own-drawing"))]
pub(crate) use slider::{HELD_KNOB, LEVEL_RADIUS, SLIDER_TRACK};
#[cfg(test)]
use slider::{LEVEL_LIGHT, PARK, share_at};
#[cfg(any(test, all(feature = "testing", feature = "own-drawing")))]
pub(crate) use slider::{SLIDER, SLIDER_KNOB};
pub use slider::{balance_slider, level, level_slider, slider, volume_slider};

use meridian_canvas::{Color, Point};
use meridian_motion::{MotionStyle, Spring};
use meridian_style::{Card, Shadow, Style, Tier};

use crate::Widget;
use crate::access::Role;
use crate::density;
use crate::paint;
use crate::view::{
    Align, BoxShadow, Fill, Glass, Insets, Length, Look, Paint, View, WidgetAccess, WidgetLayout,
    WidgetLook, WidgetMaterial, WidgetMotion, empty, icon, label, stack,
};

pub(crate) const RADIO: f32 = 20.0;
pub(crate) const RADIO_DOT: f32 = 6.0;
pub(crate) const RING: f32 = 1.5;
pub(crate) const RADIO_RING: f32 = 0.12;
pub(crate) const CHECK_TICK: f32 = 14.0;
pub(crate) const CHECK_DASH_WIDTH: f32 = 10.0;
pub(crate) const CHECK_DASH_HEIGHT: f32 = 2.0;
const SWATCH_RING: Color = [1.0, 1.0, 1.0, 0.18];
const WHITE: Color = [1.0, 1.0, 1.0, 1.0];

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

fn indicator_unchecked_scale(style: MotionStyle) -> f32 {
    match style {
        MotionStyle::DepthPeel => 0.5,
        MotionStyle::MagneticFan => 0.3,
        MotionStyle::StackLift => 0.4,
    }
}

/// One choice among others: a faint ring, or, chosen, a disc in the
/// accent with a dot in it.
#[track_caller]
pub fn radio<M>(chosen: bool) -> View<M> {
    let disc: View<M> = View::from(
        crate::overlay![
            empty()
                .min_size(RADIO_DOT, RADIO_DOT)
                .radius(RADIO_DOT / 2.0)
                .background(Paint::Foreground(1.0))
                .align(Align::Center, Align::Center)
                .scale(if chosen { 1.0 } else { 0.5 })
                .styled(move |look, style| {
                    look.scale = if chosen {
                        1.0
                    } else {
                        indicator_unchecked_scale(style.motion_style)
                    };
                })
                .opacity(if chosen { 1.0 } else { 0.0 })
                .animate(Spring::QUICK)
        ]
        .min_size(RADIO, RADIO)
        .align(Align::Center, Align::Center)
        .radius(RADIO / 2.0)
        .color_transition(Spring::QUICK)
        .press_scale()
        .role(Role::RadioButton)
        .toggled(chosen),
    );
    let mut disc: View<M> = if chosen {
        disc.background(paint::ACCENT).foreground(paint::ON_ACCENT)
    } else {
        disc.border(RING, Paint::Foreground(RADIO_RING))
    };
    disc.look_mut().surface_adapt = if chosen {
        crate::view::SurfaceAdapt::AccentFill
    } else {
        crate::view::SurfaceAdapt::SubtleOutline
    };
    disc.min_touch_target()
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
    let tick = View::from(
        icon("object-select-symbolic", CHECK_TICK)
            .align(Align::Center, Align::Center)
            .scale(if checked { 1.0 } else { 0.5 })
            .opacity(if checked { 1.0 } else { 0.0 })
            .animate(Spring::QUICK),
    )
    .styled(move |look, style| {
        look.scale = if checked {
            1.0
        } else {
            indicator_unchecked_scale(style.motion_style)
        };
    });
    let dash = empty()
        .min_size(CHECK_DASH_WIDTH, CHECK_DASH_HEIGHT)
        .radius(CHECK_DASH_HEIGHT / 2.0)
        .background(Paint::Foreground(1.0))
        .align(Align::Center, Align::Center)
        .scale(if mixed { 1.0 } else { 0.5 })
        .styled(move |look, style| {
            look.scale = if mixed {
                1.0
            } else {
                indicator_unchecked_scale(style.motion_style)
            };
        })
        .opacity(if mixed { 1.0 } else { 0.0 })
        .animate(Spring::QUICK);
    let disc: View<M> = View::from(
        crate::overlay![tick, dash]
            .min_size(RADIO, RADIO)
            .align(Align::Center, Align::Center)
            .radius(meridian_style::control_radius(RADIO))
            .color_transition(Spring::QUICK)
            .press_scale()
            .role(Role::CheckBox)
            .toggled_state(state),
    );
    let mut disc: View<M> = if filled {
        disc.background(paint::ACCENT).foreground(paint::ON_ACCENT)
    } else {
        disc.border(RING, Paint::Foreground(RADIO_RING))
    };
    disc.look_mut().surface_adapt = if filled {
        crate::view::SurfaceAdapt::AccentFill
    } else {
        crate::view::SurfaceAdapt::SubtleOutline
    };
    disc.min_touch_target()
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
    let track: View<M> = View::from(
        crate::overlay![knob]
            .radius(track_radius)
            .min_size(width, height)
            .align(Align::Center, Align::Center)
            .color_transition(Spring::SWIFT)
            .press_scale()
            .role(Role::Switch)
            .toggled(on),
    )
    .min_touch_target();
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
    crate::view::widget::material::part(look, style, tier, plain);
}

pub(crate) fn shaded(look: &mut Look, fill: Option<f32>, hover: f32, pressed: f32) {
    if let Some(fill) = fill {
        look.fill = Some(Paint::Foreground(fill).into());
    }
    look.hovered = Some(Paint::Foreground(hover).into());
    look.pressed = Some(Paint::Foreground(pressed).into());
}

pub(crate) fn inset(look: &mut Look, style: &Style) {
    if crate::view::widget::material::app_glass_active(style) {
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
    let shades = style.controls(on_glass && crate::view::widget::material::app_glass_active(style));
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
    if on_glass && crate::view::widget::material::app_glass_active(style) {
        signal(
            look,
            crate::view::widget::material::surface_glass(style, Tier::Card).destructive,
            style.destructive.foreground,
        );
    } else {
        signal(look, style.destructive.button, WHITE);
    }
}

pub(crate) fn suggested(look: &mut Look, style: &Style, on_glass: bool) {
    if on_glass && crate::view::widget::material::app_glass_active(style) {
        chosen(look, style, true);
    } else {
        signal(look, style.accent.button, WHITE);
    }
}

pub(crate) const WASH_HOVER: f32 = 0.5;
pub(crate) const WASH_CHOSEN_HOVER: f32 = 1.4;
pub(crate) const ACTIVE_PRESSED: f32 = 1.8;

pub(crate) fn active(look: &mut Look, style: &Style, on_glass: bool, on_app_glass: bool) {
    let accent =
        if (on_glass && crate::view::widget::material::app_glass_active(style)) || on_app_glass {
            style.glass_accent()
        } else {
            style.accent
        };
    let soft = accent.soft;
    look.fill = Some(soft.into());
    look.hovered = Some(meridian_style::alpha(soft, WASH_CHOSEN_HOVER).into());
    look.pressed = Some(meridian_style::alpha(soft, ACTIVE_PRESSED).into());
    look.foreground = Some(accent.color.into());
    if on_glass {
        inset(look, style);
    }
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

pub(crate) fn app_glass_interaction_shares(dark_ink: bool) -> (f32, f32) {
    if dark_ink { (0.06, 0.12) } else { (0.08, 0.15) }
}

pub(crate) fn app_glass_plate(look: &mut Look, style: &Style) {
    let glass = crate::view::widget::material::surface_glass(style, Tier::Bar);
    look.glass = Some(Glass::for_tier(style, Tier::Bar));
    look.fill = Some(glass.fill.into());
    look.foreground
        .get_or_insert_with(|| glass.foreground.into());
    look.border = None;
    look.box_shadow = glass.depth.map(cast);
}

pub(crate) fn app_glass_interactive(look: &mut Look, style: &Style) {
    let glass = style.app_glass_surface(Tier::Bar);
    let (hover, pressed) = app_glass_interaction_shares(style.glass_dark_ink());
    look.glass = Some(Glass::for_tier(style, Tier::Bar));
    look.fill = Some(glass.fill.into());
    look.hovered = Some(over_glass_fill(glass.fill, glass.foreground, hover).into());
    look.pressed = Some(over_glass_fill(glass.fill, glass.foreground, pressed).into());
    look.foreground
        .get_or_insert_with(|| glass.foreground.into());
    look.border = None;
    look.box_shadow = glass.depth.map(cast);
}

pub(crate) fn app_glass_toned(look: &mut Look, token: meridian_style::Glass) {
    look.glass = Some(Glass::frosted(token.frost, meridian_canvas::Contrast::Dark));
    signal(look, token.fill, token.foreground);
    look.border = None;
    look.box_shadow = token.depth.map(cast);
}

pub(crate) fn app_glass_active_toggle(look: &mut Look, style: &Style) {
    let glass = style.app_glass_surface(Tier::Bar);
    let accent = style.glass_accent();
    let soft = accent.soft;
    let fill = over_glass_fill(glass.fill, soft, soft[3]);
    let hover = over_glass_fill(glass.fill, soft, (soft[3] * WASH_CHOSEN_HOVER).min(0.6));
    let pressed = over_glass_fill(glass.fill, soft, (soft[3] * ACTIVE_PRESSED).min(0.75));
    look.glass = Some(Glass::for_tier(style, Tier::Bar));
    look.fill = Some(fill.into());
    look.hovered = Some(hover.into());
    look.pressed = Some(pressed.into());
    look.foreground = Some(accent.color.into());
    look.border = None;
    look.box_shadow = glass.depth.map(cast);
}

pub(crate) fn crystal_control(look: &mut Look, style: &Style) {
    if !style.glass {
        control(look, style, true);
        return;
    }
    let token = style.crystal_control();
    look.glass = Some(Glass::for_mounted_crystal(style, token.dark_content));
    look.fill = Some(Fill::Gradient {
        top: token.fill_top,
        bottom: token.fill_bottom,
    });
    look.hovered = Some(token.hover.into());
    look.pressed = Some(token.pressed.into());
    look.border = Some((1.0, token.rim.into()));
    look.foreground
        .get_or_insert_with(|| token.foreground.into());
    look.box_shadow = Some(cast(token.depth));
}

pub(crate) fn strip_glass_surface(look: &mut Look) {
    look.fill = None;
    look.hovered = None;
    look.pressed = None;
    look.focused = None;
    look.border = None;
    look.surface_rim = None;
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
    let fill = if on_glass && crate::view::widget::material::app_glass_active(style) {
        crate::view::widget::material::surface_glass(style, Tier::Card).accent
    } else {
        style.accent.background
    };
    signal(look, fill, style.accent.foreground);
}

#[cfg(test)]
#[expect(clippy::float_cmp, reason = "colors are compared as they were given")]
mod tests;
