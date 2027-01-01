//! Workspace bars: horizontal slabs for each workspace of the bar's display
//! with an analytical gliding active slab that stretches with velocity.

pub(super) mod motion;

use std::time::Instant;

use meridian_locale::tr;
use meridian_toolkit::{
    Align, DragData, Insets, Paint, ScrollDelta, Sender, Timer, View, Widget, WidgetAccess,
    WidgetInput, WidgetLayout, WidgetLook, WidgetMotion, empty, overlay, row,
};

pub(super) use self::motion::WorkspaceBars;
use self::motion::{
    ACTIVE_OPACITY, ActiveFrame, CORNER_RADIUS, MotionPolicy, OutputBars, SLAB_HEIGHT, SLAB_WIDTH,
    SlabFrame, TICK_INTERVAL, WorkspaceSlot, compute_frame, hit_span, slots_from,
};
use super::{Bars, Message, Spot, applets::BUTTON_MARGIN, dots};
use crate::{config, wayland::Wayland};

pub(super) const BAR_SIDES: f32 = 3.0;
const STREAM_RING_REACH: f32 = 2.0;
const STREAM_RING_WIDTH: f32 = 1.5;
const TOUCH_MIN_TARGET: f32 = 44.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum WorkspaceIndicator {
    Bars,
    Squares,
}

impl WorkspaceIndicator {
    const fn kind(self) -> &'static str {
        match self {
            Self::Bars => "workspace-bars",
            Self::Squares => "workspace-squares",
        }
    }

    const fn tick_message(self) -> Message {
        Message::WorkspaceIndicatorTick(self)
    }
}

pub(super) trait IndicatorOutputs {
    fn any_moving(&self) -> bool;
    fn sync_output(
        &mut self,
        output: &str,
        slots: &[WorkspaceSlot],
        motion: MotionPolicy,
        now: Instant,
    ) -> bool;
    fn set_hover(
        &mut self,
        output: &str,
        key: &str,
        inside: bool,
        motion: MotionPolicy,
        now: Instant,
    ) -> bool;
    fn clear_hover(&mut self, output: &str, motion: MotionPolicy, now: Instant) -> bool;
    fn sync_motion(&mut self, motion: MotionPolicy) -> bool;
    fn advance_all(&mut self, motion: MotionPolicy, now: Instant) -> (bool, bool);
    fn retain_outputs(&mut self, live: &[&str]);
}

impl IndicatorOutputs for WorkspaceBars {
    fn any_moving(&self) -> bool {
        Self::any_moving(self)
    }

    fn sync_output(
        &mut self,
        output: &str,
        slots: &[WorkspaceSlot],
        motion: MotionPolicy,
        now: Instant,
    ) -> bool {
        Self::sync_output(self, output, slots, motion, now)
    }

    fn set_hover(
        &mut self,
        output: &str,
        key: &str,
        inside: bool,
        motion: MotionPolicy,
        now: Instant,
    ) -> bool {
        Self::set_hover(self, output, key, inside, motion, now)
    }

    fn clear_hover(&mut self, output: &str, motion: MotionPolicy, now: Instant) -> bool {
        Self::clear_hover(self, output, motion, now)
    }

    fn sync_motion(&mut self, motion: MotionPolicy) -> bool {
        Self::sync_motion(self, motion)
    }

    fn advance_all(&mut self, motion: MotionPolicy, now: Instant) -> (bool, bool) {
        Self::advance_all(self, motion, now)
    }

