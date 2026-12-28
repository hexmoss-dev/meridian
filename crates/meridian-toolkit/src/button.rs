//! Buttons: words or a symbol on a control, in the sizes and kinds every
//! app and part of the desktop shares.

use meridian_motion::Spring;
use meridian_style::Style;
use meridian_text::Font;

use crate::{
    IntoView, WidgetAccess, WidgetLayout, WidgetLook, WidgetMotion, controls, paint,
    view::{Align, Insets, Look, View, Widget, empty, icon, label},
};

#[cfg(all(feature = "testing", feature = "own-drawing"))]
pub(crate) const REGULAR: f32 = meridian_style::Density::Default.metrics().regular_button;
#[cfg(any(test, all(feature = "testing", feature = "own-drawing")))]
pub(crate) const REGULAR_RADIUS: f32 = meridian_style::Density::Default
    .metrics()
    .regular_button_radius;
#[cfg(all(feature = "testing", feature = "own-drawing"))]
pub(crate) const LARGE: f32 = meridian_style::Density::Default.metrics().large_button;
#[cfg(all(feature = "testing", feature = "own-drawing"))]
pub(crate) const LARGE_RADIUS: f32 = meridian_style::Density::Default
    .metrics()
    .large_button_radius;
pub(crate) const SMALL: f32 = meridian_style::Density::Default.metrics().small_button;
#[cfg(any(test, all(feature = "testing", feature = "own-drawing")))]
pub(crate) const SMALL_RADIUS: f32 = meridian_style::Density::Default
    .metrics()
    .small_button_radius;
pub(crate) const SIDES: f32 = 10.0;
pub(crate) const SYMBOL: f32 = 16.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Plain,
    Flat,
    Suggested,
    Destructive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum ButtonBadge {
    #[default]
    None,
    Dot,
    Count(u32),
}

const BADGE_DOT: f32 = 7.0;
const BADGE_COUNT_HEIGHT: f32 = 14.0;

/// A button, from [`button`] or [`icon_button`]: plain, at the regular
/// size and with continuous squircle corners until told otherwise.
#[must_use]
pub struct Button<M> {
    view: View<M>,
    kind: Kind,
    active: bool,
    floating: bool,
    on_glass: bool,
    on_toolbar: bool,
    large: bool,
    small: bool,
    square: bool,
    text: Option<String>,
    icon_name: Option<String>,
    ellipsize: bool,
    badge: ButtonBadge,
}

const ICON_GAP: f32 = 6.0;

/// A button showing `text`.
#[track_caller]
pub fn button<M>(text: impl Into<String>) -> Button<M> {
    let text = text.into();
    let content = labelled_content(&text, None, true);
    Button::made(crate::overlay![content].into(), false, Some(text), None)
}

/// A button showing the symbolic icon `name`, called `called` by
/// assistive technologies and in its tooltip.
#[track_caller]
pub fn icon_button<M>(name: impl Into<String>, called: impl Into<String>) -> Button<M> {
    let name = name.into();
    let called = called.into();
    let symbol = icon(&name, SYMBOL).align(Align::Center, Align::Center);
    Button::made(crate::overlay![symbol].into(), true, None, Some(name))
        .accessible_name(called.clone())
        .tooltip(called)
}

fn labelled_content<M>(text: &str, icon_name: Option<&str>, ellipsize: bool) -> View<M> {
    let words = label(text.to_owned())
        .font(Font::HEADING)
        .align(Align::Center, Align::Center);
    let words = if ellipsize { words.ellipsize() } else { words };
    let sides = Insets {
        right: SIDES,
        left: SIDES,
        ..Insets::default()
    };
    match icon_name {
        Some(name) => crate::row![
            icon(name, SYMBOL).align(Align::Center, Align::Center),
            words,
        ]
        .spacing(ICON_GAP)
        .align(Align::Center, Align::Center)
        .margin(sides)
        .into(),
        None => words.margin(sides).into(),
    }
}

