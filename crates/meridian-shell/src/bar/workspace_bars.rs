//! Workspace bars: horizontal slabs for each workspace of the bar's display
//! with an analytical gliding active slab that stretches with velocity.

mod motion;

use std::time::Instant;

use meridian_locale::tr;
use meridian_toolkit::{
    Align, DragData, Insets, Paint, ScrollDelta, View, Widget, WidgetAccess, WidgetInput,
    WidgetLayout, WidgetLook, WidgetMotion, empty, overlay, row,
};

pub(super) use self::motion::WorkspaceBars;
use self::motion::{
    ACTIVE_OPACITY, ActiveFrame, CORNER_RADIUS, MotionPolicy, OutputBars, SLAB_HEIGHT, SLAB_WIDTH,
    SlabFrame, TICK_INTERVAL, WorkspaceSlot, compute_frame, hit_span, slots_from,
};
use super::{Bars, Message, Spot, applets::BUTTON_MARGIN, dots};
use crate::config;

const BAR_SIDES: f32 = 3.0;
const STREAM_RING_REACH: f32 = 2.0;
const STREAM_RING_WIDTH: f32 = 1.5;
const TOUCH_MIN_TARGET: f32 = 44.0;

#[derive(Debug, Clone)]
pub(super) enum Event {
    Activate(String, String),
    Hover(String, String, bool),
    ContainerHover(String, bool),
    Overview,
}

pub(crate) type KeyCallback<M> = Box<dyn Fn(&str) -> M>;
pub(crate) type HoverCallback<M> = Box<dyn Fn(&str, bool) -> M>;
pub(crate) type ToggleCallback<M> = Box<dyn Fn(bool) -> M>;
pub(crate) type ScrollCallback<M> = Box<dyn Fn(ScrollDelta) -> M>;

pub(crate) struct Callbacks<M> {
    pub(crate) activate: KeyCallback<M>,
    pub(crate) hover: HoverCallback<M>,
    pub(crate) rested: KeyCallback<M>,
    pub(crate) container_hover: ToggleCallback<M>,
    pub(crate) scroll: ScrollCallback<M>,
    pub(crate) scroll_end: M,
    pub(crate) overview: M,
}

pub(crate) fn view<M: Clone + 'static>(
    slots: &[WorkspaceSlot],
    state: Option<&OutputBars>,
    tall: f32,
    accent: Paint,
    callbacks: Callbacks<M>,
) -> View<M> {
    let frame = compute_frame(slots, state, tall);
    let cy = tall / 2.0;
    let mut layers = Vec::with_capacity(slots.len() * 2 + 2);
    for (slot, slab) in slots.iter().zip(&frame.slabs) {
        if slab.stream {
            layers.push(stream_ring_view(&slot.key, slab.center_x, cy, accent));
        }
        layers.push(base_slab_view(&slot.key, *slab, accent));
    }
    layers.push(active_slab_view(frame.active, accent));
    layers.push(hit_row_view(slots, frame.first_stream, tall, &callbacks));

    let track = overlay(layers)
        .min_size(frame.total_width, tall)
        .align(Align::Center, Align::Center)
        .margin(Insets {
            top: 0.0,
            right: BAR_SIDES,
            bottom: 0.0,
            left: BAR_SIDES,
        });

    overlay![track]
        .min_size(0.0, tall)
        .focusable(false)
        .accessible_name(tr!("workspaces"))
        .on_middle_press(callbacks.overview)
        .on_scroll(callbacks.scroll)
        .on_scroll_end(callbacks.scroll_end)
        .on_hover(callbacks.container_hover)
        .margin(BUTTON_MARGIN)
        .align(Align::Start, Align::Center)
        .into()
}

