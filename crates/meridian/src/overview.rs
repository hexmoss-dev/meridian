//! The overview: the windows of the workspace shown, spread out side by side
//! over their outputs and scaled down alike, to pick one from, under a strip
//! of every workspace to go to or drag a window onto. Windows stay where
//! they are for their clients and keep drawing; only where they are drawn
//! changes.

mod channels;
mod drag;
mod effect;
mod input;
mod layout;
mod palette;
mod row;
mod search;
mod strip;
mod title;

use std::time::Instant;

use crate::{
    animation::{Animated, Kind, Motion, Pose, Spring, smoothstep},
    geometry::{Logical, Point, Rectangle, Size},
    gestures::Hold,
    outputs::Output,
    scene::Id,
    seat::events::InputTime,
    settings::MotionStyle,
    shell::output_area,
    state::{Shell, State},
    window::{Window, WindowId},
    workspaces::WorkspaceId,
};

use self::drag::{Flight, Press, Riding, Thrown, toward_close};
use self::effect::{Channel, Direction, WindowPoseContext, compose_window_pose, veil_timing};
pub use self::input::{CLOSE_COLOR, CLOSE_RIM, CLOSE_RIM_COLOR, close_button_area};
use self::layout::{lift, placed_pose};
pub use self::palette::*;
use self::row::View;
pub use self::strip::WorkspaceThumbnail;
pub(crate) use self::title::{DARK_INK, WHITE_INK, set_title, set_title_within, title_pill_rect};
pub use self::title::{TITLE_MAX_WIDTH, TITLE_PAD_X, TITLE_PILL, Title};

#[derive(Debug)]
pub struct Overview {
    /// True while open; false while animating closed as windows return.
    pub active: bool,
    effect: MotionStyle,
    direction: Direction,
    hero: Option<WindowId>,
    places: Vec<Place>,
    selected: Option<WindowId>,
    pressed: Option<Press>,
    /// How far the overview is open overall, carrying reopen/gesture velocity.
    pub shown: Animated,
    veil: Channel,
    pub title: Option<Title>,
    title_window: Option<WindowId>,
    pub title_pill: Id,
    pub title_shadow: crate::render::shadow::SliceIds,
    pub dim: Id,
    pub highlight: Id,
    pub highlight_rim: Id,
    closer: Option<WindowId>,
    close_hovered: bool,
    stream_closer: Option<WorkspaceId>,
    pub close_button: Id,
    pub close_icon: Id,
    pub close_shadow: crate::render::shadow::SliceIds,
    rim: Animated,
    pub close_rim: Id,
    closing: Option<(WindowId, Instant)>,
    thrown: Option<Thrown>,
    views: Vec<View>,
    /// Every workspace on every output, along the top of those that have
    /// more than one.
    pub strip: Vec<WorkspaceThumbnail>,
    strip_channels: Vec<Channel>,
    flights: Vec<Flight>,
    landing: Option<WindowId>,
    /// The window the pointer was last over: one is selected as the
    /// pointer comes over it, so keys can select another under it.
    under_pointer: Option<WindowId>,
    hold: Option<Hold>,
    held: Option<f64>,
    waiting: Option<(WorkspaceId, Instant)>,
    riding: Option<Riding>,
    reduced: bool,
    laid: bool,
    shell_notified: bool,
}

#[derive(Debug)]
struct Place {
    id: WindowId,
    frame: Rectangle<i32, Logical>,
    laid_from: Size<i32, Logical>,
    group: std::ops::Range<usize>,
    row: usize,
    workspace: WorkspaceId,
    view: usize,
    motion: Motion,
    z_norm: f64,
    is_hero: bool,
    timing_center: Point<f64, Logical>,
    enter: Channel,
    lift: Channel,
}

