//! What the pointer does: moving over windows, pressing on them, and taking
//! hold of their frames and titlebars.

use std::{
    cell::Cell,
    time::{Duration, Instant},
};

use wayland_protocols::xdg::shell::server::xdg_toplevel::State as XdgState;
use wayland_server::{Resource, protocol::wl_surface::WlSurface};

use crate::{
    animation::Spring,
    compositor::{TraversalAction, with_surface_tree_downward},
    geometry::{Logical, Point, Rectangle},
    grabs::{Edges, Following, MoveGrab, ResizeGrab},
    held_pointer::Hold,
    keyboard::SuperTap,
    layers::{Layer, LayerSurface},
    outputs::Output,
    render::SurfaceHit,
    seat::{
        events::{AxisFrame, ButtonState, InputTime},
        menus::Menus,
        pointer::PointerGrab,
    },
    serial::Serial,
    settings::WindowButton,
    shell::output_area,
    state::State,
    tiling::{self, Fit, Snap, Snapping, Tile, along_edges},
    titlebar::Titlebar,
    window::{Window, WindowId},
};

fn surface_in_tree(root: &WlSurface, target: &WlSurface) -> bool {
    let found = Cell::new(false);
    with_surface_tree_downward(
        root,
        &(),
        |_, _, ()| TraversalAction::DoChildren(()),
        |surface, _, ()| {
            if surface == target {
                found.set(true);
            }
        },
        |_, _, ()| !found.get(),
    );
    found.get()
}

fn promoted_popup_under(
    window: &Window,
    point: Point<f64, Logical>,
    higher_frames: &[Rectangle<i32, Logical>],
) -> Option<SurfaceHit> {
    let geometry = window.geometry();
    let content_origin = window.content_origin();
    let origin = (content_origin - geometry.loc).to_f64();
    let within = point - origin;
    crate::xdg::popups_of(window.wl_surface())
        .into_iter()
        .find_map(|(popup, offset)| {
            let covered = crate::render::popup_bounds(&popup, content_origin, offset)
                .is_some_and(|rect| higher_frames.iter().any(|frame| frame.overlaps(rect)));
            if covered {
                return None;
            }
            crate::scene::under(popup.wl_surface(), within, geometry.loc + offset)
                .map(|(surface, location)| (surface, origin + location.to_f64()))
        })
}

pub const BTN_LEFT: u32 = 0x110;
pub const BTN_RIGHT: u32 = 0x111;
pub const BTN_MIDDLE: u32 = 0x112;
const BORDER: i32 = 10;
pub(crate) const FINGER_BORDER: i32 = 24;
const CORNER: i32 = 24;
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
/// How far a window filling its output is dragged before it lets go.
const UNFILL_DISTANCE: f64 = 8.0;
const CORNER_PRESSURE: f64 = 60.0;
const CORNER_TIME: Duration = Duration::from_secs(1);
/// How far the pointer goes from the corner before pushing counts again.
const CORNER_REARM: f64 = 16.0;
const WORKSPACE_SCROLL: f64 = 60.0;
const MIN_VISIBLE_STRIP: i32 = 48;

/// The top left corner of the outputs, pushed into.
#[derive(Debug)]
pub struct HotCorner {
    pressure: f64,
    since: Option<Instant>,
    /// Not yet pushed through since the pointer came.
    armed: bool,
}

impl Default for HotCorner {
    fn default() -> Self {
        Self {
            pressure: 0.0,
            since: None,
            armed: true,
        }
    }
}

impl HotCorner {
    fn disarm(&mut self) {
        self.pressure = 0.0;
        self.since = None;
        self.armed = false;
    }
}

impl State {
    pub(crate) fn pointer_moved(&mut self, location: Point<f64, Logical>, time: InputTime) {
        self.seat_used();
        self.shell.pointer = location;
        self.update_hot_corner(location);
        self.trail.push(time.instant(), location);
        if self.switcher_shown() {
            self.switcher_hover(location);
        } else if self.overview_active() {
            self.overview_hover(location);
        } else if !self.seat.pointer.is_grabbed() {
            self.snap_layouts_hover(location);
        }
        self.repoint(time);
    }

    pub(crate) fn pointer_device_used(&mut self) {
        if self.shell.cursor.used(Instant::now()) {
            self.queue_frame();
        }
        self.pointer_home = None;
        if std::mem::take(&mut self.pointer_away) {
            self.repoint(InputTime::now());
        }
    }

    /// Fingers done with the pointer, or reaching what hears touch: the
    /// pointer leaves what it was over, so nothing answers it as if a
    /// mouse rested there, and goes back to where a pointing device left
    /// it. Not while a button or a finger holds it.
    pub(crate) fn put_pointer_away(&mut self, time: InputTime) {
        let held = !self.seat.pointer.pressed().is_empty()
            || self.pressed_button.is_some()
            || self.touches.values().any(|finger| {
                matches!(
                    finger,
                    crate::touch::Finger::Pointer | crate::touch::Finger::Untouched(_)
                )
            });
        if self.pointer_away || held {
            return;
        }
        self.pointer_away = true;
        if let Some(home) = self.pointer_home.take() {
            self.shell.pointer = home;
            self.update_hot_corner(home);
        }
        self.let_snap_layouts_go();
        self.overview_pointer_away();
        self.repoint(time);
        self.queue_frame();
    }

    pub(crate) fn take_pointer_for_finger(&mut self) {
        self.pointer_away = false;
        self.pointer_home.get_or_insert(self.shell.pointer);
    }

    pub(crate) fn rest_pointer(&mut self) {
        if self.shell.cursor.rest() {
            self.queue_frame();
        }
    }

    pub(crate) fn rest_still_pointer(&mut self, now: Instant) {
        let Some(at) = (self.shell.desktop.behaviour.pointer_hides_when_still)
            .and_then(|after| self.shell.cursor.rests_at(after))
        else {
            return;
        };
        if at > now {
            self.frame_at(at);
        } else if self.seat.pointer.pressed().is_empty() {
            self.rest_pointer();
        }
    }

    pub(crate) fn answer_titlebar_buttons(&mut self, now: Instant) {
        let taken = self.switcher_shown()
            || self.overview_active()
            || self.locked()
            || self.pointer_away
            || self.seat.pointer.is_grabbed();
        let under = (!taken)
            .then(|| self.titlebar_button_under(self.shell.pointer))
            .flatten();
        let pressed = self.pressed_button;
        let quick = self.shell.desktop.animations.spring(Spring::QUICK);
        for window in &mut self.shell.windows {
            let buttons = [
                WindowButton::Close,
                WindowButton::Maximize,
                WindowButton::Minimize,
            ];
            for (button, answers) in buttons.into_iter().zip(&mut window.buttons) {
                let this = Some((window.id, button));
                let to = if pressed == this {
                    2.0
                } else if under == this && pressed.is_none() {
                    1.0
                } else {
                    0.0
                };
                if (answers.target() - to).abs() > f64::EPSILON {
                    *answers = answers.toward(to, quick, now);
                }
            }
        }
    }

