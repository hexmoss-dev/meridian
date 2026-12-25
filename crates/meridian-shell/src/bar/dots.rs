//! A dot for each workspace of the bar's display, the shown one's long,
//! and those with a window wanting attention in the accent color. The
//! long one passes from dot to dot on a spring; a scroll over them goes
//! through the workspaces, a click opens the overview, and something
//! dragged from elsewhere held on a dot goes to its workspace.

use meridian_locale::tr;
use meridian_toolkit::{
    Align, DragData, Insets, Paint, Spring, View, Widget, WidgetAccess, WidgetInput, WidgetLayout,
    WidgetLook, WidgetMotion, empty, overlay, paint, row,
};

use crate::{
    edge::{Look, Shade},
    wayland::{Wayland, Workspace},
};

const PLATELESS_DARK_ACCENT: Paint =
    Paint::styled(|style| Paint::Color(style.for_glass_polarity(false).glass_accent().color));
const PLATELESS_LIGHT_ACCENT: Paint =
    Paint::styled(|style| Paint::Color(style.for_glass_polarity(true).glass_accent().color));

pub(super) fn accent_for(look: Look, shade: Shade, tinted: bool) -> Paint {
    match look {
        Look::Transparent => match shade {
            Shade::Dark => PLATELESS_DARK_ACCENT,
            Shade::Light => PLATELESS_LIGHT_ACCENT,
        },
        Look::AppColor if !tinted => match shade {
            Shade::Dark => PLATELESS_DARK_ACCENT,
            Shade::Light => PLATELESS_LIGHT_ACCENT,
        },
        Look::AppColor | Look::Solid(_) => Paint::Foreground(1.0),
        Look::Scheme | Look::Floating | Look::FloatingBar | Look::Attached => paint::ACCENT_TEXT,
    }
}

const SIZE: f32 = 6.0;
const GAP: f32 = 2.0;
const LONG_HEIGHT: f32 = 8.0;
const RING_REACH: f32 = 3.0;
const RING: f32 = 1.5;
const STREAM_PILL: f32 = 22.0;
pub(super) const STREAM_GAP: f32 = 6.0;
pub(crate) const FAINT: f32 = 0.5;

pub(crate) fn long_length(dots: usize) -> f32 {
    match dots {
        ..=3 => 29.0,
        4..=6 => 26.0,
        _ => 22.0,
    }
}

pub(super) fn first_stream_index(workspaces: &[Workspace]) -> Option<usize> {
    workspaces
        .iter()
        .position(|workspace| workspace.stream)
        .filter(|&index| index > 0)
}

pub(super) fn stream_dot<M: 'static>(
    workspace: &Workspace,
    inactive_fill: Paint,
    accent: Paint,
) -> View<M> {
    let (width, fill) = if workspace.active {
        (STREAM_PILL, accent)
    } else {
        (SIZE, inactive_fill)
    };
    overlay![
        overlay(Vec::<View<M>>::new())
            .min_size(width, SIZE)
            .radius(SIZE / 2.0)
            .background(fill)
            .animate(Spring::SWIFT)
            .align(Align::Center, Align::Center)
    ]
    .min_size(width + 2.0 * RING_REACH, SIZE + 2.0 * RING_REACH)
    .radius(SIZE / 2.0 + RING_REACH)
    .border(RING, accent)
    .animate(Spring::SWIFT)
    .accessible_name(tr!("workspace-number-streamed", number = &workspace.name))
    .into()
}

pub(super) fn view<M: Clone + 'static>(
    workspaces: &[Workspace],
    tall: f32,
    accent: Paint,
    rested: impl Fn(&str) -> M,
) -> View<M> {
    let length = long_length(workspaces.len());
    let first_stream = first_stream_index(workspaces);
    row(workspaces.iter().enumerate().map(|(index, workspace)| {
        let body = if workspace.stream {
            stream_dot(workspace, Paint::Foreground(FAINT), accent)
                .align(Align::Center, Align::Center)
                .margin(Insets {
                    top: 0.0,
                    right: GAP,
                    bottom: 0.0,
                    left: GAP,
                })
        } else {
            let fill = if workspace.urgent {
                accent
            } else if workspace.active {
                Paint::Foreground(1.0)
            } else {
                Paint::Foreground(FAINT)
            };
            dot(workspace.active, length, fill)
                .accessible_name(tr!("workspace-number", number = &workspace.name))
        };
        let extra_left = if first_stream == Some(index) {
            STREAM_GAP
        } else {
            0.0
        };
        let key = workspace.key();
        overlay![body]
            .min_size(0.0, tall)
            .margin(Insets {
                top: 0.0,
                right: 0.0,
                bottom: 0.0,
                left: extra_left,
            })
            .animate(Spring::SWIFT)
            .spring_loaded({
                let rested = rested(key);
                move |carried| (!matches!(carried, DragData::Text(Some(_)))).then(|| rested.clone())
            })
            .key(key)
    }))
    .align(Align::Center, Align::Center)
    .into()
}