    fn retain_outputs(&mut self, live: &[&str]) {
        Self::retain_outputs(self, live);
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct RingGeometry {
    pub(super) center_x: f32,
    pub(super) cy: f32,
    pub(super) width: f32,
    pub(super) height: f32,
    pub(super) radius: f32,
}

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
    let count = slots.len();
    let mut layers = Vec::with_capacity(count * 2 + 2);
    for (slot, slab) in slots.iter().zip(&frame.slabs) {
        if slab.stream {
            layers.push(stream_ring_view(
                "bar-ring",
                &slot.key,
                RingGeometry {
                    center_x: slab.center_x,
                    cy,
                    width: SLAB_WIDTH,
                    height: SLAB_HEIGHT,
                    radius: CORNER_RADIUS,
                },
                accent,
            ));
        }
        layers.push(base_slab_view(&slot.key, *slab, accent));
    }
    layers.push(active_slab_view(frame.active, accent));
    layers.push(hit_row_view(
        "bar-hit",
        slots,
        |index| hit_span(index, count, frame.first_stream).1,
        tall,
        &callbacks,
    ));

    track_container(layers, frame.total_width, tall, callbacks)
}

pub(super) fn track_container<M: Clone + 'static>(
    layers: Vec<View<M>>,
    total_width: f32,
    tall: f32,
    callbacks: Callbacks<M>,
) -> View<M> {
    let track = overlay(layers)
        .min_size(total_width, tall)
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

pub(super) fn stream_ring_view<M: 'static>(
    prefix: &'static str,
    key: &str,
    ring: RingGeometry,
    accent: Paint,
) -> View<M> {
    let width = ring.width + 2.0 * STREAM_RING_REACH;
    let height = ring.height + 2.0 * STREAM_RING_REACH;
    let radius = (ring.radius + STREAM_RING_REACH).min(height / 2.0);
    empty()
        .min_size(width, height)
        .exact_radius(radius)
        .border(STREAM_RING_WIDTH, accent)
        .align(Align::Start, Align::Start)
        .position(ring.center_x - width / 2.0, ring.cy - height / 2.0)
        .inert()
        .hidden_from_access()
        .key((prefix, key.to_owned()))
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

pub(super) fn hit_row_view<M: Clone + 'static>(
    prefix: &'static str,
    slots: &[WorkspaceSlot],
    span_width: impl Fn(usize) -> f32,
    tall: f32,
    callbacks: &Callbacks<M>,
) -> View<M> {
    let vertical_slop = ((TOUCH_MIN_TARGET - tall) / 2.0).max(0.0);
    let cells = slots.iter().enumerate().map(|(index, slot)| {
        let width = span_width(index);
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
            .key((prefix, slot.key.clone()))
    });
    row(cells).align(Align::Start, Align::Center).into()
}

pub(super) fn slots_for_output(wayland: &Wayland, output: &str) -> Option<Vec<WorkspaceSlot>> {
    if !wayland.has_workspaces() {
        return None;
    }
    let workspaces = wayland.workspaces_on(Some(output));
    if workspaces.is_empty() {
        return None;
    }
    let windows = wayland.windows();
    Some(slots_from(&workspaces, &windows, output))
}

pub(super) fn workspace_callbacks(output: &str, which: WorkspaceIndicator) -> Callbacks<Message> {
    let activate_out = output.to_owned();
    let hover_out = output.to_owned();
    let rested_out = output.to_owned();
    let container_out = output.to_owned();
    let scroll_out = output.to_owned();
    let scroll_end_out = output.to_owned();
    Callbacks {
        activate: Box::new(move |id| {
            Message::WorkspaceIndicator(which, Event::Activate(activate_out.clone(), id.to_owned()))
        }),
        hover: Box::new(move |id, inside| {
            Message::WorkspaceIndicator(
                which,
                Event::Hover(hover_out.clone(), id.to_owned(), inside),
            )
        }),
        rested: Box::new(move |id| Message::Rested(rested_out.clone(), id.to_owned())),
        container_hover: Box::new(move |inside| {
            Message::WorkspaceIndicator(which, Event::ContainerHover(container_out.clone(), inside))
        }),
        scroll: Box::new(move |delta| Message::Wheel(scroll_out.clone(), delta)),
        scroll_end: Message::WheelEnd(scroll_end_out),
        overview: Message::WorkspaceIndicator(which, Event::Overview),
    }
}

fn ensure_tick(
    tracker: &dyn IndicatorOutputs,
    tick: &mut Option<Timer>,
    sender: &Sender<Message>,
    which: WorkspaceIndicator,
) {
    if tracker.any_moving() {
        if tick.is_none() {
            *tick = Some(sender.after(TICK_INTERVAL, which.tick_message()));
        }
    } else {
        *tick = None;
    }
}

fn sync_tracker(
    tracker: &mut dyn IndicatorOutputs,
    tick: &mut Option<Timer>,
    sender: &Sender<Message>,
    which: WorkspaceIndicator,
    live: &[&str],
    per_output: &[(String, Vec<WorkspaceSlot>)],
) {
    tracker.retain_outputs(live);
    if per_output.is_empty() {
        *tick = None;
        return;
    }
    let motion = MotionPolicy::from_motion(&config::get());
    let now = Instant::now();
    for (output, slots) in per_output {
        tracker.sync_output(output, slots, motion, now);
    }
    ensure_tick(tracker, tick, sender, which);
}

fn tick_tracker(
    tracker: &mut dyn IndicatorOutputs,
    tick: &mut Option<Timer>,
    sender: &Sender<Message>,
    which: WorkspaceIndicator,
) -> bool {
    *tick = None;
    let motion = MotionPolicy::from_motion(&config::get());
    let (changed, still_moving) = tracker.advance_all(motion, Instant::now());
    if still_moving {
        *tick = Some(sender.after(TICK_INTERVAL, which.tick_message()));
    }
    changed
}