    pub(crate) fn pointer_moved_by(
        &mut self,
        delta: Point<f64, Logical>,
        unaccelerated: Point<f64, Logical>,
        time: InputTime,
    ) {
        if self.input_capture.taken() {
            self.seat_used();
            self.capture_motion(delta, time);
            return;
        }
        let under = self.surface_under(self.shell.pointer);
        self.pointer_relative_motion(under.as_ref(), delta, unaccelerated, time);
        let hold = under.as_ref().and_then(|hit| Some((hit, self.hold(hit)?)));
        let kind = match &hold {
            Some((_, Hold::Locked)) => "locked",
            Some((_, Hold::Confined(_))) => "confined",
            None => "free",
        };
        let at = self.shell.pointer;
        self.backend.log_event(
            "input",
            format_args!(
                "motion dx={:.2} dy={:.2} hold={kind} x={:.1} y={:.1}",
                delta.x, delta.y, at.x, at.y
            ),
        );
        let delta = match hold {
            Some((_, Hold::Locked)) => {
                self.seat_used();
                self.pointer_frame();
                return;
            }
            Some((hit, Hold::Confined(region))) => self.confined(delta, hit, region.as_ref()),
            None => delta,
        };
        let moved = self.shell.pointer + delta;
        let kept = self.clamp_to_layout(moved);
        let from = self.shell.pointer;
        self.push_corner(kept, moved - kept);
        self.pointer_moved(kept, time);
        self.cross_barriers(from, moved);
    }

    fn hot_corner_blocked(&self) -> bool {
        self.seat.pointer.is_grabbed()
            || !self.seat.pointer.pressed().is_empty()
            || self.pressed_button.is_some()
            || self.seat.touch.holds_window()
            || self.seat.touch.grab().is_some()
            || self.overview_pressed()
    }

    pub(crate) fn update_hot_corner(
        &mut self,
        at: Point<f64, Logical>,
    ) -> Option<(usize, Point<f64, Logical>)> {
        let (index, corner) =
            self.shell
                .outputs
                .iter()
                .enumerate()
                .find_map(|(index, output)| {
                    let area = output_area(output).to_f64();
                    area.contains(at).then_some((index, area.loc))
                })?;
        if (at.x - corner.x).max(at.y - corner.y) > CORNER_REARM {
            self.hot_corner = HotCorner::default();
            return None;
        }
        if self.hot_corner_blocked() {
            self.hot_corner.disarm();
            return None;
        }
        Some((index, corner))
    }

    fn push_corner(&mut self, at: Point<f64, Logical>, past: Point<f64, Logical>) {
        let Some((index, corner)) = self.update_hot_corner(at) else {
            return;
        };
        let pushed = (-past.x).max(0.0) + (-past.y).max(0.0);
        let cornered = at.x < corner.x + 1.0 && at.y < corner.y + 1.0;
        if !self.hot_corner.armed
            || !cornered
            || pushed == 0.0
            || !self.shell.desktop.behaviour.hot_corner
            || self.desktop_out_of_reach()
            || self.stream_has_input_on(&self.shell.outputs[index])
        {
            return;
        }
        let hot = &mut self.hot_corner;
        let now = Instant::now();
        if hot
            .since
            .is_none_or(|since| now.duration_since(since) > CORNER_TIME)
        {
            hot.since = Some(now);
            hot.pressure = 0.0;
        }
        hot.pressure += pushed;
        if hot.pressure < CORNER_PRESSURE {
            return;
        }
        hot.armed = false;
        let output = &self.shell.outputs[index];
        let filled = self
            .shell
            .windows
            .iter()
            .any(|window| window.covers(output) && self.shell.shows(window));
        if !self.locked() && !filled {
            self.toggle_overview();
        }
    }

    pub(crate) fn repoint(&mut self, time: InputTime) {
        self.release_closed_menus(time);
        let location = self.shell.pointer;
        let (focus, edge) = self.pointed_at(location);
        if !self.seat.pointer.is_grabbed() {
            self.shell.cursor.hold(edge.map(Edges::cursor));
        }
        self.pointer_motion(focus, location, time);
        self.pointer_frame();
        self.take_hold();
    }

    /// Tells clients what the pointer is over, should a surface have come,
    /// gone or moved under it since it last moved; checked as each frame is
    /// drawn, which is when what is under it changes on screen.
    pub(crate) fn repick(&mut self) {
        if self.seat.pointer.is_grabbed() || self.input_capture.taken() {
            return;
        }
        let (under, _) = self.pointed_at(self.shell.pointer);
        if under.as_ref() != self.seat.pointer.focus_hit() {
            self.repoint(InputTime::now());
        }
    }

    pub(crate) fn pointer_button(&mut self, button: u32, state: ButtonState, time: InputTime) {
        self.seat_used();
        if self.capture_button(button, state == ButtonState::Pressed, time) {
            return;
        }
        if state == ButtonState::Pressed {
            self.super_tap = SuperTap::Up;
            if self.close_menus_elsewhere(self.shell.pointer, time)
                || (!self.picking()
                    && (self.press_lost_stream(self.shell.pointer)
                        || self.press_rotate_button(self.shell.pointer)))
            {
                self.closing_press = Some(button);
                return;
            }
            // Its release was lost, as it is when a device goes away.
            if self.closing_press == Some(button) {
                self.closing_press = None;
            }
        } else if self.closing_press == Some(button) {
            self.closing_press = None;
            return;
        }
        if self.switcher_shown() {
            self.switcher_button(state == ButtonState::Pressed);
            return;
        }
        // Panels and the dock over the overview take their own clicks, but
        // for a window let go over them.
        let over_layer = self.layer_above(self.shell.pointer).is_some();
        if self.overview_active() && (!over_layer || self.overview_pressed()) {
            self.overview_button(state == ButtonState::Pressed);
            return;
        }
        let serial = Serial::next();
        match state {
            ButtonState::Pressed if !self.seat.pointer.is_grabbed() => {
                if self.press(button, serial) {
                    // Taken by the compositor: the grab, if one began, still
                    // counts the button as held.
                    if self.seat.pointer.is_grabbed() {
                        self.pointer_button_motion(button, state, serial, time);
                    }
                    self.pointer_frame();
                    return;
                }
            }
            ButtonState::Released => {
                if let Some((id, pressed)) = self.pressed_button.take() {
                    if self.titlebar_button_under(self.shell.pointer) == Some((id, pressed)) {
                        self.activate_button(id, pressed);
                    }
                    return;
                }
            }
            ButtonState::Pressed => {}
        }
        self.pointer_button_motion(button, state, serial, time);
        self.pointer_frame();
    }

    pub(crate) fn close_menus_elsewhere(
        &mut self,
        location: Point<f64, Logical>,
        time: InputTime,
    ) -> bool {
        let Some(menus) = &self.seat.menus else {
            return false;
        };
        let open = !menus.ended();
        let inside = menus
            .current()
            .zip(self.surface_under(location))
            .is_some_and(|(menu, (surface, _))| menu.id().same_client_as(&surface.id()));
        if inside {
            return false;
        }
        self.release_menus(time);
        open
    }