pub(crate) fn dot<M>(shown: bool, length: f32, fill: Paint) -> View<M> {
    let (width, height) = if shown {
        (length, LONG_HEIGHT)
    } else {
        (SIZE, SIZE)
    };
    empty()
        .min_size(width, height)
        .radius(height / 2.0)
        .background(fill)
        .animate(Spring::SWIFT)
        .align(Align::Center, Align::Center)
        .margin(Insets {
            top: 0.0,
            right: GAP,
            bottom: 0.0,
            left: GAP,
        })
}

// Matches the compositor's WORKSPACE_SCROLL threshold so touchpad scrolling
// over shell surfaces never switches faster than Super+scroll.
const CONTINUOUS_STEP: f32 = 60.0;
const SNAP: f32 = 1e-5;

#[derive(Debug, Default)]
pub struct Wheel {
    accumulated: f32,
}

impl Wheel {
    pub fn reset(&mut self) {
        self.accumulated = 0.0;
    }

    pub fn push(&mut self, delta: meridian_toolkit::ScrollDelta) -> i32 {
        let primary = if delta.dy.abs() >= delta.dx.abs() {
            delta.dy
        } else {
            delta.dx
        };
        if primary == 0.0 {
            return 0;
        }
        let step = if delta.notches {
            primary
        } else {
            primary / CONTINUOUS_STEP
        };
        self.accumulated += step;
        let whole = (self.accumulated + self.accumulated.signum() * SNAP).trunc();
        if whole == 0.0 {
            return 0;
        }
        self.accumulated -= whole;
        if self.accumulated.abs() < SNAP {
            self.accumulated = 0.0;
        }
        whole as i32
    }
}

#[derive(Debug, Default)]
pub struct Wheels(std::collections::HashMap<String, Wheel>);

impl Wheels {
    pub fn step(&mut self, wayland: &Wayland, output: &str, delta: meridian_toolkit::ScrollDelta) {
        let steps = self.0.entry(output.to_owned()).or_default().push(delta);
        if steps != 0 {
            step_on(wayland, Some(output), steps);
        }
    }

    pub fn reset(&mut self, output: &str) {
        if let Some(wheel) = self.0.get_mut(output) {
            wheel.reset();
        }
    }

    pub fn retain_outputs(&mut self, outputs: &[meridian_toolkit::surface::Output]) {
        self.0
            .retain(|name, _| outputs.iter().any(|shown| shown.name == *name));
    }
}

/// Goes to the workspace identified by `id` on the display named `connector`.
pub fn go_to(wayland: &Wayland, connector: &str, id: &str) {
    let workspaces = wayland.workspaces_on(Some(connector));
    if let Some(workspace) = workspaces.iter().find(|workspace| workspace.key() == id) {
        wayland.activate_workspace(workspace);
    }
}

/// Goes to the workspace after the one shown on the display named
/// `connector`, or before it, as `by` is more than nothing or less.
pub fn step_on(wayland: &Wayland, connector: Option<&str>, by: i32) {
    let workspaces = wayland.workspaces_on(connector);
    let Some(active) = workspaces.iter().position(|workspace| workspace.active) else {
        return;
    };
    let next = match by.cmp(&0) {
        std::cmp::Ordering::Greater => workspaces.get(active + 1),
        std::cmp::Ordering::Less => active
            .checked_sub(1)
            .and_then(|index| workspaces.get(index)),
        std::cmp::Ordering::Equal => None,
    };
    if let Some(next) = next {
        wayland.activate_workspace(next);
    }
}

#[cfg(test)]
mod tests;
