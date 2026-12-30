//! Glass: what is behind a surface's glass is drawn again on its own, as
//! far out as the blur reaches, blurred, and shown under the surface cut to
//! each shape it asked for. The overview's blurred wallpaper goes through
//! the same blur.

mod backdrop;
mod bake;
mod cluster;
mod panels;
mod panes;

use std::{cell::RefCell, time::Instant};

use foldhash::{HashMap, HashSet};
use meridian_kms::drm::buffer::DrmFourcc;
use meridian_renderer::glass::{
    grown,
    pane::{Optics, pane_params},
};
use meridian_vulkan::{Renderer, Texture, VulkanError};
use wayland_protocols::xdg::shell::server::xdg_toplevel::State as XdgState;
use wayland_server::{Resource, protocol::wl_surface::WlSurface};

pub use meridian_renderer::glass::pane::{Contrast, Placed, Shape};

pub use self::{
    backdrop::{gauge, tint},
    panels::panels,
    panes::Panes,
};

/// Completed gauge and tint GPU readbacks ready to send to clients.
#[derive(Default)]
pub struct ReadyGauges {
    pub behind: Vec<(WlSurface, u8)>,
    pub tints: Vec<(WlSurface, [u8; 3])>,
}

use self::{
    backdrop::{WallpaperCtx, glaze_waves},
    cluster::{
        Prepared, build_clusters, mark_intra_overlaps_behind_window, prepare_found,
        resolve_behind_window_spatial,
    },
    panes::pixels,
};
use super::{OutputElement, target::Target, wallpaper};
use crate::{
    canvas::with_canvas,
    compositor::with_states,
    geometry::{Logical, Physical, Point, Rectangle, Size},
    glass::{Glass, glass_of},
    outputs::Output,
    renderer::{
        self,
        programs::{blur_first, glass},
    },
    scene::{self, Id, View},
};

#[cfg(test)]
use std::time::Duration;

#[cfg(test)]
use meridian_renderer::glass::{
    backdrop::Backdrop,
    gauge::{Gauge, Measure},
    pane::Pane,
    reach, thinned,
};

#[cfg(test)]
use self::{
    backdrop::{gauge_behind_index, uniform_solid_below},
    bake::{BakeKey, WindowClip, build_pane},
    panels::title_pill_min_backdrop,
    panes::{
        BackdropView, FitContext, MAX_SPARE_BACKDROPS, MAX_SPARE_PIXELS, backdrop_area, moved_over,
    },
};
#[cfg(test)]
use crate::{
    geometry::{Scale, Transform},
    renderer::programs::{box_shadow, rounded_rect, rounded_texture},
    scene::{Draw, Sampled},
};

pub(super) const WALLPAPER_FROST: u32 = 5;
// Cap on accumulated opaque occlusion rects while culling covered glass
// clusters, keeping cross-window subtraction bounded in complex scenes.
const MAX_CULL_OPAQUE_RECTS: usize = 64;

/// The glass of a surface that is gone, on a picture of it: a menu that
/// fades as it closes.
pub struct Pictured<'a> {
    /// The picture's element.
    pub id: Id,
    pub glass: &'a Glass,
    /// Where the surface is in the picture, and the picture's size, both
    /// as it was taken.
    pub surface: Point<i32, Logical>,
    pub size: Size<f64, Logical>,
    pub room: Option<Rectangle<i32, Physical>>,
    pub min_backdrop: Option<Size<i32, Physical>>,
}

/// Optical settings applied to shell glass and in-app window glass.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct GlassOptics {
    pub shell: Optics,
    pub app: Optics,
}

impl GlassOptics {
    /// Optics for an app window (`app == true`) or a shell surface (`app == false`).
    #[must_use]
    pub const fn of(self, app: bool) -> Optics {
        if app { self.app } else { self.shell }
    }
}

pub(in crate::render::glass) struct DeferredCanvas {
    pub(in crate::render::glass) surface: WlSurface,
    pub(in crate::render::glass) ceiling: Id,
    pub(in crate::render::glass) content_floor: Id,
    pub(in crate::render::glass) floor: Id,
    pub(in crate::render::glass) area: Rectangle<i32, Physical>,
}