    fn release_closed_menus(&mut self, time: InputTime) {
        if self.seat.menus.as_ref().is_some_and(Menus::ended) {
            self.release_menus(time);
        }
    }

    pub(crate) fn pointer_scrolled(&mut self, frame: AxisFrame) {
        self.seat_used();
        if self.capture_scroll(&frame) {
            return;
        }
        if self.switcher_shown() {
            return;
        }
        let held = self.desktop_held();
        // Over a client holding the shortcuts, Super and the wheel are its,
        // and Super and Control with it go between workspaces.
        let modifiers = self.seat.keyboard.modifier_state();
        if modifiers.logo && modifiers.ctrl && !self.locked() && !self.desktop_out_of_reach() {
            self.super_tap = SuperTap::Up;
            if self.shortcuts_inhibited() && !self.shell.screen_loupe.active() {
                self.scroll_workspaces(&frame);
            } else {
                self.loupe_scroll(&frame);
            }
            return;
        }
        if modifiers.logo
            && !self.shortcuts_inhibited()
            && !self.locked()
            && !self.desktop_out_of_reach()
        {
            self.super_tap = SuperTap::Up;
            self.scroll_workspaces(&frame);
            return;
        }
        // The overview's own windows take no scroll, it moves along its
        // workspaces; the panels over it do take it.
        if self.overview_active()
            && !held
            && self
                .layer_above(self.seat.pointer.current_location())
                .is_none()
        {
            self.overview_scroll(&frame);
            return;
        }
        self.pointer_axis(frame);
        self.pointer_frame();
    }

    pub(crate) fn scroll_workspaces(&mut self, frame: &AxisFrame) {
        let (across, down) = frame.axis;
        let amount = match frame.v120 {
            Some((across, down)) => f64::from(if down == 0 { across } else { down }) / 120.0,
            None => (if down == 0.0 { across } else { down }) / WORKSPACE_SCROLL,
        };
        self.workspace_scroll += amount;
        let steps = self.workspace_scroll.trunc();
        self.workspace_scroll -= steps;
        if frame.stop.0 || frame.stop.1 {
            self.workspace_scroll = 0.0;
        }
        let Some(row) = self.current_row() else {
            return;
        };
        let (active, last) = (row.active_index(), row.count().saturating_sub(1));
        let index = match steps {
            0.0 => return,
            ..0.0 => active.saturating_sub(1),
            _ => (active + 1).min(last),
        };
        if !self.overview_active() {
            self.switch_workspace(index);
        } else if index != active
            && let Some(&id) = row.ids().get(index)
        {
            self.overview_workspace(id);
        }
    }

    fn super_held(&self) -> bool {
        self.seat.keyboard.modifier_state().logo
    }

    fn layer_above_over_popups(
        &self,
        point: Point<f64, Logical>,
    ) -> Option<(LayerSurface, SurfaceHit)> {
        let (layer, hit) = self.layer_above(point)?;
        let over_popups =
            layer.layer() != Layer::Top || !surface_in_tree(layer.wl_surface(), &hit.0);
        over_popups.then_some((layer, hit))
    }

    fn window_popup_under(&self, point: Point<f64, Logical>) -> Option<(WindowId, SurfaceHit)> {
        if self.overview_active() {
            return None;
        }
        let carried = self.carried_window();
        let glass = self.scratchpad_glass_at(point);
        let mut higher_frames: Vec<Rectangle<i32, Logical>> = Vec::new();
        for window in self.shell.windows.iter().rev() {
            if !self.shell.shows(window)
                || Some(window.id) == carried
                || (glass && window.workspace != crate::workspaces::SCRATCHPAD)
            {
                continue;
            }
            if self.shell.modal_child(window.id).is_none()
                && let Some(hit) = promoted_popup_under(window, point, &higher_frames)
            {
                return Some((window.id, hit));
            }
            if crate::render::surface_under(window, point).is_some()
                || (window.titlebar_height() > 0
                    && window.holds(point)
                    && Rectangle::new(
                        window.location,
                        (window.frame().size.w, window.titlebar_height()).into(),
                    )
                    .to_f64()
                    .contains(point))
            {
                return None;
            }
            higher_frames.push(window.frame());
        }
        None
    }

    pub(crate) fn surface_under(&self, point: Point<f64, Logical>) -> Option<SurfaceHit> {
        if self.locked() {
            return self.lock_surface_under(point);
        }
        if let Some(hit) = self.shell.method_popup_under(point) {
            return Some(hit);
        }
        if let Some(hit) = self
            .shell
            .x11_menu_under(point)
            .filter(|_| !self.overview_active())
        {
            return Some(hit);
        }
        if self.switcher_shown() || self.snap_layouts_under(point) {
            return None;
        }
        if let Some((_, hit)) = self.layer_above_over_popups(point) {
            return Some(hit);
        }
        if let Some((_, hit)) = self.window_popup_under(point) {
            return Some(hit);
        }
        if let Some((_, hit)) = self.layer_above(point) {
            return Some(hit);
        }
        if self.overview_active() {
            return None;
        }
        match self.window_under(point) {
            Some((id, hit)) => hit.filter(|_| self.shell.modal_child(id).is_none()),
            None if self.scratchpad_glass_at(point) => None,
            None => self.layer_below(point).map(|(_, hit)| hit),
        }
    }

    fn press(&mut self, button: u32, serial: Serial) -> bool {
        let point = self.shell.pointer;
        if self.locked() {
            self.press_lock(point);
            return false;
        }
        if self.shell.method_popup_under(point).is_some() {
            return false;
        }
        if !self.overview_active() && self.shell.x11_menu_under(point).is_some() {
            return false;
        }
        if self.snap_layouts_press(point) {
            return true;
        }
        if let Some((layer, _)) = self.layer_above_over_popups(point) {
            self.press_layer(&layer);
            return false;
        }
        if let Some((id, _)) = self.window_popup_under(point) {
            self.focus(Some(id));
            return false;
        }
        if let Some((layer, _)) = self.layer_above(point) {
            self.press_layer(&layer);
            return false;
        }
        if button == BTN_LEFT
            && let Some((id, edges)) = self.resize_target_at(point, self.press_reach())
        {
            self.focus(Some(id));
            self.start_resize(id, edges, serial, point);
            return true;
        }
        let Some((id, surface)) = self.window_under(point) else {
            // Pressed on its glass, the scratchpad goes, and the press with it.
            if self.scratchpad_glass_at(point) {
                self.hide_scratchpad(true);
                return true;
            }
            if let Some((layer, _)) = self.layer_below(point) {
                self.press_layer(&layer);
            }
            return false;
        };
        self.focus(Some(id));
        if self.shell.modal_child(id).is_some() {
            return true;
        }
        // A client holding the shortcuts has Super with the buttons too.
        let super_held = self.super_held() && !self.shortcuts_inhibited();
        let resize_button = if self.shell.desktop.behaviour.resize_with_right_button {
            BTN_RIGHT
        } else {
            BTN_MIDDLE
        };
        if super_held && (button == BTN_LEFT || button == resize_button) {
            if button == BTN_LEFT {
                self.start_move(id, serial, point, false);
            } else if let Some(frame) = self.shell.window(id).map(Window::frame) {
                self.start_resize(id, Edges::nearest(frame, point), serial, point);
            }
            return true;
        }
        let menu_button = if resize_button == BTN_RIGHT {
            BTN_MIDDLE
        } else {
            BTN_RIGHT
        };
        if super_held && button == menu_button {
            self.show_window_menu(id, point);
            return true;
        }
        if surface.is_some() {
            return false;
        }
        // The titlebar.
        if button == BTN_RIGHT {
            self.show_window_menu(id, point);
        }
        if button != BTN_LEFT {
            return true;
        }
        if let Some(pressed) = self.titlebar_button_under(point) {
            self.pressed_button = Some(pressed);
            return true;
        }
        let now = Instant::now();
        match self.last_titlebar_click.take() {
            Some((clicked, at)) if clicked == id && now.duration_since(at) <= DOUBLE_CLICK => {
                let maximized = self.shell.window(id).is_some_and(Window::maximized);
                self.set_maximized(id, !maximized);
            }
            _ => {
                self.last_titlebar_click = Some((id, now));
                self.start_move(id, serial, point, self.pointer_is_touch());
            }
        }
        true
    }

