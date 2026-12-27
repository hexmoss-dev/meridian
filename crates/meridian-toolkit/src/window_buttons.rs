//! The window's own buttons: small round ones in a row, each showing its
//! symbol dimly until the pointer is over it.

use crate::i18n::tr;
use meridian_motion::Spring;
use meridian_style::window_buttons::{
    AT_REST, ButtonColors, CLOSE, FILL, MAXIMIZE, MINIMIZE, REACH_ACROSS, RIM, ROW, SYMBOL,
    UNFOCUSED,
};
pub(crate) use meridian_style::window_buttons::{CIRCLE, SPACING};
use meridian_style::{Color, Tier};

const MIN_INK_CONTRAST: f32 = 4.5;
const LIGHT_INK: Color = [1.0; 4];
const DARK_INK: Color = [0.14, 0.14, 0.14, 1.0];

use crate::Widget;
use crate::paint;
use crate::preferences::WindowButton;
use crate::surface::WindowState;
use crate::view::{
    Align, Glass, Insets, Look, Paint, Sink, View, WidgetAccess, WidgetInput, WidgetLayout,
    WidgetLook, WidgetMotion, WindowControl, icon, row,
};

#[derive(Clone, Copy)]
pub(crate) enum Backdrop {
    Flat(Option<Color>),
    Page(Option<Color>),
    Floating,
}

/// The window's `buttons` in a row as the session orders them, closing it
/// telling `close`. Maximize shows restoring while the window is
/// maximized, and is left out where the compositor offers no maximizing.
#[track_caller]
pub fn window_buttons<M: Clone>(
    buttons: &[WindowButton],
    state: WindowState,
    close: &M,
) -> View<M> {
    window_buttons_sink(
        buttons,
        state,
        &Sink::Tell(close.clone()),
        Backdrop::Flat(None),
    )
}

#[track_caller]
pub(crate) fn window_buttons_sink<M: Clone>(
    buttons: &[WindowButton],
    state: WindowState,
    close: &Sink<M>,
    backdrop: Backdrop,
) -> View<M> {
    let shown = buttons.iter().filter(|&&button| {
        button != WindowButton::Maximize || !state.no_maximize || state.maximized
    });
    let circles = shown.map(|&button| window_button(button, state, close, backdrop));
    let buttons: View<M> = row(circles)
        .spacing(SPACING)
        .input_overflow()
        .min_size(0.0, ROW)
        .into();
    match backdrop {
        Backdrop::Floating => buttons.styled(|look, style| {
            let fg = if !style.colored_window_buttons && style.app_glass() {
                crate::view::widget::material::surface_glass(style, Tier::Bar).foreground
            } else {
                style.floating.foreground
            };
            look.foreground = Some(Paint::Color(fg));
        }),
        Backdrop::Page(bg) => buttons.styled(move |look, style| {
            look.foreground = if !style.colored_window_buttons && style.app_glass() {
                Some(Paint::Color(
                    crate::view::widget::material::surface_glass(style, Tier::Bar).foreground,
                ))
            } else {
                bg.and_then(|color| contrast_ink_on(color, style))
                    .map(Paint::Color)
            };
        }),
        Backdrop::Flat(Some(bg)) => buttons.styled(move |look, style| {
            look.foreground = contrast_ink_on(bg, style).map(Paint::Color);
        }),
        Backdrop::Flat(None) => buttons,
    }
}

pub(crate) fn contrast_ink_on(backdrop: Color, style: &meridian_style::Style) -> Option<Color> {
    let alpha = backdrop[3].clamp(0.0, 1.0);
    if alpha <= 0.0 {
        return None;
    }
    let base = style.dialog.background;
    let effective = [
        backdrop[0] * alpha + base[0] * (1.0 - alpha),
        backdrop[1] * alpha + base[1] * (1.0 - alpha),
        backdrop[2] * alpha + base[2] * (1.0 - alpha),
        1.0,
    ];
    let current = meridian_style::contrast_ratio(style.dialog.foreground, effective);
    if current >= MIN_INK_CONTRAST {
        return None;
    }
    let light_ratio = meridian_style::contrast_ratio(LIGHT_INK, effective);
    let dark_ratio = meridian_style::contrast_ratio(DARK_INK, effective);
    let (alternate, best) = if light_ratio >= dark_ratio {
        (LIGHT_INK, light_ratio)
    } else {
        (DARK_INK, dark_ratio)
    };
    (best > current).then_some(alternate)
}

