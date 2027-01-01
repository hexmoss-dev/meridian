//! Window management: where windows go, which has the keyboard, and what
//! they fill.

mod focus;
mod layout;
mod placement;
mod resize;

use std::time::Instant;

use wayland_server::{Resource, protocol::wl_surface::WlSurface};

pub(crate) use self::resize::PendingSelfResize;

#[cfg(test)]
use self::focus::signal_kill;
#[cfg(test)]
use self::placement::{CASCADE, cascade_position};
use self::placement::{centered_on, fitted_in, room_for};
use crate::{
    animation::{Animated, Kind, Pose},
    compositor::{
        BufferAssignment, SurfaceAttributes, add_destruction_hook, add_pre_commit_hook, with_states,
    },
    control::WindowChange,
    geometry::{Logical, Point, Rectangle, Size},
    layers::zones_leave,
    outputs::Output,
    render::SurfaceHit,
    scene,
    settings::WindowButton,
    state::{Closing, State},
    titlebar::Titlebar,
    window::{Anchor, Opened, Window, WindowId},
    workspaces::SCRATCHPAD,
};

/// Where an output sits in the layout, and how much of it: its mode, turned
/// and scaled.
pub fn output_area(output: &Output) -> Rectangle<i32, Logical> {
    Rectangle::new(output.current_location(), output.logical_size())
}

impl State {
    pub(crate) fn add_window(&mut self, toplevel: crate::xdg::Toplevel) {
        let id = self.shell.next_window_id();
        Self::watch_window(id, toplevel.wl_surface());
        let workspace = self.ordinary_workspace();
        let prompt = toplevel
            .wl_surface()
            .client()
            .is_some_and(|client| self.is_prompt(&client));
        let mut window = Window::new(id, toplevel, workspace);
        window.prompt = prompt;
        window.corner_scale = self.shell.desktop.look.corner_scale;
        self.shell.windows.push(window);
        self.sync_window_refresh_cap(id);
    }

    pub(crate) fn watch_window(id: WindowId, surface: &WlSurface) {
        // Once a commit takes the buffer away, what the window showed is
        // gone: it is drawn for the way out before.
        add_pre_commit_hook(surface, move |state, surface| {
            let unmapping = with_states(surface, |states| {
                matches!(
                    states
                        .cached_state
                        .get::<SurfaceAttributes>()
                        .pending()
                        .buffer,
                    Some(BufferAssignment::Removed)
                )
            });
            if unmapping {
                state.play_closing(id);
            }
        });
        // A client that quits takes its surfaces with it; what they showed
        // stays with them, to draw the way out with.
        add_destruction_hook(surface, |state, surface| {
            state.remove_window(surface);
        });
    }

    fn play_closing(&mut self, id: WindowId) {
        let Some(window) = self.shell.window(id) else {
            return;
        };
        if !self.shell.desktop.animations.enabled
            || !window.drawn()
            || !self.shell.workspaces.shows(window)
        {
            return;
        }
        let now = Instant::now();
        // Where it shows: spread out in the overview, when it is.
        let shown = window.pose(now);
        let overview = self
            .shell
            .overview
            .as_ref()
            .filter(|overview| overview.active);
        let from = overview
            .and_then(|overview| overview.pose(id, now, shown))
            .unwrap_or(shown);
        // Its card thrown away goes on its way as it fades.
        let down = overview
            .and_then(|overview| overview.thrown_left(window.workspace, now))
            .unwrap_or(0.0);
        let rate = window
            .motion
            .map(|going| going.rate(now, window.target_pose()));
        let under = self
            .shell
            .windows
            .iter()
            .skip_while(|window| window.id != id)
            .skip(1)
            .find(|window| window.drawn())
            .map(|window| window.id);
        let kept_out = self.shell.kept_out().contains(&id);
        let Some(snapshot) = self.backend.gpu_mut().snapshot(&mut self.shell, id) else {
            return;
        };
        let style = self.shell.desktop.animations.effective_style();
        let (kind, to) = if down.abs() > 1e-3 {
            let mut to = Pose { alpha: 0.0, ..from };
            to.frame.loc.y += down;
            (Kind::Fade, to)
        } else {
            (Kind::Close, from.closed(style))
        };
        if let Some(motion) = self.shell.motion(kind, from, Some(to)) {
            self.shell.closing.push(Closing {
                window: Some(id),
                snapshot,
                motion: rate.map_or(motion, |rate| motion.carrying(rate, now)),
                under,
                kept_out,
            });
        }
    }