fn stream_ring_view<M: 'static>(key: &str, center_x: f32, cy: f32, accent: Paint) -> View<M> {
    let width = SLAB_WIDTH + 2.0 * STREAM_RING_REACH;
    let height = SLAB_HEIGHT + 2.0 * STREAM_RING_REACH;
    let radius = (CORNER_RADIUS + STREAM_RING_REACH).min(height / 2.0);
    empty()
        .min_size(width, height)
        .exact_radius(radius)
        .border(STREAM_RING_WIDTH, accent)
        .align(Align::Start, Align::Start)
        .position(center_x - width / 2.0, cy - height / 2.0)
        .inert()
        .hidden_from_access()
        .key(("bar-ring", key.to_owned()))
}

fn base_slab_view<M: 'static>(key: &str, slab: SlabFrame, accent: Paint) -> View<M> {
    let fill = if slab.urgent {
        accent.opacity(slab.alpha)
    } else {
        Paint::Foreground(slab.alpha)
    };
    empty()
        .min_size(slab.width, slab.height)
        .exact_radius(slab.radius)
        .background(fill)
        .pulses(slab.urgent)
        .align(Align::Start, Align::Start)
        .position(slab.x, slab.y)
        .inert()
        .hidden_from_access()
        .key(("bar-slab", key.to_owned()))
}

fn active_slab_view<M: 'static>(active: ActiveFrame, accent: Paint) -> View<M> {
    let fill = if active.stream {
        accent
    } else {
        Paint::Foreground(ACTIVE_OPACITY)
    };
    empty()
        .min_size(active.width, active.height)
        .exact_radius(active.radius)
        .background(fill)
        .align(Align::Start, Align::Start)
        .position(active.x, active.y)
        .inert()
        .hidden_from_access()
        .key("workspace-bars-active")
}

fn hit_row_view<M: Clone + 'static>(
    slots: &[WorkspaceSlot],
    first_stream: Option<usize>,
    tall: f32,
    callbacks: &Callbacks<M>,
) -> View<M> {
    let count = slots.len();
    let vertical_slop = ((TOUCH_MIN_TARGET - tall) / 2.0).max(0.0);
    let cells = slots.iter().enumerate().map(|(index, slot)| {
        let (_, width) = hit_span(index, count, first_stream);
        let key = slot.key.as_str();
        let on_enter = (callbacks.hover)(key, true);
        let on_leave = (callbacks.hover)(key, false);
        let rested = (callbacks.rested)(key);
        let label = if slot.stream {
            tr!("workspace-number-streamed", number = &slot.name)
        } else {
            tr!("workspace-number", number = &slot.name)
        };
        empty()
            .min_size(width, tall)
            .focusable(false)
            .accessible_name(label)
            .selected(slot.active)
            .on_press((callbacks.activate)(key))
            .on_hover(move |inside| {
                if inside {
                    on_enter.clone()
                } else {
                    on_leave.clone()
                }
            })
            .spring_loaded(move |carried| {
                (!matches!(carried, DragData::Text(Some(_)))).then(|| rested.clone())
            })
            .touch_hit_slop(Insets {
                top: vertical_slop,
                right: 0.0,
                bottom: vertical_slop,
                left: 0.0,
            })
            .key(("bar-hit", slot.key.clone()))
    });
    row(cells).align(Align::Start, Align::Center).into()
}

