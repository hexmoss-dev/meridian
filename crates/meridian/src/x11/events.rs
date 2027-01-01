use std::{os::fd::AsFd, sync::Arc};

use wayland_protocols::xdg::shell::server::xdg_toplevel;
use wayland_server::{Resource, protocol::wl_surface::WlSurface};
use x11rb::protocol::xproto::Window as XWindow;

use crate::{
    compositor::{self, RegionAttributes, SurfaceAttributes},
    control::WindowChange,
    geometry::{Logical, Point, Rectangle, Size},
    outputs::Output,
    seat::pointer::PointerGrab,
    serial::Serial,
    shell::output_area,
    state::State,
    window::{Window, WindowId},
    xwayland::{
        Opaque, X11Window,
        wm::{self, Edge, Geometry, States, WmEvent},
    },
};

impl State {
    fn add_x11_window(&mut self, x11: X11Window, surface: &WlSurface) {
        if self.shell.window_by_surface(surface).is_some() {
            return;
        }
        let id = self.shell.next_window_id();
        Self::watch_window(id, surface);
        self.shell.x11_menus.retain(|menu| *menu != x11);
        let filled = self.x11_filled_output(&x11);
        let (fullscreen, maximized) = (x11.is_fullscreen(), x11.is_maximized());
        let parent = self.x11_parent(&x11);
        let wants_frame = !x11.frameless() && !x11.is_override_redirect();
        let covering_output = if filled.is_none()
            && !fullscreen
            && !maximized
            && x11.frameless()
            && !x11.is_override_redirect()
        {
            self.output_matching(x11.last_configure())
        } else {
            None
        };
        let workspace = self.current_workspace();
        let mut window = Window::new_x11(id, x11, surface.clone(), workspace);
        window.x11_parent = parent;
        window.wants_frame = wants_frame;
        window.corner_scale = self.shell.desktop.look.corner_scale;
        if let Some(output) = covering_output {
            window.location = output_area(&output).loc;
        }
        self.shell.windows.push(window);
        self.sync_window_refresh_cap(id);
        // States it set itself before it was shown, as a game opening
        // fullscreen does, are preserved on map.
        if let Some(output) = filled {
            self.set_fullscreen_on(id, true, Some(&output));
        } else if fullscreen {
            self.set_fullscreen(id, true);
        } else if maximized {
            self.set_maximized(id, true);
        }
        self.open(id);
        // What it drew before it had a window of Meridian's.
        self.toplevel_committed(surface, None);
    }

    pub(crate) fn output_matching(&self, area: Rectangle<i32, Logical>) -> Option<Output> {
        self.shell
            .outputs
            .iter()
            .find(|output| output_area(output) == area)
            .cloned()
    }

    fn x11_filled_output(&self, x11: &X11Window) -> Option<Output> {
        x11.is_override_redirect()
            .then(|| self.output_matching(x11.last_configure()))
            .flatten()
    }

    fn x11_covering_target(
        &self,
        shown: &Window,
        x: Option<i32>,
        y: Option<i32>,
        size: Size<i32, Logical>,
    ) -> Option<Output> {
        if let (Some(rx), Some(ry)) = (x, y) {
            return self.output_matching(Rectangle::new(Point::from((rx, ry)), size));
        }
        self.home_of(shown).filter(|output| {
            let whole = output_area(output);
            whole.size == size
                && x.is_none_or(|rx| rx == whole.loc.x)
                && y.is_none_or(|ry| ry == whole.loc.y)
        })
    }

    fn snap_bare_x11_to_output(&mut self, id: WindowId) {
        let target_loc = self
            .shell
            .window(id)
            .filter(|shown| !shown.fitted() && shown.bare())
            .and_then(|shown| {
                let output = self.home_of(shown)?;
                let whole = output_area(&output);
                (shown.frame().size == whole.size || shown.asked_size() == Some(whole.size))
                    .then_some(whole.loc)
            });
        if let Some(target_loc) = target_loc
            && let Some(shown) = self.shell.window_mut(id)
        {
            shown.location = target_loc;
            shown.opened = None;
            shown.configure_anyway();
            self.shell.find_covering();
        }
    }

