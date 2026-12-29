use std::time::Instant;

use super::{output_area, placement::centered_on};
use crate::{
    animation::{Kind, Pose},
    geometry::{Logical, Point, Rectangle, Size},
    layers::{area_above_keys, usable_area, zones_leave},
    outputs::Output,
    render::{lamp::Lamp, snapshot::Reshaped},
    settings::{MinimizeEffect, TileGaps},
    state::State,
    tiling::{Fit, Tile},
    titlebar::Titlebar,
    window::{PendingReshape, Window, WindowId, center},
};

impl State {
    pub fn move_to(&mut self, id: WindowId, location: Point<i32, Logical>) {
        if let Some(window) = self.shell.window_mut(id) {
            window.location = location;
            window.resize_anchor = None;
            window.resize_ended = None;
        }
        if self
            .shell
            .snap_layouts
            .as_ref()
            .is_some_and(|layouts| layouts.window == id)
        {
            self.let_snap_layouts_go();
        }
    }

    /// Asks the client for a frame of this size, titlebar included, held within
    /// what it allows. A window filling an output takes it once put back.
    pub fn resize(&mut self, id: WindowId, size: Size<i32, Logical>) {
        self.resize_to(id, size, true);
    }

    pub(crate) fn resize_later(&mut self, id: WindowId, size: Size<i32, Logical>) {
        self.resize_to(id, size, false);
    }

    fn resize_to(&mut self, id: WindowId, size: Size<i32, Logical>, configure: bool) {
        let narrowest = Titlebar::minimum_width(&self.shell.desktop.look);
        if let Some(window) = self.shell.window_mut(id).filter(|window| window.fills()) {
            let titlebar = window.framed_titlebar_height();
            let taken = window.bounded_size((size.w, (size.h - titlebar).max(1)).into(), narrowest);
            let size = Size::from((taken.w, taken.h + titlebar));
            let area = window.filling().map(usable_area);
            match (&mut window.floating, area) {
                (Some(floating), _) => floating.size = size,
                (None, Some(area)) => {
                    window.floating = Some(Rectangle::new(centered_on(size, area), size));
                }
                (None, None) => {}
            }
            return;
        }
        if let Some(window) = self.shell.window_mut(id).filter(|window| !window.fitted()) {
            window.floating = None;
        }
        if let Some(window) = self.shell.window_mut(id) {
            let size = window.bounded_size(
                (size.w, (size.h - window.titlebar_height()).max(1)).into(),
                narrowest,
            );
            window.ask_size(Some(size));
            if configure {
                window.resize_configure = false;
                window.configure();
            } else {
                window.resize_configure = true;
            }
        }
    }

    pub(crate) fn docked(&self, id: WindowId) -> Option<Pose> {
        let window = self.shell.window(id)?;
        let rest = window.rest_pose();
        if window.fullscreen() {
            return Some(Pose { alpha: 0.0, ..rest });
        }
        if let Some(icon) = self.icon_box(window) {
            return Some(rest.iconified(icon));
        }
        let output = self.output_at(center(window.frame()))?;
        Some(rest.docked(output_area(&output)))
    }

    pub(super) fn unminimize(&mut self, id: WindowId) {
        let root = self.modal_root(id);
        let members = self.modal_family(root);
        let mut restored = false;
        for member in members {
            restored |= self.unminimize_one(member);
        }
        if restored {
            self.tidy_workspaces();
        }
    }