/// Finishes deferred rounded window corners for every live canvas in `canvases`
/// that still holds pending corners, returning the net change in `elements.len()`.
pub fn finish_canvas_corners(
    renderer: &mut Renderer,
    canvases: &[WlSurface],
    elements: &mut Vec<OutputElement>,
) -> isize {
    let mut delta = 0_isize;
    for surface in canvases.iter().filter(|surface| surface.is_alive()) {
        if let Some(splice) = crate::canvas::shape_corners(surface, renderer, elements) {
            delta += splice.delta();
        }
    }
    delta
}

fn collect_deferred_canvases(canvases: &[WlSurface]) -> Vec<DeferredCanvas> {
    canvases
        .iter()
        .filter(|surface| surface.is_alive())
        .filter_map(|surface| {
            let (ceiling, content_floor, floor, area) =
                crate::canvas::pending_corners_info(surface)?;
            Some(DeferredCanvas {
                surface: surface.clone(),
                ceiling,
                content_floor,
                floor,
                area,
            })
        })
        .collect()
}

struct Found {
    index: usize,
    behind: usize,
    skip_below: usize,
    behind_end: Option<usize>,
    behind_window: bool,
    glass: Glass,
    placed: Vec<Placed>,
    room: Option<Rectangle<i32, Physical>>,
    min_backdrop: Option<Size<i32, Physical>>,
    within: Option<Rectangle<i32, Physical>>,
    clip: Option<(Rectangle<f64, Physical>, [f64; 4])>,
    app: bool,
    content_stamp: Option<u64>,
    surface_alpha: f32,
    stretched: bool,
    resizing: bool,
}

thread_local! {
    static SCRATCH_PANES: RefCell<Panes> = RefCell::new(Panes::default());
}

fn with_scratch_panes(renderer: &mut Renderer, f: impl FnOnce(&mut Renderer, &mut Panes)) {
    SCRATCH_PANES.with(|cell| {
        let mut panes = cell.borrow_mut();
        panes.retain_for_device(renderer);
        f(renderer, &mut panes);
        panes.release_scratch(Instant::now());
    });
}

pub(super) fn scratch_spare_until() -> Option<Instant> {
    SCRATCH_PANES.with(|cell| {
        cell.try_borrow()
            .ok()
            .and_then(|panes| panes.own_spare_until())
    })
}

pub(super) fn let_go_of_scratch_spare(now: Instant) {
    SCRATCH_PANES.with(|cell| {
        if let Ok(mut panes) = cell.try_borrow_mut() {
            panes.let_go_of_own_spare(now);
        }
    });
}

pub(super) fn let_go_of_scratch_spare_at_once() {
    SCRATCH_PANES.with(|cell| {
        if let Ok(mut panes) = cell.try_borrow_mut() {
            panes.let_go_of_own_spare_at_once();
        }
    });
}

pub(super) fn clear_scratch_panes() {
    SCRATCH_PANES.with(|cell| {
        if let Ok(mut panes) = cell.try_borrow_mut() {
            panes.clear_own_backdrops();
        }
    });
}

