//! Visibility-scoped canvas animation checks and hidden-canvas settle
//! wakeups so off-workspace, minimized, occluded, or unlit canvases do not
//! drive continuous compositor refresh ticks.

use std::{cell::Cell, time::Instant};

use wayland_server::{Resource, protocol::wl_surface::WlSurface};

use super::with_canvas;
use crate::{
    compositor::{TraversalAction, with_states, with_surface_tree_downward},
    cursor::CursorImage,
    layers::{BELOW, Layer, drawn_opaque, map_of, stacked, top_menu_open},
    on_screen_keyboard,
    outputs::Output,
    render::canvas::model::Model,
    shell::output_area,
    state::Shell,
    xdg::popups_of,
};

impl Shell {
    /// Whether a node on any visible canvas on a lit output is animating.
    pub fn canvases_animating(&self) -> bool {
        self.any_visible_canvas(Model::animating)
    }

    /// Whether a node on any visible canvas on a lit output is settling.
    pub fn canvases_settling(&self) -> bool {
        self.any_visible_canvas(Model::settling)
    }

    /// Earliest completion time of a finite `cookie != 0` animation on a
    /// hidden canvas so `meridian_canvas_v1.settled` fires via one wakeup.
    pub(crate) fn hidden_canvas_settles_at(&self) -> Option<Instant> {
        let mut waiting = Vec::new();
        for surface in &self.canvases {
            if !surface.is_alive() {
                continue;
            }
            if let Some(at) = with_states(surface, |states| {
                with_canvas(states, |canvas| canvas.model.settles_at())
            })
            .flatten()
            {
                waiting.push((surface, at));
            }
        }
        if waiting.is_empty() {
            return None;
        }
        let now = Instant::now();
        waiting
            .into_iter()
            .filter(|(surface, _)| !self.surface_visible(surface, now))
            .map(|(_, at)| at)
            .min()
    }

    fn any_visible_canvas(&self, moving: fn(&Model) -> bool) -> bool {
        let any_moving = self.canvases.iter().any(|surface| {
            surface.is_alive()
                && with_states(surface, |states| {
                    with_canvas(states, |canvas| moving(&canvas.model))
                })
                .unwrap_or(false)
        });
        if !any_moving {
            return false;
        }
        let now = Instant::now();
        self.any_visible_root(now, |root| any_canvas_in_tree(root, moving))
    }

    fn surface_visible(&self, target: &WlSurface, now: Instant) -> bool {
        self.any_visible_root(now, |root| tree_contains_surface(root, target))
    }

    fn output_fully_covered(&self, output: &Output, now: Instant) -> bool {
        self.overview.is_none()
            && !self.workspaces.sliding()
            && self.covering_in_front(output).is_some_and(|cover| {
                cover.opacity >= 1.0 && cover.pose(now).alpha >= 1.0 && drawn_opaque(cover)
            })
    }

    fn any_visible_root(&self, now: Instant, mut visit: impl FnMut(&WlSurface) -> bool) -> bool {
        for window in &self.windows {
            if window.mapped
                && self.captured_windows.contains(&window.id)
                && visit_with_popups(window.wl_surface(), true, &mut visit)
            {
                return true;
            }
        }
        let lit_outputs: Vec<&Output> = self
            .outputs
            .iter()
            .filter(|output| !self.unlit.contains(*output))
            .collect();
        if lit_outputs.is_empty() {
            return false;
        }
        if self.visit_pointer_roots(&mut visit) {
            return true;
        }
        for output in lit_outputs {
            if self.visit_output_roots(output, now, &mut visit) {
                return true;
            }
        }
        false
    }

    fn visit_pointer_roots(&self, visit: &mut impl FnMut(&WlSurface) -> bool) -> bool {
        if let Some(icon) = &self.drag_icon
            && visit(&icon.surface)
        {
            return true;
        }
        if self
            .text_input
            .popups()
            .iter()
            .any(|popup| visit(&popup.surface))
        {
            return true;
        }
        if let CursorImage::Surface(surface) = &self.cursor.status
            && visit(surface)
        {
            return true;
        }
        false
    }

    fn visit_output_roots(
        &self,
        output: &Output,
        now: Instant,
        visit: &mut impl FnMut(&WlSurface) -> bool,
    ) -> bool {
        let shows_session = self.stream_display.as_ref() == Some(output);
        let lock = self
            .locked
            .as_ref()
            .filter(|locked| !(locked.monitors_only() && shows_session));
        if let Some(locked) = lock {
            if let Some(surface) = locked.surface_on(output)
                && visit(surface)
            {
                return true;
            }
            let map = map_of(output);
            for surface in stacked(&map, Layer::Overlay)
                .iter()
                .filter(|surface| on_screen_keyboard::over_lock(surface))
            {
                if self.layer_shown(surface.namespace(), output, now) > 0.0
                    && self.on_screen_keyboard.slid(surface, output, now).is_some()
                    && visit_with_popups(surface.wl_surface(), true, visit)
                {
                    return true;
                }
            }
            if locked.shown(now) >= 1.0 {
                return false;
            }
        }
        self.visit_output_layers(output, now, visit)
            || self.visit_output_windows(output, now, visit)
    }

