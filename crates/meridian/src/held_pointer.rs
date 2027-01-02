//! Windows that hold the pointer, as games do: locked where it is, the
//! window told only how it moves, or kept within the window or a part of
//! it. Only the window in use holds it, from when the pointer is where it
//! asked, until it is used no more. A surface the pointer is over can also
//! move it to another point of itself.

use wayland_server::{
    Resource,
    protocol::{wl_pointer::WlPointer, wl_surface::WlSurface},
};

use crate::{
    compositor::{RegionAttributes, SurfaceAttributes, get_parent, with_states},
    geometry::{Logical, Point, Rectangle},
    layers::{layer_geometry, map_of},
    render::SurfaceHit,
    scene,
    seat::{
        constraints::{Constraint, Object},
        events::InputTime,
        pointer::PointerGrab,
    },
    serial::Serial,
    shell::output_area,
    state::State,
    xdg::{popup_of, popups_of},
};

/// How the window under the pointer holds it.
pub enum Hold {
    Locked,
    /// Within its surface and, when it gave one, this region of it.
    Confined(Option<RegionAttributes>),
}

impl State {
    pub(crate) fn hold(&self, hit: &SurfaceHit) -> Option<Hold> {
        let (surface, origin) = hit;
        let at = (self.shell.pointer - *origin).to_i32_round();
        let constraint = self
            .constraint_of(surface)
            .filter(|constraint| constraint.is_active())?;
        if !constraint
            .region
            .as_ref()
            .is_none_or(|region| region.contains(at))
        {
            return None;
        }
        Some(match constraint.object {
            Object::Locked(_) => Hold::Locked,
            Object::Confined(_) => Hold::Confined(constraint.region.clone()),
        })
    }

    pub(crate) fn confined(
        &self,
        delta: Point<f64, Logical>,
        hit: &SurfaceHit,
        region: Option<&RegionAttributes>,
    ) -> Point<f64, Logical> {
        let (surface, origin) = hit;
        let from = self.shell.pointer;
        let inside = |to: Point<f64, Logical>| {
            region.is_none_or(|region| region.contains((to - *origin).to_i32_round()))
                && self
                    .surface_under(to)
                    .is_some_and(|(under, _)| under == *surface)
        };
        clamp_confined_delta(from, delta, inside)
    }

    pub(crate) fn take_hold(&mut self) {
        if !matches!(self.seat.pointer.grab(), None | Some(PointerGrab::Click(_))) {
            return;
        }
        let Some((surface, origin)) = self.surface_under(self.shell.pointer) else {
            return;
        };
        if self.seat.pointer.current_focus() != Some(&surface) || !self.in_use(&surface) {
            return;
        }
        let at = (self.shell.pointer - origin).to_i32_round();
        let Some(kind) = self
            .constraint_of(&surface)
            .filter(|constraint| {
                !constraint.is_active()
                    && constraint
                        .region
                        .as_ref()
                        .is_none_or(|region| region.contains(at))
            })
            .map(|constraint| constraint.object.kind())
        else {
            return;
        };
        self.activate_constraint(&surface);
        self.backend
            .log_event("input", format_args!("constraint on={kind}"));
    }

    pub(crate) fn release_hold(&mut self) {
        let Some(surface) = self.seat.pointer.current_focus().cloned() else {
            return;
        };
        if self.in_use(&surface) {
            return;
        }
        let Some(object) = self
            .constraint_of(&surface)
            .filter(|constraint| constraint.is_active())
            .map(|constraint| constraint.object.clone())
        else {
            return;
        };
        self.deactivate_constraint(&surface);
        self.backend
            .log_event("input", format_args!("constraint off={}", object.kind()));
        if matches!(object, Object::Locked(_)) {
            self.unlock_at_hint(&surface);
        }
    }