impl Overview {
    /// Where a window is drawn at `now`, if it is laid out; `here` is how it
    /// is at rest.
    pub fn pose(&self, id: WindowId, now: Instant, here: Pose) -> Option<Pose> {
        let carried = self.dragged() == Some(id);
        let place = self.places.iter().find(|place| place.id == id);
        let pose = self
            .flight_pose(id, now, here)
            .or_else(|| Some(self.place_pose(place?, now, here, carried)))?;
        let (frame, left) = match place {
            Some(place) => self.lowered(place.workspace, pose.frame, now),
            None => (pose.frame, 1.0),
        };
        let pose = Pose {
            frame,
            alpha: pose.alpha * left,
            ..pose
        };
        Some(match self.pressed {
            Some(Press {
                at,
                window: Some(dragged),
                from,
                dragged: Some(pointer),
                line,
                card: None,
                ..
            }) if dragged == id => {
                let pose = if from.is_none() {
                    self.near_strip(pose, here, pointer)
                } else {
                    pose
                };
                toward_close(pose, at, pointer, line)
            }
            _ => pose,
        })
    }

    fn place_pose(&self, place: &Place, now: Instant, here: Pose, carried: bool) -> Pose {
        let view = &self.views[place.view];
        let across = if carried {
            0.0
        } else {
            view.shift(place.workspace, now)
        };
        let placed = place.motion.pose(now, here);
        let (p_win, lift_val) = self.place_channels(place, now);
        let mut pose = if self.is_stream(place.workspace) {
            let p_unit = p_win.clamp(0.0, 1.0);
            if self.reduced {
                Pose {
                    alpha: placed.alpha * p_unit as f32,
                    rotation: 0.0,
                    ..placed
                }
            } else {
                here.toward(placed, p_unit, p_unit)
            }
        } else {
            compose_window_pose(
                WindowPoseContext {
                    effect: self.effect,
                    direction: self.direction,
                    z_norm: place.z_norm,
                    is_focused: place.is_hero,
                    stage: view.frame,
                    reduced: self.reduced,
                },
                here,
                placed,
                p_win,
                lift_val,
            )
        };
        pose.frame.loc.x += across;
        pose
    }

    /// How far the overview is open at `now`, from 0 as the desktop is to 1
    /// with the windows spread.
    pub fn progress(&self, now: Instant) -> f64 {
        self.held
            .unwrap_or_else(|| self.shown.value(now))
            .clamp(0.0, 1.0)
    }

    /// Smooth chrome opacity (title pill, highlight, close button) that stays
    /// non-zero from frame 1 while easing cleanly into full strength.
    pub fn chrome_alpha(&self, now: Instant) -> f32 {
        let p = self.progress(now);
        if p <= 0.0 {
            return 0.0;
        }
        smoothstep(0.0, 0.85, p).max(p * 0.2) as f32
    }

    pub fn open_still(&self, now: Instant) -> bool {
        self.active
            && self.held.is_none()
            && self.shown.done(now)
            && self.veil.done(now)
            && self
                .places
                .iter()
                .all(|place| place.enter.done(now) && place.lift.done(now))
    }

    /// Unlifted overview card scale relative to `frame`, stable across hover
    /// lift so stretched canvas resolution does not re-bake on pointer hover.
    pub fn card_scale(&self, id: WindowId, frame: Rectangle<i32, Logical>) -> Option<f64> {
        let place = self.places.iter().find(|place| place.id == id)?;
        Some(
            (f64::from(place.frame.size.w) / f64::from(frame.size.w.max(1)))
                .min(f64::from(place.frame.size.h) / f64::from(frame.size.h.max(1))),
        )
    }

    /// Resting frame of `id` in the spread (with selection lift when selected).
    pub fn resting_frame(&self, id: WindowId) -> Option<Rectangle<f64, Logical>> {
        let place = self.places.iter().find(|place| place.id == id)?;
        let frame = place.frame.to_f64();
        Some(if self.selected == Some(id) {
            lift(frame)
        } else {
            frame
        })
    }