    pub(crate) fn play_exit_snapshot(
        &mut self,
        id: WindowId,
        exclude: &[WindowId],
        kind: Kind,
        target_pose: impl FnOnce(Pose) -> Pose,
        now: Instant,
    ) {
        if !self.shell.desktop.animations.enabled {
            return;
        }
        let Some(window) = self
            .shell
            .window(id)
            .filter(|window| window.drawn() && self.shell.shows(window))
        else {
            return;
        };
        let from = window.pose(now);
        let rate = window
            .motion
            .map(|going| going.rate(now, window.target_pose()));
        let under = self
            .shell
            .windows
            .iter()
            .skip_while(|window| window.id != id)
            .skip(1)
            .find(|window| {
                !exclude.contains(&window.id) && window.drawn() && self.shell.shows(window)
            })
            .map(|window| window.id);
        let kept_out = self.shell.kept_out().contains(&id);
        let Some(snapshot) = self.backend.gpu_mut().snapshot(&mut self.shell, id) else {
            return;
        };
        let to = target_pose(from);
        if let Some(motion) = self.shell.motion_at(kind, from, Some(to), now) {
            self.shell
                .closing
                .retain(|closing| closing.window != Some(id));
            self.shell.closing.push(Closing {
                window: Some(id),
                snapshot,
                motion: rate.map_or(motion, |rate| motion.carrying(rate, now)),
                under,
                kept_out,
            });
        }
    }

    pub(crate) fn remove_window(&mut self, surface: &WlSurface) {
        self.clear_text_loupe_for(surface);
        let Some(id) = self
            .shell
            .window_by_surface(surface)
            .map(|window| window.id)
        else {
            return;
        };
        self.remember_window_size(id);
        self.play_closing(id);
        let Some(index) = self.shell.windows.iter().position(|window| window.id == id) else {
            return;
        };
        let was_focused = self.focused() == Some(id);
        if self.shell.windows[index].mapped {
            self.notify(WindowChange::Close, id);
        }
        let terminal = self.give_terminal_back(id);
        self.forget_hidden_window(id);
        let Some(index) = self.shell.windows.iter().position(|window| window.id == id) else {
            return;
        };
        let window = self.shell.windows.remove(index);
        self.cancel_window_grabs(id);
        self.shell
            .leaving
            .retain(|leaving| leaving.over != Some(id));
        self.overview_forget(id);
        self.switcher_forget(id);
        self.shell.focus_order.retain(|&id| id != window.id);
        let stream_changed = self.stream_surface_unmapped(surface);
        if was_focused {
            self.focus_back(terminal);
        }
        self.hide_empty_scratchpad();
        self.tidy_workspaces();
        if let Some(output) = stream_changed {
            self.after_active_workspace_changed(&[output]);
        }
        self.tty_refresh_policy();
    }