    pub(crate) fn active_locked_hit(&self) -> Option<SurfaceHit> {
        if self.overview_active() || self.switcher_shown() {
            return None;
        }
        let (surface, origin) = self.seat.pointer.focus_hit()?;
        if !self.in_use(surface) || !crate::scene::is_mapped(surface) {
            return None;
        }
        let constraint = self.constraint_of(surface).filter(|constraint| {
            constraint.is_active() && matches!(constraint.object, Object::Locked(_))
        })?;
        let origin = self.on_window(surface, Point::default()).unwrap_or(*origin);
        let at = (self.shell.pointer - origin).to_i32_round();
        constraint
            .region
            .as_ref()
            .is_none_or(|region| region.contains(at))
            .then(|| (surface.clone(), origin))
    }

    pub(crate) fn constraint_region_changed(&mut self, surface: &WlSurface) {
        let Some((active, object, region)) = self.constraint_of(surface).map(|constraint| {
            (
                constraint.is_active(),
                constraint.object.clone(),
                constraint.region.clone(),
            )
        }) else {
            return;
        };
        if !active {
            self.take_hold();
            return;
        }
        let origin = self.on_window(surface, Point::default()).or_else(|| {
            self.seat
                .pointer
                .focus_hit()
                .filter(|(focused, _)| focused == surface)
                .map(|(_, origin)| *origin)
        });
        let inside = origin.is_some_and(|origin| {
            let at = (self.shell.pointer - origin).to_i32_round();
            region.as_ref().is_none_or(|region| region.contains(at))
        });
        if !inside {
            self.deactivate_constraint(surface);
            self.backend
                .log_event("input", format_args!("constraint off={}", object.kind()));
            if matches!(object, Object::Locked(_)) {
                self.unlock_at_hint(surface);
            }
        }
    }

    fn in_use(&self, surface: &WlSurface) -> bool {
        if self.locked() {
            return false;
        }
        let mut root = surface.clone();
        while let Some(parent) = get_parent(&root) {
            root = parent;
        }
        self.focused()
            .and_then(|id| self.shell.window(id))
            .is_some_and(|window| *window.wl_surface() == root && self.shell.shows(window))
    }

    fn on_window(
        &self,
        surface: &WlSurface,
        at: Point<f64, Logical>,
    ) -> Option<Point<f64, Logical>> {
        let mut offset = Point::<i32, Logical>::default();
        let mut root = surface.clone();
        while let Some(parent) = get_parent(&root) {
            offset += crate::compositor::with_states(&root, |states| {
                crate::scene::view_of(states).map_or(states.location, |view| view.offset)
            });
            root = parent;
        }
        let window = self.shell.window_by_surface(&root)?;
        let geometry = window.geometry();
        Some((window.content_origin() - geometry.loc + offset).to_f64() + at)
    }
}

impl State {
    /// Xwayland asks for a game whether or not the pointer came over it
    /// since the window opened under it: told it has first, as a held
    /// pointer stays put and how it moves goes to the surface it is over.
    pub(crate) fn constraint_added(&mut self, surface: &WlSurface) {
        let kind = self
            .constraint_of(surface)
            .map_or("-", |constraint| constraint.object.kind());
        self.backend
            .log_event("input", format_args!("constraint new={kind}"));
        self.repoint(InputTime::now());
    }

    pub(crate) fn cursor_position_hinted(&mut self, surface: &WlSurface, at: Point<f64, Logical>) {
        self.shell.pointer_hint = self.on_window(surface, at).map(|at| (surface.clone(), at));
        self.backend.log_event(
            "input",
            format_args!("constraint hint x={:.1} y={:.1}", at.x, at.y),
        );
    }

    pub(crate) fn constraint_removed(&mut self, constraint: &Constraint) {
        self.backend.log_event(
            "input",
            format_args!(
                "constraint removed={} active={}",
                constraint.object.kind(),
                constraint.is_active()
            ),
        );
        if constraint.is_active() && matches!(constraint.object, Object::Locked(_)) {
            self.unlock_at_hint(&constraint.surface);
        }
        self.shell
            .pointer_hint
            .take_if(|(hinted, _)| *hinted == constraint.surface);
    }

    pub(crate) fn constraint_left(&mut self, surface: &WlSurface) {
        let Some(kind) = self
            .constraint_of(surface)
            .filter(|constraint| constraint.is_active())
            .map(|constraint| constraint.object.kind())
        else {
            return;
        };
        self.deactivate_constraint(surface);
        self.shell
            .pointer_hint
            .take_if(|(hinted, _)| hinted == surface);
        self.backend
            .log_event("input", format_args!("constraint left={kind}"));
    }