    fn x11_window(&self, x11: &X11Window) -> Option<WindowId> {
        self.shell
            .windows
            .iter()
            .find(|window| window.x11() == Some(x11))
            .map(|window| window.id)
    }

    fn x11_parent(&self, x11: &X11Window) -> Option<WlSurface> {
        let parent_id = x11.transient_for()?;
        if parent_id == x11.window_id() {
            return None;
        }
        let surface = self
            .shell
            .windows
            .iter()
            .find(|window| {
                window
                    .x11()
                    .is_some_and(|other| other.window_id() == parent_id)
            })
            .map(|window| window.wl_surface().clone())?;
        if self.x11_parent_would_loop(x11.window_id(), &surface) {
            return None;
        }
        Some(surface)
    }

    fn x11_parent_would_loop(&self, child: XWindow, parent: &WlSurface) -> bool {
        let mut at = Some(parent.clone());
        for _ in 0..self.shell.windows.len() {
            let Some(surface) = at else {
                return false;
            };
            let Some(window) = self.shell.window_by_surface(&surface) else {
                return false;
            };
            if window.x11().is_some_and(|other| other.window_id() == child) {
                return true;
            }
            at = window.parent();
        }
        at.is_some()
    }

    fn x11_grab(&self, x11: &X11Window) -> Option<WindowId> {
        let pointer = &self.seat.pointer;
        if !matches!(pointer.grab(), Some(PointerGrab::Click(_))) || pointer.pressed().is_empty() {
            return None;
        }
        self.x11_window(x11)
    }

    fn known_x11(&self, window: XWindow) -> Option<X11Window> {
        self.runtime.x11.as_ref()?.windows.get(&window).cloned()
    }

    pub(super) fn heard_from_x11(&mut self, heard: WmEvent) {
        match heard {
            WmEvent::Created {
                window,
                override_redirect,
                geometry,
                properties,
            } => {
                if let Some(x11) = &mut self.runtime.x11 {
                    let created = X11Window::new(
                        window,
                        &x11.shared,
                        override_redirect,
                        geometry,
                        properties,
                    );
                    x11.windows.insert(window, created);
                }
            }
            WmEvent::MapRequest { window, states } => {
                if let Some(x11) = self.known_x11(window) {
                    x11.set_override_redirect(false);
                    x11.set_client_states(states);
                    x11.map();
                }
            }
            WmEvent::OverrideMapped(window) => {
                if let Some(x11) = self.known_x11(window) {
                    x11.set_override_redirect(true);
                    if self.x11_window(&x11).is_none() && !self.shell.x11_menus.contains(&x11) {
                        self.shell.x11_menus.push(x11);
                    }
                }
            }
            WmEvent::Unmapped(window) => self.x11_unmapped(window),
            WmEvent::Destroyed(window) => self.x11_destroyed(window),
            WmEvent::ConfigureRequest {
                window,
                x,
                y,
                width,
                height,
            } => self.x11_configure_request(window, x, y, width, height),
            WmEvent::Placed { window, geometry } => self.x11_placed(window, geometry),
            WmEvent::Properties { window, properties } => {
                if let Some(x11) = self.known_x11(window) {
                    let had = x11.set_properties(properties);
                    self.x11_properties_changed(&x11, &had);
                }
            }
            WmEvent::StateRequest {
                window,
                states,
                mask,
            } => self.x11_state_request(window, states, mask),
            WmEvent::Minimize(window) => {
                if let Some(id) = self.known_x11(window).and_then(|x11| self.x11_window(&x11)) {
                    self.set_minimized(id, true);
                }
            }
            WmEvent::MoveResize { window, edge } => self.x11_move_resize(window, edge),
            WmEvent::Activate { window, active } => self.x11_activate(window, active),
            WmEvent::SurfaceSerial { window, serial } => self.x11_serial_heard(window, serial),
            WmEvent::Icon(window, image) => {
                if let Some(x11) = &mut self.runtime.x11 {
                    match image {
                        Some(image) => x11.icons.insert(window, Arc::new(image)),
                        None => x11.icons.remove(&window),
                    };
                }
            }
            WmEvent::Pid(window, pid) => self.x11_pid_found(window, pid),
            WmEvent::Offered(selection, mime_types) => {
                self.x11_set_selection(selection, mime_types);
            }
            WmEvent::Cleared(selection) => self.x11_clear_selection(selection),
            WmEvent::Wanted {
                selection,
                mime_type,
                fd,
            } => self.send_selection_to_x11(selection, mime_type, fd.as_fd()),
            WmEvent::DragStarted => self.x11_drag_started(),
            WmEvent::DragGone => self.x11_drag_gone(),
            WmEvent::DragOffered {
                mime_types,
                actions,
            } => self.x11_drag_offered(mime_types, &actions),
            WmEvent::DragActions(actions) => self.x11_drag_actions(&actions),
            WmEvent::DragStatus { accepted, action } => self.x11_drag_status(accepted, action),
            WmEvent::DragFinished { accepted, action } => self.x11_drag_finished(accepted, action),
            WmEvent::DragTargetGone => self.x11_drag_target_gone(),
            WmEvent::DragWanted { mime_type, fd } => self.x11_drag_wanted(mime_type, fd),
            // Not from within its own window manager's events.
            WmEvent::Gone => {
                self.loop_handle.insert_idle(State::xwayland_ended);
            }
        }
    }