    fn visit_output_layers(
        &self,
        output: &Output,
        now: Instant,
        visit: &mut impl FnMut(&WlSurface) -> bool,
    ) -> bool {
        let above = self.layers_above(output);
        let under = self.layers_under_scratchpad(output);
        let covered = self.fullscreen_in_front(output) && !top_menu_open(output);
        let lowered = self.bar_lowered(output, now).filter(|_| covered);
        let fully_covered = self.output_fully_covered(output, now);
        let desktop_shows = self.desktop_shows(output);
        let map = map_of(output);
        for layer in [Layer::Overlay, Layer::Top, Layer::Bottom, Layer::Background] {
            let shown_layer = match layer {
                Layer::Overlay => above.contains(&Layer::Overlay),
                Layer::Top => above.contains(&Layer::Top) || under.contains(&Layer::Top),
                Layer::Bottom | Layer::Background => !fully_covered,
            };
            if !shown_layer {
                continue;
            }
            for surface in stacked(&map, layer) {
                let alpha = if layer == Layer::Top && covered && lowered.is_none() {
                    self.layer_uncovered(surface.namespace(), output, now)
                } else {
                    self.layer_shown(surface.namespace(), output, now)
                };
                if alpha <= 0.0 {
                    continue;
                }
                if surface.namespace() == on_screen_keyboard::NAMESPACE
                    && self.on_screen_keyboard.slid(surface, output, now).is_none()
                {
                    continue;
                }
                let with_popups = !BELOW.contains(&layer) || desktop_shows;
                if visit_with_popups(surface.wl_surface(), with_popups, visit) {
                    return true;
                }
            }
        }
        false
    }

    fn visit_output_windows(
        &self,
        output: &Output,
        now: Instant,
        visit: &mut impl FnMut(&WlSurface) -> bool,
    ) -> bool {
        let area = output_area(output).to_f64();
        for window in &self.windows {
            if !window.mapped {
                continue;
            }
            let in_overview = self.overview.as_ref().is_some_and(|overview| {
                overview
                    .pose(window.id, now, window.pose(now))
                    .is_some_and(|pose| pose.frame.overlaps(area))
            });
            let in_switcher = [&self.switcher, &self.switcher_leaving]
                .into_iter()
                .flatten()
                .any(|switcher| {
                    switcher.output == *output
                        && switcher.alpha(now) > 0.0
                        && switcher
                            .thumbnails
                            .iter()
                            .any(|thumb| thumb.window == window.id)
                });
            let on_workspace = window.drawn()
                && self
                    .workspaces
                    .window_travel(window, output, now)
                    .is_some_and(|travel| {
                        let mut frame = window.pose(now).frame;
                        frame.loc.x += travel.offset;
                        frame.overlaps(area)
                    });
            let surface_visible =
                in_overview || in_switcher || (on_workspace && !self.covered(window));
            if surface_visible && visit(window.wl_surface()) {
                return true;
            }
            if (in_overview || on_workspace)
                && popups_of(window.wl_surface())
                    .iter()
                    .any(|(popup, _)| visit(popup.wl_surface()))
            {
                return true;
            }
        }
        false
    }
}

fn visit_with_popups(
    root: &WlSurface,
    with_popups: bool,
    visit: &mut impl FnMut(&WlSurface) -> bool,
) -> bool {
    if visit(root) {
        return true;
    }
    if !with_popups {
        return false;
    }
    popups_of(root)
        .iter()
        .any(|(popup, _)| visit(popup.wl_surface()))
}

fn any_canvas_in_tree(root: &WlSurface, moving: fn(&Model) -> bool) -> bool {
    if !root.is_alive() {
        return false;
    }
    let found = Cell::new(false);
    with_surface_tree_downward(
        root,
        &(),
        |_, states, ()| {
            if found.get() || crate::scene::view_of(states).is_none() {
                TraversalAction::SkipChildren
            } else {
                TraversalAction::DoChildren(())
            }
        },
        |_, states, ()| {
            if !found.get()
                && crate::scene::view_of(states).is_some()
                && with_canvas(states, |canvas| moving(&canvas.model)).unwrap_or(false)
            {
                found.set(true);
            }
        },
        |_, _, ()| !found.get(),
    );
    found.get()
}

fn tree_contains_surface(root: &WlSurface, target: &WlSurface) -> bool {
    if !root.is_alive() {
        return false;
    }
    let found = Cell::new(false);
    with_surface_tree_downward(
        root,
        &(),
        |surface, states, ()| {
            if crate::scene::view_of(states).is_none() {
                return TraversalAction::SkipChildren;
            }
            if surface == target {
                found.set(true);
            }
            if found.get() {
                TraversalAction::SkipChildren
            } else {
                TraversalAction::DoChildren(())
            }
        },
        |_, _, ()| {},
        |_, _, ()| !found.get(),
    );
    found.get()
}
