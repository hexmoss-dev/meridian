//! Surfaces the desktop's own clients put in layers below and above the
//! windows: wallpapers, panels, docks, notifications. Those anchored to an
//! edge can keep windows off it with an exclusive zone.

mod map;
pub(crate) mod shell;

use std::{
    cell::Cell,
    sync::atomic::{AtomicU64, Ordering},
    time::Instant,
};

use wayland_protocols::wp::content_type::v1::server::wp_content_type_v1::Type as ContentType;
use wayland_protocols_wlr::layer_shell::v1::server::zwlr_layer_surface_v1::Anchor;
use wayland_server::protocol::wl_surface::WlSurface;

use crate::{
    animation::{Kind, MotionStyle, Pose, scale_rect_around_center},
    compositor::{SurfaceAttributes, TraversalAction, with_states, with_surface_tree_downward},
    content_type::window_content,
    geometry::{Logical, Point, Rectangle, Size},
    glass::pictured_glass,
    on_screen_keyboard,
    outputs::Output,
    render::{SurfaceHit, tree_under},
    scene,
    shell::output_area,
    state::{Leaving, Shell, State},
    window::{Window, WindowId, center},
    xdg::popups_of,
};

pub use self::{
    map::{LayerMap, map_of},
    shell::{KeyboardInteractivity, Layer, LayerSurface, create_global},
};

/// The layers drawn over the windows, topmost first.
pub const ABOVE: [Layer; 2] = [Layer::Overlay, Layer::Top];
/// The layers drawn under the windows, topmost first.
pub const BELOW: [Layer; 2] = [Layer::Bottom, Layer::Background];
pub(crate) const DOCK: &str = "dock";
pub(crate) const DESKTOP_ICONS: &str = "spiral-desktop";

static NEXT_STACKED: AtomicU64 = AtomicU64::new(1);

/// The surfaces on a layer of an output, topmost first: the on-screen
/// keyboard over the others, as it is for typing into them.
pub fn stacked(map: &LayerMap, layer: Layer) -> &[LayerSurface] {
    map.stacked(layer)
}

/// What of an output windows may cover: all of it but the zones layer
/// surfaces keep for themselves.
pub fn usable_area(output: &Output) -> Rectangle<i32, Logical> {
    let mut zone = zones_leave(output);
    let keys = area_above_keys(output);
    let bottom = (zone.loc.y + zone.size.h).min(keys.loc.y + keys.size.h);
    zone.size.h = bottom - zone.loc.y;
    zone
}

/// What of an output the zones layer surfaces keep leave, the on-screen
/// keyboard's room not taken off: it comes and goes, and a window sized
/// to what it leaves would stay that small once it went.
pub fn zones_leave(output: &Output) -> Rectangle<i32, Logical> {
    let mut zone = map_of(output).usable();
    zone.loc += output.current_location();
    zone
}

/// All of an output but what the on-screen keyboard takes along its bottom
/// while up.
pub fn area_above_keys(output: &Output) -> Rectangle<i32, Logical> {
    let mut area = crate::shell::output_area(output);
    area.size.h -= on_screen_keyboard::keyboard_room(output);
    area
}

/// Where a layer surface shows on its output, and how large: where its
/// map placed it, centered between opposite anchors where it draws smaller
/// than it was told. One drawing nothing, as one only holding popups, stays
/// where it was placed, for its popups to be placed from there.
pub fn layer_geometry(layer: &LayerSurface) -> Option<Rectangle<i32, Logical>> {
    let placed = layer.placed()?;
    let drawn = scene::view(layer.wl_surface()).map_or_else(Size::default, |view| view.dst);
    let anchor = layer.asked().anchor;
    let centred = |between: Anchor, room: i32, drawn: i32| {
        if anchor.contains(between) && drawn > 0 && drawn < room {
            (room - drawn) / 2
        } else {
            0
        }
    };
    let offset = Point::from((
        centred(Anchor::Left | Anchor::Right, placed.size.w, drawn.w),
        centred(Anchor::Top | Anchor::Bottom, placed.size.h, drawn.h),
    ));
    Some(Rectangle::new(placed.loc + offset, drawn))
}