    fn unminimize_one(&mut self, id: WindowId) -> bool {
        self.forget_hidden_window(id);
        if !self.shell.window(id).is_some_and(|window| window.minimized) {
            return false;
        }
        if self.turn_back(id) {
            if let Some(window) = self.shell.window_mut(id) {
                window.minimized = false;
                window.minimize_front = false;
                window.sync_x11_hidden();
            }
            return true;
        }
        let now = Instant::now();
        let (from, rate, lamp) = match self.shell.window(id) {
            Some(window) if window.motion.is_some() => (
                Some(window.pose(now)),
                window
                    .motion
                    .map(|going| going.rate(now, window.target_pose())),
                None,
            ),
            _ => (self.docked(id), None, self.lamp(id)),
        };
        let kind = if lamp.is_some() {
            Kind::Unbend
        } else {
            Kind::Restore
        };
        let motion = from
            .and_then(|from| self.shell.motion_at(kind, from, None, now))
            .map(|motion| match rate {
                Some(rate) => motion.without_detach(now).carrying(rate, now),
                None => motion,
            });
        if let Some(window) = self.shell.window_mut(id) {
            window.minimized = false;
            window.minimize_front = false;
            window.sync_x11_hidden();
            window.lamp = lamp.filter(|_| motion.is_some());
            window.set_out(motion.as_ref());
        }
        true
    }

    fn lamp(&mut self, id: WindowId) -> Option<Lamp> {
        let animations = self.shell.desktop.animations;
        if !animations.enabled
            || animations.reduced
            || animations.minimize != MinimizeEffect::MagicLamp
        {
            return None;
        }
        let window = self.shell.window(id)?;
        let icon = self.icon_box(window)?;
        let now = Instant::now();
        let busy = window.motion.is_some_and(|motion| !motion.done(now));
        if busy || window.fullscreen() || !Lamp::bends_into(window.frame(), icon) {
            return None;
        }
        let target = window.rest_pose().iconified(icon).frame;
        let snapshot = self
            .backend
            .gpu_mut()
            .glazed_snapshot(&mut self.shell, id)?;
        Some(Lamp::new(snapshot, target))
    }

    fn turn_back(&mut self, id: WindowId) -> bool {
        let Some(window) = self.shell.window_mut(id) else {
            return false;
        };
        let here = window.rest_pose();
        window.lamp.is_some()
            && window
                .motion
                .as_mut()
                .is_some_and(|motion| motion.turn_back(here, Instant::now()))
    }

    pub fn set_minimized(&mut self, id: WindowId, minimized: bool) {
        if !minimized {
            self.unminimize(id);
            return;
        }
        let root = self.modal_root(id);
        let members = self.modal_family(root);
        let mut minimized_any = false;
        let mut focused_member = None;
        for &member in members.iter().rev() {
            if self.minimize_one(member) {
                minimized_any = true;
                if self.focused() == Some(member) {
                    focused_member = Some(member);
                }
            }
        }
        if !minimized_any {
            return;
        }
        if let Some(focused) = focused_member {
            for member in members {
                if let Some(window) = self.shell.window_mut(member)
                    && window.minimized
                    && window.motion.is_some()
                {
                    window.minimize_front = true;
                }
            }
            self.set_activated(focused, false);
            self.focus_front();
        }
        self.tidy_workspaces();
    }

    fn minimize_one(&mut self, id: WindowId) -> bool {
        let Some(window) = self.shell.window(id) else {
            return false;
        };
        if !window.mapped || window.minimized {
            return false;
        }
        self.cancel_window_grabs(id);
        let Some(window) = self.shell.window(id) else {
            return false;
        };
        let surface = window.wl_surface().clone();
        self.dismiss_popups_of(&surface);
        let Some(window) = self.shell.window(id) else {
            return false;
        };
        let now = Instant::now();
        let (from, rate) = (
            window.drawn().then(|| window.pose(now)),
            window
                .motion
                .map(|going| going.rate(now, window.target_pose())),
        );
        self.take_preview(id);
        if !self.turn_back(id) {
            let lamp = from.and_then(|_| self.lamp(id));
            let kind = if lamp.is_some() {
                Kind::Bend
            } else {
                Kind::Minimize
            };
            let motion = from
                .zip(self.docked(id))
                .and_then(|(from, to)| self.shell.motion_at(kind, from, Some(to), now))
                .map(|motion| match rate {
                    Some(rate) => motion.without_detach(now).carrying(rate, now),
                    None => motion,
                });
            if let Some(window) = self.shell.window_mut(id) {
                window.lamp = lamp.filter(|_| motion.is_some());
                window.set_out(motion.as_ref());
            }
        }
        let Some(window) = self.shell.window_mut(id) else {
            return false;
        };
        window.minimized = true;
        window.minimize_front = false;
        window.sync_x11_hidden();
        self.overview_forget(id);
        self.shell.focus_order.retain(|&other| other != id);
        self.shell.focus_order.push(id);
        true
    }

