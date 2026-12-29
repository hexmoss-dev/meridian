use std::time::Duration;

use meridian_motion::{MotionStyle, Spring};
use meridian_style::Tier;
use meridian_text::Font;

use super::{TOAST_BOTTOM, TOAST_SIDES, banner_height, toast_height};
use crate::access::Role;
use crate::button::{button, icon_button};
use crate::controls;
use crate::view::{
    Align, Insets, IntoView, Key, Kind, Paint, Sink, View, Widget, WidgetAccess, WidgetInput,
    WidgetLayout, WidgetLook, WidgetMotion, label, overlay,
};

/// A toast, from [`toast`]: what it tells along the bottom of the window,
/// with a button doing something about it if it has one, and a button
/// closing it.
#[must_use]
pub struct Toast<M> {
    bar: View<M>,
    text: String,
    action: Option<(String, Sink<M>)>,
    dismissed: Sink<M>,
    timeout: Option<Duration>,
}

/// A toast along the bottom of the window telling `text`, closed by its
/// button telling `dismissed`.
///
/// Inside an [`App`](crate::App), prefer [`Sender::toast`](crate::Sender::toast)
/// for ephemeral notifications. When placing a declarative `toast(...)`
/// directly in a view with [`Toast::timeout`], chain `.key(generation)` so
/// repeating the same message text restarts the dismissal timer.
#[track_caller]
pub fn toast<M>(text: impl Into<String>, dismissed: M) -> Toast<M> {
    toast_sink_at(text, Sink::Tell(dismissed), TOAST_BOTTOM)
}

#[track_caller]
pub(crate) fn toast_sink_at<M>(
    text: impl Into<String>,
    dismissed: Sink<M>,
    bottom: f32,
) -> Toast<M> {
    let height = toast_height();
    let mut bar = View::from(
        overlay(Vec::<View<M>>::new())
            .min_size(0.0, height)
            .radius(meridian_style::control_radius(height)),
    )
    .styled(|look, style| {
        crate::view::widget::material::app_part(look, style, Tier::Menu, style.floating);
        if let Some(fade) = &mut look.fade
            && !fade.children_only
        {
            let (scale, offset_y, lift) = match style.motion_style {
                MotionStyle::DepthPeel => (Some(0.95), 0.0, 0.0),
                MotionStyle::MagneticFan => (Some(0.92), 20.0, 0.0),
                MotionStyle::StackLift => (None, 16.0, 6.0),
            };
            fade.scale = scale;
            fade.offset = meridian_canvas::Point {
                x: 0.0,
                y: offset_y,
            };
            fade.lift = lift;
        }
    })
    .align(Align::Center, Align::End)
    .margin(Insets {
        top: TOAST_SIDES,
        right: TOAST_SIDES,
        bottom,
        left: TOAST_SIDES,
    })
    .slide_fade_transition(Spring::SWIFT, 0.0, 16.0);
    bar.look_mut().glass_scope = Some(crate::view::GlassScope::Scheme);
    Toast {
        bar,
        text: text.into(),
        action: None,
        dismissed,
        timeout: None,
    }
}

impl<M> Toast<M> {
    /// A button labeled `label` before its close button, telling
    /// `pressed`.
    pub fn action(mut self, label: impl Into<String>, pressed: M) -> Self {
        self.action = Some((label.into(), Sink::Tell(pressed)));
        self
    }

    pub(crate) fn action_sink(mut self, label: impl Into<String>, pressed: Sink<M>) -> Self {
        self.action = Some((label.into(), pressed));
        self
    }

    /// Closes it too once it has shown for `after`, telling `dismissed`.
    /// The pointer or a finger on it holds it, and it waits all of `after`
    /// again once they leave; another text shown in it starts the wait
    /// again too.
    pub fn timeout(mut self, after: Duration) -> Self {
        self.timeout = Some(after);
        self
    }
}

impl<M: Clone> From<Toast<M>> for View<M> {
    fn from(toast: Toast<M>) -> Self {
        let Toast {
            mut bar,
            text,
            action,
            dismissed,
            timeout,
        } = toast;
        if let Some(after) = timeout {
            bar = dismissed.clone().attach_expires(bar, after);
            bar.key.get_or_insert(Key::of(&text));
        }
        let close = crate::window_buttons::close_button_sink(dismissed).key("close");
        let action = action.map(|(text, pressed)| {
            let metrics = crate::density::density_metrics();
            pressed.attach_press(
                crate::overlay![
                    label(text)
                        .font(Font::HEADING)
                        .align(Align::Center, Align::Center)
                        .margin(Insets {
                            left: 10.0,
                            right: 10.0,
                            ..Insets::default()
                        })
                ]
                .min_size(0.0, metrics.small_button)
                .radius(metrics.small_button_radius)
                .hover_background(Paint::Foreground(0.15))
                .pressed_background(Paint::Foreground(0.3))
                .color_transition(Spring::QUICK)
                .key("action")
                .into(),
            )
        });
        let content = crate::row![
            label(text)
                .wrap()
                .align(Align::Start, Align::Center)
                .expand_width()
                .margin(Insets {
                    left: 6.0,
                    right: 6.0,
                    ..Insets::default()
                }),
            ..action,
            close,
        ]
        .spacing(6.0)
        .margin(Insets {
            top: 6.0,
            right: 6.0,
            bottom: 6.0,
            left: 12.0,
        });
        bar.kind = Kind::Overlay(vec![content.into()]);
        bar
    }
}