    pub(crate) fn toplevel_committed(
        &mut self,
        root: &WlSurface,
        self_resize: Option<PendingSelfResize>,
    ) {
        let Some(window) = self
            .shell
            .windows
            .iter_mut()
            .find(|window| window.wl_surface() == root)
        else {
            return;
        };
        let id = window.id;
        let was_mapped = window.mapped;
        let configured = window.configured();
        let has_buffer = scene::is_mapped(root);
        // Unmap before `surfaces_committed` clears the pre-unmap geometry.
        if was_mapped && (!configured || !has_buffer) {
            self.unmap_committed(id);
            return;
        }
        window.surfaces_committed();
        if let Some(window) = self.shell.window_mut(id) {
            window.commits += 1;
            window.committed = Instant::now();
            if was_mapped {
                window.remember_mapped_identity();
            }
        }
        // A commit taking a window's buffer away takes it back to how it was
        // made; the commit after it opens it again.
        if !configured {
            self.open(id);
            return;
        }
        self.forget_floating(id);
        if let Some(window) = self
            .shell
            .window_mut(id)
            .filter(|window| window.drawn_as_asked())
        {
            window.until_drawn = None;
        }
        if self.shell.window(id).is_some_and(Window::drawn_as_asked) {
            self.shell.play_held_reshape(id);
        }
        self.keep_resize_anchor(id);
        let compositor_asked_size = self
            .shell
            .window(id)
            .is_some_and(|window| window.asked_size() == Some(window.geometry().size));
        self.clear_stale_asked_size(id);
        let capabilities_changed = self.sync_window_capabilities(id);
        // Glass a window takes on after it opened gives it its own shape.
        if let Some(window) = self
            .shell
            .window(id)
            .filter(|window| window.tell_states() || capabilities_changed)
        {
            window.configure();
        }
        self.keep_opened(id);
        self.overview_sync();
        match (was_mapped, has_buffer) {
            (false, true) => self.map(id),
            (true, true) if !compositor_asked_size => {
                if let Some(pending) = self_resize {
                    self.finish_self_resize(pending);
                }
            }
            _ => {}
        }
        let (in_front, tearing) =
            self.shell
                .outputs
                .iter()
                .fold((false, false), |(front, tearing), output| {
                    let covers = self
                        .shell
                        .covering_in_front(output)
                        .is_some_and(|window| window.id == id);
                    (
                        front || covers,
                        tearing || (covers && self.shell.tearing(output)),
                    )
                });
        // Under VRR or tearing a frame shows as soon as it is drawn, so a
        // commit is drawn immediately instead of waiting for the frame clock grid.
        let following = self
            .shell
            .window(id)
            .and_then(|window| self.home_of(window))
            .is_some_and(|output| self.follows_refresh(&output));
        if should_frame_early_on_commit(in_front, tearing, following) {
            self.frame_early(false);
        }
    }

    fn unmap_committed(&mut self, id: WindowId) {
        if let Some(window) = self.shell.window_mut(id) {
            window.commits += 1;
            window.committed = Instant::now();
        }
        self.unmap(id);
        if let Some(window) = self.shell.window_mut(id) {
            window.surfaces_committed();
        }
    }

    fn clear_stale_asked_size(&mut self, id: WindowId) {
        if let Some(window) = self.shell.window(id).filter(|window| {
            window.toplevel().is_some()
                && !window.fitted()
                && !window.resizing()
                && !window.resize_configure
                && window.resize_anchor.is_none()
                && window.until_drawn.is_none()
                && window.pending_reshape.is_none()
                && window.caught_up()
                && window
                    .asked_size()
                    .is_some_and(|asked| asked != window.geometry().size)
        }) {
            window.ask_size(None);
        }
    }