pub(crate) fn popup_accepts_input(popup: &crate::xdg::Popup) -> bool {
    with_states(popup.wl_surface(), |states| {
        states
            .cached_state
            .get::<SurfaceAttributes>()
            .current()
            .input_region
            .as_ref()
            .is_none_or(|region| region.rects().next().is_some())
    })
}

/// Whether a surface on the top layer of an output has an interactive menu open.
pub fn top_menu_open(output: &Output) -> bool {
    map_of(output).stacked(Layer::Top).iter().any(|surface| {
        popups_of(surface.wl_surface())
            .iter()
            .any(|(popup, _)| popup_accepts_input(popup))
    })
}

/// Whether a surface has something to show.
pub fn has_buffer(surface: &WlSurface) -> bool {
    scene::is_mapped(surface)
}

/// Where a layer surface is, in the layout.
pub fn layer_location(output: &Output, layer: &LayerSurface) -> Option<Point<i32, Logical>> {
    let geometry = layer_geometry(layer)?;
    Some(geometry.loc + output.current_location())
}

/// A visible window eligible for automatic seamless video cadence step-down.
#[derive(Debug, Clone, Copy)]
pub struct VideoCandidate {
    pub id: WindowId,
    pub frames: u64,
    pub committed: Instant,
    pub explicit_video: bool,
}

fn dominant_on(window: &Window, area: Rectangle<i32, Logical>) -> bool {
    if window.fullscreen() || window.covering.is_some() || window.maximized() {
        return true;
    }
    let Some(overlap) = window.frame().intersection(area) else {
        return false;
    };
    let output_px = i64::from(area.size.w.max(0)) * i64::from(area.size.h.max(0));
    let overlap_px = i64::from(overlap.size.w.max(0)) * i64::from(overlap.size.h.max(0));
    output_px > 0 && overlap_px * 10 >= output_px * 6
}

fn candidate_from(window: &Window, explicit_video: bool) -> VideoCandidate {
    VideoCandidate {
        id: window.id,
        frames: window.frames,
        committed: window.committed,
        explicit_video,
    }
}

