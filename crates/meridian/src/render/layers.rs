use super::{
    BLACK, Painter, Posing, conversions, popup_bounds,
    rounded::{Radii, RoundedRect, rounded_surface},
    window::{Framing, window_posing},
};
use crate::{
    geometry::{Logical, Point, Scale},
    layers::{BELOW, Layer, LayerSurface, layer_geometry, map_of, stacked, top_menu_open},
    on_screen_keyboard,
    outputs::Output,
    overview::CardShown,
    scene,
    shell::output_area,
    state::Shell,
    workspaces::SCRATCHPAD,
    xdg::popups_of,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum LayerParts {
    All,
    PopupsOnly,
    SurfacesOnly,
}

impl Painter<'_> {
    pub(super) fn layers(&mut self, output: &Output, layers: &[Layer], shell: &Shell) {
        self.layers_parts(output, layers, shell, LayerParts::All);
    }

    pub(super) fn layers_parts(
        &mut self,
        output: &Output,
        layers: &[Layer],
        shell: &Shell,
        parts: LayerParts,
    ) {
        // Over a fullscreen window the top layer shows faded in with the
        // overview, as far down as the bar is brought in, or whole while a
        // menu of it is open.
        let covered = shell.fullscreen_in_front(output) && !top_menu_open(output);
        let lowered = shell.bar_lowered(output, self.now).filter(|_| covered);
        let map = map_of(output);
        for &layer in layers {
            each_stacked(stacked(&map, layer), |surface| {
                let namespace = surface.namespace();
                let (alpha, raised) = match lowered {
                    Some(down) if layer == Layer::Top => {
                        let bottom = layer_geometry(surface)
                            .map_or(0, |geometry| geometry.loc.y + geometry.size.h);
                        let raised = ((1.0 - down) * f64::from(bottom)).round() as i32;
                        (shell.layer_shown(namespace, output, self.now), raised)
                    }
                    _ if covered && layer == Layer::Top => {
                        (shell.layer_uncovered(namespace, output, self.now), 0)
                    }
                    _ => (shell.layer_shown(namespace, output, self.now), 0),
                };
                let Some(posing) = self.keys_posing(surface, output, shell) else {
                    return;
                };
                self.layer_surface(surface, layer, alpha, raised, posing, parts);
            });
        }
    }

    pub(super) fn keyboard_over_lock(&mut self, output: &Output, shell: &Shell) {
        if self.blackout.is_some() {
            return;
        }
        let map = map_of(output);
        for surface in stacked(&map, Layer::Overlay)
            .iter()
            .filter(|surface| on_screen_keyboard::over_lock(surface))
        {
            let alpha = shell.layer_shown(surface.namespace(), output, self.now);
            if let Some(posing) = self.keys_posing(surface, output, shell) {
                self.layer_surface(surface, Layer::Overlay, alpha, 0, posing, LayerParts::All);
            }
        }
    }

    fn keys_posing(
        &self,
        surface: &LayerSurface,
        output: &Output,
        shell: &Shell,
    ) -> Option<Posing> {
        if surface.namespace() != on_screen_keyboard::NAMESPACE {
            return Some(Posing::default());
        }
        let slid = shell.on_screen_keyboard.slid(surface, output, self.now)?;
        Some(Posing {
            moved: Point::from((slid.x * self.place.scale.x, slid.y * self.place.scale.y)),
            ..Posing::default()
        })
    }

    fn layer_surface(
        &mut self,
        surface: &LayerSurface,
        layer: Layer,
        alpha: f32,
        raised: i32,
        posing: Posing,
        parts: LayerParts,
    ) {
        let Some(geometry) = layer_geometry(surface).filter(|_| alpha > 0.0) else {
            return;
        };
        if self.blackout.is_some() && surface.prompt() {
            if parts != LayerParts::PopupsOnly {
                self.shape(RoundedRect::new(
                    scene::surface_id(surface.wl_surface()),
                    geometry.to_f64(),
                    BLACK,
                    Radii::default(),
                    alpha,
                ));
            }
            return;
        }
        let origin = geometry.loc - Point::from((0, raised));
        let scale = self.place.scale;
        let physical = |at: Point<i32, Logical>| at.to_physical_precise_round(scale).to_f64();
        if parts != LayerParts::SurfacesOnly && !BELOW.contains(&layer) {
            for (popup, offset) in popups_of(surface.wl_surface()) {
                let at = physical(origin + offset);
                self.posed_surface_tree(popup.wl_surface(), at, alpha, posing);
            }
        }
        if parts != LayerParts::PopupsOnly {
            self.posed_surface_tree(surface.wl_surface(), physical(origin), alpha, posing);
        }
    }

    pub(super) fn window_menus(&mut self, output: &Output, shell: &Shell) {
        let now = self.now;
        let scratchpad_over = shell.scratchpad_over(output);
        let visible_higher = |candidate: &crate::window::Window| {
            shell.shows(candidate)
                && !(scratchpad_over && candidate.workspace != SCRATCHPAD)
                && shell
                    .workspaces
                    .window_offset(candidate, output, now)
                    .is_some()
        };
        for (idx, window) in shell.windows.iter().enumerate().rev() {
            if !shell.shows(window) || (scratchpad_over && window.workspace != SCRATCHPAD) {
                continue;
            }
            let Some(offset) = shell.workspaces.window_offset(window, output, self.now) else {
                continue;
            };
            let bent = window.lamp_warping(self.now);
            let eligible = offset == 0.0
                && shell.workspaces.window_opacity(window, self.now) >= 1.0
                && self.blackout.is_none_or(|out| !out.contains(&window.id))
                && !bent
                && shell.modal_child(window.id).is_none();
            if !eligible {
                continue;
            }
            let popups = popups_of(window.wl_surface());
            if popups.is_empty() {
                continue;
            }
            let higher = &shell.windows[idx + 1..];
            let mut pose = window.pose(self.now);
            pose.alpha *= window.opacity;
            let framing = if window.motion.is_some_and(|motion| motion.is_resize()) {
                Framing::unstretched(window, pose, self.live_corner_scale)
            } else {
                Framing::new(window, pose, self.live_corner_scale)
            };
            let posing = window_posing(self.place, &framing);
            let origin = window.content_origin();
            for (popup, popup_offset) in popups {
                let covered_by_higher =
                    popup_bounds(&popup, origin, popup_offset).is_some_and(|rect| {
                        higher
                            .iter()
                            .any(|other| visible_higher(other) && other.frame().overlaps(rect))
                    });
                if covered_by_higher {
                    continue;
                }
                let at = (framing.real_content.loc - self.place.origin + popup_offset)
                    .to_physical_precise_round(self.place.scale)
                    .to_f64();
                self.posed_surface_tree(popup.wl_surface(), at, framing.pose.alpha, posing);
                self.promoted_popups.push(popup.wl_surface().clone());
            }
        }
    }

    pub(super) fn card_layers(
        &mut self,
        output: &Output,
        shell: &Shell,
        card: &CardShown,
        cover: f32,
    ) {
        let map = map_of(output);
        let area = output_area(output);
        let stretch = Scale::from((
            card.frame.size.w / f64::from(area.size.w.max(1)),
            card.frame.size.h / f64::from(area.size.h.max(1)),
        ));
        let posing = Posing {
            origin: Point::default(),
            stretch,
            moved: self.place.physical(card.frame.loc).to_i32_round().to_f64(),
        };
        let shape = self.place.physical_rect(card.frame);
        let radii = Radii::all(card.radius).scaled(self.place.scale.x);
        let in_place = posing.in_place();
        for &layer in &BELOW {
            each_stacked(stacked(&map, layer), |surface| {
                let alpha =
                    shell.layer_shown(surface.namespace(), output, self.now) * card.alpha * cover;
                let Some(geometry) = layer_geometry(surface).filter(|_| alpha > 0.0) else {
                    return;
                };
                let origin = geometry
                    .loc
                    .to_physical_precise_round(self.place.scale)
                    .to_f64();
                let elements = self.tree(surface.wl_surface(), origin, alpha, posing);
                let surface_conversions = conversions(surface.wl_surface(), self.target);
                let simple_corners = self.look.simple_corners;
                self.elements.extend(elements.into_iter().map(|element| {
                    let conversion = surface_conversions
                        .iter()
                        .find(|(id, _)| *id == element.id)
                        .map(|&(_, found)| found);
                    rounded_surface(element, shape, radii, in_place, simple_corners, conversion)
                }));
            });
        }
    }

    pub(super) fn desktop_menus(&mut self, output: &Output, shell: &Shell) {
        let map = map_of(output);
        for &layer in &BELOW {
            each_stacked(stacked(&map, layer), |surface| {
                let alpha = shell.layer_shown(surface.namespace(), output, self.now);
                let Some(geometry) = layer_geometry(surface).filter(|_| alpha > 0.0) else {
                    return;
                };
                let origin = geometry.loc;
                for (popup, offset) in popups_of(surface.wl_surface()) {
                    let at = (origin + offset)
                        .to_physical_precise_round(self.place.scale)
                        .to_f64();
                    self.surface_tree(popup.wl_surface(), at, alpha);
                }
            });
        }
    }
}

fn each_stacked(surfaces: impl AsRef<[LayerSurface]>, mut f: impl FnMut(&LayerSurface)) {
    for surface in surfaces.as_ref() {
        f(surface);
    }
}