impl<M: Clone> IntoView<M> for Toast<M> {}

impl<M: Clone> Widget for Toast<M> {
    type Message = M;

    fn with_view(self, change: impl FnOnce(View<M>) -> View<M>) -> Self {
        Self {
            bar: change(self.bar),
            ..self
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum BannerTone {
    #[default]
    Accent,
    Success,
    Warning,
    Error,
}

/// A banner, from [`banner`]: a message that stays above a page's content
/// while what it tells is so, as that the app is offline, with an optional
/// action button and close button.
#[must_use]
pub struct Banner<M> {
    bar: View<M>,
    text: String,
    tone: BannerTone,
    action: Option<(String, M)>,
    dismiss: Option<M>,
}

/// A banner telling `text` above a page's content.
#[doc(alias = "notice")]
#[track_caller]
pub fn banner<M>(text: impl Into<String>) -> Banner<M> {
    let height = banner_height();
    Banner {
        bar: overlay(Vec::<View<M>>::new())
            .min_size(0.0, height)
            .radius(meridian_style::control_radius(height))
            .clip()
            .animate(Spring::SWIFT)
            .collapse_transition()
            .role(Role::Group)
            .into(),
        text: text.into(),
        tone: BannerTone::Accent,
        action: None,
        dismiss: None,
    }
}

impl<M> Banner<M> {
    /// A button labeled `label` at its end, telling `pressed`.
    pub fn action(mut self, label: impl Into<String>, pressed: M) -> Self {
        self.action = Some((label.into(), pressed));
        self
    }

    /// Adds a close button at the banner's end, sending `dismissed`.
    pub fn on_dismiss(mut self, dismissed: M) -> Self {
        self.dismiss = Some(dismissed);
        self
    }

    /// Tints the banner in the success color.
    pub fn success(mut self) -> Self {
        self.tone = BannerTone::Success;
        self
    }

    /// Tints the banner in the warning color.
    pub fn warning(mut self) -> Self {
        self.tone = BannerTone::Warning;
        self
    }

    /// Tints the banner in the error color.
    pub fn error(mut self) -> Self {
        self.tone = BannerTone::Error;
        self
    }
}

impl<M> From<Banner<M>> for View<M> {
    fn from(banner: Banner<M>) -> Self {
        let Banner {
            mut bar,
            text,
            tone,
            action,
            dismiss,
        } = banner;
        if bar.look.fill.is_none() {
            bar.look_mut().glass_scope = Some(crate::view::GlassScope::Scheme);
            bar = bar.styled(move |look, style| {
                if crate::view::widget::material::app_glass_active(style) {
                    let glass = crate::view::widget::material::surface_glass(style, Tier::Menu);
                    let signal = match tone {
                        BannerTone::Accent => style.accent.background,
                        BannerTone::Success => style.success.background,
                        BannerTone::Warning => style.warning.background,
                        BannerTone::Error => style.error.background,
                    };
                    look.glass = Some(crate::view::Glass::for_tier(style, Tier::Menu));
                    look.fill = Some(banner_glass_fill(glass.fill, signal).into());
                    look.foreground = Some(glass.foreground.into());
                    look.border = Some((1.0, style.floating.rim.into()));
                    if let Some(depth) = glass.depth {
                        look.box_shadow = Some(controls::cast(depth));
                    }
                } else {
                    let tint = match tone {
                        BannerTone::Accent => meridian_style::alpha(style.accent.background, 0.2),
                        BannerTone::Success => meridian_style::alpha(style.success.background, 0.2),
                        BannerTone::Warning => {
                            meridian_style::alpha(style.warning.background, 0.22)
                        }
                        BannerTone::Error => meridian_style::alpha(style.error.background, 0.2),
                    };
                    look.glass = None;
                    look.fill = Some(tint.into());
                }
            });
        }
        let content = crate::row![
            label(text)
                .wrap()
                .align(Align::Start, Align::Center)
                .expand_width(),
            ..action.map(|(text, pressed)| {
                button(text)
                    .on_glass()
                    .on_press(pressed)
                    .align(Align::End, Align::Center)
                    .key("action")
            }),
            ..dismiss.map(|dismissed| {
                icon_button("window-close-symbolic", crate::i18n::tr!("close"))
                    .flat()
                    .small()
                    .on_press(dismissed)
                    .align(Align::End, Align::Center)
                    .key("dismiss")
            }),
        ]
        .spacing(12.0)
        .margin(Insets {
            top: 8.0,
            right: 8.0,
            bottom: 8.0,
            left: 16.0,
        });
        bar.kind = Kind::Overlay(vec![content.into()]);
        bar
    }
}

fn banner_glass_fill(
    base: meridian_style::Color,
    signal: meridian_style::Color,
) -> meridian_style::Color {
    const TINT_SHARE: f32 = 0.18;
    [
        base[0] * (1.0 - TINT_SHARE) + signal[0] * TINT_SHARE,
        base[1] * (1.0 - TINT_SHARE) + signal[1] * TINT_SHARE,
        base[2] * (1.0 - TINT_SHARE) + signal[2] * TINT_SHARE,
        base[3].max(TINT_SHARE),
    ]
}

impl<M> IntoView<M> for Banner<M> {}

impl<M> Widget for Banner<M> {
    type Message = M;

    fn with_view(self, change: impl FnOnce(View<M>) -> View<M>) -> Self {
        Self {
            bar: change(self.bar),
            ..self
        }
    }
}