impl Shell {
    /// The layers shown over the windows on an output, topmost first: a
    /// fullscreen window in front covers all but the overlay, unless the
    /// overview is over it, the bar is brought in over it, or a menu of the
    /// top layer is open, as the Control Center, which brings the bar with
    /// it.
    pub fn layers_above(&self, output: &Output) -> &'static [Layer] {
        let now = Instant::now();
        let uncovered = self.overview.is_some()
            || top_menu_open(output)
            || self.bar_lowered(output, now).is_some()
            || crate::touch_gestures::bottom_revealed(output, now);
        if self.fullscreen_in_front(output) && !uncovered || self.scratchpad_over(output) {
            &ABOVE[..1]
        } else {
            &ABOVE
        }
    }

    /// The layers left under the scratchpad's glass while it is called up
    /// over an output: the panels and the dock, out of reach until it goes.
    pub fn layers_under_scratchpad(&self, output: &Output) -> &'static [Layer] {
        if self.scratchpad_over(output)
            && !(self.fullscreen_in_front(output) && self.overview.is_none())
        {
            &ABOVE[1..]
        } else {
            &[]
        }
    }

    /// Whether the scratchpad is called up over an output.
    pub fn scratchpad_over(&self, output: &Output) -> bool {
        self.workspaces.scratchpad() == Some(output.name().as_str())
    }

    /// Whether a fullscreen window, or one covering the output, is in front
    /// on an output. The topmost window filling the output decides, as
    /// smaller ones in front of a fullscreen one, its dialogs or a picture
    /// in picture, leave the rest of it covering the output.
    pub fn fullscreen_in_front(&self, output: &Output) -> bool {
        self.covering_in_front(output).is_some()
    }

    /// The fullscreen window, or the one covering the output, in front on
    /// it, as `fullscreen_in_front` has it.
    pub fn covering_in_front(&self, output: &Output) -> Option<&Window> {
        let area = output_area(output);
        self.windows
            .iter()
            .rev()
            .find(|window| {
                self.shows(window)
                    && window.frame().overlaps(area)
                    && (window.fullscreen() || window.covering.is_some() || window.maximized())
            })
            .filter(|window| window.fullscreen() || window.covering.is_some())
    }

    fn window_on_output(&self, window: &Window, area: Rectangle<i32, Logical>) -> bool {
        let frame = window.frame();
        let mid = center(frame).to_i32_round();
        if area.contains(mid) {
            return true;
        }
        frame.overlaps(area)
            && self
                .outputs
                .iter()
                .all(|other| !output_area(other).contains(mid))
    }

    /// Visible foreground or covering video window on `output`, preferring
    /// `wp_content_type_v1` `Type::Video` and excluding `Type::Game`.
    pub fn video_candidate(&self, output: &Output) -> Option<VideoCandidate> {
        if !self.desktop.idle_refresh_step_down || self.overview.is_some() || self.locked.is_some()
        {
            return None;
        }
        if let Some(cover) = self.covering_in_front(output) {
            return match window_content(cover.wl_surface()) {
                ContentType::Game | ContentType::Photo => None,
                ContentType::Video => Some(candidate_from(cover, true)),
                _ => Some(candidate_from(cover, false)),
            };
        }
        let area = output_area(output);
        if self.windows.iter().any(|window| {
            window.activated
                && self.shows(window)
                && self.window_on_output(window, area)
                && window_content(window.wl_surface()) == ContentType::Game
        }) {
            return None;
        }
        let mut dominant_fallback = None;
        for window in self.windows.iter().rev().filter(|window| {
            self.shows(window) && window.frame().overlaps(area) && !self.covered(window)
        }) {
            match window_content(window.wl_surface()) {
                ContentType::Video => return Some(candidate_from(window, true)),
                ContentType::None if dominant_fallback.is_none() && dominant_on(window, area) => {
                    dominant_fallback = Some(candidate_from(window, false));
                }
                _ => {}
            }
        }
        dominant_fallback
    }

    /// Seamless per-app refresh-rate cap in hertz active on `output`, if any.
    pub fn refresh_cap_on(&self, output: &Output) -> Option<u32> {
        if self.overview.is_some() || self.locked.is_some() || !self.has_refresh_cap_rules {
            return None;
        }
        let area = output_area(output);
        if let Some(focused) = self.windows.iter().find(|window| {
            window.activated && self.shows(window) && self.window_on_output(window, area)
        }) {
            return focused.refresh_cap;
        }
        self.covering_in_front(output)
            .and_then(|window| window.refresh_cap)
    }

    /// The window whose frames a display's refresh follows where it varies:
    /// the one covering it in front, while neither the overview nor the lock
    /// is shown.
    pub fn refresh_follows(&self, output: &Output) -> Option<&Window> {
        if self.overview.is_some() || self.locked.is_some() {
            return None;
        }
        self.covering_in_front(output)
    }

    /// Whether a window is out of sight under the window covering a
    /// display in front: on that display, below it, and that window drawn
    /// opaque all over.
    pub fn covered(&self, window: &Window) -> bool {
        let place = |id| self.windows.iter().position(|window| window.id == id);
        let frame = window.frame();
        self.outputs.iter().any(|output| {
            output_area(output).contains_rect(frame)
                && self
                    .covering_in_front(output)
                    .is_some_and(|cover| place(window.id) < place(cover.id) && drawn_opaque(cover))
        })
    }

    /// Finds the windows lying bare over all of an output, not filling it
    /// or tiled on it by Meridian.
    pub fn find_covering(&mut self) {
        let outputs = &self.outputs;
        for window in &mut self.windows {
            let frame = window.frame();
            window.covering = if !window.mapped || !window.bare() || window.fitted() {
                None
            } else {
                outputs
                    .iter()
                    .find(|output| output_area(output) == frame)
                    .cloned()
            };
        }
    }

    /// Whether the desktop's menus show on an output: not with a fullscreen
    /// window in front, which covers the desktop, nor in the overview, which
    /// takes the desktop into its cards.
    pub fn desktop_shows(&self, output: &Output) -> bool {
        self.overview.is_none()
            && !self.fullscreen_in_front(output)
            && !self.scratchpad_over(output)
    }

    /// Whether the layer surfaces of `namespace` on `output` are out of
    /// reach: the on-screen keyboard once it is going down, and the dock
    /// under keys docked there.
    pub fn layer_hidden(&self, namespace: &str, output: &Output) -> bool {
        let keyboard = &self.on_screen_keyboard;
        match namespace {
            on_screen_keyboard::NAMESPACE => !keyboard.up(),
            DOCK => keyboard.docked_on(output),
            _ => false,
        }
    }

    /// How far the layer surfaces of `namespace` on `output` show of
    /// themselves at `now`: the on-screen keyboard fades out going down,
    /// and the dock comes back as keys docked there do.
    pub fn layer_alpha(&self, namespace: &str, output: &Output, now: Instant) -> f32 {
        let keyboard = &self.on_screen_keyboard;
        match namespace {
            on_screen_keyboard::NAMESPACE => keyboard.alpha(now),
            DOCK => keyboard.dock_alpha(output, now),
            _ => 1.0,
        }
    }
}

