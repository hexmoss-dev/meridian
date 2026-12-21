//! Window management: where windows go, which has the keyboard, and what
//! they fill.

use std::time::Instant;

use wayland_protocols::xdg::shell::server::xdg_toplevel::State as XdgState;
use wayland_server::{Resource, protocol::wl_surface::WlSurface};

use crate::{
    animation::{Animated, Kind, Pose, Spring},
    compositor::{
        BufferAssignment, SurfaceAttributes, add_destruction_hook, add_pre_commit_hook, with_states,
    },
    control::WindowChange,
    geometry::{Logical, Point, Rectangle, Size},
    layers::{self, KeyboardInteractivity, area_above_keys, usable_area, zones_leave},
    outputs::Output,
    render::{SurfaceHit, lamp::Lamp, snapshot::Reshaped},
    scene,
    settings::{MinimizeEffect, TileGaps, WindowButton},
    state::{Closing, State},
    tiling::{Fit, Tile},
    titlebar::Titlebar,
    window::{Anchor, Opened, PendingReshape, Window, WindowId, center},
    workspaces::SCRATCHPAD,
};

const CASCADE: i32 = crate::titlebar::HEIGHT;

struct CascadeGrid {
    area: Rectangle<i32, Logical>,
    max_x: i32,
    max_y: i32,
    step_x: i32,
    step_y: i32,
    base_lane_x: i32,
    lane_count: i32,
    steps_per_lane: i32,
}

impl CascadeGrid {
    fn fits(&self, pt: Point<i32, Logical>) -> bool {
        pt.x >= self.area.loc.x
            && pt.x <= self.max_x
            && pt.y >= self.area.loc.y
            && pt.y <= self.max_y
    }

    fn lane_origin(&self, lane: i32, (ox, oy): (i32, i32)) -> Point<i32, Logical> {
        let span_x = (self.max_x - self.area.loc.x).max(0);
        let span_y = (self.max_y - self.area.loc.y).max(0);
        let x = if self.step_x > 0 {
            let raw = self.base_lane_x + lane * self.step_x + ox;
            self.area.loc.x + raw.rem_euclid(span_x + 1)
        } else {
            self.area.loc.x
        };
        let y = if self.step_y > 0 {
            self.area.loc.y + oy.min(span_y)
        } else {
            self.area.loc.y
        };
        Point::from((x, y))
    }

    fn find_free(
        &self,
        offset: (i32, i32),
        occupied: &[Point<i32, Logical>],
    ) -> Option<Point<i32, Logical>> {
        for lane in 1..=self.lane_count {
            let origin = self.lane_origin(lane, offset);
            for step in 0..self.steps_per_lane {
                let candidate = origin + Point::from((step * self.step_x, step * self.step_y));
                if !self.fits(candidate) {
                    break;
                }
                if !occupied.contains(&candidate) {
                    return Some(candidate);
                }
            }
        }
        None
    }
}

fn cascade_position(
    size: Size<i32, Logical>,
    area: Rectangle<i32, Logical>,
    front: Option<Point<i32, Logical>>,
    occupied: &[Point<i32, Logical>],
) -> Option<Point<i32, Logical>> {
    let front = front?;
    let avail_x = area.size.w - size.w;
    let avail_y = area.size.h - size.h;
    if avail_x <= 0 && avail_y <= 0 {
        return None;
    }
    let step_x = if avail_x > 0 { CASCADE.min(avail_x) } else { 0 };
    let step_y = if avail_y > 0 { CASCADE.min(avail_y) } else { 0 };
    let diag_steps = if step_y > 0 {
        (front.y - area.loc.y).div_euclid(step_y)
    } else {
        0
    };
    let grid = CascadeGrid {
        area,
        max_x: area.loc.x + avail_x.max(0),
        max_y: area.loc.y + avail_y.max(0),
        step_x,
        step_y,
        base_lane_x: (front.x - area.loc.x) - diag_steps * step_x,
        lane_count: if step_x > 0 {
            (avail_x / step_x + 1).max(1)
        } else {
            1
        },
        steps_per_lane: if step_y > 0 {
            (avail_y / step_y + 1).max(1)
        } else {
            1
        },
    };
    let direct = front + Point::from((step_x, step_y));
    if grid.fits(direct) && !occupied.contains(&direct) {
        return Some(direct);
    }
    let offsets = [
        (0, 0),
        (step_x / 2, 0),
        (0, step_y / 2),
        (step_x / 2, step_y / 2),
        (step_x / 4, step_y / 4),
        ((3 * step_x) / 4, (3 * step_y) / 4),
    ];
    offsets
        .into_iter()
        .find_map(|offset| grid.find_free(offset, occupied))
}