#[track_caller]
pub(crate) fn close_button_sink<M: Clone>(close: Sink<M>) -> View<M> {
    let circle = base_circle("window-close-symbolic", tr!("close"))
        .foreground(Paint::Foreground(AT_REST))
        .background(Paint::Foreground(FILL))
        .border(1.0, Paint::Foreground(RIM))
        .hover_background(paint::DESTRUCTIVE)
        .pressed_background(paint::DESTRUCTIVE)
        .hover_foreground(paint::ON_DESTRUCTIVE);
    close.attach_press(circle)
}

fn button_colors(button: WindowButton) -> ButtonColors {
    match button {
        WindowButton::Close => CLOSE,
        WindowButton::Minimize => MINIMIZE,
        WindowButton::Maximize => MAXIMIZE,
    }
}

fn style_colored_button(
    look: &mut Look,
    style: &meridian_style::Style,
    button: WindowButton,
    active: bool,
    backdrop: Backdrop,
) {
    let colors = button_colors(button);
    look.glass = None;
    look.hovered = Some(colors.fill.into());
    look.pressed = Some(colors.pressed.into());
    look.hovered_foreground = Some(Paint::Color(colors.ink_hover));
    look.box_shadow = (matches!(backdrop, Backdrop::Floating) && style.shadows_enabled)
        .then(|| crate::controls::cast(style.shadows.bar));
    if active {
        look.fill = Some(colors.fill.into());
        look.border = Some((1.0, Paint::Color(colors.rim)));
        look.hovered_border = None;
        look.foreground = Some(Paint::Color(colors.ink_rest));
    } else {
        if matches!(backdrop, Backdrop::Floating) {
            look.fill = Some(style.floating.background.into());
            look.border = Some((1.0, style.floating.rim.into()));
        } else {
            look.fill = Some(Paint::Foreground(FILL).into());
            look.border = Some((1.0, Paint::Foreground(RIM)));
        }
        look.hovered_border = Some((1.0, Paint::Color(colors.rim)));
        look.foreground = Some(Paint::Foreground(UNFOCUSED));
    }
}

fn neutral_button_backdrop(
    look: &mut Look,
    style: &meridian_style::Style,
    backdrop: Backdrop,
    app_glass: bool,
    (hover_share, pressed_share): (f32, f32),
) -> (Paint, Paint) {
    if app_glass {
        let glass = crate::view::widget::material::surface_glass(style, Tier::Bar);
        look.glass = Some(Glass::for_tier(style, Tier::Bar));
        look.fill = Some(glass.fill.into());
        look.border = None;
        look.box_shadow = glass.depth.map(crate::controls::cast);
        return (
            crate::controls::over_glass_fill(glass.fill, glass.foreground, hover_share).into(),
            crate::controls::over_glass_fill(glass.fill, glass.foreground, pressed_share).into(),
        );
    }
    look.glass = None;
    if matches!(backdrop, Backdrop::Floating) {
        let floating = style.floating;
        look.fill = Some(floating.background.into());
        look.border = Some((1.0, floating.rim.into()));
        look.box_shadow = style
            .shadows_enabled
            .then(|| crate::controls::cast(style.shadows.bar));
        (
            crate::controls::over_glass_fill(floating.background, floating.foreground, hover_share)
                .into(),
            crate::controls::over_glass_fill(
                floating.background,
                floating.foreground,
                pressed_share,
            )
            .into(),
        )
    } else {
        look.fill = Some(Paint::Foreground(FILL).into());
        look.border = Some((1.0, Paint::Foreground(RIM)));
        look.box_shadow = None;
        (
            Paint::Foreground(FILL + hover_share),
            Paint::Foreground(FILL + pressed_share),
        )
    }
}