/// Puts the blur of what is behind each glass surface, each picture of one
/// and each pane of glass of a canvas among the elements right under it,
/// bottom first, so that glass over glass shows it blurred.
#[expect(
    clippy::too_many_arguments,
    reason = "the renderer, the output and what lies under the glass"
)]
pub fn frost(
    renderer: &mut Renderer,
    (output, target): (&Output, &Target),
    (glazed, canvases): (&[WlSurface], &[WlSurface]),
    pictured: &[Pictured<'_>],
    clear: [f32; 4],
    optics: GlassOptics,
    loupe_view: Option<View>,
    panes: &mut Panes,
    elements: &mut Vec<OutputElement>,
) {
    let Some(size) = output.current_mode().map(|mode| mode.size) else {
        return;
    };
    panes.tracks_scratch = true;
    let whole = Rectangle::from_size(output.current_transform().transform_size(size));
    fill_element_index_map(elements, &mut panes.index_by_id);
    let mut found: Vec<Found> = glazed
        .iter()
        .filter(|surface| surface.is_alive())
        .filter_map(|surface| find(surface, elements, &panes.index_by_id))
        .chain(
            pictured
                .iter()
                .filter_map(|pictured| find_pictured(pictured, elements, &panes.index_by_id)),
        )
        .chain(
            canvases
                .iter()
                .filter(|surface| surface.is_alive())
                .flat_map(|surface| find_in_canvas(surface, elements, &panes.index_by_id, true)),
        )
        .collect();
    panes.index_by_id.clear();
    for shape in found.iter_mut().flat_map(|found| &mut found.placed) {
        let screen = at_edge(shape.rect, whole);
        for (attached, at_screen) in shape.at_edge.iter_mut().zip(screen) {
            *attached |= at_screen;
        }
    }
    let deferred_canvases = collect_deferred_canvases(canvases);
    glaze_scene(
        renderer,
        (target, whole, output.current_scale()),
        found,
        (clear, optics),
        (loupe_view, Some(output)),
        panes,
        elements,
        deferred_canvases,
    );
}

fn at_edge(rect: Rectangle<f64, Physical>, whole: Rectangle<i32, Physical>) -> [bool; 4] {
    let whole = whole.to_f64();
    // Within the pixel the edge is blended in.
    let near = 0.5;
    [
        rect.loc.y <= whole.loc.y + near,
        rect.loc.x + rect.size.w >= whole.loc.x + whole.size.w - near,
        rect.loc.y + rect.size.h >= whole.loc.y + whole.size.h - near,
        rect.loc.x <= whole.loc.x + near,
    ]
}

/// As [`frost`], the elements of a window drawn alone into a picture
/// `size` large, on nothing: its glass shows what the window draws under
/// it, and nothing past it.
pub fn frost_alone(
    renderer: &mut Renderer,
    target: &Target,
    size: Size<i32, Physical>,
    scale: f64,
    (glazed, canvases): (&[WlSurface], &[WlSurface]),
    optics: Optics,
    elements: &mut Vec<OutputElement>,
) {
    with_scratch_panes(renderer, |renderer, panes| {
        frost_alone_with(
            renderer,
            target,
            size,
            scale,
            (glazed, canvases),
            optics,
            panes,
            elements,
        );
    });
}

/// As [`frost_alone`], reusing caller-supplied `panes`.
#[expect(
    clippy::too_many_arguments,
    reason = "the renderer, target, snapshot size, glass surfaces, optics, panes cache, and elements"
)]
pub fn frost_alone_with(
    renderer: &mut Renderer,
    target: &Target,
    size: Size<i32, Physical>,
    scale: f64,
    (glazed, canvases): (&[WlSurface], &[WlSurface]),
    optics: Optics,
    panes: &mut Panes,
    elements: &mut Vec<OutputElement>,
) {
    fill_element_index_map(elements, &mut panes.index_by_id);
    let found: Vec<Found> = glazed
        .iter()
        .filter(|surface| surface.is_alive())
        .filter_map(|surface| find(surface, elements, &panes.index_by_id))
        .chain(
            canvases
                .iter()
                .filter(|surface| surface.is_alive())
                .flat_map(|surface| find_in_canvas(surface, elements, &panes.index_by_id, false)),
        )
        .collect();
    panes.index_by_id.clear();
    let deferred_canvases = collect_deferred_canvases(canvases);
    if found.is_empty() {
        panes.let_go_of_own_spare(Instant::now());
        finish_canvas_corners(renderer, canvases, elements);
        return;
    }
    glaze_scene(
        renderer,
        (target, Rectangle::from_size(size), scale),
        found,
        (
            [0.0; 4],
            GlassOptics {
                shell: optics,
                app: optics,
            },
        ),
        (None, None),
        panes,
        elements,
        deferred_canvases,
    );
}

/// As [`frost_alone`], glazing only panes within `elements[..window_len]` while
/// letting `behind_window` panes blur the real desktop backdrop appended at
/// `elements[window_len..]`.
#[expect(
    clippy::too_many_arguments,
    reason = "the renderer, target, snapshot size, glass surfaces, optics, clear color, and elements"
)]
pub fn frost_with_backdrop(
    renderer: &mut Renderer,
    target: &Target,
    size: Size<i32, Physical>,
    scale: f64,
    (glazed, canvases): (&[WlSurface], &[WlSurface]),
    optics: Optics,
    clear: [f32; 4],
    window_len: usize,
    elements: &mut Vec<OutputElement>,
) {
    with_scratch_panes(renderer, |renderer, panes| {
        frost_with_backdrop_with(
            renderer,
            target,
            size,
            scale,
            (glazed, canvases),
            optics,
            clear,
            window_len,
            panes,
            elements,
        );
    });
}