    pub(crate) fn reshape(&mut self, id: WindowId) {
        let Some(window) = self.shell.window(id).filter(|window| window.drawn()) else {
            return;
        };
        if window.pending_reshape.is_some() && window.reshape_from.is_some() {
            return;
        }
        let now = Instant::now();
        let from = window.pose(now);
        let rate = window
            .motion
            .map(|going| going.rate(now, window.target_pose()));
        let pending = PendingReshape {
            location: window.location,
            fit: window.fit.clone(),
            fullscreen_on: window.fullscreen_on.clone(),
            gapped: window.gapped,
            asked_size: window.asked_size(),
        };
        self.queue_reshape(id, from, rate, pending);
    }

    fn queue_reshape(
        &mut self,
        id: WindowId,
        from: Pose,
        rate: Option<[f64; 4]>,
        pending: PendingReshape,
    ) {
        let now = Instant::now();
        let animated = self
            .shell
            .motion_at(Kind::Reshape, from, None, now)
            .is_some();
        if let Some(window) = self.shell.window_mut(id) {
            window.set_out(None);
            // Played once the client draws at the new size, so what grows
            // is that, never its old picture stretched.
            window.reshape_from = animated.then_some((from, now));
            window.reshaped = None;
            window.pending_reshape = animated.then_some(pending);
        }
        self.shell
            .set_reshape_rate(id, animated.then_some(rate).flatten());
    }

    fn cancel_noop_reshape(&mut self, id: WindowId) {
        let noop = self.shell.reshape_rate(id).is_none()
            && self.shell.window(id).is_some_and(|window| {
                window
                    .reshape_from
                    .is_some_and(|(from, _)| window.target_pose() == from)
            });
        if noop {
            if let Some(window) = self.shell.window_mut(id) {
                window.pending_reshape = None;
                window.reshape_from = None;
                window.reshaped = None;
            }
            self.shell.take_reshape_rate(id);
        }
    }

    pub(crate) fn take_pending_reshape(&mut self, id: WindowId) {
        let Some(pending) = self
            .shell
            .window_mut(id)
            .and_then(|window| window.pending_reshape.take())
        else {
            return;
        };
        let Some(window) = self.shell.window_mut(id) else {
            return;
        };
        let current = PendingReshape {
            location: std::mem::replace(&mut window.location, pending.location),
            fit: std::mem::replace(&mut window.fit, pending.fit),
            fullscreen_on: std::mem::replace(&mut window.fullscreen_on, pending.fullscreen_on),
            gapped: std::mem::replace(&mut window.gapped, pending.gapped),
            asked_size: window.asked_size(),
        };
        window.ask_size(pending.asked_size);
        let snapshot = self.backend.gpu_mut().snapshot(&mut self.shell, id);
        if let Some(window) = self.shell.window_mut(id) {
            window.location = current.location;
            window.fit = current.fit;
            window.fullscreen_on = current.fullscreen_on;
            window.gapped = current.gapped;
            window.ask_size(current.asked_size);
            window.reshaped = snapshot.map(Reshaped::new);
        }
    }

    pub(crate) fn take_pending_reshapes(&mut self) {
        if !self
            .shell
            .windows
            .iter()
            .any(|window| window.pending_reshape.is_some())
        {
            return;
        }
        let ids: Vec<WindowId> = self
            .shell
            .windows
            .iter()
            .filter(|window| window.pending_reshape.is_some())
            .map(|window| window.id)
            .collect();
        for id in ids {
            self.take_pending_reshape(id);
        }
    }

    fn fitted_frame_size(&self, output: &Output, tile: Tile, gaps: TileGaps) -> Size<i32, Logical> {
        let area = tile.area(usable_area(output), gaps);
        let gapped = gaps != TileGaps::default();
        let width = self
            .shell
            .desktop
            .look
            .border
            .filter(|_| gapped)
            .map_or(0, |border| border.width);
        Size::from((
            (area.size.w - 2 * width).max(1),
            (area.size.h - 2 * width).max(1),
        ))
    }