    fn landing(&self, now: Instant) -> Option<WindowId> {
        self.landing.filter(|&id| {
            self.places
                .iter()
                .any(|place| place.id == id && !place.motion.done(now))
        })
    }

    pub fn selected(&self) -> Option<WindowId> {
        self.selected.filter(|_| self.active)
    }

    /// The window whose title pill is shown: the active selection (hidden
    /// while dragging a window), or the last selected window fading out as
    /// the overview closes.
    pub fn title_window(&self) -> Option<WindowId> {
        if self.dragged().is_some() {
            return None;
        }
        if self.active {
            self.selected
        } else {
            self.title_window
        }
    }

    fn is_shown(&self, place: &Place) -> bool {
        self.views[place.view].active == place.workspace
    }

    fn shown_places(&self) -> impl Iterator<Item = (usize, &Place)> {
        self.places
            .iter()
            .enumerate()
            .filter(|(_, place)| self.is_shown(place))
    }

    /// The windows of the workspaces shown laid out and where, without the
    /// selected one's lift.
    pub fn places(&self) -> Vec<(WindowId, Rectangle<i32, Logical>)> {
        self.shown_places()
            .map(|(_, place)| (place.id, place.frame))
            .collect()
    }

    pub fn animating(&self, now: Instant) -> bool {
        !self.shown.done(now)
            || !self.veil.done(now)
            || self.held.is_some()
            || self.waiting.is_some()
            || self.views.iter().any(|view| view.moving(now))
            || self.places.iter().any(|place| {
                !place.motion.done(now) || !place.enter.done(now) || !place.lift.done(now)
            })
            || self.strip_channels.iter().any(|channel| !channel.done(now))
            || self.flights.iter().any(|flight| !flight.motion.done(now))
            || !self.rim.done(now)
            || self.closing.is_some()
            || self
                .thrown
                .as_ref()
                .is_some_and(|thrown| !thrown.down.done(now) || !thrown.asked.done(now))
    }

    /// Whether it has closed and every window is back.
    pub fn over(&self, now: Instant) -> bool {
        !self.active && !self.animating(now)
    }

    pub(super) fn is_stream(&self, workspace: WorkspaceId) -> bool {
        self.views.iter().any(|view| {
            view.index(workspace)
                .is_some_and(|index| index >= view.ordinary)
        })
    }

    fn index_of(&self, id: Option<WindowId>) -> Option<usize> {
        let id = id?;
        self.places.iter().position(|place| place.id == id)
    }
}

impl State {
    pub fn toggle_overview(&mut self) {
        if self
            .shell
            .overview
            .as_ref()
            .is_some_and(|overview| overview.active)
        {
            self.close_overview(None);
        } else {
            self.open_overview();
        }
    }

    pub fn open_overview(&mut self) {
        self.start_overview(false);
    }

    pub(crate) fn open_overview_held(&mut self) -> f64 {
        self.start_overview(true)
    }