/// As [`frost_with_backdrop`], reusing caller-supplied `panes`.
#[expect(
    clippy::too_many_arguments,
    reason = "the renderer, target, snapshot size, glass surfaces, optics, clear color, panes cache, and elements"
)]
pub fn frost_with_backdrop_with(
    renderer: &mut Renderer,
    target: &Target,
    size: Size<i32, Physical>,
    scale: f64,
    (glazed, canvases): (&[WlSurface], &[WlSurface]),
    optics: Optics,
    clear: [f32; 4],
    window_len: usize,
    panes: &mut Panes,
    elements: &mut Vec<OutputElement>,
) {
    fill_element_index_map(&elements[..window_len], &mut panes.index_by_id);
    let found: Vec<Found> = glazed
        .iter()
        .filter(|surface| surface.is_alive())
        .filter_map(|surface| find(surface, elements, &panes.index_by_id))
        .chain(
            canvases
                .iter()
                .filter(|surface| surface.is_alive())
                .flat_map(|surface| find_in_canvas(surface, elements, &panes.index_by_id, true)),
        )
        .collect();
    panes.index_by_id.clear();
    let deferred_canvases = collect_deferred_canvases(canvases);
    if found.is_empty() {
        panes.let_go_of_own_spare(Instant::now());
        finish_canvas_corners(renderer, canvases, elements);
        return;
    }
    glaze_scene(
        renderer,
        (target, Rectangle::from_size(size), scale),
        found,
        (
            clear,
            GlassOptics {
                shell: optics,
                app: optics,
            },
        ),
        (None, None),
        panes,
        elements,
        deferred_canvases,
    );
}

fn push_element_opaque(
    element: &OutputElement,
    whole: Rectangle<i32, Physical>,
    out: &mut Vec<Rectangle<i32, Physical>>,
) {
    if element.alpha < 1.0 || element.opaque.is_empty() || element.hole.is_some() {
        return;
    }
    let Some(on) = element.area().and_then(|area| area.intersection(whole)) else {
        return;
    };
    for rect in element
        .opaque
        .iter()
        .filter_map(|rect| rect.intersection(on))
    {
        if out.iter().any(|existing| existing.contains_rect(rect)) {
            continue;
        }
        out.retain(|existing| !rect.contains_rect(*existing));
        if out.len() < MAX_CULL_OPAQUE_RECTS {
            out.push(rect);
        } else if let Some((idx, smallest)) = out
            .iter()
            .enumerate()
            .min_by_key(|(_, existing)| pixels(**existing))
            && pixels(rect) > pixels(*smallest)
        {
            out[idx] = rect;
        }
    }
}

fn cluster_seen_by_upper_sampler(
    visible: &[Rectangle<i32, Physical>],
    (top_index, bottom_index): (usize, usize),
    samplers: &[(usize, Option<usize>, Rectangle<i32, Physical>)],
    elements: &[OutputElement],
    whole: Rectangle<i32, Physical>,
) -> bool {
    let mut between_opaque = Vec::new();
    for &(u_behind, u_behind_end, u_needed) in samplers {
        if u_behind > top_index || u_behind_end.is_some_and(|end| bottom_index >= end) {
            continue;
        }
        let sampled: Vec<Rectangle<i32, Physical>> = visible
            .iter()
            .filter_map(|rect| rect.intersection(u_needed))
            .collect();
        if sampled.is_empty() {
            continue;
        }
        between_opaque.clear();
        for element in &elements[u_behind..top_index] {
            push_element_opaque(element, whole, &mut between_opaque);
        }
        if !Rectangle::subtract_rects_many(sampled, between_opaque.iter().copied()).is_empty() {
            return true;
        }
    }
    false
}

fn prepared_visible_extents(
    item: &Prepared,
    elements: &[OutputElement],
    whole: Rectangle<i32, Physical>,
) -> Vec<Rectangle<i32, Physical>> {
    let element = &elements[item.found.index];
    let clip = element.clip;
    let rotation = element.rotation;
    item.extents
        .iter()
        .filter_map(|&ext| {
            let local = clipped_extent(ext, clip)?;
            let bounds = match rotation {
                Some(rotation) => {
                    let rotated = rotation.bounds(local);
                    match rotation.clip {
                        Some(screen_clip) => rotated.intersection(screen_clip)?,
                        None => rotated,
                    }
                }
                None => local,
            };
            bounds.intersection(whole)
        })
        .collect()
}