    pub(crate) fn can_tile_window(&self, window: &Window, output: &Output, tile: Tile) -> bool {
        if self.is_attached_modal(window) {
            return false;
        }
        let gaps = self.shell.desktop.behaviour.tile_gaps;
        window.can_tile(self.fitted_frame_size(output, tile, gaps))
    }

    pub(crate) fn can_maximize_window(&self, window: &Window, output: Option<&Output>) -> bool {
        if self.is_attached_modal(window) {
            return false;
        }
        let behaviour = &self.shell.desktop.behaviour;
        let gaps = if behaviour.edge_tiling {
            behaviour.tile_gaps
        } else {
            TileGaps::default()
        };
        let work_area = output
            .cloned()
            .or_else(|| self.home_output(window))
            .map(|output| self.fitted_frame_size(&output, Tile::FULL, gaps));
        window.can_maximize(work_area)
    }

    pub(crate) fn update_window_bounds(&mut self, id: WindowId) -> bool {
        let Some(window) = self.shell.window(id) else {
            return false;
        };
        let Some(toplevel) = window.toplevel().cloned() else {
            return false;
        };
        let Some(output) = self.home_output(window) else {
            return false;
        };
        let area = zones_leave(&output).size;
        let titlebar = window.titlebar_height();
        let bounds = Some(Size::from((area.w.max(0), (area.h - titlebar).max(0))));
        toplevel.with_asked(|state| {
            let changed = state.bounds != bounds;
            state.bounds = bounds;
            changed
        })
    }

    pub(crate) fn sync_window_bounds(&mut self, id: WindowId) {
        if self.update_window_bounds(id)
            && let Some(window) = self.shell.window(id).filter(|window| window.configured())
        {
            window.configure();
        }
    }

    pub(crate) fn sync_window_capabilities(&mut self, id: WindowId) -> bool {
        let Some(no_maximize) = self
            .shell
            .window(id)
            .map(|window| !self.can_maximize_window(window, None))
        else {
            return false;
        };
        let Some(window) = self.shell.window_mut(id) else {
            return false;
        };
        let changed = window.no_maximize != no_maximize;
        window.no_maximize = no_maximize;
        if let Some(toplevel) = window.toplevel() {
            toplevel.with_asked(|state| state.no_maximize = no_maximize);
        }
        changed
    }

    /// Maximizes a window over the output it is on, or puts it back: in
    /// the tile it was maximized from, else floating.
    pub fn set_maximized(&mut self, id: WindowId, maximized: bool) {
        let Some(window) = self.shell.window(id) else {
            return;
        };
        if maximized && !self.can_maximize_window(window, None) {
            if window.configured() {
                window.configure_anyway();
            }
            return;
        }
        let fit = match (&window.fit, maximized) {
            (Fit::Maximized { .. }, true) | (Fit::Floating | Fit::Tiled { .. }, false) => {
                window.fit.clone()
            }
            (Fit::Tiled { output, tile }, true) => Fit::Maximized {
                output: output.clone(),
                from: Some(*tile),
            },
            (Fit::Floating, true) => {
                let Some(output) = self.home_output(window) else {
                    return;
                };
                Fit::Maximized { output, from: None }
            }
            (Fit::Maximized { output, from }, false) => match from {
                Some(tile) => Fit::Tiled {
                    output: output.clone(),
                    tile: self.tile_beside(id, output, *tile),
                },
                None => Fit::Floating,
            },
        };
        let fullscreen = window.fullscreen_on.clone();
        self.arrange(id, fit, fullscreen);
    }

    pub(crate) fn home_output(&self, window: &Window) -> Option<Output> {
        if let Some(output) = window.filling() {
            return Some(output.clone());
        }
        let point = if window.mapped {
            center(window.frame())
        } else {
            self.shell.pointer
        };
        self.output_at(point)
    }