    fn start_overview(&mut self, held: bool) -> f64 {
        if self.locked() {
            return 0.0;
        }
        if let Some(overview) = self
            .shell
            .overview
            .as_ref()
            .filter(|overview| overview.active)
        {
            return overview.progress(Instant::now());
        }
        self.cancel_pointer_gestures(crate::seat::events::InputTime::now());
        self.end_show_desktop();
        self.close_switcher(false);
        self.hide_scratchpad(true);
        if let Some(fade) = self.shell.theme_fade.take() {
            self.shell.keep_silent(Some(fade));
            self.prune_dead_style_silent();
        }
        let now = Instant::now();
        let before = self.shell.overview.take();
        let (at, velocity) = before.as_ref().map_or((0.0, 0.0), |overview| {
            (overview.progress(now), overview.shown.velocity(now))
        });
        let effect = self.shell.desktop.animations.effective_style();
        let speed = self.overview_speed();
        let reduced = self.shell.desktop.animations.reduced;
        let shown = overview_reopen_shown(at, velocity, held, Spring::SMOOTH.at_speed(speed), now);
        let (veil_from, veil_vel) = before.as_ref().map_or((at, velocity), |overview| {
            (overview.veil.value(now), overview.veil.velocity(now))
        });
        let veil_time = if reduced {
            effect::reduced_timing()
        } else {
            veil_timing(effect)
        };
        let veil = if held {
            Channel::at(veil_from, now)
        } else {
            Channel::landing(veil_from, veil_vel, 1.0, veil_time, speed, now)
        };
        let hero = self.focused();
        let (prior_places, prior_strip) = before
            .as_ref()
            .map(|overview| overview.snapshot_reopen_channels(now))
            .unwrap_or_default();
        let mut opening =
            Overview::new_open(effect, hero, shown, veil, held.then_some(at), reduced);
        opening.strip = before
            .map(|overview| overview.strip)
            .filter(|strip| !strip.is_empty())
            .unwrap_or_else(|| std::mem::take(&mut self.shell.overview_strip_cache));
        self.shell.overview = Some(opening);
        self.lay_out_overview();
        if let Some(overview) = self.shell.overview.as_mut() {
            overview.launch_enter_channels(&prior_places, &prior_strip, (at, velocity), speed, now);
        }
        self.select(self.focused());
        self.repoint(InputTime::now());
        self.shortcuts_follow_focus(self.keyboard_focus().as_ref());
        self.tell_streams_shown();
        if !held {
            self.runtime
                .shell_actions
                .activate_with("overview", Some(meridian_loop::bus::owned(true)));
        }
        self.tty_refresh_policy();
        at
    }

    /// Closes it, giving the keyboard to the window chosen, if any; the
    /// windows go back to where they are.
    pub fn close_overview(&mut self, chosen: Option<WindowId>) {
        self.close_overview_with(chosen, None);
    }

    fn close_overview_with(&mut self, chosen: Option<WindowId>, release: Option<(f64, f64)>) {
        let now = Instant::now();
        let speed = self.overview_speed();
        let Some(overview) = self
            .shell
            .overview
            .as_mut()
            .filter(|overview| overview.active)
        else {
            return;
        };
        let scrubbed = overview.held.take();
        if let Some(held) = scrubbed {
            overview.shown = Animated::at(held);
        }
        let exit_hero = self.overview_exit_hero(chosen);
        let exit_hero_ids = self.overview_hero_group(exit_hero);
        let Some(overview) = self.shell.overview.as_mut() else {
            return;
        };
        overview.active = false;
        overview.hero = exit_hero;
        if exit_hero == overview.selected {
            overview.title_window = overview.selected;
        } else {
            overview.title = None;
            overview.title_window = None;
        }
        overview.selected = None;
        overview.pressed = None;
        overview.stream_closer = None;
        overview.flights.clear();
        overview.landing = None;
        overview.waiting = None;
        overview.riding = None;
        overview.closing = None;
        overview.thrown = None;
        overview.rim = Animated::at(0.0);
        let spring = Spring::SMOOTH.at_speed(speed);
        overview.shown = match release {
            Some((at, velocity)) => Animated::landing(at, velocity, 0.0, spring, now),
            None => overview.shown.toward(0.0, spring, now),
        };
        overview.launch_exit_channels(
            &exit_hero_ids,
            scrubbed,
            release.map(|(_, velocity)| velocity),
            speed,
            now,
        );
        let notified = std::mem::replace(&mut overview.shell_notified, false);
        if let Some(chosen) = chosen {
            self.focus(Some(chosen));
        }
        self.repoint(InputTime::now());
        self.shortcuts_follow_focus(self.keyboard_focus().as_ref());
        self.tell_streams_shown();
        if notified {
            self.runtime
                .shell_actions
                .activate_with("overview", Some(meridian_loop::bus::owned(false)));
        }
        self.tty_refresh_policy();
    }