    fn x11_destroyed(&mut self, window: XWindow) {
        self.x11_drag_target_window_gone(window);
        self.x11_unmapped(window);
        if let Some(x11) = &mut self.runtime.x11 {
            x11.windows.remove(&window);
            x11.icons.remove(&window);
        }
    }

    fn x11_unmapped(&mut self, window: XWindow) {
        let Some(x11) = self.known_x11(window) else {
            return;
        };
        self.shell.x11_menus.retain(|menu| *menu != x11);
        let surface = self
            .x11_window(&x11)
            .and_then(|id| self.shell.window(id))
            .map(|shown| shown.wl_surface().clone());
        if let Some(surface) = surface {
            let parent = self
                .shell
                .window_by_surface(&surface)
                .and_then(|window| window.x11_parent.clone());
            let mut affected = Vec::new();
            for child in &mut self.shell.windows {
                if child.x11_parent.as_ref() == Some(&surface) {
                    child.x11_parent.clone_from(&parent);
                    if parent.is_none() {
                        child.orphaned = true;
                    }
                    affected.push(child.id);
                }
            }
            self.remove_window(&surface);
            for id in affected {
                self.sync_window_capabilities(id);
            }
            self.attach_dialogs();
        }
        if let Some((surface, hook)) = x11.set_surface(None, None) {
            compositor::remove_pre_commit_hook(&surface, hook);
        }
        if let Some(xwayland) = &mut self.runtime.x11 {
            xwayland
                .windows_by_serial
                .retain(|_, paired| *paired != window);
        }
    }

    fn x11_configure_request(
        &mut self,
        window: XWindow,
        x: Option<i32>,
        y: Option<i32>,
        width: Option<u32>,
        height: Option<u32>,
    ) {
        let Some(x11) = self.known_x11(window) else {
            return;
        };
        let scale = self
            .runtime
            .x11
            .as_ref()
            .map_or(1.0, |x11| x11.shared.scale());
        let logical = |value: i32| (f64::from(value) / scale).round() as i32;
        let (x, y) = (x.map(logical), y.map(logical));
        let (width, height) = (
            width.map(|width| logical(width.cast_signed())),
            height.map(|height| logical(height.cast_signed())),
        );
        let Some(id) = self.x11_window(&x11) else {
            // Not shown yet: it starts as it asks.
            let mut geometry = x11.last_configure();
            geometry.loc = Point::from((x.unwrap_or(geometry.loc.x), y.unwrap_or(geometry.loc.y)));
            geometry.size = Size::from((
                width.unwrap_or(geometry.size.w),
                height.unwrap_or(geometry.size.h),
            ));
            x11.configure(geometry);
            return;
        };
        // A floating window takes the size it asks for; where windows go,
        // and the size of any other, is Meridian's to say.
        let Some(shown) = self.shell.window(id) else {
            return;
        };
        let floating = !shown.fitted() && !shown.fullscreen();
        let had = shown.asked_size().unwrap_or(shown.geometry().size);
        let requested_size = Size::from((width.unwrap_or(had.w), height.unwrap_or(had.h)));
        let cover_target = if floating && shown.bare() {
            self.x11_covering_target(shown, x, y, requested_size)
        } else {
            None
        };
        if let Some(output) = cover_target {
            let target_loc = output_area(&output).loc;
            if let Some(shown) = self.shell.window_mut(id) {
                shown.location = target_loc;
                shown.opened = None;
                if width.is_some() || height.is_some() {
                    shown.ask_size(Some(requested_size));
                }
                shown.configure_anyway();
            }
            self.shell.find_covering();
            return;
        }
        if floating && (width.is_some() || height.is_some()) {
            let extents = x11.frame_extents();
            let content_w = width.map(|w| w.saturating_sub(extents.left + extents.right).max(1));
            let content_h = height.map(|h| h.saturating_sub(extents.top + extents.bottom).max(1));
            shown.ask_size(Some(Size::from((
                content_w.unwrap_or(had.w),
                content_h.unwrap_or(had.h),
            ))));
        }
        shown.configure_anyway();
    }