impl<M> Button<M> {
    fn made(view: View<M>, square: bool, text: Option<String>, icon_name: Option<String>) -> Self {
        let view = view.styled(|_, _| {}).color_transition(Spring::QUICK);
        let view = if square { view.press_scale() } else { view };
        Self {
            // Its material first, for every look said of it later to win.
            view,
            kind: Kind::Plain,
            active: false,
            floating: false,
            on_glass: false,
            on_toolbar: false,
            large: false,
            small: false,
            square,
            text,
            icon_name,
            ellipsize: true,
            badge: ButtonBadge::None,
        }
        .shaped()
        .restyled()
    }

    /// Shows the symbolic icon `name` before the button's label (or replaces
    /// the symbol on an [`icon_button`]).
    pub fn icon(mut self, name: impl Into<String>) -> Self {
        self.icon_name = Some(name.into());
        self.rebuild_content();
        self.shaped()
    }

    /// Shows a small accent notification dot at the top-end corner of the
    /// button while `shown` is true, preserving toolbar styling and window-menu
    /// overflow integration.
    pub fn badge_dot(mut self, shown: bool) -> Self {
        self.badge = if shown {
            ButtonBadge::Dot
        } else {
            ButtonBadge::None
        };
        self.rebuild_content();
        self
    }

    /// Shows a compact accent count badge (`1..=99`, capped at `"99+"`) at the
    /// top-end corner of the button when `count > 0`, hiding it at `0` while
    /// preserving toolbar styling and window-menu overflow integration.
    pub fn badge(mut self, count: u32) -> Self {
        self.badge = if count > 0 {
            ButtonBadge::Count(count)
        } else {
            ButtonBadge::None
        };
        self.rebuild_content();
        self
    }

    fn rebuild_content(&mut self) {
        let inner: View<M> = match (&self.text, &self.icon_name) {
            (Some(text), icon_name) => labelled_content(text, icon_name.as_deref(), self.ellipsize),
            (None, Some(name)) => icon(name, SYMBOL)
                .align(Align::Center, Align::Center)
                .into(),
            (None, None) => return,
        };
        if let crate::view::Kind::Overlay(children) = &mut self.view.kind {
            children.clear();
            children.push(inner);
            if let Some(indicator) = badge_indicator(self.badge) {
                children.push(indicator);
            }
        }
    }

    /// Filled only under the pointer and pressed, as one among others in a
    /// bar or beside a field.
    pub fn flat(self) -> Self {
        Self {
            kind: Kind::Flat,
            ..self
        }
        .restyled()
    }

    /// The one most asked for, in the accent.
    pub fn suggested(self) -> Self {
        Self {
            kind: Kind::Suggested,
            ..self
        }
        .restyled()
    }

    /// One that loses something, in the destructive red.
    pub fn destructive(self) -> Self {
        Self {
            kind: Kind::Destructive,
            ..self
        }
        .restyled()
    }