fn signal_kill(pid: i32, avoid_pid: Option<i32>) {
    if pid <= 0 || pid.cast_unsigned() == std::process::id() || Some(pid) == avoid_pid {
        return;
    }
    let Some(target) = rustix::process::Pid::from_raw(pid) else {
        return;
    };
    if let Err(error) = rustix::process::kill_process(target, rustix::process::Signal::KILL)
        && error != rustix::io::Errno::SRCH
    {
        tracing::warn!(pid, "cannot force-kill client process: {error}");
    }
}

fn centered_on(size: Size<i32, Logical>, area: Rectangle<i32, Logical>) -> Point<i32, Logical> {
    Point::from((
        area.loc.x + ((area.size.w - size.w) / 2).max(0),
        area.loc.y + ((area.size.h - size.h) / 2).max(0),
    ))
}

fn room_for(window: &Window, output: &Output) -> Rectangle<i32, Logical> {
    let whole = output_area(output);
    if window.bare() && window.frame().size == whole.size {
        whole
    } else {
        zones_leave(output)
    }
}

fn fitted_in(window: &Window, area: Option<Rectangle<i32, Logical>>) -> Size<i32, Logical> {
    let drawn = window.frame().size;
    area.filter(|_| !window.fitted()).map_or(drawn, |area| {
        Size::from((drawn.w.min(area.size.w), drawn.h.min(area.size.h)))
    })
}

/// Where an output sits in the layout, and how much of it: its mode, turned
/// and scaled.
pub fn output_area(output: &Output) -> Rectangle<i32, Logical> {
    Rectangle::new(output.current_location(), output.logical_size())
}