    pub(crate) fn open(&mut self, id: WindowId) {
        self.apply_titlebar_rule(id);
        if self
            .shell
            .window(id)
            .is_some_and(|window| window.maximized() && !self.can_maximize_window(window, None))
        {
            self.set_maximized(id, false);
        }
        let in_place_of = self.terminal_to_swallow(id);
        if let Some(window) = self.shell.window_mut(id) {
            window.in_place_of = in_place_of;
        }
        // Before its first buffer, so that it draws maximized from the
        // start; one taking a terminal's place takes it as it lies.
        if in_place_of.is_none() {
            self.maximize_as_opening(id);
        }
        let (titlebar, fitted) = self.shell.window(id).map_or((0, false), |window| {
            (window.titlebar_height(), window.fitted())
        });
        let size = in_place_of
            .and_then(|terminal| self.shell.window(terminal))
            .map(Window::frame)
            .map(|place| Size::from((place.size.w, place.size.h - titlebar)))
            .or_else(|| self.opening_size(id));
        // What a client picking its own size keeps within.
        let bounds = self
            .output_at(self.shell.pointer)
            .map(|output| zones_leave(&output).size - Size::from((0, titlebar)));
        self.sync_window_capabilities(id);
        let Some(window) = self.shell.window(id) else {
            return;
        };
        // Fitted to an output since before this, it was given the size
        // of its place there.
        if fitted {
            if self
                .shell
                .window(id)
                .is_some_and(|window| window.asked_size().is_none())
            {
                self.refit(id);
            }
        } else {
            window.ask_size(size);
        }
        let Some(window) = self.shell.window(id) else {
            return;
        };
        if let Some(toplevel) = window.toplevel() {
            toplevel.with_asked(|state| state.bounds = bounds);
        }
        window.tell_states();
        self.prefer_window_buffers(id);
        window.configure_anyway();
    }

    fn map_area(&self, id: WindowId) -> Option<Rectangle<i32, Logical>> {
        let window = self.shell.window(id)?;
        let covering_output = (window.bare() && !window.fitted())
            .then(|| self.output_matching(window.x11()?.last_configure()))
            .flatten();
        let output = covering_output.or_else(|| self.output_at(self.shell.pointer))?;
        Some(room_for(window, &output))
    }

    fn map(&mut self, id: WindowId) {
        let area = self.map_area(id);
        let parent = self.shell.window(id).and_then(|window| {
            let parent = self
                .shell
                .window_by_surface(&window.parent()?)
                .filter(|parent| parent.mapped)?;
            Some((
                self.place_over(window, parent),
                parent.workspace,
                parent.above,
                parent.sticky,
            ))
        });
        let over_parent = parent.map(|(over, ..)| over);
        let cascaded = area
            .filter(|_| parent.is_none() && self.shell.desktop.behaviour.cascade_windows)
            .and_then(|area| self.cascaded(id, area));
        let active = self.ordinary_workspace();
        let workspace_gone = self.workspace_removed_for(id);
        let Some(window) = self.shell.window_mut(id) else {
            return;
        };
        window.mapped = true;
        window.remember_mapped_identity();
        if workspace_gone {
            window.workspace = active;
        }
        let opening = !window.placed;
        let mut too_large = None;
        if !window.placed {
            window.placed = true;
            // A dialog goes with its parent, anything else where the user is.
            window.workspace = parent.map_or(active, |(_, workspace, ..)| workspace);
            if let Some((_, _, above, sticky)) = parent {
                window.above = above;
                window.sticky = sticky;
            }
            let filling = window.fitted();
            let size = fitted_in(window, area);
            too_large = (size != window.frame().size)
                .then(|| Size::from((size.w, size.h - window.titlebar_height())));
            window.location = match (over_parent, area) {
                // Over the output it was filled on before it opened.
                _ if filling => window.location,
                (Some(over), _) => over,
                (None, Some(area)) => cascaded.unwrap_or_else(|| centered_on(size, area)),
                (None, None) => Point::default(),
            };
            let at = window.location;
            window.opened = (!filling && over_parent.is_none() && area.is_some()).then(|| Opened {
                at,
                anchor: match cascaded {
                    Some(_) => Anchor::TopLeft(at),
                    None => Anchor::Middle(at + Point::from((size.w / 2, size.h / 2))),
                },
            });
        }
        if let Some(size) = too_large {
            self.ask_size(id, size);
        }
        if opening {
            self.float_as_opened(id);
        }
        let stream = self.place_stream(id);
        let background = (opening && parent.is_none() && !stream)
            .then(|| self.take_autostart_on_map(id))
            .flatten();
        if parent.is_none() && !stream {
            if opening {
                self.place_opening_toplevel(id, background.is_some());
            }
            self.shell.find_covering();
        }
        // A window made for a drag opens under the pointer.
        if opening {
            self.carry_window();
        }
        if opening && background.is_none() && !stream && self.carried_window() != Some(id) {
            self.start_appear_motion(id);
        }
        if let Some(mode) = background {
            self.map_in_background(id, mode);
            return;
        }
        self.complete_startup_launch_on_map(id, Instant::now());
        self.shell.focus_order.insert(0, id);
        self.notify(WindowChange::Open, id);
        self.focus_mapped(id, opening, stream);
        self.tidy_workspaces();
    }