    /// Toggled-on state for toggle buttons, styled with a soft accent fill and
    /// accent ink when `active` is true, and reporting its toggled state to
    /// assistive technologies. Distinct from [`Button::suggested`], which uses
    /// a solid accent fill for a primary action.
    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self.toggled(active).restyled()
    }

    /// Set into the glass of the part it is on.
    pub fn on_glass(self) -> Self {
        Self {
            on_glass: true,
            ..self
        }
        .restyled()
    }

    /// Floating or dialog standalone action button rendered in physical crystal
    /// glass when app glass is enabled. Ordinary inline buttons on flat opaque
    /// pages omit this and stay standard flat or tinted controls.
    pub fn floating(self) -> Self {
        Self {
            floating: true,
            ..self
        }
        .restyled()
    }

    /// As large as a dialog's answers and a page's main action.
    pub fn large(self) -> Self {
        Self {
            large: true,
            small: false,
            ..self
        }
        .shaped()
    }

    /// As small as those on a window's toolbar, beside the window's own
    /// small buttons.
    pub fn small(self) -> Self {
        Self {
            small: true,
            large: false,
            ..self
        }
        .shaped()
    }

    /// As one on a toolbar: small, flat unless it is suggested or
    /// destructive, concentric with its capsule, and keeping its full label
    /// width so overflow moves it into the window menu before its text clips.
    pub fn on_toolbar(mut self) -> Self {
        if self.text.is_some() {
            self.ellipsize = false;
            self.rebuild_content();
        }
        if self
            .view
            .handlers
            .get()
            .and_then(|h| h.access.as_deref())
            .and_then(|a| a.role)
            .is_none()
        {
            self = self.role(crate::access::Role::Button);
        }
        self.on_toolbar = true;
        let button = if self.kind == Kind::Plain {
            self.flat()
        } else {
            self.restyled()
        };
        button.small().radius_within(
            crate::navigation::capsule_radius(),
            crate::navigation::CAPSULE_ROOM,
        )
    }

    fn shaped(self) -> Self {
        let metrics = crate::density::density_metrics();
        let (height, radius) = if self.large {
            (metrics.large_button, metrics.large_button_radius)
        } else if self.small {
            (metrics.small_button, metrics.small_button_radius)
        } else {
            (metrics.regular_button, metrics.regular_button_radius)
        };
        let square = self.square;
        let width = if square { height } else { 0.0 };
        let mut shaped = self.min_size(width, height).radius(radius);
        shaped.view.handlers_mut().touch_min_target = true;
        // A symbol's stays as wide as it is tall where it is given more room.
        if square {
            shaped.align(Align::Center, Align::Center)
        } else {
            shaped
        }
    }

    fn restyled(mut self) -> Self {
        let (kind, floating, on_glass, on_toolbar, active) = (
            self.kind,
            self.floating,
            self.on_glass,
            self.on_toolbar,
            self.active,
        );
        let lifted_app_glass = floating && !on_glass && !on_toolbar;
        self.view.styling[0] = Box::new(move |_, look: &mut Look, style: &Style| {
            if active && matches!(kind, Kind::Plain | Kind::Flat) {
                if lifted_app_glass && kind == Kind::Plain && style.app_glass() {
                    controls::app_glass_active_toggle(look, style);
                } else {
                    controls::active(look, style, on_glass, on_toolbar && style.app_glass());
                }
                return;
            }
            match kind {
                Kind::Plain if lifted_app_glass && style.app_glass() => {
                    controls::app_glass_interactive(look, style);
                }
                Kind::Plain => controls::control(look, style, on_glass),
                Kind::Flat => controls::flat(look, style),
                Kind::Suggested if lifted_app_glass && style.app_glass() => {
                    controls::app_glass_toned(look, style.app_glass_suggested());
                }
                Kind::Suggested => controls::suggested(look, style, on_glass),
                Kind::Destructive if lifted_app_glass && style.app_glass() => {
                    controls::app_glass_toned(look, style.app_glass_destructive());
                }
                Kind::Destructive => controls::destructive(look, style, on_glass),
            }
        });
        self
    }
}

fn badge_indicator<M>(badge: ButtonBadge) -> Option<View<M>> {
    match badge {
        ButtonBadge::None => None,
        ButtonBadge::Dot => Some(
            empty()
                .min_size(BADGE_DOT, BADGE_DOT)
                .radius(BADGE_DOT / 2.0)
                .background(paint::ACCENT)
                .align(Align::End, Align::Start)
                .margin(Insets {
                    top: 3.0,
                    right: 3.0,
                    ..Insets::default()
                })
                .hidden_from_access(),
        ),
        ButtonBadge::Count(count) => {
            let text = if count > 99 {
                "99+".to_owned()
            } else {
                count.to_string()
            };
            Some(
                crate::overlay![
                    label(text)
                        .font(Font::SMALL.size(9.0).bold().tabular())
                        .color(paint::ON_ACCENT)
                        .align(Align::Center, Align::Center)
                        .margin(Insets::x(3.5))
                ]
                .min_size(BADGE_COUNT_HEIGHT, BADGE_COUNT_HEIGHT)
                .radius(BADGE_COUNT_HEIGHT / 2.0)
                .background(paint::ACCENT)
                .align(Align::End, Align::Start)
                .margin(Insets {
                    top: 2.0,
                    right: 2.0,
                    ..Insets::default()
                })
                .hidden_from_access()
                .into(),
            )
        }
    }
}

impl<M> IntoView<M> for Button<M> {}

impl<M> From<Button<M>> for View<M> {
    fn from(button: Button<M>) -> Self {
        button.view
    }
}

impl<M> Widget for Button<M> {
    type Message = M;

    fn with_view(self, change: impl FnOnce(View<M>) -> View<M>) -> Self {
        Self {
            view: change(self.view),
            ..self
        }
    }
}

#[cfg(test)]
mod tests;