impl State {
    pub(crate) fn add_window(&mut self, toplevel: crate::xdg::Toplevel) {
        let id = self.shell.next_window_id();
        Self::watch_window(id, toplevel.wl_surface());
        let workspace = self.current_workspace();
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
        let modal = window.modal();
        let Some(snapshot) = self.backend.gpu_mut().snapshot(&mut self.shell, id) else {
            return;
        };
        // A modal dialog goes as it came.
        let to = if modal {
            from.shrunk()
        } else {
            let mut to = Pose { alpha: 0.0, ..from };
            to.frame.loc.y += down;
            to
        };
        if let Some(motion) = self.shell.motion(Kind::Close, from, Some(to)) {
            self.shell.closing.push(Closing {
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
        self.stream_window_unmapped(id);
        self.forget_hidden_window(id);
        let Some(index) = self.shell.windows.iter().position(|window| window.id == id) else {
            return;
        };
        let window = self.shell.windows.remove(index);
        self.shell
            .snapping
            .take_if(|snapping| snapping.window == id);
        self.pressed_button.take_if(|(window, _)| *window == id);
        self.shell
            .leaving
            .retain(|leaving| leaving.over != Some(id));
        self.overview_forget(id);
        self.switcher_forget(id);
        self.shell.focus_order.retain(|&id| id != window.id);
        if was_focused {
            self.focus_back(terminal);
        }
        self.tidy_workspaces();
        self.tty_refresh_policy();
    }

    pub(crate) fn toplevel_committed(&mut self, root: &WlSurface) {
        let Some(window) = self
            .shell
            .windows
            .iter_mut()
            .find(|window| window.wl_surface() == root)
        else {
            return;
        };
        window.surfaces_committed();
        let id = window.id;
        let was_mapped = window.mapped;
        let configured = window.configured();
        if let Some(window) = self.shell.window_mut(id) {
            window.commits += 1;
            window.committed = Instant::now();
        }
        // A commit taking a window's buffer away takes it back to how it was
        // made; the commit after it opens it again.
        if !configured {
            if was_mapped {
                self.unmap(id);
            } else {
                self.open(id);
            }
            return;
        }
        let capabilities_changed = self.sync_window_capabilities(id);
        // Glass a window takes on after it opened gives it its own shape.
        if let Some(window) = self
            .shell
            .window(id)
            .filter(|window| window.tell_states() || capabilities_changed)
        {
            window.configure();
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
        self.keep_opened(id);
        self.overview_sync();
        let has_buffer = scene::is_mapped(root);
        match (was_mapped, has_buffer) {
            (false, true) => self.map(id),
            (true, false) => self.unmap(id),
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
        if !fitted {
            window.ask_size(size);
        }
        if let Some(toplevel) = window.toplevel() {
            toplevel.with_asked(|state| state.bounds = bounds);
        }
        window.tell_states();
        self.prefer_window_buffers(id);
        window.configure_anyway();
    }

    fn forget_floating(&mut self, id: WindowId) {
        if let Some(window) = self
            .shell
            .window_mut(id)
            .filter(|window| !window.fitted() && window.caught_up())
        {
            window.floating = None;
        }
    }

    fn keep_resize_anchor(&mut self, id: WindowId) {
        let Some(window) = self.shell.window_mut(id) else {
            return;
        };
        let Some((edges, grabbed)) = window.resize_anchor else {
            return;
        };
        if window.resize_settled() {
            window.location = edges.anchored(grabbed, window.frame().size);
            window.resize_anchor = None;
            window.resize_ended = None;
            return;
        }
        if window.resize_expired(Instant::now()) {
            window.resize_anchor = None;
            window.resize_ended = None;
            return;
        }
        window.location = edges.anchored(grabbed, window.frame().size);
    }

    fn keep_opened(&mut self, id: WindowId) {
        let Some(window) = self.shell.window(id) else {
            return;
        };
        let Some(opened) = window.opened else {
            return;
        };
        // Resized from its edges as a dialog is, it keeps its middle.
        if window.resize_anchor.is_some_and(|(edges, _)| edges.centred) {
            let at = window.location;
            if let Some(window) = self.shell.window_mut(id) {
                window.opened = Some(Opened { at, ..opened });
            }
            return;
        }
        let placed_elsewhere =
            window.location != opened.at || window.fitted() || window.resize_anchor.is_some();
        if placed_elsewhere || !window.mapped {
            if placed_elsewhere && let Some(window) = self.shell.window_mut(id) {
                window.opened = None;
            }
            return;
        }
        let size = window.frame().size;
        let (anchor, wanted) = match opened.anchor {
            Anchor::Middle(middle) => (middle, middle - Point::from((size.w / 2, size.h / 2))),
            Anchor::TopLeft(top_left) => (top_left, top_left),
        };
        let Some(area) = self
            .output_at(anchor.to_f64())
            .map(|output| room_for(window, &output))
        else {
            return;
        };
        let at = Point::from((
            wanted.x.clamp(
                area.loc.x,
                area.loc.x.max(area.loc.x + area.size.w - size.w),
            ),
            wanted.y.clamp(
                area.loc.y,
                area.loc.y.max(area.loc.y + area.size.h - size.h),
            ),
        ));
        if let Some(window) = self.shell.window_mut(id) {
            window.location = at;
            window.opened = Some(Opened { at, ..opened });
        }
    }

    fn ask_size(&self, id: WindowId, size: Size<i32, Logical>) {
        if let Some(window) = self.shell.window(id) {
            window.ask_size(Some(size));
            window.configure();
        }
    }

    fn map(&mut self, id: WindowId) {
        let pointer = self.shell.pointer;
        let area = self
            .output_at(pointer)
            .zip(self.shell.window(id))
            .map(|(output, window)| room_for(window, &output));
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
        let stream = opening && self.place_stream(id);
        if opening && parent.is_none() && !stream {
            self.apply_window_rule(id);
            self.follow_display(id);
            self.keep_picture_in_picture(id);
            self.swallow_terminal(id);
            self.shell.find_covering();
        }
        // A window made for a drag opens under the pointer.
        if opening {
            self.carry_window();
        }
        if opening && parent.is_some() {
            let appearing = self
                .shell
                .window(id)
                .filter(|window| window.modal())
                .and_then(|window| {
                    let here = window.target_pose();
                    self.shell.motion(Kind::Appear, here.shrunk(), None)
                });
            if let Some(window) = self.shell.window_mut(id) {
                window.set_out(appearing.as_ref());
            }
        }
        let background = (opening && parent.is_none() && !stream)
            .then(|| self.take_autostart_on_map(id))
            .flatten();
        if let Some(mode) = background {
            self.map_in_background(id, mode);
            return;
        }
        self.shell.focus_order.insert(0, id);
        self.notify(WindowChange::Open, id);
        self.focus_mapped(id, opening, stream);
        self.tidy_workspaces();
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
                && self.shell.workspaces.row_of(window.workspace).is_none()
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
        } else if !opening && self.take_layer_grant() {
            self.activate_window(id);
        }
    }

    fn float_as_opened(&mut self, id: WindowId) {
        let Some(window) = self
            .shell
            .window(id)
            .filter(|window| window.fitted() && window.floating.is_none())
        else {
            return;
        };
        let Some(area) = window.filling().map(usable_area) else {
            return;
        };
        let titlebar = window.framed_titlebar_height();
        let Some(size) = self.opening_size(id) else {
            return;
        };
        let size = Size::from((
            size.w.min(area.size.w),
            (size.h + titlebar).min(area.size.h),
        ));
        if let Some(window) = self.shell.window_mut(id) {
            window.floating = Some(Rectangle::new(centered_on(size, area), size));
        }
    }

    fn cascaded(&self, id: WindowId, area: Rectangle<i32, Logical>) -> Option<Point<i32, Logical>> {
        let window = self.shell.window(id)?;
        if window.fitted() || window.parent().is_some() || window.modal() {
            return None;
        }
        let size = fitted_in(window, Some(area));
        let mut front = None;
        let mut occupied = Vec::new();
        for &other in &self.shell.focus_order {
            let Some(other) = self.shell.window(other) else {
                continue;
            };
            if other.id != id
                && self.shell.shows(other)
                && other.parent().is_none()
                && !other.fitted()
                && area.to_f64().contains(center(other.frame()))
            {
                if front.is_none() {
                    front = Some(other.location);
                }
                occupied.push(other.location);
            }
        }
        cascade_position(size, area, front, &occupied)
    }

    fn unmap(&mut self, id: WindowId) {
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
            window.minimized = false;
            window.tray_hidden = false;
            // Taken up again from the start once it maps again.
            window.activated = false;
            window.in_use = Animated::at(0.0);
            window.pending_reshape = None;
            window.resize_configure = false;
        }
        self.forget_hidden_window(id);
        self.overview_forget(id);
        self.switcher_forget(id);
        self.stream_window_unmapped(id);
        self.shell
            .snapping
            .take_if(|snapping| snapping.window == id);
        self.pressed_button.take_if(|(window, _)| *window == id);
        self.shell.focus_order.retain(|&other| other != id);
        if was_focused {
            self.focus_back(terminal);
        }
        self.tidy_workspaces();
        self.tty_refresh_policy();
    }

    /// The window in use: it has the keyboard, unless a layer surface took
    /// it for a while.
    pub fn focused(&self) -> Option<WindowId> {
        self.shell
            .windows
            .iter()
            .find(|window| window.mapped && window.activated)
            .map(|window| window.id)
    }

    pub(crate) fn update_keyboard_focus(&mut self) {
        self.count_screen_time();
        self.release_hold();
        if self.locked() {
            let target = self.lock_focus();
            self.set_keyboard_focus(target);
            return;
        }
        if let Some(menu) = self.menu_keyboard_focus() {
            self.set_keyboard_focus(Some(menu));
            return;
        }
        let pressed = self.layer_focus.clone().filter(|layer| {
            layer.alive()
                && layers::has_buffer(layer.wl_surface())
                && layer.asked().keyboard_interactivity != KeyboardInteractivity::None
        });
        self.layer_focus.clone_from(&pressed);
        let target = self
            .exclusive_layer()
            .or(pressed)
            .map(|layer| layer.wl_surface().clone())
            .or_else(|| {
                self.focused()
                    .and_then(|id| self.shell.window(id))
                    .map(|window| window.wl_surface().clone())
            });
        self.set_keyboard_focus(target);
    }

    /// The first in the focus order that is shown, on whichever display.
    pub fn front(&self) -> Option<WindowId> {
        self.shell.focus_order.iter().copied().find(|&id| {
            self.shell
                .window(id)
                .is_some_and(|window| self.shell.shows(window))
        })
    }

    pub(crate) fn focus_front(&mut self) {
        let front = self.front();
        self.focus(front);
        if front.is_none() {
            self.focus_desktop_layer();
        }
    }

    fn focus_back(&mut self, terminal: Option<WindowId>) {
        if terminal.is_some() {
            self.focus(terminal);
        } else {
            self.focus_front();
        }
    }

    /// The window used last of those shown on the display named `output`.
    pub fn front_on(&self, output: &str) -> Option<WindowId> {
        self.shell.focus_order.iter().copied().find(|&id| {
            self.shell.window(id).is_some_and(|window| {
                self.shell.shows(window)
                    && self.shell.workspaces.output_of(window.workspace) == Some(output)
            })
        })
    }

    /// Gives a window the keyboard and raises it, with the windows it is the
    /// parent of above it, showing its workspace, or bringing it to the one
    /// shown when it comes back from minimized; none takes the keyboard
    /// from every window. A modal dialog takes the focus meant for the
    /// window it blocks, which comes back from minimized along with it.
    pub fn focus(&mut self, id: Option<WindowId>) {
        let target = match id {
            Some(id) => {
                let target = self.in_terminal_place(id);
                if !self
                    .shell
                    .window(target)
                    .is_some_and(|window| window.mapped)
                {
                    return;
                }
                Some(target)
            }
            None => None,
        };
        if target.is_some() {
            self.end_show_desktop();
        }
        // Turning to a window outside the scratchpad sends it away.
        let outside = target
            .and_then(|id| self.shell.window(id))
            .is_none_or(|window| window.workspace != SCRATCHPAD);
        if outside {
            self.hide_scratchpad(false);
        }
        let previous = self.focused();
        self.layer_focus = None;
        let Some(mut id) = target else {
            if let Some(previous) = previous {
                self.set_activated(previous, false);
            }
            self.update_keyboard_focus();
            self.prioritize(None);
            self.tty_refresh_policy();
            return;
        };
        self.forget_hidden_window(id);
        self.fetch_minimized(id);
        self.show_workspace_of(id);
        self.heed(id);
        // Bounded, should parents ever be set in a loop.
        for _ in 0..self.shell.windows.len() {
            let Some(dialog) = self.shell.modal_child(id) else {
                break;
            };
            self.unminimize(id);
            id = dialog;
            self.heed(id);
        }
        if previous != Some(id)
            && let Some(previous) = previous
        {
            self.set_activated(previous, false);
        }
        // In use before it comes back, so that the picture it comes back
        // out of the dock as has the shadow it ends with.
        self.set_activated(id, true);
        self.unminimize(id);
        self.raise(id);
        self.shell.focus_order.retain(|&other| other != id);
        self.shell.focus_order.insert(0, id);
        self.update_keyboard_focus();
        self.prioritize(Some(id));
        if previous != Some(id) {
            self.notify(WindowChange::Focus, id);
            self.tty_refresh_policy();
        }
    }

    pub(crate) fn want_attention(&mut self, id: WindowId) {
        if self.focused() == Some(id) {
            return;
        }
        if let Some(window) = self.shell.window_mut(id).filter(|window| !window.attention) {
            window.attention = true;
            self.queue_frame();
        }
    }

    fn heed(&mut self, id: WindowId) {
        if let Some(window) = self.shell.window_mut(id).filter(|window| window.attention) {
            window.attention = false;
            self.queue_frame();
        }
    }

    fn set_activated(&mut self, id: WindowId, activated: bool) {
        let animations = self.shell.desktop.animations;
        if let Some(window) = self.shell.window_mut(id) {
            let in_use = f64::from(u8::from(activated));
            window.in_use = if window.drawn() && animations.enabled {
                let spring = animations.spring(Spring::QUICK);
                window.in_use.toward(in_use, spring, Instant::now())
            } else {
                Animated::at(in_use)
            };
            window.activated = activated;
            window.ask_state(XdgState::Activated, activated);
            window.configure();
        }
    }

    pub(crate) fn family(&self, id: WindowId) -> Vec<WindowId> {
        let mut family = vec![id];
        while let Some(child) = self.shell.windows.iter().find(|window| {
            !family.contains(&window.id)
                && window
                    .parent()
                    .and_then(|parent| self.shell.window_by_surface(&parent))
                    .is_some_and(|parent| family.contains(&parent.id))
        }) {
            family.push(child.id);
        }
        family
    }

    pub(crate) fn raise(&mut self, id: WindowId) {
        let mut raised = Vec::new();
        self.stack_family(id, &mut raised);
        let windows = std::mem::take(&mut self.shell.windows);
        let (mut family, rest): (Vec<_>, Vec<_>) = windows
            .into_iter()
            .partition(|window| raised.contains(&window.id));
        family.sort_by_key(|window| raised.iter().position(|&id| id == window.id));
        self.shell.windows = rest;
        self.shell.windows.extend(family);
        self.keep_above_on_top();
    }

    fn stack_family(&self, id: WindowId, stacked: &mut Vec<WindowId>) {
        let Some(window) = self.shell.window(id).filter(|_| !stacked.contains(&id)) else {
            return;
        };
        stacked.push(id);
        let surface = window.wl_surface();
        let children: Vec<WindowId> = self
            .shell
            .windows
            .iter()
            .filter(|child| child.parent().as_ref() == Some(surface))
            .map(|child| child.id)
            .collect();
        for child in children {
            self.stack_family(child, stacked);
        }
    }

    /// Asks the client to close a window; one showing another machine's
    /// display is asked to end the stream, which it has the user confirm.
    pub fn close(&self, id: WindowId) {
        if let Some(stream) = self.stream_of_window(id) {
            stream.ask_to_disconnect();
        } else if let Some(window) = self.shell.window(id) {
            window.close();
        }
    }

    /// Forcefully terminates the client owning `id`.
    pub fn kill(&mut self, id: WindowId) {
        let Some(window) = self.shell.window(id) else {
            return;
        };
        if let Some(x11) = window.x11().cloned() {
            let xwayland_pid = self.xwayland_pid();
            if let Some(pid) = x11.pid() {
                signal_kill(pid, xwayland_pid);
            }
            // Terminate only the X11 client connection, never Xwayland itself.
            x11.kill();
            return;
        }
        let Some(client) = window.wl_surface().client() else {
            return;
        };
        if let Ok(credentials) = client.get_credentials(&self.display) {
            signal_kill(credentials.pid, None);
        }
        self.display.backend_handle().kill_client(
            client.id(),
            wayland_server::backend::DisconnectReason::ConnectionClosed,
        );
        let _ = self.killed_clients.send(client.id());
    }

    pub fn move_to(&mut self, id: WindowId, location: Point<i32, Logical>) {
        if let Some(window) = self.shell.window_mut(id) {
            window.location = location;
            window.resize_anchor = None;
            window.resize_ended = None;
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

    fn unminimize(&mut self, id: WindowId) {
        self.forget_hidden_window(id);
        if !self.shell.window(id).is_some_and(|window| window.minimized) {
            return;
        }
        if self.turn_back(id) {
            if let Some(window) = self.shell.window_mut(id) {
                window.minimized = false;
                window.sync_x11_hidden();
            }
            return;
        }
        let now = Instant::now();
        let (from, lamp) = match self.shell.window(id) {
            Some(window) if window.motion.is_some() => (Some(window.pose(now)), None),
            _ => (self.docked(id), self.lamp(id)),
        };
        let kind = if lamp.is_some() {
            Kind::Unbend
        } else {
            Kind::Restore
        };
        let motion = from.and_then(|from| self.shell.motion(kind, from, None));
        if let Some(window) = self.shell.window_mut(id) {
            window.minimized = false;
            window.sync_x11_hidden();
            window.lamp = lamp.filter(|_| motion.is_some());
            window.set_out(motion.as_ref());
        }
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
        let Some(window) = self.shell.window(id) else {
            return;
        };
        if !window.mapped || window.minimized {
            return;
        }
        let surface = window.wl_surface().clone();
        self.dismiss_popups_of(&surface);
        let Some(window) = self.shell.window(id) else {
            return;
        };
        let from = window.drawn().then(|| window.pose(Instant::now()));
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
                .and_then(|(from, to)| self.shell.motion(kind, from, Some(to)));
            if let Some(window) = self.shell.window_mut(id) {
                window.lamp = lamp.filter(|_| motion.is_some());
                window.set_out(motion.as_ref());
            }
        }
        let Some(window) = self.shell.window_mut(id) else {
            return;
        };
        window.minimized = true;
        window.sync_x11_hidden();
        self.overview_forget(id);
        let was_focused = self.focused() == Some(id);
        self.shell.focus_order.retain(|&other| other != id);
        self.shell.focus_order.push(id);
        if was_focused {
            self.set_activated(id, false);
            self.focus_front();
        }
    }

    pub(crate) fn reshape(&mut self, id: WindowId) {
        let Some(window) = self.shell.window(id).filter(|window| window.drawn()) else {
            return;
        };
        if window.pending_reshape.is_some() {
            return;
        }
        let from = window.pose(Instant::now());
        let pending = PendingReshape {
            location: window.location,
            fit: window.fit.clone(),
            fullscreen_on: window.fullscreen_on.clone(),
            gapped: window.gapped,
            asked_size: window.asked_size(),
        };
        self.queue_reshape(id, from, pending);
    }

    fn queue_reshape(&mut self, id: WindowId, from: Pose, pending: PendingReshape) {
        let now = Instant::now();
        let animated = self.shell.motion(Kind::Reshape, from, None).is_some();
        if let Some(window) = self.shell.window_mut(id) {
            window.set_out(None);
            // Played once the client draws at the new size, so what grows
            // is that, never its old picture stretched.
            window.reshape_from = animated.then_some((from, now));
            window.reshaped = None;
            window.pending_reshape = animated.then_some(pending);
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

    pub(crate) fn can_maximize_window(&self, window: &Window, output: Option<&Output>) -> bool {
        let work_area = output
            .cloned()
            .or_else(|| self.home_output(window))
            .map(|output| usable_area(&output).size);
        window.can_maximize(work_area)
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
        if self.shell.window(id).is_some_and(Window::is_fixed_size) {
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
                    area.size - Size::from((2 * width, 2 * width)),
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
        let size = size.map(|size| Size::from((size.w, size.h - titlebar)));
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
        let area = usable_area(&self.output_at(center(window.frame()))?);
        let size = Size::from((area.size.w * 2 / 3, area.size.h * 2 / 3));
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
            window.pending_reshape = None;
            window.until_drawn = (!window.drawn_as_asked()).then_some((shown, now));
        }
    }

    pub(crate) fn refit(&mut self, id: WindowId) {
        let Some(window) = self.shell.window(id).filter(|window| window.fitted()) else {
            return;
        };
        if window.resizing() {
            return;
        }
        let before = window.target_frame();
        let capture = (window.drawn() && window.pending_reshape.is_none()).then(|| {
            (
                window.pose(Instant::now()),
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
            && let Some((from, pending)) = capture
        {
            self.queue_reshape(id, from, pending);
        }
    }

    pub fn output_at(&self, point: Point<f64, Logical>) -> Option<Output> {
        self.shell
            .outputs
            .iter()
            .find(|output| output_area(output).to_f64().contains(point))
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
mod tests {
    use std::os::unix::process::ExitStatusExt;
    use std::process::{Command, Stdio};

    use super::{
        CASCADE, Point, Rectangle, Size, cascade_position, centered_on,
        should_frame_early_on_commit, signal_kill,
    };

    #[test]
    fn cascade_wraps_multi_column_and_avoids_occupied_for_up_to_20_windows() {
        let area = Rectangle::new((0, 36).into(), (1440, 804).into());
        let size = Size::from((960, 640));
        let mut occupied = Vec::new();
        let mut front = None;

        for count in 1..=20 {
            let at = cascade_position(size, area, front, &occupied)
                .unwrap_or_else(|| centered_on(size, area));
            assert!(
                at.x >= area.loc.x
                    && at.y >= area.loc.y
                    && at.x + size.w <= area.loc.x + area.size.w
                    && at.y + size.h <= area.loc.y + area.size.h,
                "window {count} at {at:?} escaped workarea {area:?}"
            );
            assert!(
                !occupied.contains(&at),
                "window {count} collided with existing window at {at:?}"
            );
            if count == 1 {
                assert_eq!(at, centered_on(size, area));
            } else if count == 2 {
                assert_eq!(at, occupied[0] + Point::from((CASCADE, CASCADE)));
            }
            occupied.push(at);
            front = Some(at);
        }
        assert_eq!(occupied.len(), 20);
    }

    #[test]
    fn cascade_centers_when_output_leaves_no_room_and_handles_single_axis_room() {
        let area = Rectangle::new((16, 32).into(), (600, 400).into());
        assert_eq!(
            cascade_position(
                (600, 400).into(),
                area,
                Some((16, 32).into()),
                &[(16, 32).into()]
            ),
            None
        );
        assert_eq!(
            cascade_position(
                (700, 500).into(),
                area,
                Some((16, 32).into()),
                &[(16, 32).into()]
            ),
            None
        );

        let wide = Size::from((600, 200));
        let first = centered_on(wide, area);
        let second = cascade_position(wide, area, Some(first), &[first]).expect("vertical room");
        assert_eq!(second, first + Point::from((0, CASCADE)));
        assert!(second.y + wide.h <= area.loc.y + area.size.h);

        let tall = Size::from((300, 400));
        let first = centered_on(tall, area);
        let second = cascade_position(tall, area, Some(first), &[first]).expect("horizontal room");
        assert_eq!(second, first + Point::from((CASCADE, 0)));
        assert!(second.x + tall.w <= area.loc.x + area.size.w);
    }

    #[test]
    fn cascade_skips_preoccupied_direct_slot_and_wraps_on_small_output() {
        let area = Rectangle::new((0, 0).into(), (800, 600).into());
        let size = Size::from((600, 480));
        let mut occupied = Vec::new();
        let mut front = None;
        for count in 1..=20 {
            let at = cascade_position(size, area, front, &occupied)
                .unwrap_or_else(|| centered_on(size, area));
            assert!(
                at.x >= 0 && at.y >= 0 && at.x + size.w <= 800 && at.y + size.h <= 600,
                "small-output window {count} at {at:?} escaped {area:?}"
            );
            assert!(
                !occupied.contains(&at),
                "small-output window {count} collided at {at:?}"
            );
            occupied.push(at);
            front = Some(at);
        }

        let direct_taken = Point::from((140, 140));
        let picked = cascade_position(
            (300, 240).into(),
            area,
            Some((100, 100).into()),
            &[(100, 100).into(), direct_taken],
        )
        .expect("alternate slot");
        assert_ne!(picked, direct_taken);
        assert_ne!(picked, Point::from((100, 100)));
    }

    #[test]
    fn fixed_refresh_fullscreen_commit_waits_for_frame_clock() {
        assert!(!should_frame_early_on_commit(false, false, false));
        assert!(!should_frame_early_on_commit(true, false, false));
        assert!(!should_frame_early_on_commit(false, true, false));
        assert!(should_frame_early_on_commit(true, true, false));
        assert!(should_frame_early_on_commit(false, false, true));
        assert!(should_frame_early_on_commit(true, false, true));
    }

    #[test]
    fn signal_kill_terminates_child_and_skips_protected_pids() {
        let mut child = Command::new("sleep")
            .arg("60")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn sleep");
        let pid = child.id().cast_signed();

        signal_kill(0, None);
        signal_kill(-1, None);
        signal_kill(std::process::id().cast_signed(), None);
        signal_kill(pid, Some(pid));
        assert!(
            child.try_wait().expect("try_wait").is_none(),
            "protected pid must stay alive"
        );

        signal_kill(pid, None);
        let status = child.wait().expect("wait");
        assert_eq!(status.signal(), Some(libc::SIGKILL));
    }
}
