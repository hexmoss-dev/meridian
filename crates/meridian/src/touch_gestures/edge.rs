use std::{sync::Mutex, time::Instant};

use calloop::timer::{TimeoutAction, Timer};
use tracing::warn;
use wayland_protocols_wlr::layer_shell::v1::server::zwlr_layer_surface_v1::Anchor;

use super::gesture::{
    BAND, BAR_REVEAL_SHARE, BEZEL_BAND, DECIDING, DOCK_REVEAL_SHARE, DOCK_ZONE_FALLBACK,
    DOCK_ZONE_MAX, DOCK_ZONE_MIN, Edge, FULLSCREEN_BOTTOM_REVEALED, KEYS_EDGE_BAND, PendingEdge,
    TouchGesture, away_from, decided_origin, on_edge, on_edge_within,
};
use crate::{
    bar_reveal::bar_height,
    control::Event,
    geometry::{Logical, Point, Rectangle},
    gestures::Along,
    haptics::Feel,
    layers::{DOCK, Layer, layer_geometry, map_of, stacked},
    on_screen_keyboard,
    outputs::Output,
    seat::events::InputTime,
    shell::output_area,
    state::State,
};

#[derive(Debug, Default)]
struct BottomReveal(Mutex<Option<Instant>>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DockPresence {
    edge: Edge,
    hidden: bool,
}

#[derive(Clone, Copy)]
struct EdgeMotion {
    finger: u32,
    start: Point<f64, Logical>,
    at: Point<f64, Logical>,
    time: InputTime,
}

pub(crate) fn bottom_revealed(output: &Output, now: Instant) -> bool {
    output
        .user_data()
        .get::<BottomReveal>()
        .and_then(|reveal| *reveal.0.lock().expect("bottom reveal"))
        .is_some_and(|until| now < until)
}

fn set_bottom_reveal(output: &Output, until: Option<Instant>) {
    output.user_data().insert_if_missing(BottomReveal::default);
    if let Some(reveal) = output.user_data().get::<BottomReveal>() {
        *reveal.0.lock().expect("bottom reveal") = until;
    }
}

fn dock_on(output: &Output) -> Option<DockPresence> {
    let map = map_of(output);
    let dock = map.layers().find(|layer| layer.namespace() == DOCK)?;
    let asked = dock.asked();
    let edge = match (
        asked.anchor.contains(Anchor::Left),
        asked.anchor.contains(Anchor::Right),
    ) {
        (true, false) => Edge::Left,
        (false, true) => Edge::Right,
        _ => Edge::Bottom,
    };
    Some(DockPresence {
        edge,
        hidden: asked.exclusive_zone <= 0,
    })
}

impl State {
    pub(super) fn dock_edge_swipes_at(&self, at: Point<f64, Logical>) -> Option<Edge> {
        if self.locked() || self.overview_active() || self.desktop_out_of_reach() {
            return None;
        }
        let output = self.output_at(at)?;
        let dock = dock_on(&output).filter(|dock| dock.hidden)?;
        (!self.covers(&output)
            && !self.keys_at(&output, at)
            && on_edge(output_area(&output).to_f64(), dock.edge, at))
        .then_some(dock.edge)
    }

    pub(super) fn bottom_stands_in_at(&self, at: Point<f64, Logical>) -> bool {
        if !self.shell.desktop.behaviour.bottom_edge_gestures
            || self.locked()
            || self.desktop_out_of_reach()
        {
            return false;
        }
        self.output_at(at).is_some_and(|output| {
            let band = self.bottom_band(&output);
            !self.keys_at(&output, at)
                && on_edge_within(output_area(&output).to_f64(), Edge::Bottom, at, band)
        })
    }

    fn bottom_band(&self, output: &Output) -> f64 {
        let Some(dock) = dock_on(output) else {
            return BAND;
        };
        if dock.edge != Edge::Bottom || dock.hidden {
            return BAND;
        }
        let now = Instant::now();
        let hidden_by_fullscreen =
            self.covers(output) && !self.overview_active() && !bottom_revealed(output, now);
        let hidden_by_overview = self.overview_active() && self.shell.overview_hides(DOCK);
        if hidden_by_fullscreen || hidden_by_overview {
            BAND
        } else {
            BEZEL_BAND
        }
    }

    fn keys_pullable(&self) -> bool {
        !self.shell.on_screen_keyboard.up() && self.keyboard_layer().is_some()
    }

    fn top_bar_height(output: &Output) -> i32 {
        stacked(&map_of(output), Layer::Top)
            .iter()
            .filter(|layer| {
                let anchor = layer.asked().anchor;
                anchor.contains(Anchor::Top) && !anchor.contains(Anchor::Bottom)
            })
            .filter_map(layer_geometry)
            .filter(|geometry| geometry.loc.y == 0)
            .map(|geometry| geometry.size.h)
            .max()
            .unwrap_or(0)
    }

    pub(super) fn keys_pull_at(&self, at: Point<f64, Logical>) -> Option<Edge> {
        if !self.keys_pullable() {
            return None;
        }
        let output = self.output_at(at)?;
        let area = output_area(&output).to_f64();
        let top_exclusion = f64::from(Self::top_bar_height(&output) + crate::titlebar::HEIGHT);
        if at.y < area.loc.y + top_exclusion {
            return None;
        }
        let edge = [Edge::Left, Edge::Right]
            .into_iter()
            .find(|&edge| on_edge_within(area, edge, at, KEYS_EDGE_BAND))?;
        (self.locked() || self.overview_active() || !self.covers(&output)).then_some(edge)
    }

    fn covers(&self, output: &Output) -> bool {
        self.shell.fullscreen_in_front(output)
    }

    pub(super) fn keys_at(&self, output: &Output, at: Point<f64, Logical>) -> bool {
        let within = at - output.current_location().to_f64();
        let now = Instant::now();
        self.shell.on_screen_keyboard.up()
            && stacked(&map_of(output), Layer::Overlay)
                .iter()
                .filter(|layer| layer.namespace() == on_screen_keyboard::NAMESPACE)
                .filter_map(|layer| {
                    let area = layer_geometry(layer)?.to_f64();
                    let slid = self.shell.on_screen_keyboard.slid(layer, output, now)?;
                    Some(Rectangle::new(area.loc + slid, area.size))
                })
                .any(|area| {
                    area.size.w > 0.0
                        && area.size.h > 0.0
                        && within.x >= area.loc.x
                        && within.x <= area.loc.x + area.size.w
                        && within.y >= area.loc.y
                        && within.y <= area.loc.y + area.size.h
                })
    }

    fn dock_rises_at(&self, start: Point<f64, Logical>) -> bool {
        !self.overview_active()
            && self.output_at(start).is_some_and(|output| {
                !bottom_revealed(&output, Instant::now())
                    && dock_on(&output).is_some_and(|dock| dock.edge == Edge::Bottom && dock.hidden)
            })
    }

    fn dock_zone(&self, output: &Output, edge: Edge) -> f64 {
        if self.shell.dock_reach > 0 && dock_on(output).is_some_and(|dock| dock.edge == edge) {
            return f64::from(self.shell.dock_reach).clamp(DOCK_ZONE_MIN, DOCK_ZONE_MAX);
        }
        let map = map_of(output);
        let layer_span = map
            .layers()
            .find(|layer| layer.namespace() == DOCK)
            .and_then(layer_geometry)
            .map(|geometry| match edge {
                Edge::Left | Edge::Right => f64::from(geometry.size.w),
                Edge::Top | Edge::Bottom => f64::from(geometry.size.h),
            })
            .filter(|&span| span > 0.0);
        layer_span
            .unwrap_or(DOCK_ZONE_FALLBACK)
            .clamp(DOCK_ZONE_MIN, DOCK_ZONE_MAX)
    }

    fn stands_in(&self) -> bool {
        self.shell.desktop.behaviour.bottom_edge_gestures
    }

    fn stand_in_along(
        &mut self,
        finger: u32,
        from: Point<f64, Logical>,
        at: Point<f64, Logical>,
        along: Along,
        dock_risen: bool,
        time: InputTime,
    ) -> bool {
        let output = self.output_at(from);
        if !self.swipe_begin_on_screen_along(output.clone(), along) {
            return false;
        }
        if let Some(output) = output.as_ref()
            && bottom_revealed(output, Instant::now())
        {
            set_bottom_reveal(output, None);
            self.tell_covered_layers();
            self.queue_frame();
        }
        self.touch.touch_gesture = Some(TouchGesture::Standing {
            finger,
            at,
            dock_risen,
        });
        self.swipe_update_on_screen(at - from, time);
        true
    }

    pub(super) fn top_swipes_at(&self, at: Point<f64, Logical>) -> bool {
        if self.locked() || self.overview_active() || self.desktop_out_of_reach() {
            return false;
        }
        self.output_at(at)
            .is_some_and(|output| on_edge(output_area(&output).to_f64(), Edge::Top, at))
    }

    pub(super) fn arm_bottom_reveal(&mut self, output: &Output) {
        let until = Instant::now() + FULLSCREEN_BOTTOM_REVEALED;
        set_bottom_reveal(output, Some(until));
        self.runtime.shell_actions.activate("reveal-dock");
        self.feel(Feel::Edge);
        self.tell_covered_layers();
        self.queue_frame();
        let watched = output.clone();
        let timer = self.loop_handle.insert_source(
            Timer::from_duration(FULLSCREEN_BOTTOM_REVEALED),
            move |_, (), state: &mut State| {
                if !bottom_revealed(&watched, Instant::now()) {
                    set_bottom_reveal(&watched, None);
                    state.tell_covered_layers();
                    state.queue_frame();
                }
                TimeoutAction::Drop
            },
        );
        if let Err(error) = timer {
            warn!("fullscreen bottom reveal timer failed: {error}");
        }
    }

    pub(super) fn dismiss_dock_rise(&mut self) {
        self.runtime.shell_actions.activate("dismiss-dock");
    }

    pub(super) fn dismiss_dock_rise_on(&mut self, output: &Output) {
        if dock_on(output).is_some_and(|dock| dock.hidden) {
            self.dismiss_dock_rise();
        }
    }

    pub(super) fn pending_edge_moved(
        &mut self,
        finger: u32,
        pending_edge: PendingEdge,
        start: Point<f64, Logical>,
        at: Point<f64, Logical>,
        time: InputTime,
    ) {
        let PendingEdge { edge, keys } = pending_edge;
        if !keys && (self.locked() || self.desktop_out_of_reach()) {
            self.release_pending();
            return;
        }
        let (went, along) = away_from(edge, start, at);
        let stands_in = edge == Edge::Bottom && self.stands_in();
        let output = self.output_at(start);
        let fullscreen_guard = stands_in
            && !self.overview_active()
            && output.as_ref().is_some_and(|output| {
                self.covers(output) && !bottom_revealed(output, Instant::now())
            });
        if went >= DECIDING && went > along.abs() {
            let motion = EdgeMotion {
                finger,
                start,
                at,
                time,
            };
            self.start_edge_away(motion, pending_edge, output, fullscreen_guard);
        } else if stands_in && !fullscreen_guard && along.abs() >= DECIDING && went > -DECIDING {
            if let Some(TouchGesture::Pending(pending)) = self.touch.touch_gesture.take() {
                self.disarm_pending(pending.timer);
            }
            self.stand_in_along(
                finger,
                decided_origin(start, at),
                at,
                Along::Workspaces,
                false,
                time,
            );
        } else if along.abs() >= DECIDING || went <= -DECIDING {
            self.release_pending();
        }
    }

    fn start_edge_away(
        &mut self,
        motion: EdgeMotion,
        pending_edge: PendingEdge,
        output: Option<Output>,
        fullscreen_guard: bool,
    ) {
        if let Some(TouchGesture::Pending(pending)) = self.touch.touch_gesture.take() {
            self.disarm_pending(pending.timer);
        }
        let EdgeMotion {
            finger,
            start,
            at,
            time,
        } = motion;
        let PendingEdge { edge, keys } = pending_edge;
        if keys {
            self.pull_keys(finger, edge, at, time);
            return;
        }
        let stands_in = edge == Edge::Bottom && self.stands_in();
        if stands_in && !fullscreen_guard && !self.dock_rises_at(start) {
            let direction = if self.overview_active() {
                Along::ClosingUp
            } else {
                Along::Opening
            };
            self.stand_in_along(
                finger,
                decided_origin(start, at),
                at,
                direction,
                false,
                time,
            );
            return;
        }
        self.touch.touch_gesture = Some(match edge {
            Edge::Top => self.swiped_down(finger, start),
            Edge::Bottom | Edge::Left | Edge::Right => {
                let Some(output) = output else {
                    return;
                };
                let zone = self.dock_zone(&output, edge);
                TouchGesture::Rising {
                    finger,
                    edge,
                    start,
                    output,
                    zone,
                    rise: 0.0,
                    dock: false,
                    fullscreen_guard,
                }
            }
        });
        self.edge_followed(start, at, time);
    }

    fn pull_keys(&mut self, finger: u32, edge: Edge, at: Point<f64, Logical>, time: InputTime) {
        let Some(output) = self.output_at(at) else {
            self.touch.touch_gesture = Some(TouchGesture::Spent);
            return;
        };
        self.release_menus(time);
        let origin = output_area(&output).loc.to_f64();
        let within = Point::from((at.x - origin.x, at.y - origin.y));
        self.keys_pull_begin(output.clone(), edge == Edge::Left, within);
        self.touch.touch_gesture = Some(TouchGesture::Keys { finger, output });
    }

    fn swiped_down(&mut self, finger: u32, start: Point<f64, Logical>) -> TouchGesture {
        if let Some(output) = self.output_at(start).filter(|output| {
            self.bar_covered(output)
                || (self.shell.fullscreen_in_front(output)
                    && !crate::layers::top_menu_open(output)
                    && self.shell.bar_lowered(output, Instant::now()).is_none())
        }) {
            let height = f64::from(bar_height(&output));
            TouchGesture::Lowering {
                finger,
                start,
                output,
                height,
                felt: false,
            }
        } else {
            self.runtime.shell_actions.activate("connectivity-shelf");
            self.feel(Feel::Edge);
            TouchGesture::Spent
        }
    }

    pub(super) fn edge_followed(
        &mut self,
        start: Point<f64, Logical>,
        at: Point<f64, Logical>,
        time: InputTime,
    ) {
        if let Some(TouchGesture::Lowering {
            output,
            height,
            felt,
            ..
        }) = self.touch.touch_gesture.as_mut()
        {
            let (output, down) = (output.clone(), (at.y - start.y) / height.max(1.0));
            let crossed = !*felt && down >= BAR_REVEAL_SHARE;
            if crossed {
                *felt = true;
            }
            self.lower_bar(&output, down);
            if crossed {
                self.feel(Feel::Edge);
            }
        } else {
            self.dock_rises(start, at, time);
        }
    }

    fn dock_rises(&mut self, start: Point<f64, Logical>, at: Point<f64, Logical>, time: InputTime) {
        if self.desktop_out_of_reach() {
            if let Some(TouchGesture::Rising { output, .. }) =
                self.touch.touch_gesture.replace(TouchGesture::Spent)
            {
                self.dismiss_dock_rise_on(&output);
            }
            return;
        }
        let Some(TouchGesture::Rising {
            finger,
            dock,
            edge,
            output,
            zone,
            rise: saved_rise,
            fullscreen_guard,
            ..
        }) = self.touch.touch_gesture.as_mut()
        else {
            return;
        };
        if *dock {
            return;
        }
        let (rise, _) = away_from(*edge, start, at);
        *saved_rise = rise;
        let (finger, edge, output, zone, fullscreen_guard) =
            (*finger, *edge, output.clone(), *zone, *fullscreen_guard);
        if rise > zone {
            if let Some(TouchGesture::Rising { dock, .. }) = self.touch.touch_gesture.as_mut() {
                *dock = true;
            }
            let motion = EdgeMotion {
                finger,
                start,
                at,
                time,
            };
            self.dock_crossed_zone(motion, edge, &output, zone, fullscreen_guard);
        } else if dock_on(&output).is_some_and(|present| present.hidden) {
            self.runtime
                .shell_actions
                .activate_with("dock-risen", Some(meridian_loop::bus::owned(rise.max(0.0))));
        }
    }

    fn dock_crossed_zone(
        &mut self,
        motion: EdgeMotion,
        edge: Edge,
        output: &Output,
        zone: f64,
        fullscreen_guard: bool,
    ) {
        if fullscreen_guard {
            self.arm_bottom_reveal(output);
            return;
        }
        self.feel(Feel::Edge);
        // Counted from past the dock: from the edge, the overview would jump
        // part of the way open as the dock went out. Anchor at at.x with
        // Along::Opening locked so horizontal thumb drift stays in the overview.
        if self.stands_in() && edge == Edge::Bottom {
            self.runtime
                .shell_actions
                .activate_with("dock-risen", Some(meridian_loop::bus::owned(zone)));
            let past_dock = Point::from((motion.at.x, motion.start.y - zone));
            if !self.stand_in_along(
                motion.finger,
                past_dock,
                motion.at,
                Along::Opening,
                true,
                motion.time,
            ) {
                self.dismiss_dock_rise();
            }
        } else {
            self.runtime.shell_actions.activate("reveal-dock");
        }
    }

    pub(super) fn finish_rising(
        &mut self,
        output: &Output,
        zone: f64,
        rise: f64,
        fullscreen_guard: bool,
    ) {
        if rise >= zone * DOCK_REVEAL_SHARE {
            if fullscreen_guard {
                self.arm_bottom_reveal(output);
            } else {
                self.runtime.shell_actions.activate("reveal-dock");
                self.feel(Feel::Edge);
            }
        } else {
            self.dismiss_dock_rise_on(output);
        }
    }

    pub(crate) fn go_home(&mut self) {
        self.go_home_on(None);
    }

    pub(crate) fn go_home_on(&mut self, output: Option<&Output>) {
        let already_aside = self
            .shell
            .windows
            .iter()
            .any(|window| window.aside && self.window_matches_target(window, output));
        if !already_aside {
            self.show_desktop_on(output);
        }
        self.control_state
            .subscribers
            .retain_mut(|subscriber| subscriber.tell(&Event::Home));
    }
}