impl State {
    fn layer_surface_made(&mut self, layer: &LayerSurface, chosen: Option<Output>) {
        match chosen.or_else(|| self.panel_output()) {
            Some(output) => map_of(&output).map(layer, &output),
            None if layer.on_primary() => self.shell.unplaced_layers.push(layer.clone()),
            None => layer.close(),
        }
    }

    fn layer_surface_destroyed(&mut self, is: impl Fn(&LayerSurface) -> bool) {
        self.shell.unplaced_layers.retain(|layer| !is(layer));
        let placed = self.shell.outputs.iter().find_map(|output| {
            let layer = map_of(output).layers().find(|layer| is(layer)).cloned()?;
            Some((output.clone(), layer))
        });
        let Some((output, layer)) = placed else {
            return;
        };
        map_of(&output).unmap(&layer, &output);
        self.clear_text_loupe_for(layer.wl_surface());
        if layer.namespace() == on_screen_keyboard::NAMESPACE {
            self.keyboard_gone();
        }
        self.layers_changed(&output);
    }

    pub(crate) fn play_menu_closing(&mut self, popup: &crate::xdg::Popup) {
        if !self.shell.desktop.animations.enabled || self.locked() {
            return;
        }
        let Some(root) = popup.root() else {
            return;
        };
        let window = self
            .shell
            .window_by_surface(&root)
            .filter(|window| window.drawn());
        let (root_origin, over) = if let Some(window) = window {
            (window.content_origin(), Some(window.id))
        } else {
            let Some(origin) = self
                .layer_of(&root)
                .and_then(|(output, layer)| layer_location(&output, &layer))
            else {
                return;
            };
            (origin, None)
        };
        let placed = popup
            .committed()
            .map_or_else(Point::default, |state| state.geometry.loc);
        let origin = root_origin + popup.parent_offset() + placed - popup.window_geometry().loc;
        let Some(snapshot) =
            self.backend
                .gpu_mut()
                .surface_snapshot(&self.shell, popup.wl_surface(), origin)
        else {
            return;
        };
        let animations = self.shell.desktop.animations;
        let from = snapshot.pose();
        let to = if animations.reduced {
            Pose { alpha: 0.0, ..from }
        } else {
            match animations.effective_style() {
                MotionStyle::DepthPeel => Pose {
                    frame: scale_rect_around_center(from.frame, 0.96),
                    alpha: 0.0,
                    ..from
                },
                MotionStyle::MagneticFan => Pose {
                    frame: scale_rect_around_center(from.frame, 0.94),
                    alpha: 0.0,
                    ..from
                },
                MotionStyle::StackLift => {
                    let mut frame = scale_rect_around_center(from.frame, 0.96);
                    frame.loc.y += 4.0;
                    Pose {
                        frame,
                        alpha: 0.0,
                        ..from
                    }
                }
            }
        };
        let glass = pictured_glass(popup.wl_surface()).map(|glass| {
            let drawn = scene::bbox(popup.wl_surface(), origin);
            (glass, origin - drawn.loc)
        });
        if let Some(motion) = self.shell.motion(Kind::Fade, from, Some(to)) {
            self.shell.leaving.push(Leaving {
                snapshot,
                motion,
                glass,
                over,
                menu_of: Some(root),
            });
        }
    }