fn cull_occluded_prepared(
    prepared: Vec<Prepared>,
    elements: &[OutputElement],
    whole: Rectangle<i32, Physical>,
) -> Vec<Prepared> {
    if prepared.is_empty() {
        return prepared;
    }
    let mut order: Vec<usize> = (0..prepared.len()).collect();
    order.sort_by_key(|&idx| prepared[idx].found.index);
    let mut keep = vec![false; prepared.len()];
    let mut screen_opaque = Vec::new();
    let mut opaque_cursor = 0usize;
    let mut samplers: Vec<(usize, Option<usize>, Rectangle<i32, Physical>)> = Vec::new();

    for idx in order {
        let item = &prepared[idx];
        let elem_idx = item.found.index;
        while opaque_cursor < elem_idx {
            push_element_opaque(&elements[opaque_cursor], whole, &mut screen_opaque);
            opaque_cursor += 1;
        }
        let visible = prepared_visible_extents(item, elements, whole);
        let on_screen =
            !Rectangle::subtract_rects_many(visible.clone(), screen_opaque.iter().copied())
                .is_empty();
        let needed_by_sampler = !on_screen
            && cluster_seen_by_upper_sampler(
                &visible,
                (elem_idx, elem_idx),
                &samplers,
                elements,
                whole,
            );
        if on_screen || needed_by_sampler {
            keep[idx] = true;
            if let Some(needed) = item.needed {
                samplers.push((item.found.behind, item.found.behind_end, needed));
            }
        }
    }

    prepared
        .into_iter()
        .zip(keep)
        .filter_map(|(item, kept)| kept.then_some(item))
        .collect()
}

#[expect(
    clippy::too_many_arguments,
    reason = "the renderer, target/output bounds, found panes, optics, panes cache, scene elements, and deferred corner canvases"
)]
fn glaze_scene(
    renderer: &mut Renderer,
    (target, whole, scale): (&Target, Rectangle<i32, Physical>, f64),
    mut found: Vec<Found>,
    (clear, optics): ([f32; 4], GlassOptics),
    (loupe_view, output): (Option<View>, Option<&Output>),
    panes: &mut Panes,
    elements: &mut Vec<OutputElement>,
    deferred_canvases: Vec<DeferredCanvas>,
) {
    found.sort_by_key(|found| std::cmp::Reverse(found.index));
    let mut prepared: Vec<Prepared> = found
        .into_iter()
        .map(|item| prepare_found(item, elements, whole, scale, optics))
        .collect();
    resolve_behind_window_spatial(&mut prepared, elements);
    mark_intra_overlaps_behind_window(&mut prepared);
    let prepared = cull_occluded_prepared(prepared, elements, whole);
    let clusters = build_clusters(prepared, elements, panes);
    let active_panes: HashSet<Id> = clusters
        .iter()
        .flat_map(|cluster| cluster.members.iter().map(|member| member.key))
        .collect();
    let active_backdrops: HashSet<Id> = clusters.iter().map(|cluster| cluster.anchor).collect();

    let now = Instant::now();
    let gone: Vec<Id> = panes
        .surfaces
        .keys()
        .filter(|key| !active_backdrops.contains(key))
        .copied()
        .collect();
    for key in gone {
        if let Some(glazed) = panes.surfaces.remove(&key) {
            panes.keep(glazed.backdrop, now);
        }
    }
    panes
        .atlas_surfaces
        .retain(|key, _| active_backdrops.contains(key));
    panes.slots.retain(|key, _| active_panes.contains(key));
    panes.let_go_of_spare(now);
    let visible_source = loupe_view.and_then(|view| view.to_source_rect(whole, whole.size));
    let wallpaper_info = output.and_then(|output| wallpaper::painted_info(renderer, output));
    let wallpaper_ctx = output
        .zip(wallpaper_info.as_ref())
        .map(|(output, info)| WallpaperCtx { output, info });

    glaze_waves(
        renderer,
        (target, whole, now, wallpaper_ctx),
        clear,
        visible_source,
        panes,
        elements,
        clusters,
        deferred_canvases,
    );
}