    pub(crate) fn overview_forget(&mut self, id: WindowId) {
        let Some(overview) = self
            .shell
            .overview
            .as_mut()
            .filter(|overview| overview.active)
        else {
            return;
        };
        let in_places = overview.index_of(Some(id)).is_some();
        let cleared_press = overview
            .pressed
            .take_if(|press| press.window == Some(id) || press.closing == Some(id))
            .is_some();
        if cleared_press {
            overview.waiting = None;
            overview.riding = None;
            if overview.closing.is_none() {
                overview.rim = Animated::at(0.0);
            }
        }
        let had_flight = overview.flights.iter().any(|flight| flight.id == id);
        overview.flights.retain(|flight| flight.id != id);
        let cleared_closer = overview
            .closer
            .take_if(|&mut closer| closer == id)
            .is_some();
        if cleared_closer {
            overview.close_hovered = false;
        }
        overview.landing.take_if(|&mut landing| landing == id);
        overview.under_pointer.take_if(|&mut under| under == id);
        if overview.title_window == Some(id) {
            overview.title = None;
            overview.title_window = None;
        }
        let cleared_closing = overview
            .closing
            .take_if(|&mut (closing, _)| closing == id)
            .is_some();
        if cleared_closing {
            overview.rim = Animated::at(0.0);
        }
        if !in_places && !cleared_press && !had_flight && !cleared_closer && !cleared_closing {
            return;
        }
        overview.places.retain(|place| place.id != id);
        let selected = overview.selected.take().filter(|&selected| selected != id);
        self.lay_out_overview();
        self.select(selected);
    }

    pub(crate) fn overview_hold(&mut self, progress: f64) {
        let now = Instant::now();
        let starting_exit = self
            .shell
            .overview
            .as_ref()
            .filter(|overview| overview.active)
            .is_some_and(|overview| {
                let clamped = progress.clamp(0.0, 1.0);
                overview.held.is_none() && clamped < overview.progress(now) - 1e-4
            });
        let exit_hero_ids = starting_exit.then(|| {
            let hero = self.overview_exit_hero(None);
            (hero, self.overview_hero_group(hero))
        });
        if let Some(overview) = self
            .shell
            .overview
            .as_mut()
            .filter(|overview| overview.active)
        {
            if let Some((hero, hero_ids)) = exit_hero_ids {
                overview.direction = Direction::Exit;
                overview.hero = hero;
                for place in &mut overview.places {
                    place.is_hero = hero_ids.contains(&place.id);
                }
            }
            overview.held = Some(progress.clamp(0.0, 1.0));
        }
    }

    fn overview_exit_hero(&self, chosen: Option<WindowId>) -> Option<WindowId> {
        chosen.or_else(|| self.focused()).or_else(|| {
            self.shell
                .windows
                .iter()
                .rev()
                .find(|window| self.shell.shows(window) && !window.above)
                .map(|window| window.id)
        })
    }

    fn overview_hero_group(&self, hero: Option<WindowId>) -> Vec<WindowId> {
        let Some(mut root) = hero else {
            return Vec::new();
        };
        for _ in 0..self.shell.windows.len() {
            let Some(parent) = self.attached_to(root) else {
                break;
            };
            root = parent;
        }
        std::iter::once(root)
            .chain(self.shell.windows.iter().filter_map(|window| {
                let mut parent = self.attached_to(window.id);
                for _ in 0..self.shell.windows.len() {
                    let current = parent?;
                    if current == root {
                        return Some(window.id);
                    }
                    parent = self.attached_to(current);
                }
                None
            }))
            .collect()
    }