    pub(crate) fn icon_box(&self, window: &Window) -> Option<Rectangle<i32, Logical>> {
        let (surface, local) = window.icon.as_ref()?;
        let origin = match self.layer_of(surface) {
            Some((output, layer)) => layer_geometry(&layer)?.loc + output.current_location(),
            None => self
                .shell
                .window_by_surface(surface)
                .filter(|owner| owner.mapped)?
                .content_origin(),
        };
        Some(Rectangle::new(origin + local.loc, local.size))
    }

    pub(crate) fn layer_of(&self, surface: &WlSurface) -> Option<(Output, LayerSurface)> {
        self.shell.outputs.iter().find_map(|output| {
            let layer = map_of(output).layer_of(surface).cloned()?;
            Some((output.clone(), layer))
        })
    }

    pub(crate) fn layer_committed(&mut self, surface: &WlSurface) -> bool {
        let Some((output, layer)) = self.layer_of(surface) else {
            return false;
        };
        let unmapped = layer.take_unmapped();
        layer.restack(|| NEXT_STACKED.fetch_add(1, Ordering::Relaxed));
        map_of(&output).arrange(&output);
        if !unmapped {
            layer.configure(true);
        }
        if matches!(layer.namespace(), "apps" | "search") && has_buffer(surface) {
            self.clear_search_handoff();
            if self.overview_active() {
                self.close_overview(None);
            }
        }
        if layer.namespace() == on_screen_keyboard::NAMESPACE {
            self.keyboard_committed();
        }
        self.layers_changed(&output);
        true
    }

    /// Fits the windows filling an output to what its layers leave them,
    /// and gives the keyboard to whom it goes now.
    /// The display the desktop's panels are on: the primary one, else the
    /// first.
    pub fn panel_output(&self) -> Option<Output> {
        self.primary_output()
            .or_else(|| self.shell.outputs.first().cloned())
    }

    pub(crate) fn unplace_layers(&mut self, output: &Output) {
        let layers: Vec<_> = {
            let mut map = map_of(output);
            let layers: Vec<_> = map.layers().cloned().collect();
            for layer in &layers {
                map.unmap(layer, output);
            }
            layers
        };
        for layer in layers {
            self.dismiss_popups_of(layer.wl_surface());
            if layer.on_primary() {
                self.shell.unplaced_layers.push(layer);
            } else {
                layer.close();
            }
        }
    }

    pub(crate) fn rehome_layers(&mut self) {
        let Some(home) = self.panel_output() else {
            return;
        };
        let mut moving = std::mem::take(&mut self.shell.unplaced_layers);
        for output in self.shell.outputs.clone() {
            if output == home {
                continue;
            }
            let leaving: Vec<LayerSurface> = {
                let mut map = map_of(&output);
                let leaving: Vec<_> = map
                    .layers()
                    .filter(|layer| layer.on_primary())
                    .cloned()
                    .collect();
                for layer in &leaving {
                    map.unmap(layer, &output);
                }
                leaving
            };
            if !leaving.is_empty() {
                for layer in &leaving {
                    self.dismiss_popups_of(layer.wl_surface());
                }
                moving.extend(leaving);
                self.layers_changed(&output);
            }
        }
        if moving.is_empty() {
            return;
        }
        {
            let mut map = map_of(&home);
            for layer in moving.iter().filter(|layer| layer.alive()) {
                map.map(layer, &home);
            }
        }
        for layer in moving
            .iter()
            .filter(|layer| layer.alive() && layer.was_committed())
        {
            layer.configure(true);
        }
        self.layers_changed(&home);
    }