    fn unlock_at_hint(&mut self, surface: &WlSurface) {
        if let Some((_, at)) = self
            .shell
            .pointer_hint
            .take_if(|(hinted, _)| hinted == surface)
        {
            self.shell.pointer = self.clamp_to_layout(at);
            self.repoint(InputTime::now());
        }
    }

    pub(crate) fn warp_pointer(
        &mut self,
        surface: &WlSurface,
        pointer: &WlPointer,
        at: Point<f64, Logical>,
        serial: Serial,
    ) {
        let to = match self.warp_target(surface, pointer, at, serial) {
            Ok(to) => to,
            Err(why) => {
                self.backend.log_event(
                    "input",
                    format_args!("warp x={:.1} y={:.1} refused={why}", at.x, at.y),
                );
                return;
            }
        };
        self.backend
            .log_event("input", format_args!("warp x={:.1} y={:.1}", at.x, at.y));
        self.shell.pointer = to;
        self.repoint(InputTime::now());
        self.queue_frame();
    }

    fn warp_target(
        &self,
        surface: &WlSurface,
        pointer: &WlPointer,
        at: Point<f64, Logical>,
        serial: Serial,
    ) -> Result<Point<f64, Logical>, &'static str> {
        if self.locked() {
            return Err("locked");
        }
        if !at.x.is_finite() || !at.y.is_finite() {
            return Err("coordinates");
        }
        if !surface.id().same_client_as(&pointer.id()) || !self.seat.pointer.owns(pointer) {
            return Err("pointer");
        }
        if self.seat.pointer.last_enter() != Some(serial) {
            return Err("serial");
        }
        let Some((focused, focused_origin)) = self.seat.pointer.focus_hit() else {
            return Err("unfocused");
        };
        if !focused.id().same_client_as(&surface.id()) {
            return Err("client");
        }
        if matches!(
            self.seat.pointer.grab(),
            Some(
                PointerGrab::Move(_)
                    | PointerGrab::Resize(_)
                    | PointerGrab::Pick(_)
                    | PointerGrab::Drag(_)
            )
        ) {
            return Err("grabbed");
        }
        self.warp_constraint_allows(focused, surface, at)?;
        let origin = if focused == surface {
            *focused_origin
        } else {
            self.surface_layout_origin(surface).ok_or("unmapped")?
        };
        let to = origin + at;
        let on_output = self
            .shell
            .outputs
            .iter()
            .any(|output| output_area(output).to_f64().contains(to));
        if !on_output {
            return Err("off-screen");
        }
        if !surface_takes_local(surface, at) {
            return Err("outside");
        }
        let click_held = matches!(
            self.seat.pointer.grab(),
            Some(PointerGrab::Click(Some((held, _)))) if held == surface
        );
        if !click_held
            && !self
                .surface_under(to)
                .is_some_and(|(there, _)| there == *surface)
        {
            return Err("elsewhere");
        }
        Ok(to)
    }

    fn warp_constraint_allows(
        &self,
        focused: &WlSurface,
        surface: &WlSurface,
        at: Point<f64, Logical>,
    ) -> Result<(), &'static str> {
        if let Some(constraint) = self
            .constraint_of(focused)
            .filter(|constraint| constraint.is_active())
        {
            match &constraint.object {
                Object::Locked(_) => return Err("locked-pointer"),
                Object::Confined(_) => {
                    let inside = focused == surface
                        && constraint
                            .region
                            .as_ref()
                            .is_none_or(|region| region.contains(at.to_i32_round()));
                    if !inside {
                        return Err("confined");
                    }
                }
            }
        }
        if focused != surface
            && let Some(constraint) = self
                .constraint_of(surface)
                .filter(|constraint| constraint.is_active())
        {
            match &constraint.object {
                Object::Locked(_) => return Err("locked-pointer"),
                Object::Confined(_) => {
                    if !constraint
                        .region
                        .as_ref()
                        .is_none_or(|region| region.contains(at.to_i32_round()))
                    {
                        return Err("confined");
                    }
                }
            }
        }
        Ok(())
    }

    fn surface_layout_origin(&self, surface: &WlSurface) -> Option<Point<f64, Logical>> {
        let mut offset = Point::<i32, Logical>::default();
        let mut root = surface.clone();
        while let Some(parent) = get_parent(&root) {
            offset += scene::view(&root)?.offset;
            root = parent;
        }
        scene::view(&root)?;
        let root_origin = self.root_surface_origin(&root)?;
        Some((root_origin + offset).to_f64())
    }

    fn root_surface_origin(&self, root: &WlSurface) -> Option<Point<i32, Logical>> {
        if let Some(window) = self.shell.window_by_surface(root) {
            return self
                .shell
                .shows(window)
                .then(|| window.content_origin() - window.geometry().loc);
        }
        if let Some(popup) = popup_of(root) {
            if popup.dismissed() {
                return None;
            }
            for window in &self.shell.windows {
                if !self.shell.shows(window) {
                    continue;
                }
                if let Some((_, offset)) = popups_of(window.wl_surface())
                    .into_iter()
                    .find(|(candidate, _)| candidate.wl_surface() == root)
                {
                    return Some(window.content_origin() + offset);
                }
            }
            return self.shell.outputs.iter().find_map(|output| {
                let map = map_of(output);
                map.layers().find_map(|layer| {
                    let geometry = layer_geometry(layer)?;
                    let (_, offset) = popups_of(layer.wl_surface())
                        .into_iter()
                        .find(|(candidate, _)| candidate.wl_surface() == root)?;
                    Some(output.current_location() + geometry.loc + offset)
                })
            });
        }
        self.shell.outputs.iter().find_map(|output| {
            let map = map_of(output);
            let layer = map.layer_of(root)?;
            let geometry = layer_geometry(layer)?;
            Some(output.current_location() + geometry.loc)
        })
    }
}