    fn start_appear_motion(&mut self, id: WindowId) {
        let style = self.shell.desktop.animations.effective_style();
        let appearing = self
            .shell
            .window(id)
            .filter(|window| {
                window.in_place_of.is_none()
                    && !window.fullscreen()
                    && !window.swallowed
                    && self.shell.workspaces.shows(window)
            })
            .and_then(|window| {
                let here = window.target_pose();
                self.shell.motion(Kind::Appear, here.closed(style), None)
            });
        if let Some(window) = self.shell.window_mut(id) {
            window.set_out(appearing.as_ref());
        }
    }

    fn place_opening_toplevel(&mut self, id: WindowId, background: bool) {
        self.apply_window_rule(id);
        self.follow_display(id);
        self.keep_picture_in_picture(id);
        if background {
            if let Some(window) = self.shell.window_mut(id) {
                window.in_place_of = None;
            }
        } else {
            self.swallow_terminal(id);
        }
    }
    fn map_in_background(&mut self, id: WindowId, mode: meridian_desktop::StartupWindowMode) {
        let hidden = mode == meridian_desktop::StartupWindowMode::Hidden;
        self.take_preview(id);
        if let Some(window) = self.shell.window_mut(id) {
            window.minimized = true;
            window.tray_hidden = hidden;
            window.sync_x11_hidden();
        }
        self.shell.find_covering();
        self.shell.focus_order.retain(|&other| other != id);
        self.shell.focus_order.push(id);
        self.notify(WindowChange::Open, id);
        self.tidy_workspaces();
    }

    fn workspace_removed_for(&self, id: WindowId) -> bool {
        self.shell.window(id).is_some_and(|window| {
            window.placed
                && window.workspace != SCRATCHPAD
                && (self.shell.workspaces.row_of(window.workspace).is_none()
                    || self.shell.workspaces.is_stream(window.workspace))
        })
    }

    fn focus_mapped(&mut self, id: WindowId, opening: bool, stream: bool) {
        let here = self
            .shell
            .window(id)
            .is_some_and(|window| self.shell.workspaces.shows(window));
        if stream && let Some(window) = self.shell.window(id) {
            let workspace = window.workspace;
            self.switch_to_workspace(workspace);
        } else if here {
            self.close_overview(None);
            self.focus(Some(id));
        } else if !opening && self.take_layer_grant(id) {
            self.activate_window(id);
        }
    }

    pub(crate) fn cancel_window_grabs(&mut self, id: WindowId) {
        self.shell
            .snapping
            .take_if(|snapping| snapping.window == id);
        if self
            .shell
            .snap_layouts
            .as_ref()
            .is_some_and(|layouts| layouts.window == id)
        {
            self.let_snap_layouts_go();
        }
        self.pointer
            .pressed_button
            .take_if(|(window, _)| *window == id);
        self.cancel_pointer_window_grab(id);
        self.cancel_touch_window_grab(id);
    }