    pub(crate) fn tell_covered_layers(&self) {
        let now = Instant::now();
        let keys_covered =
            !self.shell.on_screen_keyboard.up() && self.shell.on_screen_keyboard.alpha(now) <= 0.0;
        for output in &self.shell.outputs {
            let covered = !self.shell.layers_above(output).contains(&Layer::Top)
                && !self
                    .shell
                    .layers_under_scratchpad(output)
                    .contains(&Layer::Top);
            let map = map_of(output);
            for surface in map.stacked(Layer::Top) {
                crate::canvas::tell_covered(surface.wl_surface(), covered);
            }
            for surface in map.stacked(Layer::Overlay) {
                if surface.namespace() == on_screen_keyboard::NAMESPACE {
                    crate::canvas::tell_covered(surface.wl_surface(), keys_covered);
                }
            }
        }
    }

    pub(crate) fn layers_changed(&mut self, output: &Output) {
        let filling: Vec<_> = self
            .shell
            .windows
            .iter()
            .filter(|window| window.filling() == Some(output))
            .map(|window| window.id)
            .collect();
        for id in filling {
            self.refit(id);
        }
        self.update_keyboard_focus();
    }

    pub(crate) fn layer_above(
        &self,
        point: Point<f64, Logical>,
    ) -> Option<(LayerSurface, SurfaceHit)> {
        let output = self.output_at(point)?;
        let menus = self
            .shell
            .desktop_shows(&output)
            .then(|| desktop_menu_under(&self.shell, &output, point))
            .flatten();
        menus
            .or_else(|| {
                layer_under(
                    &self.shell,
                    &output,
                    self.shell.layers_above(&output),
                    point,
                    |_| true,
                )
            })
            .filter(|(surface, _)| {
                !(self.overview_active() && self.shell.overview_hides(surface.namespace()))
            })
    }

    pub(crate) fn keyboard_over_lock_under(
        &self,
        point: Point<f64, Logical>,
    ) -> Option<(LayerSurface, SurfaceHit)> {
        let output = self.output_at(point)?;
        layer_under(
            &self.shell,
            &output,
            &[Layer::Overlay],
            point,
            on_screen_keyboard::over_lock,
        )
    }

    pub(crate) fn layer_below(
        &self,
        point: Point<f64, Logical>,
    ) -> Option<(LayerSurface, SurfaceHit)> {
        let output = self.output_at(point)?;
        layer_under(&self.shell, &output, &BELOW, point, |_| true)
    }

    pub(crate) fn exclusive_layer(&self) -> Option<LayerSurface> {
        ABOVE.iter().find_map(|&layer| {
            self.shell.outputs.iter().find_map(|output| {
                map_of(output)
                    .stacked(layer)
                    .iter()
                    .find(|surface| {
                        surface.asked().keyboard_interactivity == KeyboardInteractivity::Exclusive
                            && has_buffer(surface.wl_surface())
                    })
                    .cloned()
            })
        })
    }

    pub(crate) fn holding_layer(&self) -> Option<LayerSurface> {
        self.exclusive_layer().or_else(|| {
            let root = self.open_menus()?.root();
            self.layer_of(root).map(|(_, layer)| layer)
        })
    }

    pub(crate) fn desktop_out_of_reach(&self) -> bool {
        self.desktop_held() || self.shell.workspaces.scratchpad().is_some()
    }

    pub(crate) fn desktop_held(&self) -> bool {
        self.open_menus().is_some() || self.exclusive_layer().is_some()
    }