    pub(crate) fn tile(&mut self, id: WindowId, output: &Output, tile: Tile) {
        let Some(window) = self.shell.window(id) else {
            return;
        };
        if !self.can_tile_window(window, output, tile) {
            return;
        }
        let fit = Fit::Tiled {
            output: output.clone(),
            tile,
        };
        self.arrange(id, fit, None);
    }

    pub(crate) fn float(&mut self, id: WindowId) {
        self.arrange(id, Fit::Floating, None);
    }

    pub(crate) fn keep_tiles(&mut self, ids: &[WindowId]) {
        let gaps = self.shell.desktop.behaviour.tile_gaps;
        let border = self.shell.desktop.look.border;
        for &id in ids {
            let Some(window) = self.shell.window_mut(id) else {
                continue;
            };
            let width = window.border_width(border);
            let asked = window.asked_frame();
            let asked = Rectangle::new(
                asked.loc - Point::from((width, width)),
                asked.size + Size::from((2 * width, 2 * width)),
            );
            if let Fit::Tiled { output, tile } = &mut window.fit {
                *tile = Tile::at(asked, usable_area(output), gaps);
            }
        }
    }

    pub(crate) fn retile(&mut self) {
        let fitted: Vec<WindowId> = self
            .shell
            .windows
            .iter()
            .filter(|window| window.fitted())
            .map(|window| window.id)
            .collect();
        for id in fitted {
            self.refit(id);
        }
    }

    pub fn set_fullscreen(&mut self, id: WindowId, fullscreen: bool) {
        self.set_fullscreen_on(id, fullscreen, None);
    }

    pub(crate) fn set_fullscreen_on(
        &mut self,
        id: WindowId,
        fullscreen: bool,
        on: Option<&Output>,
    ) {
        let Some(window) = self.shell.window(id) else {
            return;
        };
        if fullscreen && self.is_attached_modal(window) {
            if window.configured() {
                window.configure_anyway();
            }
            return;
        }
        let output = if fullscreen {
            let Some(output) = on.cloned().or_else(|| self.home_output(window)) else {
                return;
            };
            Some(output)
        } else {
            None
        };
        // Back in its tile, it takes the room the tiles beside it leave by
        // now.
        let fit = match &window.fit {
            Fit::Tiled { output: on, tile } if window.fullscreen() && !fullscreen => Fit::Tiled {
                output: on.clone(),
                tile: self.tile_beside(id, on, *tile),
            },
            fit => fit.clone(),
        };
        self.arrange(id, fit, output);
    }

    pub(crate) fn arrange(&mut self, id: WindowId, fit: Fit, fullscreen: Option<Output>) {
        let Some(window) = self.shell.window(id) else {
            return;
        };
        if window.fit == fit && window.fullscreen_on == fullscreen {
            if window.configured() {
                window.configure_anyway();
            }
            return;
        }
        // Taken before fullscreen hides the titlebar the frame counts; by
        // the size it was last given, which its client may not have taken
        // yet, as it may not have taken the one before.
        let floating = (window.mapped && !window.fitted()).then(|| {
            let size = window
                .floating
                .map_or_else(|| window.target_frame().size, |floating| floating.size);
            Rectangle::new(window.location, size)
        });
        self.reshape(id);
        let Some(window) = self.shell.window_mut(id) else {
            return;
        };
        let fullscreen_changed = window.fullscreen_on != fullscreen;
        if floating.is_some() {
            window.floating = floating;
        }
        window.fit = fit;
        window.fullscreen_on = fullscreen;
        self.lay(id);
        self.cancel_noop_reshape(id);
        if self
            .shell
            .snap_layouts
            .as_ref()
            .is_some_and(|layouts| layouts.window == id)
        {
            self.let_snap_layouts_go();
        }
        if fullscreen_changed {
            self.tty_refresh_policy();
        }
    }