impl Bars {
    pub(super) fn workspace_bars_view(&self, accent: Paint, spot: &Spot) -> Option<View<Message>> {
        if !self.shell.wayland.has_workspaces() {
            return None;
        }
        let workspaces = self.shell.wayland.workspaces_on(Some(&spot.output));
        if workspaces.is_empty() {
            return None;
        }
        let windows = self.shell.wayland.windows();
        let slots = slots_from(&workspaces, &windows, &spot.output);
        let output = spot.output.clone();
        let hover_out = spot.output.clone();
        let rested_out = spot.output.clone();
        let container_out = spot.output.clone();
        let scroll_out = spot.output.clone();
        let scroll_end_out = spot.output.clone();
        Some(view(
            &slots,
            self.workspace_bars.get(&spot.output),
            Self::button_height(),
            accent,
            Callbacks {
                activate: Box::new(move |id| {
                    Message::WorkspaceBars(Event::Activate(output.clone(), id.to_owned()))
                }),
                hover: Box::new(move |id, inside| {
                    Message::WorkspaceBars(Event::Hover(hover_out.clone(), id.to_owned(), inside))
                }),
                rested: Box::new(move |id| Message::Rested(rested_out.clone(), id.to_owned())),
                container_hover: Box::new(move |inside| {
                    Message::WorkspaceBars(Event::ContainerHover(container_out.clone(), inside))
                }),
                scroll: Box::new(move |delta| Message::Wheel(scroll_out.clone(), delta)),
                scroll_end: Message::WheelEnd(scroll_end_out),
                overview: Message::WorkspaceBars(Event::Overview),
            },
        ))
    }

    pub(super) fn sync_workspace_bars(&mut self) {
        let motion = MotionPolicy::from_motion(&config::get());
        let now = Instant::now();
        let outputs_with_bars: Vec<String> = self
            .outputs
            .iter()
            .filter(|output| {
                self.placed.get(&output.name).is_some_and(|placed| {
                    placed
                        .iter()
                        .any(|placement| placement.kind() == "workspace-bars")
                })
            })
            .map(|output| output.name.clone())
            .collect();
        let live: Vec<&str> = outputs_with_bars.iter().map(String::as_str).collect();
        self.workspace_bars.retain_outputs(&live);
        if outputs_with_bars.is_empty() || !self.shell.wayland.has_workspaces() {
            self.workspace_bars_tick = None;
            return;
        }
        let windows = self.shell.wayland.windows();
        for output in &outputs_with_bars {
            let workspaces = self.shell.wayland.workspaces_on(Some(output));
            let slots = slots_from(&workspaces, &windows, output);
            self.workspace_bars.sync_output(output, &slots, motion, now);
        }
        self.ensure_workspace_bars_tick();
    }

    pub(super) fn workspace_bars_tick(&mut self) -> bool {
        self.workspace_bars_tick = None;
        let motion = MotionPolicy::from_motion(&config::get());
        let (changed, still_moving) = self.workspace_bars.advance_all(motion, Instant::now());
        if still_moving {
            self.workspace_bars_tick =
                Some(self.sender.after(TICK_INTERVAL, Message::WorkspaceBarsTick));
        }
        changed
    }

    pub(super) fn workspace_bars_motion_changed(&mut self) -> bool {
        let motion = MotionPolicy::from_motion(&config::get());
        let changed = self.workspace_bars.sync_motion(motion);
        self.ensure_workspace_bars_tick();
        changed
    }

    pub(super) fn workspace_bars_heard(&mut self, event: Event) -> bool {
        let motion = MotionPolicy::from_motion(&config::get());
        let now = Instant::now();
        match event {
            Event::Activate(output, id) => {
                dots::go_to(&self.shell.wayland, &output, &id);
                false
            }
            Event::Hover(output, id, inside) => {
                let changed = self
                    .workspace_bars
                    .set_hover(&output, &id, inside, motion, now);
                self.ensure_workspace_bars_tick();
                changed
            }
            Event::ContainerHover(output, inside) => {
                if inside {
                    return false;
                }
                self.wheels.reset(&output);
                let changed = self.workspace_bars.clear_hover(&output, motion, now);
                self.ensure_workspace_bars_tick();
                changed
            }
            Event::Overview => {
                meridian_control::tell("overview toggle");
                false
            }
        }
    }

    fn ensure_workspace_bars_tick(&mut self) {
        if self.workspace_bars.any_moving() {
            if self.workspace_bars_tick.is_none() {
                self.workspace_bars_tick =
                    Some(self.sender.after(TICK_INTERVAL, Message::WorkspaceBarsTick));
            }
        } else {
            self.workspace_bars_tick = None;
        }
    }
}

#[cfg(test)]
mod tests;