    fn x11_placed(&mut self, window: XWindow, geometry: Geometry) {
        let Some(x11) = self.known_x11(window) else {
            return;
        };
        x11.set_geometry(geometry);
        if !x11.is_override_redirect() {
            return;
        }
        let filled = self.x11_filled_output(&x11);
        match (self.x11_window(&x11), filled) {
            (None, Some(_)) => {
                if let Some(surface) = x11.wl_surface() {
                    self.add_x11_window(x11, &surface);
                }
            }
            (Some(id), None) => {
                let surface = self
                    .shell
                    .window(id)
                    .map(|shown| shown.wl_surface().clone());
                if let Some(surface) = surface {
                    self.remove_window(&surface);
                }
                self.shell.x11_menus.push(x11);
            }
            (Some(id), Some(output)) => {
                let moved = self
                    .shell
                    .window(id)
                    .is_some_and(|shown| shown.fullscreen_on.as_ref() != Some(&output));
                if moved {
                    self.set_fullscreen_on(id, true, Some(&output));
                }
            }
            (None, None) => {}
        }
    }

    fn x11_properties_changed(&mut self, x11: &X11Window, had: &wm::Properties) {
        let Some(id) = self.x11_window(x11) else {
            return;
        };
        let title_changed = x11.title() != had.title;
        let class_changed = x11.class() != had.class;
        if title_changed && self.shell.window(id).is_some_and(|window| window.mapped) {
            self.notify(WindowChange::Title, id);
        }
        if title_changed {
            self.refresh_overview_title(Some(id));
            self.refresh_switcher_title(Some(id));
        }
        if title_changed || class_changed {
            self.sync_window_refresh_cap(id);
        }
        if x11.frameless() != had.frameless
            && let Some(shown) = self.shell.window_mut(id)
        {
            shown.wants_frame = !x11.frameless();
            self.apply_titlebar_rule(id);
            self.snap_bare_x11_to_output(id);
        }
        if x11.transient_for() != had.transient_for {
            let parent = self.x11_parent(x11);
            if let Some(shown) = self.shell.window_mut(id) {
                shown.x11_parent = parent;
            }
        }
        self.sync_window_capabilities(id);
    }

    fn x11_state_request(&mut self, window: XWindow, states: States, mask: States) {
        let Some(x11) = self.known_x11(window) else {
            return;
        };
        let was_modal = x11.is_modal();
        // A dialog's own say on whether it is modal is taken as it is.
        if mask.contains(States::MODAL) {
            x11.set_states(states, States::MODAL);
        }
        let Some(id) = self.x11_window(&x11) else {
            return;
        };
        if x11.is_modal() != was_modal {
            self.sync_window_capabilities(id);
            self.attach_dialogs();
            self.queue_frame();
        }
        if mask.contains(States::MAXIMIZED) {
            self.set_maximized(id, states.contains(States::MAXIMIZED));
        }
        if mask.contains(States::FULLSCREEN) {
            self.set_fullscreen(id, states.contains(States::FULLSCREEN));
        }
        if mask.contains(States::DEMANDS_ATTENTION) && states.contains(States::DEMANDS_ATTENTION) {
            self.want_attention(id);
        }
    }

