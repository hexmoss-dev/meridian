//! Segmented `Toggle` and `toggle_group` pill control.

use meridian_canvas::Point;
use meridian_motion::Spring;

use crate::{
    IntoView, Widget, WidgetAccess, WidgetInput, WidgetLayout, WidgetLook, WidgetMotion,
    access::Role,
    view::{Align, BoxShadow, Insets, Paint, View, empty, icon, label, row},
};

/// A toggle group: how wide and tall a toggle is at least, how round the
/// group, and how far its toggles are inside it.
#[cfg(any(test, all(feature = "testing", feature = "own-drawing")))]
pub(crate) const TOGGLE: f32 = 34.0;
#[cfg(all(feature = "testing", feature = "own-drawing"))]
pub(crate) const TOGGLE_RADIUS: f32 = crate::button::REGULAR_RADIUS;
pub(crate) const TOGGLE_PADDING: f32 = 3.0;
/// Either side of what a toggle shows: a 16 px icon fills the least
/// width, and text gets as much room.
pub(crate) const TOGGLE_SIDES: f32 = 9.0;

/// One item of a [`toggle_group`]: text, a symbolic icon with tooltip, or a
/// custom view, telling its message when pressed.
#[must_use]
pub struct Toggle<M> {
    content: View<M>,
    accessible_name: String,
    tooltip: String,
    pressed: M,
}

impl<M> Toggle<M> {
    /// A text option in a [`toggle_group`].
    #[track_caller]
    pub fn text(text: impl Into<String>, pressed: M) -> Self {
        let text = text.into();
        Self {
            content: label(text.clone()).ellipsize().into(),
            accessible_name: text,
            tooltip: String::new(),
            pressed,
        }
    }

    /// A symbolic icon option in a [`toggle_group`], with `tooltip` as its
    /// accessible label and hover tooltip.
    #[track_caller]
    pub fn icon(icon_name: impl Into<String>, tooltip: impl Into<String>, pressed: M) -> Self {
        let tooltip = tooltip.into();
        Self {
            content: icon(icon_name, 16.0).into(),
            accessible_name: tooltip.clone(),
            tooltip,
            pressed,
        }
    }

    /// A custom view option in a [`toggle_group`].
    pub fn custom(view: impl IntoView<M>, pressed: M) -> Self {
        Self {
            content: view.into(),
            accessible_name: String::new(),
            tooltip: String::new(),
            pressed,
        }
    }

    /// Sets a hover tooltip (and accessible label when none is set) on this option.
    pub fn tooltip(mut self, tooltip: impl Into<String>) -> Self {
        let tooltip = tooltip.into();
        if self.accessible_name.is_empty() {
            self.accessible_name.clone_from(&tooltip);
        }
        self.tooltip = tooltip;
        self
    }

    /// Sets the accessible label on this option without adding a hover tooltip.
    pub fn accessible_name(mut self, name: impl Into<String>) -> Self {
        self.accessible_name = name.into();
        self
    }
}

fn toggle_track<M>(count: usize, chosen: Option<usize>, raised: Paint, radius: f32) -> View<M> {
    let slots = (0..count).map(|slot| {
        if chosen == Some(slot) {
            let mut thumb = empty()
                .radius_within(radius, TOGGLE_PADDING)
                .background(raised)
                .animate(Spring::QUICK)
                .fade_transition(Spring::QUICK)
                .key("thumb")
                .styled(move |look, style| {
                    look.held_lens = crate::lens::HeldLens::toggle_pill(style, slot);
                    if style.shadows_enabled {
                        look.box_shadow = Some(BoxShadow {
                            offset: Point { x: 0.0, y: 1.0 },
                            blur: 3.0,
                            spread: 1.0,
                            color: [0.0, 0.0, 0.024, 0.07],
                            inset: false,
                        });
                    }
                });
            thumb.look_mut().held_instant = true;
            thumb
        } else {
            empty().key(("gap", slot))
        }
    });
    row(slots)
        .homogeneous()
        .spacing(TOGGLE_PADDING)
        .key("track")
        .into()
}

/// A toggle group: a few `toggles` side by side in a faint pill, the
/// one `chosen` raised on a card that glides between segments; each tells
/// its message as it is pressed.
#[track_caller]
pub fn toggle_group<M>(
    toggles: impl IntoIterator<Item = Toggle<M>>,
    chosen: Option<usize>,
) -> View<M> {
    let metrics = crate::density::density_metrics();
    let height = metrics.regular_button;
    let radius = metrics.regular_button_radius;
    let items: Vec<Toggle<M>> = toggles.into_iter().collect();
    let count = items.len();
    let raised = Paint::styled(|style| {
        let light = if style.glass {
            style.glass_dark_ink()
        } else {
            style.scheme == meridian_style::Scheme::Light
        };
        Paint::Color(if light {
            [1.0, 1.0, 1.0, 1.0]
        } else {
            [1.0, 1.0, 1.0, 0.2]
        })
    });
    let track = toggle_track(count, chosen, raised, radius);
    let buttons = row(items.into_iter().enumerate().map(
        |(
            at,
            Toggle {
                content,
                accessible_name,
                tooltip,
                pressed,
            },
        )| {
            let content = content.margin(Insets {
                left: TOGGLE_SIDES,
                right: TOGGLE_SIDES,
                ..Insets::default()
            });
            let toggle = crate::overlay![content.align(Align::Center, Align::Center)]
                .min_size(height, height - 2.0 * TOGGLE_PADDING)
                .radius_within(radius, TOGGLE_PADDING)
                .clip()
                .color_transition(Spring::QUICK)
                .on_press(pressed)
                .role(Role::RadioButton)
                .toggled(chosen == Some(at))
                .key(("toggle", at));
            let toggle = if accessible_name.is_empty() {
                toggle
            } else {
                toggle.accessible_name(accessible_name)
            };
            let toggle = if tooltip.is_empty() {
                toggle
            } else {
                toggle.tooltip(tooltip)
            };
            if chosen == Some(at) {
                View::from(toggle)
            } else {
                View::from(
                    toggle
                        .hover_background(Paint::Foreground(0.07))
                        .pressed_background(Paint::Foreground(0.16)),
                )
            }
        },
    ))
    .homogeneous()
    .spacing(TOGGLE_PADDING)
    .key("buttons");
    View::from(
        crate::overlay![track, buttons]
            .padding(Insets::all(TOGGLE_PADDING))
            .radius(radius)
            .background(Paint::Foreground(0.1))
            .align(Align::Center, Align::Center)
            .role(Role::RadioGroup),
    )
    .segmented_scrub()
}