    pub(crate) fn overview_let_go(&mut self, open: bool, velocity: f64) {
        let now = Instant::now();
        let speed = self.overview_speed();
        let velocity = effect::clamp_release_velocity(velocity);
        let Some(overview) = self
            .shell
            .overview
            .as_mut()
            .filter(|overview| overview.active)
        else {
            return;
        };
        let scrubbed = overview.held.take();
        let at = scrubbed.unwrap_or_else(|| overview.shown.value(now));
        let spring = Spring::SMOOTH.at_speed(speed);
        if open {
            overview.shown = Animated::landing(at, velocity, 1.0, spring, now);
            overview.launch_release_open_channels(scrubbed, velocity, speed, now);
            let notify = !std::mem::replace(&mut overview.shell_notified, true);
            if notify {
                self.runtime
                    .shell_actions
                    .activate_with("overview", Some(meridian_loop::bus::owned(true)));
            }
        } else {
            if let Some(u) = scrubbed {
                overview.held = Some(u);
            }
            self.close_overview_with(None, Some((at, velocity)));
        }
    }

    fn prune_overview_stale(&mut self) -> bool {
        let workspaces = &self.shell.workspaces;
        let streams = &self.shell.streams;
        let windows = &self.shell.windows;
        let Some(overview) = self.shell.overview.as_mut() else {
            return false;
        };
        let ws_exists = |ws: WorkspaceId| workspaces.row_of(ws).is_some();
        let win_exists = |id: WindowId| {
            windows
                .iter()
                .any(|window| window.id == id && window.mapped)
        };
        let mut changed = false;
        changed |= overview
            .stream_closer
            .take_if(|&mut ws| !ws_exists(ws) || streams.of_workspace(ws).is_none())
            .is_some();
        changed |= overview
            .thrown
            .take_if(|thrown| !ws_exists(thrown.workspace))
            .is_some();
        changed |= overview
            .waiting
            .take_if(|&mut (ws, _)| !ws_exists(ws) || workspaces.is_stream(ws))
            .is_some();
        changed |= overview
            .riding
            .take_if(|riding| !ws_exists(riding.workspace))
            .is_some();
        let cleared_press = overview
            .pressed
            .take_if(|press| {
                press.card.is_some_and(|ws| !ws_exists(ws))
                    || press.from.is_some_and(|(ws, _)| !ws_exists(ws))
                    || press.window.is_some_and(|id| !win_exists(id))
                    || press.closing.is_some_and(|id| !win_exists(id))
            })
            .is_some();
        if cleared_press {
            overview.waiting = None;
            overview.riding = None;
            if overview.closing.is_none() {
                overview.rim = Animated::at(0.0);
            }
            changed = true;
        }
        if overview.closer.take_if(|&mut id| !win_exists(id)).is_some() {
            overview.close_hovered = false;
            changed = true;
        }
        changed |= overview
            .landing
            .take_if(|&mut id| !win_exists(id))
            .is_some();
        changed |= overview
            .under_pointer
            .take_if(|&mut id| !win_exists(id))
            .is_some();
        if overview
            .closing
            .take_if(|&mut (id, _)| !win_exists(id))
            .is_some()
        {
            overview.rim = Animated::at(0.0);
            changed = true;
        }
        changed
    }

    pub(crate) fn overview_sync(&mut self) {
        if self.shell.overview.is_none() {
            return;
        }
        let pruned = self.prune_overview_stale();
        let Some(overview) = self.shell.overview.as_ref() else {
            return;
        };
        let rows: Vec<_> = self
            .shell
            .outputs
            .iter()
            .filter_map(|output| {
                self.shell
                    .workspaces
                    .row(&output.name())
                    .map(|row| (output, row))
            })
            .collect();
        let current = rows.len() == overview.views.len()
            && rows
                .iter()
                .zip(&overview.views)
                .all(|((output, row), view)| {
                    view.output == **output
                        && view.area == output_area(output)
                        && view.frame == self.stage_of(output, row.ids().len() > 1)
                        && view.ids == row.ids()
                        && view.ordinary == row.ordinary()
                        && view.active == row.active()
                })
            && overview.places.iter().all(|place| {
                self.shell
                    .window(place.id)
                    .is_none_or(|window| window.frame().size == place.laid_from)
            });
        if current {
            if pruned {
                self.queue_frame();
            }
            return;
        }
        let selected = self
            .shell
            .overview
            .as_mut()
            .and_then(|overview| overview.selected.take());
        self.lay_out_overview();
        self.select(selected);
    }