    fn unmap(&mut self, id: WindowId) {
        self.remember_window_size(id);
        if let Some(surface) = self
            .shell
            .window(id)
            .map(|window| window.wl_surface().clone())
        {
            self.clear_text_loupe_for(&surface);
        }
        self.notify(WindowChange::Close, id);
        let was_focused = self.focused() == Some(id);
        let terminal = self.give_terminal_back(id);
        if let Some(window) = self.shell.window_mut(id) {
            window.mapped = false;
            window.clear_mapped_identity();
            window.minimized = false;
            window.tray_hidden = false;
            window.aside = false;
            window.covering = None;
            // Taken up again from the start once it maps again.
            window.activated = false;
            window.in_use = Animated::at(0.0);
            window.motion = None;
            window.held = None;
            window.lamp = None;
            window.reshaped = None;
            window.until_drawn = None;
            window.reshape_from = None;
            window.opened = None;
            window.pending_reshape = None;
            window.resized = None;
            window.resize_anchor = None;
            window.resize_ended = None;
            window.resize_configure = false;
            window.orphaned = false;
        }
        self.shell.find_covering();
        self.cancel_window_grabs(id);
        self.forget_hidden_window(id);
        self.overview_forget(id);
        self.switcher_forget(id);
        self.shell.focus_order.retain(|&other| other != id);
        let stream_changed = self.stream_window_unmapped(id);
        if was_focused {
            self.focus_back(terminal);
        }
        self.hide_empty_scratchpad();
        self.tidy_workspaces();
        if let Some(output) = stream_changed {
            self.after_active_workspace_changed(&[output]);
        }
        self.tty_refresh_policy();
    }

    pub fn output_at(&self, point: Point<f64, Logical>) -> Option<Output> {
        self.shell
            .outputs
            .iter()
            .find(|output| output_area(output).to_f64().contains(point))
            .or_else(|| {
                self.shell.outputs.iter().find(|output| {
                    let area = output_area(output).to_f64();
                    point.x >= area.loc.x
                        && point.x <= area.loc.x + area.size.w
                        && point.y >= area.loc.y
                        && point.y <= area.loc.y + area.size.h
                })
            })
            .or_else(|| self.shell.outputs.first())
            .cloned()
    }

    /// The titlebar button at a point in the layout.
    pub fn titlebar_button_under(
        &self,
        point: Point<f64, Logical>,
    ) -> Option<(WindowId, WindowButton)> {
        let (id, None) = self.window_under(point)? else {
            return None;
        };
        let window = self.shell.window(id)?;
        let local = point - window.location.to_f64();
        Titlebar::button_at(
            &self.shell.desktop.look,
            window.frame().size.w,
            self.can_maximize_window(window, None),
            local.x,
            local.y,
        )
        .map(|button| (id, button))
    }

    pub fn activate_button(&mut self, id: WindowId, button: WindowButton) {
        match button {
            WindowButton::Close => self.close(id),
            WindowButton::Maximize => {
                let maximized = self.shell.window(id).is_some_and(Window::maximized);
                self.set_maximized(id, !maximized);
            }
            WindowButton::Minimize => self.set_minimized(id, true),
        }
    }

    /// The window at a point in the layout, and the surface of it there, if
    /// the point is not on its titlebar.
    pub fn window_under(
        &self,
        point: Point<f64, Logical>,
    ) -> Option<(WindowId, Option<SurfaceHit>)> {
        // A window carried by a drag is not what the drag is over.
        let carried = self.carried_window();
        let glass = self.scratchpad_glass_at(point);
        self.shell
            .windows
            .iter()
            .rev()
            .filter(|window| {
                self.shell.shows(window)
                    && Some(window.id) != carried
                    && (!glass || window.workspace == SCRATCHPAD)
            })
            .find_map(|window| {
                if let Some(hit) = crate::render::surface_under(window, point) {
                    return Some((window.id, Some(hit)));
                }
                (window.titlebar_height() > 0
                    && window.holds(point)
                    && Rectangle::new(
                        window.location,
                        (window.frame().size.w, window.titlebar_height()).into(),
                    )
                    .to_f64()
                    .contains(point))
                .then_some((window.id, None))
            })
    }
}

fn should_frame_early_on_commit(in_front: bool, tearing: bool, following: bool) -> bool {
    (in_front && tearing) || following
}

#[cfg(test)]
pub(crate) mod tests;