pub(crate) const GLASS_AT_REST: f32 = 0.78;
const GLASS_UNFOCUSED: f32 = 0.50;

fn style_neutral_button(
    look: &mut Look,
    style: &meridian_style::Style,
    button: WindowButton,
    active: bool,
    backdrop: Backdrop,
) {
    let app_glass = !matches!(backdrop, Backdrop::Flat(_)) && style.app_glass();
    let shares = crate::controls::app_glass_interaction_shares(style.glass_dark_ink());
    let (neutral_hover, neutral_pressed) =
        neutral_button_backdrop(look, style, backdrop, app_glass, shares);
    look.hovered_border = None;
    let (rest, unfocused) = if app_glass {
        (GLASS_AT_REST, GLASS_UNFOCUSED)
    } else {
        (AT_REST, UNFOCUSED)
    };
    look.foreground = Some(Paint::Foreground(if active { rest } else { unfocused }));
    if button == WindowButton::Close {
        let (hover_fill, hover_fg) = if app_glass && !style.glass_dark_ink() {
            let destructive = style.app_glass_destructive();
            (destructive.fill, destructive.foreground)
        } else {
            (style.destructive.background, style.destructive.foreground)
        };
        let pressed_fill = crate::controls::mixed(
            hover_fill,
            [0.0, 0.0, 0.0, 1.0],
            crate::controls::SIGNAL_PRESSED,
        );
        look.hovered = Some(hover_fill.into());
        look.pressed = Some(pressed_fill.into());
        look.hovered_foreground = Some(Paint::Color(hover_fg));
    } else {
        look.hovered = Some(neutral_hover.into());
        look.pressed = Some(neutral_pressed.into());
        look.hovered_foreground = Some(Paint::Foreground(1.0));
    }
}

#[track_caller]
fn base_circle<M>(name: &'static str, called: String) -> View<M> {
    View::from(
        crate::overlay![icon(name, SYMBOL).align(Align::Center, Align::Center)]
            .min_size(CIRCLE, CIRCLE)
            .radius(CIRCLE / 2.0)
            .color_transition(Spring::QUICK)
            .press_scale()
            .hit_slop(Insets {
                top: (ROW - CIRCLE) / 2.0,
                right: REACH_ACROSS,
                bottom: (ROW - CIRCLE) / 2.0,
                left: REACH_ACROSS,
            })
            .accessible_name(called)
            .align(Align::Center, Align::Center)
            .key(name),
    )
    .min_touch_target()
}

#[track_caller]
fn window_button<M: Clone>(
    button: WindowButton,
    state: WindowState,
    close: &Sink<M>,
    backdrop: Backdrop,
) -> View<M> {
    let (name, called) = match button {
        WindowButton::Minimize => ("window-minimize-symbolic", tr!("minimize")),
        WindowButton::Maximize if state.maximized => ("window-restore-symbolic", tr!("restore")),
        WindowButton::Maximize => ("window-maximize-symbolic", tr!("maximize")),
        WindowButton::Close => ("window-close-symbolic", tr!("close")),
    };
    let active = state.active;
    let circle = base_circle(name, called).styled(move |look, style| {
        if style.colored_window_buttons {
            style_colored_button(look, style, button, active, backdrop);
        } else {
            style_neutral_button(look, style, button, active, backdrop);
        }
    });
    match button {
        WindowButton::Minimize => circle.on_press_window(WindowControl::Minimize),
        WindowButton::Maximize => circle.on_press_window(WindowControl::Maximize),
        WindowButton::Close => close.clone().attach_press(circle),
    }
}

#[cfg(test)]
mod tests;