    fn lay(&mut self, id: WindowId) {
        let behaviour = &self.shell.desktop.behaviour;
        let gaps = behaviour.tile_gaps;
        // Maximized windows touch the edges unless tiles keep room.
        let maximized_gaps = if behaviour.edge_tiling {
            gaps
        } else {
            TileGaps::default()
        };
        let border = self.shell.desktop.look.border;
        let made_up = self.made_up_floating(id);
        let Some(window) = self.shell.window_mut(id) else {
            return;
        };
        let gaps = if window.maximized() {
            maximized_gaps
        } else {
            gaps
        };
        window.gapped = window.fit != Fit::Floating && gaps != TileGaps::default();
        window.tell_states();
        // Its border fits its place, around it.
        let width = window.border_width(border);
        let area = match &window.fullscreen_on {
            Some(output) => Some(area_above_keys(output)),
            None => window.fit.area(gaps).map(|area| {
                Rectangle::new(
                    area.loc + Point::from((width, width)),
                    Size::from((
                        (area.size.w - 2 * width).max(1),
                        (area.size.h - 2 * width).max(1),
                    )),
                )
            }),
        };
        let (location, size) = match (area, window.floating.or(made_up)) {
            (Some(area), _) => (area.loc, Some(area.size)),
            (None, Some(floating)) => (floating.loc, Some(floating.size)),
            // Put back before it opened: its client picks its size.
            (None, None) => (window.location, None),
        };
        window.location = location;
        window.resize_anchor = None;
        window.resize_ended = None;
        window.resize_configure = false;
        let titlebar = window.titlebar_height();
        let size = size.map(|size| Size::from((size.w.max(1), (size.h - titlebar).max(1))));
        window.ask_size(size);
        // Before its first configure, which carries all of this.
        let configured = window.configured();
        if configured {
            self.prefer_window_buffers(id);
            if let Some(window) = self.shell.window(id) {
                window.configure();
            }
        }
    }

    fn made_up_floating(&self, id: WindowId) -> Option<Rectangle<i32, Logical>> {
        let window = self
            .shell
            .window(id)
            .filter(|window| window.mapped && window.floating.is_none())?;
        let area = usable_area(&self.home_output(window)?);
        let titlebar = window.framed_titlebar_height();
        let raw = Size::from((
            (area.size.w * 2 / 3).max(1),
            (area.size.h * 2 / 3 - titlebar).max(1),
        ));
        let content = window.within_limits(raw);
        let size = Size::from((content.w.max(1), content.h.max(1) + titlebar));
        let at = self
            .ruled_position(id)
            .map_or_else(|| centered_on(size, area), |position| area.loc + position);
        Some(Rectangle::new(at, size))
    }

    pub(crate) fn refit_when_drawn(&mut self, id: WindowId) {
        let now = Instant::now();
        let Some(window) = self.shell.window(id).filter(|window| window.fitted()) else {
            return;
        };
        if window.resizing() {
            return;
        }
        let shown = window.pose(now);
        self.lay(id);
        if let Some(window) = self.shell.window_mut(id) {
            window.motion = None;
            window.reshape_from = None;
            window.reshaped = None;
            window.resized = None;
            window.pending_reshape = None;
            window.until_drawn = (!window.drawn_as_asked()).then_some((shown, now));
        }
        self.shell.take_reshape_rate(id);
    }

    pub(crate) fn refit(&mut self, id: WindowId) {
        let Some(window) = self.shell.window(id).filter(|window| window.fitted()) else {
            return;
        };
        if window.resizing() {
            return;
        }
        let before = window.target_frame();
        let now = Instant::now();
        let capture = (window.drawn() && window.pending_reshape.is_none()).then(|| {
            (
                window.pose(now),
                window
                    .motion
                    .map(|going| going.rate(now, window.target_pose())),
                PendingReshape {
                    location: window.location,
                    fit: window.fit.clone(),
                    fullscreen_on: window.fullscreen_on.clone(),
                    gapped: window.gapped,
                    asked_size: window.asked_size(),
                },
            )
        });
        self.lay(id);
        if self.shell.window(id).map(Window::target_frame) != Some(before)
            && let Some((from, rate, pending)) = capture
        {
            self.queue_reshape(id, from, rate, pending);
        }
        self.cancel_noop_reshape(id);
    }
}

#[cfg(test)]
mod tests;