    fn pointer_is_touch(&self) -> bool {
        self.touches
            .values()
            .any(|finger| matches!(finger, crate::touch::Finger::Pointer))
    }

    fn press_reach(&self) -> i32 {
        let finger = self.touches.values().any(|finger| {
            matches!(
                finger,
                crate::touch::Finger::Pointer | crate::touch::Finger::Untouched(_)
            )
        });
        if finger { FINGER_BORDER } else { BORDER }
    }

    fn pointed_at(&self, point: Point<f64, Logical>) -> (Option<SurfaceHit>, Option<Edges>) {
        if self.input_capture.taken() || self.pointer_away {
            return (None, None);
        }
        let edges = (!self.seat.pointer.is_grabbed())
            .then(|| self.edge_under(point))
            .flatten();
        match edges {
            Some(edges) => (None, Some(edges)),
            None => (self.surface_under(point), None),
        }
    }

    fn edge_under(&self, point: Point<f64, Logical>) -> Option<Edges> {
        let taken = self.locked()
            || self.overview_active()
            || self.switcher_shown()
            || self.shell.method_popup_under(point).is_some()
            || self.shell.x11_menu_under(point).is_some()
            || self.snap_layouts_under(point)
            || self.window_popup_under(point).is_some()
            || self.layer_above(point).is_some();
        if taken {
            return None;
        }
        self.resize_target_at(point, BORDER).map(|(_, edges)| edges)
    }

    pub(crate) fn resize_target_at(
        &self,
        point: Point<f64, Logical>,
        reach: i32,
    ) -> Option<(WindowId, Edges)> {
        let border = self.shell.desktop.look.border;
        let tiles: Vec<(WindowId, Option<&Output>, Rectangle<f64, Logical>)> = self
            .shell
            .windows
            .iter()
            .filter(|window| window.tile().is_some() && self.shell.shows(window))
            .map(|window| {
                let frame = window.bordered_frame(border).to_f64();
                (window.id, window.filling(), frame)
            })
            .collect();
        for window in self
            .shell
            .windows
            .iter()
            .rev()
            .filter(|window| self.shell.shows(window))
        {
            let is_tile = window.tile().is_some();
            if is_tile {
                let edges = self.seam_edges(window, &tiles, point, reach);
                if edges != Edges::default() {
                    return self
                        .resized_edges(window.id, edges)
                        .map(|(edges, _)| (window.id, edges));
                }
            }
            let frame = window.frame();
            // From outside its border, which resizes it too.
            let reach = reach + window.border_width(border);
            let outer = Rectangle::new(
                frame.loc - Point::from((reach, reach)),
                frame.size + (2 * reach, 2 * reach).into(),
            );
            if !outer.to_f64().contains(point) {
                continue;
            }
            if window.holds(point)
                || window.fills()
                || !window.can_resize()
                || self.shell.modal_child(window.id).is_some()
            {
                return None;
            }
            // Over a tile beside it, only the strip along the room between
            // them resizes them, which is not here.
            let over_tile = tiles
                .iter()
                .any(|&(other, _, frame)| other != window.id && frame.contains(point));
            if is_tile && over_tile {
                continue;
            }
            let (x, y) = (point.x, point.y);
            let (left, top) = (f64::from(frame.loc.x), f64::from(frame.loc.y));
            let (right, bottom) = (
                left + f64::from(frame.size.w),
                top + f64::from(frame.size.h),
            );
            let corner = f64::from(CORNER);
            let edges = Edges {
                left: x < left + corner,
                right: x >= right - corner,
                top: y < top + corner,
                bottom: y >= bottom - corner,
                centred: false,
            };
            // Where it resizes by none of them, the press goes to what
            // lies behind.
            return self
                .resized_edges(window.id, edges)
                .map(|(edges, _)| (window.id, edges));
        }
        None
    }

    fn seam_edges(
        &self,
        window: &Window,
        tiles: &[(WindowId, Option<&Output>, Rectangle<f64, Logical>)],
        point: Point<f64, Logical>,
        reach: i32,
    ) -> Edges {
        let mut edges = Edges::default();
        let Some(&(_, on, frame)) = tiles.iter().find(|&&(id, ..)| id == window.id) else {
            return edges;
        };
        let gap = f64::from(self.shell.desktop.behaviour.tile_gaps.inner);
        let half = gap.max(f64::from(reach)) / 2.0;
        let apart = gap + f64::from(tiling::SLACK);
        // From `end` of one to `start` of the other, along `along` from
        // `from` to `to`.
        let in_room = |end: f64, start: f64, at: f64, (from, to): (f64, f64), along: f64| {
            (0.0..=apart).contains(&(start - end))
                && (at - f64::midpoint(end, start)).abs() <= half
                && (from - half..=to + half).contains(&along)
        };
        let (left, top) = (frame.loc.x, frame.loc.y);
        let (right, bottom) = (left + frame.size.w, top + frame.size.h);
        for &(other, other_on, beside) in tiles {
            if other == window.id || other_on != on {
                continue;
            }
            let (other_left, other_top) = (beside.loc.x, beside.loc.y);
            let (other_right, other_bottom) =
                (other_left + beside.size.w, other_top + beside.size.h);
            let level = top < other_bottom && other_top < bottom;
            let above = left < other_right && other_left < right;
            let (x, y) = (point.x, point.y);
            if level {
                edges.right |= in_room(right, other_left, x, (top, bottom), y);
                edges.left |= in_room(other_right, left, x, (top, bottom), y);
            }
            if above {
                edges.bottom |= in_room(bottom, other_top, y, (left, right), x);
                edges.top |= in_room(other_bottom, top, y, (left, right), x);
            }
        }
        // Near its end, a corner, as along any window's border.
        let corner = f64::from(CORNER);
        if edges.left || edges.right {
            edges.top |= point.y < top + corner;
            edges.bottom |= point.y >= bottom - corner;
        }
        if edges.top || edges.bottom {
            edges.left |= point.x < left + corner;
            edges.right |= point.x >= right - corner;
        }
        edges
    }