fn surface_takes_local(surface: &WlSurface, at: Point<f64, Logical>) -> bool {
    let Some(view) = scene::view(surface) else {
        return false;
    };
    if !Rectangle::from_size(view.dst).to_f64().contains(at) {
        return false;
    }
    with_states(surface, |states| {
        let mut attributes = states.cached_state.get::<SurfaceAttributes>();
        attributes
            .current()
            .input_region
            .as_ref()
            .is_none_or(|region| region.contains(at.to_i32_floor()))
    })
}

fn clamp_axis(
    from: Point<f64, Logical>,
    span: f64,
    horizontal: bool,
    inside: &impl Fn(Point<f64, Logical>) -> bool,
) -> f64 {
    let step = |scale: f64| {
        if horizontal {
            Point::from((span * scale, 0.0))
        } else {
            Point::from((0.0, span * scale))
        }
    };
    if span.abs() <= f64::EPSILON {
        return 0.0;
    }
    if inside(from + step(1.0)) {
        return span;
    }
    let mut low = 0.0_f64;
    let mut high = 1.0_f64;
    // 24 halvings converges within 0.001 px across multi-output pointer jumps.
    for _ in 0..24 {
        let mid = f64::midpoint(low, high);
        if inside(from + step(mid)) {
            low = mid;
        } else {
            high = mid;
        }
        if (high - low) * span.abs() <= 0.001 {
            break;
        }
    }
    span * low
}

fn clamp_confined_delta(
    from: Point<f64, Logical>,
    delta: Point<f64, Logical>,
    inside: impl Fn(Point<f64, Logical>) -> bool,
) -> Point<f64, Logical> {
    if !delta.x.is_finite() || !delta.y.is_finite() || !inside(from) {
        return Point::default();
    }
    if inside(from + delta) {
        return delta;
    }
    let clamped_x = clamp_axis(from, delta.x, true, &inside);
    let clamped_y = clamp_axis(from, delta.y, false, &inside);
    let combined = Point::from((clamped_x, clamped_y));
    if inside(from + combined) {
        return combined;
    }
    if clamped_x.abs() >= clamped_y.abs() {
        Point::from((clamped_x, 0.0))
    } else {
        Point::from((0.0, clamped_y))
    }
}

#[cfg(test)]
mod tests;