    pub(crate) fn press_layer(&mut self, layer: &LayerSurface) {
        if self.exclusive_layer().is_some() {
            return;
        }
        let interactivity = layer.asked().keyboard_interactivity;
        let takes = match interactivity {
            KeyboardInteractivity::OnDemand => true,
            KeyboardInteractivity::Exclusive => BELOW.contains(&layer.layer()),
            KeyboardInteractivity::None => false,
        };
        if takes {
            self.keys.layer_focus = Some(layer.clone());
            self.update_keyboard_focus();
        }
    }
}

fn desktop_menu_under(
    shell: &Shell,
    output: &Output,
    point: Point<f64, Logical>,
) -> Option<(LayerSurface, SurfaceHit)> {
    let map = map_of(output);
    let within = point - output.current_location().to_f64();
    BELOW.iter().find_map(|&layer| {
        map.stacked(layer).iter().find_map(|surface| {
            if shell.layer_hidden(surface.namespace(), output) {
                return None;
            }
            let location = layer_geometry(surface)?.loc;
            let (hit, at) = tree_under(
                surface.wl_surface(),
                within - location.to_f64(),
                Point::default(),
                false,
            )?;
            let origin = (output.current_location() + location + at).to_f64();
            Some((surface.clone(), (hit, origin)))
        })
    })
}

/// Whether a layer surface over the windows of `output` but `apart` takes
/// the pointer at a point in the layout.
pub fn layer_over(
    shell: &Shell,
    output: &Output,
    point: Point<f64, Logical>,
    apart: &WlSurface,
) -> bool {
    layer_under(
        shell,
        output,
        shell.layers_above(output),
        point,
        |surface| surface.wl_surface() != apart,
    )
    .is_some()
}

fn layer_under(
    shell: &Shell,
    output: &Output,
    layers: &[Layer],
    point: Point<f64, Logical>,
    keep: impl Fn(&LayerSurface) -> bool,
) -> Option<(LayerSurface, SurfaceHit)> {
    let map = map_of(output);
    let within = point - output.current_location().to_f64();
    let now = Instant::now();
    layers.iter().find_map(|&layer| {
        map.stacked(layer).iter().find_map(|surface| {
            if shell.layer_hidden(surface.namespace(), output) || !keep(surface) {
                return None;
            }
            let location = layer_geometry(surface)?.loc;
            let slid = if surface.namespace() == on_screen_keyboard::NAMESPACE {
                shell.on_screen_keyboard.slid(surface, output, now)?
            } else {
                Point::default()
            };
            let drawn = location.to_f64() + slid;
            let (hit, at) =
                tree_under(surface.wl_surface(), within - drawn, Point::default(), true)?;
            let origin = output.current_location().to_f64() + drawn + at.to_f64();
            Some((surface.clone(), (hit, origin)))
        })
    })
}

pub(crate) fn drawn_opaque(window: &Window) -> bool {
    let root = window.wl_surface();
    let Some(whole) = scene::view(root).map(|view| Rectangle::from_size(view.dst)) else {
        return false;
    };
    // The states are read from the walk's own: asking for a surface's there
    // would take a lock the walk holds.
    let placed = |surface: &WlSurface,
                  states: &crate::compositor::SurfaceData,
                  parent: Point<i32, Logical>| {
        let at = parent + scene::view_of(states)?.offset;
        let opaque = scene::hides(states, Rectangle::new(whole.loc - at, whole.size))
            || (surface == root && crate::canvas::has_opaque_interior(states));
        Some((at, opaque))
    };
    let opaque = Cell::new(false);
    with_surface_tree_downward(
        root,
        &Point::default(),
        |surface, states, &parent| match placed(surface, states, parent) {
            Some((at, _)) => TraversalAction::DoChildren(at),
            None => TraversalAction::SkipChildren,
        },
        |surface, states, &parent| {
            if placed(surface, states, parent).is_some_and(|(_, covers)| covers) {
                opaque.set(true);
            }
        },
        |_, _, _| !opaque.get(),
    );
    opaque.get()
}