    pub(crate) fn start_move(
        &mut self,
        id: WindowId,
        serial: Serial,
        start: Point<f64, Logical>,
        by_touch: bool,
    ) {
        if let Some(grab) = self.move_grab(id, start, by_touch) {
            self.set_pointer_grab(PointerGrab::Move(grab), serial, true);
            self.update_hot_corner(self.shell.pointer);
        }
    }

    pub(crate) fn move_grab(
        &self,
        id: WindowId,
        start: Point<f64, Logical>,
        by_touch: bool,
    ) -> Option<MoveGrab> {
        let id = self.attached_to(id).unwrap_or(id);
        let window = self
            .shell
            .window(id)
            .filter(|window| !window.fullscreen())?;
        Some(MoveGrab {
            start,
            window: id,
            origin: window.location,
            unfill: window.fitted(),
            by_touch,
        })
    }

    pub(crate) fn start_resize(
        &mut self,
        id: WindowId,
        edges: Edges,
        serial: Serial,
        start: Point<f64, Logical>,
    ) {
        if let Some(grab) = self.resize_grab(id, edges, start) {
            self.shell.cursor.hold(Some(grab.edges.cursor()));
            self.set_pointer_grab(PointerGrab::Resize(grab), serial, true);
            self.update_hot_corner(self.shell.pointer);
        }
    }

    pub(crate) fn resize_grab(
        &mut self,
        id: WindowId,
        edges: Edges,
        start: Point<f64, Logical>,
    ) -> Option<ResizeGrab> {
        self.shell
            .window(id)
            .filter(|window| !window.fills() && window.can_resize())?;
        let (mut edges, neighbours) = self.resized_edges(id, edges)?;
        for &(neighbour, edges, grabbed) in &neighbours {
            if let Some(window) = self.shell.window_mut(neighbour) {
                window.resize_anchor = Some((edges, grabbed));
                window.resize_ended = None;
                window.ask_state(XdgState::Resizing, true);
            }
        }
        let window = self.shell.window_mut(id)?;
        edges.centred = neighbours.is_empty() && window.tile().is_none() && window.modal();
        // Resized by hand, it floats at the size it is given from then on.
        if !window.fitted() {
            window.floating = None;
        }
        // Moved since it was placed, it is no longer kept there.
        window.opened.take_if(|opened| opened.at != window.location);
        let grabbed = window.frame();
        window.resize_anchor = Some((edges, grabbed));
        window.resize_ended = None;
        window.ask_state(XdgState::Resizing, true);
        Some(ResizeGrab {
            start,
            window: id,
            edges,
            grabbed,
            neighbours,
        })
    }

    fn resized_edges(&self, id: WindowId, edges: Edges) -> Option<(Edges, Vec<Following>)> {
        let Some(following) = self.tiles_following(id, edges) else {
            return Some((edges, Vec::new()));
        };
        // A tile keeps its edges against the output's there; the others
        // follow the pointer, with the tiles across them or free.
        let tile = self.shell.window(id)?.tile()?;
        let free = tile.inner(edges);
        let neighbours: Vec<Following> = following
            .into_iter()
            .filter(|&(other, ..)| other != id)
            .collect();
        (free != Edges::default()).then_some((free, neighbours))
    }

    fn tiles_following(&self, id: WindowId, edges: Edges) -> Option<Vec<Following>> {
        let is_tiled = |window: &&Window| window.tile().is_some();
        let output = self.shell.window(id).filter(is_tiled)?.filling().cloned();
        let tiles: Vec<(WindowId, Rectangle<i32, Logical>)> = self
            .shell
            .windows
            .iter()
            .filter(|other| {
                is_tiled(other) && other.filling() == output.as_ref() && self.shell.shows(other)
            })
            .map(|other| (other.id, other.frame()))
            .collect();
        let gap = self.shell.desktop.behaviour.tile_gaps.inner;
        let border = self.shell.desktop.look.border;
        // Their borders meet across the room between them.
        let bordered: Vec<(WindowId, Rectangle<i32, Logical>)> = tiles
            .iter()
            .filter_map(|&(tile, _)| {
                let window = self.shell.window(tile)?;
                Some((tile, window.bordered_frame(border)))
            })
            .collect();
        Some(
            along_edges(id, edges, &bordered, gap)
                .into_iter()
                .filter_map(|(other, edges)| {
                    let &(_, frame) = tiles.iter().find(|&&(tile, _)| tile == other)?;
                    Some((other, edges, frame))
                })
                .collect(),
        )
    }

    /// `delta` held so that none of the windows resized together at their
    /// edges from their frames when grabbed goes past the smallest or
    /// largest size its client allows, for their edges to keep meeting.
    pub(crate) fn held_delta(
        &self,
        resized: impl IntoIterator<Item = Following>,
        delta: Point<i32, Logical>,
    ) -> Point<i32, Logical> {
        let narrowest = Titlebar::minimum_width(&self.shell.desktop.look);
        let (mut low, mut high) = ([i32::MIN; 2], [i32::MAX; 2]);
        for (id, edges, grabbed) in resized {
            let Some(window) = self.shell.window(id) else {
                continue;
            };
            let (min, max) = window.frame_bounds(narrowest);
            let axes = [
                (edges.left, edges.right, grabbed.size.w, min.w, max.w),
                (edges.top, edges.bottom, grabbed.size.h, min.h, max.h),
            ];
            for (axis, (start, end, size, min, max)) in axes.into_iter().enumerate() {
                let (from, to) = match (start, end) {
                    (true, _) => (size - max, size - min),
                    (_, true) => (min - size, max - size),
                    _ => continue,
                };
                low[axis] = low[axis].max(from);
                high[axis] = high[axis].min(to);
            }
        }
        // Grabbed past what one allows already, they go as the pointer does.
        let hold = |delta: i32, axis: usize| {
            if low[axis] <= high[axis] {
                delta.clamp(low[axis], high[axis])
            } else {
                delta
            }
        };
        (hold(delta.x, 0), hold(delta.y, 1)).into()
    }

    pub(crate) fn end_resize(&mut self, id: WindowId, neighbours: &[WindowId]) {
        self.shell.cursor.hold(None);
        let resized: Vec<WindowId> = std::iter::once(id)
            .chain(neighbours.iter().copied())
            .collect();
        let ended = Instant::now();
        for &id in &resized {
            if let Some(window) = self.shell.window_mut(id) {
                window.resize_configure = false;
                window.resize_ended = Some(ended);
                window.ask_state(XdgState::Resizing, false);
                window.configure();
            }
        }
        self.keep_tiles(&resized);
    }