fn motion_tracker(
    tracker: &mut dyn IndicatorOutputs,
    tick: &mut Option<Timer>,
    sender: &Sender<Message>,
    which: WorkspaceIndicator,
) -> bool {
    let motion = MotionPolicy::from_motion(&config::get());
    let changed = tracker.sync_motion(motion);
    ensure_tick(tracker, tick, sender, which);
    changed
}

impl Bars {
    pub(super) fn workspace_bars_view(&self, accent: Paint, spot: &Spot) -> Option<View<Message>> {
        let slots = slots_for_output(&self.shell.wayland, &spot.output)?;
        Some(view(
            &slots,
            self.workspace_bars.get(&spot.output),
            Self::button_height(),
            accent,
            workspace_callbacks(&spot.output, WorkspaceIndicator::Bars),
        ))
    }

    pub(super) fn sync_workspace_indicators(&mut self) {
        self.sync_indicator(WorkspaceIndicator::Bars);
        self.sync_indicator(WorkspaceIndicator::Squares);
    }

    fn sync_indicator(&mut self, which: WorkspaceIndicator) {
        let kind = which.kind();
        let outputs_with: Vec<String> = self
            .outputs
            .iter()
            .filter(|output| {
                self.placed
                    .get(&output.name)
                    .is_some_and(|placed| placed.iter().any(|placement| placement.kind() == kind))
            })
            .map(|output| output.name.clone())
            .collect();
        let per_output: Vec<(String, Vec<WorkspaceSlot>)> =
            if outputs_with.is_empty() || !self.shell.wayland.has_workspaces() {
                Vec::new()
            } else {
                let windows = self.shell.wayland.windows();
                outputs_with
                    .iter()
                    .map(|output| {
                        let workspaces = self.shell.wayland.workspaces_on(Some(output));
                        (output.clone(), slots_from(&workspaces, &windows, output))
                    })
                    .collect()
            };
        let live: Vec<&str> = outputs_with.iter().map(String::as_str).collect();
        match which {
            WorkspaceIndicator::Bars => sync_tracker(
                &mut self.workspace_bars,
                &mut self.workspace_bars_tick,
                &self.sender,
                which,
                &live,
                &per_output,
            ),
            WorkspaceIndicator::Squares => sync_tracker(
                &mut self.workspace_squares,
                &mut self.workspace_squares_tick,
                &self.sender,
                which,
                &live,
                &per_output,
            ),
        }
    }

    pub(super) fn workspace_indicator_tick(&mut self, which: WorkspaceIndicator) -> bool {
        match which {
            WorkspaceIndicator::Bars => tick_tracker(
                &mut self.workspace_bars,
                &mut self.workspace_bars_tick,
                &self.sender,
                which,
            ),
            WorkspaceIndicator::Squares => tick_tracker(
                &mut self.workspace_squares,
                &mut self.workspace_squares_tick,
                &self.sender,
                which,
            ),
        }
    }

    pub(super) fn workspace_motion_changed(&mut self) -> bool {
        let bars = motion_tracker(
            &mut self.workspace_bars,
            &mut self.workspace_bars_tick,
            &self.sender,
            WorkspaceIndicator::Bars,
        );
        let squares = motion_tracker(
            &mut self.workspace_squares,
            &mut self.workspace_squares_tick,
            &self.sender,
            WorkspaceIndicator::Squares,
        );
        bars || squares
    }

    pub(super) fn workspace_indicator_heard(
        &mut self,
        which: WorkspaceIndicator,
        event: Event,
    ) -> bool {
        let motion = MotionPolicy::from_motion(&config::get());
        let now = Instant::now();
        let (tracker, tick): (&mut dyn IndicatorOutputs, &mut Option<Timer>) = match which {
            WorkspaceIndicator::Bars => (&mut self.workspace_bars, &mut self.workspace_bars_tick),
            WorkspaceIndicator::Squares => (
                &mut self.workspace_squares,
                &mut self.workspace_squares_tick,
            ),
        };
        match event {
            Event::Activate(output, id) => {
                dots::go_to(&self.shell.wayland, &output, &id);
                false
            }
            Event::Hover(output, id, inside) => {
                let changed = tracker.set_hover(&output, &id, inside, motion, now);
                ensure_tick(tracker, tick, &self.sender, which);
                changed
            }
            Event::ContainerHover(output, inside) => {
                if inside {
                    return false;
                }
                self.wheels.reset(&output);
                let changed = tracker.clear_hover(&output, motion, now);
                ensure_tick(tracker, tick, &self.sender, which);
                changed
            }
            Event::Overview => {
                meridian_control::tell("overview toggle");
                false
            }
        }
    }
}

#[cfg(test)]
mod tests;
