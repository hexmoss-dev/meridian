//! What the pointer does: moving over windows, pressing on them, and taking
//! hold of their frames and titlebars.

mod grabs;

pub(crate) use self::grabs::FINGER_BORDER;
#[cfg(test)]
use self::grabs::clamp_drag;

use std::{
    cell::Cell,
    time::{Duration, Instant},
};

use wayland_server::{Resource, protocol::wl_surface::WlSurface};

use crate::{
    animation::Spring,
    compositor::{TraversalAction, with_surface_tree_downward},
    geometry::{Logical, Point, Rectangle},
    grabs::Edges,
    held_pointer::Hold,
    keyboard::SuperTap,
    layers::{Layer, LayerSurface},
    render::SurfaceHit,
    seat::{
        events::{AxisFrame, AxisSource, ButtonState, InputTime},
        menus::Menus,
    },
    serial::Serial,
    settings::WindowButton,
    shell::output_area,
    state::State,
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
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
const CORNER_PRESSURE: f64 = 60.0;
const CORNER_TIME: Duration = Duration::from_secs(1);
/// How far the pointer goes from the corner before pushing counts again.
const CORNER_REARM: f64 = 16.0;
const WORKSPACE_SCROLL: f64 = 60.0;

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
        self.pacing.trail.push(time.instant(), location);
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
        self.pointer.pointer_home = None;
        if std::mem::take(&mut self.pointer.pointer_away) {
            self.repoint(InputTime::now());
        }
    }

    /// Fingers done with the pointer, or reaching what hears touch: the
    /// pointer leaves what it was over, so nothing answers it as if a
    /// mouse rested there, and goes back to where a pointing device left
    /// it. Not while a button or a finger holds it.
    pub(crate) fn put_pointer_away(&mut self, time: InputTime) {
        let held = !self.seat.pointer.pressed().is_empty()
            || self.pointer.pressed_button.is_some()
            || self.touch.touches.values().any(|finger| {
                matches!(
                    finger,
                    crate::touch::Finger::Pointer | crate::touch::Finger::Untouched(_)
                )
            });
        if self.pointer.pointer_away || held {
            return;
        }
        self.pointer.pointer_away = true;
        if let Some(home) = self.pointer.pointer_home.take() {
            self.shell.pointer = home;
            self.update_hot_corner(home);
        }
        self.let_snap_layouts_go();
        self.overview_pointer_away();
        self.repoint(time);
        self.queue_frame();
    }

    pub(crate) fn take_pointer_for_finger(&mut self) {
        self.pointer.pointer_away = false;
        self.pointer.pointer_home.get_or_insert(self.shell.pointer);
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
            || self.pointer.pointer_away
            || self.seat.pointer.is_grabbed();
        let under = (!taken)
            .then(|| self.titlebar_button_under(self.shell.pointer))
            .flatten();
        let pressed = self.pointer.pressed_button;
        let quick = self.shell.desktop.animations.spring_calm(Spring::QUICK);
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
        if self.protocols.input_capture.taken() {
            self.seat_used();
            self.capture_motion(delta, time);
            return;
        }
        let locked = self.active_locked_hit();
        let is_locked = locked.is_some();
        let under = locked.or_else(|| self.surface_under(self.shell.pointer));
        self.pointer_relative_motion(delta, unaccelerated, time);
        let hold = if is_locked {
            under.as_ref().map(|hit| (hit, Hold::Locked))
        } else {
            under.as_ref().and_then(|hit| Some((hit, self.hold(hit)?)))
        };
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

    pub(crate) fn pointer_moved_absolute(
        &mut self,
        location: Point<f64, Logical>,
        time: InputTime,
    ) {
        if self.protocols.input_capture.taken() {
            self.seat_used();
            self.capture_motion(location - self.shell.pointer, time);
            return;
        }
        if self.active_locked_hit().is_some() {
            self.seat_used();
            self.pointer_frame();
            return;
        }
        let under = self.surface_under(self.shell.pointer);
        let hold = under.as_ref().and_then(|hit| Some((hit, self.hold(hit)?)));
        let location = match hold {
            Some((_, Hold::Locked)) => {
                self.seat_used();
                self.pointer_frame();
                return;
            }
            Some((hit, Hold::Confined(region))) => {
                let delta = self.confined(location - self.shell.pointer, hit, region.as_ref());
                self.clamp_to_layout(self.shell.pointer + delta)
            }
            None => self.clamp_to_layout(location),
        };
        self.pointer_moved(location, time);
    }

    fn hot_corner_blocked(&self) -> bool {
        self.seat.pointer.is_grabbed()
            || !self.seat.pointer.pressed().is_empty()
            || self.pointer.pressed_button.is_some()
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
            self.pointer.hot_corner = HotCorner::default();
            return None;
        }
        if self.hot_corner_blocked() {
            self.pointer.hot_corner.disarm();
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
        if !self.pointer.hot_corner.armed
            || !cornered
            || pushed == 0.0
            || !self.shell.desktop.behaviour.hot_corner
            || self.desktop_out_of_reach()
            || self.stream_has_input_on(&self.shell.outputs[index])
        {
            return;
        }
        let hot = &mut self.pointer.hot_corner;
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
        if self.seat.pointer.is_grabbed()
            || self.protocols.input_capture.taken()
            || self.active_locked_hit().is_some()
        {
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
            self.keys.super_tap = SuperTap::Up;
            if self.close_menus_elsewhere(self.shell.pointer, time)
                || (!self.picking()
                    && (self.press_lost_stream(self.shell.pointer)
                        || self.press_rotate_button(self.shell.pointer)))
            {
                self.pointer.closing_press = Some(button);
                return;
            }
            // Its release was lost, as it is when a device goes away.
            if self.pointer.closing_press == Some(button) {
                self.pointer.closing_press = None;
            }
        } else if self.pointer.closing_press == Some(button) {
            self.pointer.closing_press = None;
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
        match state {
            ButtonState::Pressed if !self.seat.pointer.is_grabbed() => {
                if self.press(button) {
                    self.clear_layer_press();
                    // Taken by the compositor: the grab, if one began, still
                    // counts the button as held.
                    if self.seat.pointer.is_grabbed() {
                        self.pointer_button_motion(button, state, Serial::next(), time);
                    }
                    self.pointer_frame();
                    return;
                }
            }
            ButtonState::Released => {
                if let Some((id, pressed)) = self.pointer.pressed_button.take() {
                    if self.titlebar_button_under(self.shell.pointer) == Some((id, pressed)) {
                        self.activate_button(id, pressed);
                    }
                    return;
                }
            }
            ButtonState::Pressed => {}
        }
        // Allocated after `press` so focus changes from the click carry an earlier serial.
        let serial = Serial::next();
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
        if open {
            self.clear_layer_press();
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
        let modifiers = self.seat.keyboard.modifier_state();
        let finger_or_continuous = matches!(
            frame.source,
            Some(AxisSource::Finger | AxisSource::Continuous)
        );
        let stopped = frame.stop.0 || frame.stop.1;
        if self.pointer.client_scrolling && finger_or_continuous {
            if stopped {
                self.pointer.client_scrolling = false;
            }
            self.pointer.workspace_scroll = 0.0;
            self.pointer_axis(frame);
            self.pointer_frame();
            return;
        }
        if !finger_or_continuous {
            self.pointer.client_scrolling = false;
        }
        // Over a client holding the shortcuts, Super and the wheel are its,
        // and Super and Control with it go between workspaces.
        if modifiers.logo && modifiers.ctrl && !self.locked() && !self.desktop_out_of_reach() {
            self.keys.super_tap = SuperTap::Up;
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
            self.keys.super_tap = SuperTap::Up;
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
        self.pointer.workspace_scroll = 0.0;
        if finger_or_continuous {
            self.pointer.client_scrolling = !stopped;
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
        self.pointer.workspace_scroll += amount;
        let steps = self.pointer.workspace_scroll.trunc();
        self.pointer.workspace_scroll -= steps;
        if frame.stop.0 || frame.stop.1 {
            self.pointer.workspace_scroll = 0.0;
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

    pub(crate) fn layer_above_over_popups(
        &self,
        point: Point<f64, Logical>,
    ) -> Option<(LayerSurface, SurfaceHit)> {
        let (layer, hit) = self.layer_above(point)?;
        let over_popups =
            layer.layer() != Layer::Top || !surface_in_tree(layer.wl_surface(), &hit.0);
        over_popups.then_some((layer, hit))
    }

    pub(crate) fn window_popup_under(
        &self,
        point: Point<f64, Logical>,
    ) -> Option<(WindowId, SurfaceHit)> {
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

    fn press(&mut self, button: u32) -> bool {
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
            && (!self.pointer_is_touch() || self.window_under(point).is_none())
            && let Some((id, edges)) = self.resize_target_at(point, self.press_reach())
        {
            self.focus(Some(id));
            self.start_resize(id, edges, Serial::next(), point);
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
                self.start_move(id, Serial::next(), point, false);
            } else if let Some(frame) = self.shell.window(id).map(Window::frame) {
                self.start_resize(id, Edges::nearest(frame, point), Serial::next(), point);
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
            self.pointer.pressed_button = Some(pressed);
            return true;
        }
        let now = Instant::now();
        match self.pointer.last_titlebar_click.take() {
            Some((clicked, at)) if clicked == id && now.duration_since(at) <= DOUBLE_CLICK => {
                let maximized = self.shell.window(id).is_some_and(Window::maximized);
                self.set_maximized(id, !maximized);
            }
            _ => {
                self.pointer.last_titlebar_click = Some((id, now));
                self.start_move(id, Serial::next(), point, self.pointer_is_touch());
            }
        }
        true
    }

    pub(crate) fn pointer_is_touch(&self) -> bool {
        self.touch
            .touches
            .values()
            .any(|finger| matches!(finger, crate::touch::Finger::Pointer))
    }

    fn press_reach(&self) -> i32 {
        let finger = self.touch.touches.values().any(|finger| {
            matches!(
                finger,
                crate::touch::Finger::Pointer | crate::touch::Finger::Untouched(_)
            )
        });
        if finger { FINGER_BORDER } else { BORDER }
    }

    fn pointed_at(&self, point: Point<f64, Logical>) -> (Option<SurfaceHit>, Option<Edges>) {
        if self.protocols.input_capture.taken() || self.pointer.pointer_away {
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
}

#[cfg(test)]
mod tests;