    fn unfill_for_drag(&mut self, grab: &mut MoveGrab, location: Point<f64, Logical>) -> bool {
        let start = grab.start;
        let delta = location - start;
        if delta.x.hypot(delta.y) < UNFILL_DISTANCE {
            return false;
        }
        grab.unfill = false;
        // Dragged far enough, a maximized window goes back to its
        // floating size under the pointer, held at the same share of its
        // width.
        let Some(window) = self.shell.window(grab.window) else {
            return false;
        };
        let filled = window.frame();
        let share = if filled.size.w > 0 {
            (start.x - f64::from(filled.loc.x)) / f64::from(filled.size.w)
        } else {
            0.5
        };
        self.float(grab.window);
        let Some(size) = self
            .shell
            .window(grab.window)
            .map(|window| window.target_frame().size)
        else {
            return false;
        };
        let down = (start.y - f64::from(filled.loc.y)).min(f64::from(size.h) / 2.0);
        grab.origin =
            Point::from((start.x - share * f64::from(size.w), start.y - down)).to_i32_round();
        // Where it would be with the pointer still at the start, as it
        // shows filling the output, for its shrinking to follow the
        // pointer from there.
        self.move_to(grab.window, grab.origin);
        true
    }

    fn clamp_touch_move(
        &self,
        id: WindowId,
        to: Point<i32, Logical>,
        location: Point<f64, Logical>,
    ) -> Point<i32, Logical> {
        let Some(frame) = self.shell.window(id).map(Window::target_frame) else {
            return to;
        };
        let on = |point: Point<f64, Logical>| {
            self.shell
                .outputs
                .iter()
                .find(|output| output_area(output).to_f64().contains(point))
        };
        let output = on(location)
            .cloned()
            .or_else(|| self.output_at(crate::window::center(frame)));
        let Some(output) = output else {
            return to;
        };
        clamp_touch_drag(
            to,
            frame.size.w,
            location,
            output_area(&output),
            crate::layers::usable_area(&output),
            |beyond| on(beyond).is_some(),
        )
    }

    pub(crate) fn drag_window(&mut self, grab: &mut MoveGrab, location: Point<f64, Logical>) {
        if grab.unfill && !self.unfill_for_drag(grab, location) {
            return;
        }
        let raw_to = grab.origin + (location - grab.start).to_i32_round();
        let to = if grab.by_touch {
            self.clamp_touch_move(grab.window, raw_to, location)
        } else {
            raw_to
        };
        // A press that drags the window is no click, nor the first of two.
        if raw_to != grab.origin {
            self.last_titlebar_click = None;
        }
        if let Some(window) = self.shell.window_mut(grab.window) {
            let by = (to - window.location).to_f64();
            if let Some(motion) = &mut window.motion {
                motion.shift(by);
            }
            if let Some((shown, _)) = &mut window.reshape_from {
                shown.frame.loc += by;
            }
            if let Some(lamp) = &mut window.lamp {
                lamp.shift(by);
            }
        }
        self.move_to(grab.window, to);
        self.hold_against_edges(grab.window, location, grab.by_touch);
    }

    fn hold_against_edges(&mut self, id: WindowId, point: Point<f64, Logical>, by_touch: bool) {
        let tiles = self.shell.desktop.behaviour.edge_tiling
            && self
                .shell
                .window(id)
                .is_some_and(|window| !window.picture_in_picture && !window.is_fixed_size());
        let snap = tiles.then(|| self.snap_at(id, point, by_touch)).flatten();
        let Some((output, snap)) = snap else {
            self.shell.snapping = None;
            return;
        };
        let now = Instant::now();
        match &mut self.shell.snapping {
            Some(snapping) if snapping.window == id => {
                if snapping.snap != snap || snapping.output != output {
                    snapping.retarget(output, snap, now);
                }
            }
            _ => {
                let Some(frame) = self.shell.window(id).map(Window::frame) else {
                    return;
                };
                let animations = self.shell.desktop.animations;
                let gaps = self.shell.desktop.behaviour.tile_gaps;
                self.shell.snapping = Some(Snapping::new(
                    id, output, snap, gaps, frame, now, animations,
                ));
            }
        }
    }

    fn snap_at(
        &self,
        dragged: WindowId,
        point: Point<f64, Logical>,
        by_touch: bool,
    ) -> Option<(Output, Snap)> {
        let on = |point: Point<f64, Logical>| {
            self.shell
                .outputs
                .iter()
                .find(|output| output_area(output).to_f64().contains(point))
        };
        let output = on(point)?;
        let snap = match tiling::snap_at(
            point,
            output_area(output),
            crate::layers::usable_area(output),
            by_touch,
            |beyond| on(beyond).is_some(),
        )? {
            Snap::Tile(tile) => Snap::Tile(self.tile_beside(dragged, output, tile)),
            Snap::Maximize => {
                let window = self.shell.window(dragged)?;
                if !self.can_maximize_window(window, Some(output)) {
                    return None;
                }
                Snap::Maximize
            }
        };
        Some((output.clone(), snap))
    }

    pub(crate) fn tile_beside(&self, id: WindowId, output: &Output, tile: Tile) -> Tile {
        tile.beside(
            self.shell
                .windows
                .iter()
                .filter(|other| {
                    other.id != id && other.filling() == Some(output) && self.shell.shows(other)
                })
                .filter_map(Window::tile),
        )
    }

    pub(crate) fn drop_window(&mut self, id: WindowId, origin: Point<i32, Logical>) {
        if self.corner_picture_in_picture(id) {
            return;
        }
        let Some(snapping) = self
            .shell
            .snapping
            .take()
            .filter(|snapping| snapping.window == id)
        else {
            return;
        };
        let output = snapping.output;
        let fit = match snapping.snap {
            Snap::Maximize => {
                if self
                    .shell
                    .window(id)
                    .is_none_or(|window| !self.can_maximize_window(window, Some(&output)))
                {
                    return;
                }
                Fit::Maximized { output, from: None }
            }
            Snap::Tile(tile) => {
                if self.shell.window(id).is_some_and(Window::is_fixed_size) {
                    return;
                }
                Fit::Tiled { output, tile }
            }
        };
        self.arrange(id, fit, None);
        if let Some(floating) = self
            .shell
            .window_mut(id)
            .and_then(|window| window.floating.as_mut())
        {
            floating.loc = origin;
        }
    }
}

pub(crate) fn clamp_touch_drag(
    to: Point<i32, Logical>,
    width: i32,
    location: Point<f64, Logical>,
    area: Rectangle<i32, Logical>,
    usable: Rectangle<i32, Logical>,
    open: impl Fn(Point<f64, Logical>) -> bool,
) -> Point<i32, Logical> {
    let bounds = area.to_f64();
    let (left, top) = (bounds.loc.x, bounds.loc.y);
    let (right, bottom) = (left + bounds.size.w, top + bounds.size.h);
    let probe_x = location.x.clamp(left, (right - 1.0).max(left));
    let probe_y = location.y.clamp(top, (bottom - 1.0).max(top));
    let strip = MIN_VISIBLE_STRIP.min(width.max(1)).min(area.size.w.max(1));
    let mut clamped = to;
    if !open((left - 1.0, probe_y).into()) {
        clamped.x = clamped.x.max(area.loc.x + strip - width);
    }
    if !open((right, probe_y).into()) {
        clamped.x = clamped.x.min(area.loc.x + area.size.w - strip);
    }
    if !open((probe_x, bottom).into()) {
        clamped.y = clamped
            .y
            .min((usable.loc.y + usable.size.h - MIN_VISIBLE_STRIP).max(usable.loc.y));
    }
    if !open((probe_x, top - 1.0).into()) {
        clamped.y = clamped.y.max(usable.loc.y);
    }
    clamped
}