    fn x11_move_resize(&mut self, window: XWindow, edge: Option<Edge>) {
        let Some(id) = self.known_x11(window).and_then(|x11| self.x11_grab(&x11)) else {
            return;
        };
        let Some(edge) = edge else {
            self.start_move(id, Serial::next(), self.shell.pointer, false);
            return;
        };
        let edge = match edge {
            Edge::Top => xdg_toplevel::ResizeEdge::Top,
            Edge::Bottom => xdg_toplevel::ResizeEdge::Bottom,
            Edge::Left => xdg_toplevel::ResizeEdge::Left,
            Edge::TopLeft => xdg_toplevel::ResizeEdge::TopLeft,
            Edge::BottomLeft => xdg_toplevel::ResizeEdge::BottomLeft,
            Edge::Right => xdg_toplevel::ResizeEdge::Right,
            Edge::TopRight => xdg_toplevel::ResizeEdge::TopRight,
            Edge::BottomRight => xdg_toplevel::ResizeEdge::BottomRight,
        };
        self.start_resize(id, edge.into(), Serial::next(), self.shell.pointer);
    }

    fn x11_activate(&mut self, window: XWindow, active: Option<XWindow>) {
        let Some(id) = self.known_x11(window).and_then(|x11| self.x11_window(&x11)) else {
            return;
        };
        if self.locked() {
            self.want_attention(id);
            return;
        }
        let from_focused = active.is_some_and(|active| {
            self.focused()
                .and_then(|id| self.shell.window(id))
                .and_then(Window::x11)
                .is_some_and(|focused| focused.window_id() == active)
        });
        if from_focused || self.take_layer_grant(id) {
            self.activate_window(id);
        } else {
            self.want_attention(id);
        }
    }

    fn x11_serial_heard(&mut self, window: XWindow, serial: u64) {
        let Some(xwayland) = &mut self.runtime.x11 else {
            return;
        };
        xwayland
            .surfaces_by_serial
            .retain(|_, surface| surface.is_alive());
        match xwayland.surfaces_by_serial.remove(&serial) {
            Some(surface) => self.x11_matched(window, &surface),
            None => {
                xwayland.windows_by_serial.insert(serial, window);
            }
        }
    }

    /// A surface of Xwayland's was given `serial`: matched now if the
    /// window manager heard it first. False when it is not above the last
    /// one given, as every serial must be.
    pub(crate) fn x11_serial_committed(&mut self, surface: &WlSurface, serial: u64) -> bool {
        let Some(xwayland) = &mut self.runtime.x11 else {
            return true;
        };
        if serial <= xwayland.last_serial {
            return false;
        }
        xwayland.last_serial = serial;
        match xwayland.windows_by_serial.remove(&serial) {
            Some(window) => self.x11_matched(window, surface),
            None => {
                xwayland.surfaces_by_serial.insert(serial, surface.clone());
            }
        }
        true
    }

    fn x11_matched(&mut self, window: XWindow, surface: &WlSurface) {
        let Some(x11) = self.known_x11(window) else {
            return;
        };
        let hook = compositor::add_pre_commit_hook(surface, move |state, surface| {
            state.lay_x11_opaque_region(window, surface);
        });
        if let Some((before, hook)) = x11.set_surface(Some(surface.clone()), Some(hook)) {
            compositor::remove_pre_commit_hook(&before, hook);
        }
        if !x11.is_override_redirect() || self.x11_filled_output(&x11).is_some() {
            self.add_x11_window(x11, surface);
        }
    }

    fn lay_x11_opaque_region(&self, window: XWindow, surface: &WlSurface) {
        let Some(x11) = self.known_x11(window) else {
            return;
        };
        let region = match x11.opaque_region() {
            Opaque::Lay(rects) => Some(RegionAttributes::from_rects(rects)),
            Opaque::Clear => None,
            Opaque::Leave => return,
        };
        compositor::with_states(surface, |states| {
            states
                .cached_state
                .get::<SurfaceAttributes>()
                .pending()
                .opaque_region = region;
        });
    }

    fn x11_pid_found(&mut self, window: XWindow, pid: i32) {
        let Some(x11) = self.known_x11(window) else {
            return;
        };
        if !x11.set_found_pid(pid) {
            return;
        }
        if let Some(id) = self.x11_window(&x11)
            && self.focused() == Some(id)
        {
            self.prioritize(Some(id));
        }
    }
}