fn clipped_extent(
    extent: Rectangle<i32, Physical>,
    clip: Option<Rectangle<i32, Physical>>,
) -> Option<Rectangle<i32, Physical>> {
    match clip {
        Some(clip) => extent.intersection(clip),
        None => Some(extent).filter(|rect| !rect.is_empty()),
    }
}

/// Outward pixels beyond `shape.extent()` sampled by `glass.frag` on `[top, right, bottom, left]`.
fn outward_sample(shape: &Placed, refraction: f32) -> [i32; 4] {
    let (bezel, bend_px) = shape.bevel(refraction);
    if bend_px <= 0.0 || bezel <= 0.0 {
        return [0; 4];
    }
    // Inward bevel rays fold back into the pane; only edge spill (4 logical px)
    // plus bilinear and 4-tap supersampling footprint reach outside.
    let extra = (4.0 * shape.scale.max(1.0)).ceil() as i32 + 2;
    shape
        .runs_on()
        .map(|runs_on| if runs_on { 0 } else { extra })
}

fn side_capture_pad(shape: &Placed, blur_reach: i32, refraction: f32) -> [i32; 4] {
    let outward = outward_sample(shape, refraction);
    if blur_reach <= 0 {
        return outward;
    }
    let inward = shape.inward_sample_margin(refraction);
    let bend_reach = shape.bend_reach(refraction);
    let overshoot_y = (bend_reach - shape.rect.size.h.floor() as i32).max(0);
    let overshoot_x = (bend_reach - shape.rect.size.w.floor() as i32).max(0);
    let overshoots = [overshoot_y, overshoot_x, overshoot_y, overshoot_x];
    let runs_on = shape.runs_on();
    std::array::from_fn(|side| {
        if runs_on[side] || inward[side] <= 0 {
            outward[side] + blur_reach
        } else if overshoots[side] > 0 {
            overshoots[side].max(outward[side]) + blur_reach
        } else {
            // Primary inward bevel rays sample at least `inward[side]` inside the edge,
            // so only the outer `blur_reach - inward[side]` blur tail or the edge spill
            // footprint extends past `shape.extent()`.
            (blur_reach - inward[side]).max(outward[side])
        }
    })
}

fn needed_area_clipped(
    placed: &[Placed],
    clip: Option<Rectangle<i32, Physical>>,
    room: Option<Rectangle<i32, Physical>>,
    blur_reach: i32,
    refraction: f32,
    whole: Rectangle<i32, Physical>,
) -> Option<Rectangle<i32, Physical>> {
    let mut max_pad = blur_reach;
    let mut merged: Option<Rectangle<i32, Physical>> = None;
    for shape in placed {
        let [top, right, bottom, left] = side_capture_pad(shape, blur_reach, refraction);
        max_pad = max_pad.max(top).max(right).max(bottom).max(left);
        let Some(ext) = clipped_extent(shape.extent().to_i32_up(), clip) else {
            continue;
        };
        let rect = Rectangle::new(
            (ext.loc.x - left, ext.loc.y - top).into(),
            (ext.size.w + left + right, ext.size.h + top + bottom).into(),
        );
        merged = Some(merged.map_or(rect, |acc| acc.merge(rect)));
    }
    if let Some(room) = room {
        let rect = grown(room, max_pad);
        merged = Some(merged.map_or(rect, |acc| acc.merge(rect)));
    }
    merged?.intersection(whole)
}

fn fill_element_index_map(elements: &[OutputElement], map: &mut HashMap<Id, usize>) {
    map.clear();
    map.reserve(elements.len());
    for (index, element) in elements.iter().enumerate() {
        map.entry(element.id).or_insert(index);
    }
}

fn find(
    surface: &WlSurface,
    elements: &[OutputElement],
    index_by_id: &HashMap<Id, usize>,
) -> Option<Found> {
    let glass = glass_of(surface)?;
    let id = scene::surface_id(surface);
    let index = *index_by_id.get(&id)?;
    let view = scene::view(surface)?;
    let resizing = root_toplevel(surface).is_some_and(|toplevel| {
        toplevel.with_asked(|state| state.states.contains(XdgState::Resizing))
    });
    place(
        index,
        &elements[index],
        glass,
        Point::default(),
        view.dst.to_f64(),
    )
    .map(|found| Found { resizing, ..found })
}