#[cfg(test)]
mod tests {
    use std::{
        os::{fd::AsFd, unix::net::UnixStream},
        time::{Duration, Instant},
    };

    use calloop::EventLoop;
    use wayland_client::{
        Connection, Dispatch, QueueHandle,
        globals::{GlobalListContents, registry_queue_init},
        protocol::{
            wl_buffer::WlBuffer, wl_compositor::WlCompositor, wl_registry::WlRegistry,
            wl_shm::WlShm, wl_shm_pool::WlShmPool, wl_surface::WlSurface,
        },
    };
    use wayland_protocols::xdg::shell::client::{
        xdg_surface::{self, XdgSurface},
        xdg_toplevel::XdgToplevel,
        xdg_wm_base::{self, XdgWmBase},
    };
    use wayland_protocols_wlr::layer_shell::v1::client::{
        zwlr_layer_shell_v1::{Layer, ZwlrLayerShellV1},
        zwlr_layer_surface_v1::{self, Anchor, ZwlrLayerSurfaceV1},
    };

    use super::*;
    use crate::{
        config::{BackendKind, Config, SettingsSource},
        geometry::Size,
        layers::usable_area,
    };

    #[derive(Default)]
    struct DragClient {
        window_configured: bool,
        bar_configured: bool,
    }

    macro_rules! ignore_dispatch {
        ($($ty:ty),+ $(,)?) => {
            $(
                impl Dispatch<$ty, ()> for DragClient {
                    fn event(
                        _: &mut Self,
                        _: &$ty,
                        _: <$ty as wayland_client::Proxy>::Event,
                        (): &(),
                        _: &Connection,
                        _: &QueueHandle<Self>,
                    ) {}
                }
            )+
        };
    }

    ignore_dispatch!(
        WlCompositor,
        WlShm,
        WlShmPool,
        WlBuffer,
        WlSurface,
        XdgToplevel,
        ZwlrLayerShellV1,
    );