    pub(crate) fn overview_active(&self) -> bool {
        self.shell
            .overview
            .as_ref()
            .is_some_and(|overview| overview.active)
    }

    pub(crate) fn overview_workspace(&mut self, workspace: WorkspaceId) {
        if self.shell.workspaces.is_active(workspace) {
            self.close_overview(None);
            return;
        }
        self.activate_workspace(workspace, None);
        let output = self
            .shell
            .workspaces
            .output_of(workspace)
            .map(str::to_owned);
        let front = output.and_then(|output| self.front_on(&output));
        self.focus(front);
        if let Some(overview) = self.shell.overview.as_mut() {
            overview.selected = None;
            overview.waiting = None;
        }
        self.lay_out_overview();
        self.select(self.focused());
    }

    fn spread_again(&mut self, selected: Option<WindowId>) {
        if let Some(overview) = self.shell.overview.as_mut() {
            overview.selected = None;
        }
        self.lay_out_overview();
        self.select(selected);
    }

    fn spread_speed(&self) -> f64 {
        if self.shell.desktop.animations.reduced {
            f64::INFINITY
        } else {
            self.overview_speed()
        }
    }

    pub(crate) fn overview_speed(&self) -> f64 {
        self.shell.desktop.animations.pace()
    }

    fn select(&mut self, id: Option<WindowId>) {
        // A window waiting on its modal dialog is picked as the dialog, which
        // stays over it.
        let id = id.map(|mut id| {
            // Bounded, should parents ever be set in a loop.
            for _ in 0..self.shell.windows.len() {
                let Some(dialog) = self
                    .shell
                    .windows
                    .iter()
                    .find(|window| self.attached_to(window.id) == Some(id))
                else {
                    break;
                };
                id = dialog.id;
            }
            id
        });
        let now = Instant::now();
        let speed = self.spread_speed();
        let look = self.shell.desktop.look.clone();
        let Some(overview) = self.shell.overview.as_mut() else {
            return;
        };
        let id = id.filter(|&id| overview.index_of(Some(id)).is_some());
        if id == overview.selected {
            return;
        }
        let previous = std::mem::replace(&mut overview.selected, id);
        let held = overview.dragged();
        for (changed, lifted) in [(previous, false), (id, true)] {
            // A window in the hand stays where the hand has it.
            if changed.is_some() && changed == held {
                continue;
            }
            let Some(index) = overview.index_of(changed) else {
                continue;
            };
            let Some(window) = self
                .shell
                .windows
                .iter()
                .find(|window| Some(window.id) == changed)
            else {
                continue;
            };
            let effect = overview.effect;
            let place = &mut overview.places[index];
            let from = place.motion.pose(now, window.pose(now));
            let frame = if lifted {
                lift(place.frame.to_f64())
            } else {
                place.frame.to_f64()
            };
            place.motion = Motion::new_styled(
                Kind::Spread,
                from,
                Some(placed_pose(frame)),
                effect,
                now,
                speed,
            );
        }
        overview.title_window = id;
        overview.title = id
            .and_then(|id| self.shell.windows.iter().find(|window| window.id == id))
            .map(Window::title)
            .filter(|title| !title.is_empty())
            .map(|title| set_title(&self.shell.typesetter, &title, &look.title_font, WHITE_INK));
    }

    /// Rebuilds the selected overview window's title pill after a window title
    /// or title font change.
    pub(crate) fn refresh_overview_title(&mut self, changed: Option<WindowId>) {
        let selected = match self.shell.overview.as_ref().filter(|o| o.active) {
            Some(overview) => overview.selected,
            None => return,
        };
        let Some(id) = selected.filter(|&id| changed.is_none_or(|c| c == id)) else {
            return;
        };
        let font = self.shell.desktop.look.title_font.clone();
        let title = self
            .shell
            .windows
            .iter()
            .find(|window| window.id == id)
            .map(Window::title)
            .filter(|title| !title.is_empty())
            .map(|title| set_title(&self.shell.typesetter, &title, &font, WHITE_INK));
        if let Some(overview) = self.shell.overview.as_mut() {
            overview.title = title;
        }
    }
}