fn root_toplevel(surface: &WlSurface) -> Option<crate::xdg::Toplevel> {
    let mut current = Some(surface.clone());
    for _ in 0..64 {
        if let Some(toplevel) = current.as_ref().and_then(crate::xdg::toplevel_of) {
            return Some(toplevel);
        }
        let Some(popup) = current.as_ref().and_then(crate::xdg::popup_of) else {
            break;
        };
        current = popup.parent();
    }
    None
}

fn find_in_canvas(
    surface: &WlSurface,
    elements: &[OutputElement],
    index_by_id: &HashMap<Id, usize>,
    include_behind_window: bool,
) -> Vec<Found> {
    let at = |id: Id| index_by_id.get(&id).copied();
    let has_window = with_states(surface, |states| {
        with_canvas(states, |canvas| canvas.model.window.is_some()).unwrap_or(false)
    });
    let toplevel = root_toplevel(surface);
    let app = has_window || toplevel.is_some();
    let resizing =
        toplevel.is_some_and(|t| t.with_asked(|state| state.states.contains(XdgState::Resizing)));
    with_states(surface, |states| {
        with_canvas(states, |canvas| {
            canvas
                .model
                .glass
                .iter()
                .filter_map(|pane| {
                    if pane.behind_window && !include_behind_window {
                        return None;
                    }
                    let index = at(pane.id)?;
                    let window = canvas.model.window.map(Rectangle::to_i32_round);
                    let within = if pane.behind_window {
                        match (window, elements[index].clip) {
                            (Some(window), Some(cut)) => window.intersection(cut),
                            (window, cut) => window.or(cut),
                        }
                    } else {
                        match (window, elements[index].clip) {
                            (Some(window), _) => Some(window),
                            (None, cut) => cut,
                        }
                    };
                    let floor = at(canvas.model.floor);
                    let content_floor = at(canvas.model.content_floor).or(floor);
                    let skip_below = if pane.behind_window {
                        0
                    } else {
                        pane.skip_below
                    };
                    let behind = if pane.behind_window {
                        floor.map_or(index + 1, |floor| floor + 1)
                    } else {
                        (index + 1 + skip_below).min(elements.len())
                    };
                    let behind_end = (!pane.behind_window && canvas.model.window.is_some())
                        .then_some(content_floor)
                        .flatten()
                        .filter(|&end| end > behind);
                    Some(Found {
                        index,
                        behind,
                        skip_below,
                        behind_end,
                        behind_window: pane.behind_window,
                        glass: Glass {
                            shapes: Vec::new(),
                            contrast: pane.contrast,
                            frost: pane.frost,
                            bends: pane.placed.at_edge != [true; 4],
                        },
                        placed: vec![Placed {
                            opacity: pane.placed.opacity * elements[index].alpha,
                            ..pane.placed
                        }],
                        room: behind_end.is_none().then_some(pane.room).flatten(),
                        min_backdrop: None,
                        within,
                        clip: (!canvas.model.has_pending_corners())
                            .then_some(pane.clip)
                            .flatten(),
                        app,
                        content_stamp: canvas.model.content_stamp,
                        surface_alpha: canvas.model.surface_alpha,
                        stretched: canvas.model.stretched,
                        resizing,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
    })
}

fn find_pictured(
    pictured: &Pictured<'_>,
    elements: &[OutputElement],
    index_by_id: &HashMap<Id, usize>,
) -> Option<Found> {
    let index = *index_by_id.get(&pictured.id)?;
    place(
        index,
        &elements[index],
        pictured.glass.clone(),
        pictured.surface,
        pictured.size,
    )
    .map(|found| Found {
        room: pictured.room,
        min_backdrop: pictured.min_backdrop,
        ..found
    })
}

fn place(
    index: usize,
    element: &OutputElement,
    glass: Glass,
    surface: Point<i32, Logical>,
    size: Size<f64, Logical>,
) -> Option<Found> {
    if size.w <= 0.0 || size.h <= 0.0 || element.alpha <= 0.0 {
        return None;
    }
    let geometry = element.geometry.to_f64();
    let stretch = (geometry.size.w / size.w, geometry.size.h / size.h);
    let alpha = element.alpha;
    let placed = glass
        .shapes
        .iter()
        .map(|shape| {
            let rect = shape.rect.to_f64();
            let (x, y) = (
                f64::from(surface.x) + rect.loc.x,
                f64::from(surface.y) + rect.loc.y,
            );
            Placed {
                rect: Rectangle::new(
                    (
                        geometry.loc.x + x * stretch.0,
                        geometry.loc.y + y * stretch.1,
                    )
                        .into(),
                    (rect.size.w * stretch.0, rect.size.h * stretch.1).into(),
                ),
                radii: shape
                    .radii
                    .map(|radius| f64::from(radius) * stretch.0.min(stretch.1)),
                opacity: shape.opacity * alpha,
                fade: 0.0,
                scale: stretch.0.min(stretch.1),
                at_edge: [false; 4],
            }
        })
        .collect();
    Some(Found {
        index,
        behind: index + 1,
        skip_below: 0,
        behind_end: None,
        behind_window: false,
        glass,
        placed,
        room: None,
        within: None,
        clip: None,
        app: false,
        content_stamp: None,
        surface_alpha: 1.0,
        stretched: false,
        resizing: false,
        min_backdrop: None,
    })
}

/// Encodes a linear `blurred` wallpaper texture into an 8-bit texture with
/// `scrim` composited over it, paired with a half-resolution linear FP16
/// texture for zero-blur glass sampling over the overview backdrop.
///
/// # Errors
/// When the GPU refuses a texture or a pass.
pub fn frosted_from_texture(
    renderer: &mut Renderer,
    blurred: &Texture,
    scrim: [f32; 4],
) -> Result<(Texture, Texture), VulkanError> {
    let (width, height) = blurred.size();
    let dims = (width.max(1), height.max(1));
    let encoded = renderer::texture(
        renderer,
        "frosted wallpaper",
        (dims.0.cast_signed(), dims.1.cast_signed()),
    )?;
    encode(renderer, blurred, &encoded)?;
    if scrim[3] > 0.0 {
        let mut frame = renderer.frame(&encoded, dims)?;
        frame.solid(
            [[2.0, 0.0], [0.0, 2.0], [-1.0, -1.0]],
            &[[0.0, 0.0, 1.0, 1.0]],
            scrim,
            true,
        );
        frame.record()?;
    }
    let linear_dims = (
        ((dims.0.cast_signed() + 1) / 2).max(1),
        ((dims.1.cast_signed() + 1) / 2).max(1),
    );
    let linear = renderer::texture_of(
        renderer,
        "frosted wallpaper linear",
        DrmFourcc::Abgr16161616f,
        linear_dims,
    )?;
    scene::pass(
        renderer,
        &blur_first::SHADER,
        &blur_first::Params {
            texel: [1.0 / dims.0 as f32, 1.0 / dims.1 as f32],
            spread: 1.0,
        },
        Some(&encoded),
        &linear,
    )?;
    Ok((encoded, linear))
}

/// Draws `blurred`, in light, into `encoded`, encoded again to be drawn as a
/// picture.
///
/// # Errors
/// When the GPU refuses the pass.
fn encode(
    renderer: &mut Renderer,
    blurred: &Texture,
    encoded: &Texture,
) -> Result<(), VulkanError> {
    let (width, height) = encoded.size();
    let size = Size::<f64, Physical>::from((f64::from(width), f64::from(height)));
    let params = pane_params(
        size,
        (0.0, 0.0),
        (size.w, size.h),
        ([0.0; 4], 0.0),
        Contrast::None,
        0.0,
        1.0,
    );
    scene::pass(renderer, &glass::SHADER, &params, Some(blurred), encoded)?;
    Ok(())
}

#[cfg(test)]
fn glaze_all(
    renderer: &mut Renderer,
    target_and_bounds: (&Target, Rectangle<i32, Physical>, f64),
    found: Vec<Found>,
    clear_and_optics: ([f32; 4], GlassOptics),
    view_and_output: (Option<View>, Option<&Output>),
    panes: &mut Panes,
    elements: &mut Vec<OutputElement>,
) {
    glaze_scene(
        renderer,
        target_and_bounds,
        found,
        clear_and_optics,
        view_and_output,
        panes,
        elements,
        Vec::new(),
    );
}

#[cfg(test)]
mod tests;