    impl Dispatch<WlRegistry, GlobalListContents> for DragClient {
        fn event(
            _: &mut Self,
            _: &WlRegistry,
            _: wayland_client::protocol::wl_registry::Event,
            _: &GlobalListContents,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    impl Dispatch<XdgWmBase, ()> for DragClient {
        fn event(
            _: &mut Self,
            wm: &XdgWmBase,
            event: xdg_wm_base::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let xdg_wm_base::Event::Ping { serial } = event {
                wm.pong(serial);
            }
        }
    }

    impl Dispatch<XdgSurface, ()> for DragClient {
        fn event(
            state: &mut Self,
            surface: &XdgSurface,
            event: xdg_surface::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let xdg_surface::Event::Configure { serial } = event {
                surface.ack_configure(serial);
                state.window_configured = true;
            }
        }
    }

    impl Dispatch<ZwlrLayerSurfaceV1, ()> for DragClient {
        fn event(
            state: &mut Self,
            surface: &ZwlrLayerSurfaceV1,
            event: zwlr_layer_surface_v1::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let zwlr_layer_surface_v1::Event::Configure { serial, .. } = event {
                surface.ack_configure(serial);
                state.bar_configured = true;
            }
        }
    }

    fn shm_buffer(shm: &WlShm, width: i32, height: i32, qh: &QueueHandle<DragClient>) -> WlBuffer {
        let len = (width * height * 4).cast_unsigned();
        let file = tempfile::tempfile().expect("shm file");
        file.set_len(u64::from(len)).expect("set len");
        let pool = shm.create_pool(file.as_fd(), len.cast_signed(), qh, ());
        pool.create_buffer(
            0,
            width,
            height,
            width * 4,
            wayland_client::protocol::wl_shm::Format::Argb8888,
            qh,
            (),
        )
    }

    fn spawn_window_and_bar(
        client_end: UnixStream,
        ready_tx: std::sync::mpsc::Sender<()>,
        done_rx: std::sync::mpsc::Receiver<()>,
    ) -> std::thread::JoinHandle<()> {
        std::thread::spawn(move || {
            let conn = Connection::from_socket(client_end).expect("wayland connection");
            let (globals, mut queue) = registry_queue_init::<DragClient>(&conn).expect("registry");
            let qh = queue.handle();
            let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("wl_compositor");
            let shm: WlShm = globals.bind(&qh, 1..=1, ()).expect("wl_shm");
            let wm_base: XdgWmBase = globals.bind(&qh, 1..=6, ()).expect("xdg_wm_base");
            let layers: ZwlrLayerShellV1 = globals.bind(&qh, 1..=4, ()).expect("layer_shell");

            let bar_surf = compositor.create_surface(&qh, ());
            let bar =
                layers.get_layer_surface(&bar_surf, None, Layer::Top, "panel".to_owned(), &qh, ());
            bar.set_anchor(Anchor::Top | Anchor::Left | Anchor::Right);
            bar.set_size(0, 32);
            bar.set_exclusive_zone(32);
            bar_surf.commit();

            let win_surf = compositor.create_surface(&qh, ());
            let xdg_surface = wm_base.get_xdg_surface(&win_surf, &qh, ());
            let _toplevel = xdg_surface.get_toplevel(&qh, ());
            win_surf.commit();

            let mut client = DragClient::default();
            while !client.window_configured || !client.bar_configured {
                queue.blocking_dispatch(&mut client).expect("configure");
            }
            let bar_buf = shm_buffer(&shm, 800, 32, &qh);
            bar_surf.attach(Some(&bar_buf), 0, 0);
            bar_surf.commit();

            let win_buf = shm_buffer(&shm, 300, 200, &qh);
            win_surf.attach(Some(&win_buf), 0, 0);
            win_surf.commit();

            queue.roundtrip(&mut client).expect("mapped");
            ready_tx.send(()).expect("ready");
            let _ = done_rx.recv();
        })
    }

    #[test]
    fn clamp_touch_drag_keeps_titlebar_below_top_bar_and_strips_reachable() {
        let area = Rectangle::new((0, 0).into(), (1000, 800).into());
        let usable = Rectangle::new((0, 32).into(), (1000, 768).into());
        let clamp = |to: (i32, i32), loc: (f64, f64)| {
            clamp_touch_drag(to.into(), 400, loc.into(), area, usable, |_| false)
        };

        assert_eq!(clamp((100, -20), (200.0, 10.0)), (100, 32).into());
        assert_eq!(clamp((-500, 200), (10.0, 220.0)), (-352, 200).into());
        assert_eq!(clamp((980, 200), (990.0, 220.0)), (952, 200).into());
        assert_eq!(clamp((100, 790), (200.0, 795.0)), (100, 752).into());
    }

    #[test]
    fn clamp_touch_drag_stays_above_bottom_panel() {
        let area = Rectangle::new((0, 0).into(), (1000, 800).into());
        let usable = Rectangle::new((0, 32).into(), (1000, 720).into());
        assert_eq!(
            clamp_touch_drag(
                (100, 740).into(),
                400,
                (200.0, 795.0).into(),
                area,
                usable,
                |_| false,
            ),
            (100, 704).into()
        );

        let tight = Rectangle::new((0, 32).into(), (1000, 20).into());
        assert_eq!(
            clamp_touch_drag(
                (100, 740).into(),
                400,
                (200.0, 795.0).into(),
                area,
                tight,
                |_| false,
            ),
            (100, 32).into()
        );
    }

    #[test]
    fn clamp_touch_drag_leaves_shared_multi_monitor_seam_unclamped() {
        let top_out = Rectangle::new((0, 0).into(), (1000, 800).into());
        let bot_out = Rectangle::new((0, 800).into(), (1000, 800).into());
        let top_usable = Rectangle::new((0, 32).into(), (1000, 768).into());
        let bot_usable = Rectangle::new((0, 832).into(), (1000, 768).into());
        let open = |point: Point<f64, Logical>| {
            top_out.to_f64().contains(point) || bot_out.to_f64().contains(point)
        };

        // Dragging up across the shared seam from the bottom monitor stays unclamped.
        assert_eq!(
            clamp_touch_drag(
                (200, 780).into(),
                400,
                (300.0, 810.0).into(),
                bot_out,
                bot_usable,
                open
            ),
            (200, 780).into()
        );
        // Dragging down across the shared seam from the top monitor stays unclamped.
        assert_eq!(
            clamp_touch_drag(
                (200, 790).into(),
                400,
                (300.0, 795.0).into(),
                top_out,
                top_usable,
                open
            ),
            (200, 790).into()
        );
        // The outer top wall of the top monitor still clamps flush below its top bar.
        assert_eq!(
            clamp_touch_drag(
                (200, -10).into(),
                400,
                (300.0, 5.0).into(),
                top_out,
                top_usable,
                open
            ),
            (200, 32).into()
        );
    }

    #[test]
    fn touch_drag_clamps_against_top_bar_while_triggering_maximize_and_mouse_stays_free() {
        let mut event_loop = EventLoop::try_new().expect("event loop");
        let config = Config {
            backend: BackendKind::Headless { outputs: 1 },
            output_size: Some(Size::from((800, 600))),
            settings: SettingsSource::Fixed,
            ..Config::default()
        };
        let mut state = State::new(&config, &mut event_loop, false).expect("headless state");
        let output = state.shell.outputs[0].clone();
        let (server_end, client_end) = UnixStream::pair().expect("socket pair");
        state.add_client(server_end);

        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let handle = spawn_window_and_bar(client_end, ready_tx, done_rx);
        let deadline = Instant::now() + Duration::from_secs(5);
        while ready_rx.try_recv().is_err() {
            assert!(Instant::now() < deadline, "timed out waiting for client");
            state
                .turn(&mut event_loop, Some(Duration::from_millis(5)))
                .expect("turn");
        }

        assert_eq!(usable_area(&output).loc.y, 32);
        let id = state.shell.windows[0].id;
        state.move_to(id, (200, 100).into());

        // Touch drag sliding into the top bar clamps y to 32 yet still triggers Maximize snap.
        let mut touch_grab = state
            .move_grab(id, (300.0, 150.0).into(), true)
            .expect("touch move grab");
        state.drag_window(&mut touch_grab, (300.0, 10.0).into());
        assert_eq!(state.shell.window(id).expect("window").location.y, 32);
        assert_eq!(
            state.shell.snapping.as_ref().map(|s| s.snap),
            Some(Snap::Maximize)
        );

        // Moving back below the bar keeps the clamped position intact when dropped unsnapped.
        state.drag_window(&mut touch_grab, (300.0, 60.0).into());
        assert!(state.shell.snapping.is_none());
        let expected_y = state.shell.window(id).expect("window").location.y;
        assert_eq!(expected_y, 32);
        state.drop_window(id, touch_grab.origin);
        assert_eq!(state.shell.window(id).expect("window").location.y, 32);

        // Mouse drag to the same location moves freely past y=32 and does not snap at y=10.
        state.move_to(id, (200, 100).into());
        let mut mouse_grab = state
            .move_grab(id, (300.0, 150.0).into(), false)
            .expect("mouse move grab");
        state.drag_window(&mut mouse_grab, (300.0, 10.0).into());
        assert_eq!(state.shell.window(id).expect("window").location.y, -40);
        assert!(state.shell.snapping.is_none());

        let _ = done_tx.send(());
        handle.join().expect("client thread");
    }

    fn headless_state() -> (EventLoop<'static, State>, State) {
        let mut event_loop = EventLoop::try_new().expect("event loop");
        let config = Config {
            backend: BackendKind::Headless { outputs: 1 },
            output_size: Some(Size::from((800, 600))),
            settings: SettingsSource::Fixed,
            ..Config::default()
        };
        let state = State::new(&config, &mut event_loop, false).expect("headless state");
        (event_loop, state)
    }

    fn dummy_touch_move() -> crate::grabs::FingerGrab {
        crate::grabs::FingerGrab::Move(MoveGrab {
            start: (200.0, 100.0).into(),
            window: WindowId(1),
            origin: (150, 80).into(),
            unfill: false,
            by_touch: true,
        })
    }

    #[test]
    fn touch_window_drag_blocks_hot_corner_until_rearmed() {
        let (_loop, mut state) = headless_state();
        let time = InputTime::from_millis(10);
        state.pointer_moved((5.0, 5.0).into(), time);
        state.hold_window_by_finger(1, dummy_touch_move());

        state.pointer_moved_by((-50.0, -50.0).into(), (-50.0, -50.0).into(), time);
        assert!(!state.overview_active());

        state.touch_up_of(1, time);
        state.pointer_moved_by((-50.0, -50.0).into(), (-50.0, -50.0).into(), time);
        assert!(!state.overview_active());

        state.pointer_moved_by((40.0, 40.0).into(), (40.0, 40.0).into(), time);
        state.pointer_moved_by((-40.0, -40.0).into(), (-40.0, -40.0).into(), time);
        state.pointer_moved_by((-40.0, -40.0).into(), (-40.0, -40.0).into(), time);
        assert!(state.overview_active());
    }

    #[test]
    fn hot_corner_clears_prior_pressure_on_corner_drag_and_stays_armed_off_corner() {
        let (_loop, mut state) = headless_state();
        let time = InputTime::from_millis(10);
        state.pointer_moved((0.0, 0.0).into(), time);
        state.pointer_moved_by((-20.0, -20.0).into(), (-20.0, -20.0).into(), time);
        assert!(!state.overview_active());

        state.hold_window_by_finger(1, dummy_touch_move());
        state.touch_up_of(1, time);
        state.pointer_moved_by((-20.0, -20.0).into(), (-20.0, -20.0).into(), time);
        assert!(!state.overview_active());

        state.pointer_moved((400.0, 300.0).into(), time);
        state.hold_window_by_finger(2, dummy_touch_move());
        state.touch_up_of(2, time);
        state.pointer_moved_by((-500.0, -400.0).into(), (-500.0, -400.0).into(), time);
        assert!(state.overview_active());
    }
}