impl Shell {
    /// Output area clear of exclusive zones and any visible dock plate
    /// (bottom, left, or right) while the overview keeps the dock shown.
    pub fn overview_clear_area(&self, output: &Output) -> Rectangle<i32, Logical> {
        use wayland_protocols_wlr::layer_shell::v1::server::zwlr_layer_surface_v1::Anchor;

        let area = output_area(output);
        let usable = crate::layers::usable_area(output);
        if self.overview_hides(crate::layers::DOCK) {
            return usable;
        }
        let map = crate::layers::map_of(output);
        let dock = map
            .layers()
            .find(|layer| layer.namespace() == crate::layers::DOCK)
            .and_then(|layer| {
                let asked = layer.asked();
                let edge = match (
                    asked.anchor.contains(Anchor::Left),
                    asked.anchor.contains(Anchor::Right),
                ) {
                    (true, false) => layout::DockEdge::Left,
                    (false, true) => layout::DockEdge::Right,
                    _ => layout::DockEdge::Bottom,
                };
                let depth = if self.dock_reach > 0 {
                    self.dock_reach
                } else if let Some(geometry) = crate::layers::layer_geometry(layer) {
                    match edge {
                        layout::DockEdge::Left | layout::DockEdge::Right => geometry.size.w,
                        layout::DockEdge::Bottom => geometry.size.h,
                    }
                } else {
                    asked.exclusive_zone.max(0)
                };
                (depth > 0).then_some((edge, depth))
            });
        layout::dock_clear_area(area, usable, dock)
    }

    /// Whether the overview hides a layer surface of `namespace` while it
    /// is open: the desktop's icons always, and the shell's top bar or dock
    /// when the settings have it so.
    pub fn overview_hides(&self, namespace: &str) -> bool {
        let behaviour = self.desktop.behaviour;
        match namespace {
            "panel" => behaviour.overview_hides_top_bar,
            "dock" => behaviour.overview_hides_dock,
            crate::layers::DESKTOP_ICONS => true,
            _ => false,
        }
    }

    /// How far a layer surface of `namespace` on `output` shows at `now`,
    /// faded out as far as the overview is shown when it hides it.
    pub fn layer_shown(&self, namespace: &str, output: &Output, now: Instant) -> f32 {
        let alpha = self.layer_alpha(namespace, output, now);
        match &self.overview {
            Some(overview) if self.overview_hides(namespace) => {
                (1.0 - overview.progress(now) as f32) * alpha
            }
            _ => alpha,
        }
    }

    /// How far a layer surface of `namespace` on `output` over a fullscreen
    /// window shows at `now`: as far as the overview over the window is
    /// shown, unless it hides it.
    pub fn layer_uncovered(&self, namespace: &str, output: &Output, now: Instant) -> f32 {
        let from_overview = match &self.overview {
            Some(overview) if !self.overview_hides(namespace) => {
                overview.progress(now) as f32 * self.layer_alpha(namespace, output, now)
            }
            _ => 0.0,
        };
        if namespace == crate::layers::DOCK && crate::touch_gestures::bottom_revealed(output, now) {
            from_overview.max(self.layer_alpha(namespace, output, now))
        } else {
            from_overview
        }
    }
}

fn overview_reopen_shown(
    at: f64,
    velocity: f64,
    held: bool,
    spring: Spring,
    now: Instant,
) -> Animated {
    if held {
        Animated::at(at)
    } else {
        Animated::landing(at, velocity, 1.0, spring, now)
    }
}

#[cfg(test)]
mod tests;
