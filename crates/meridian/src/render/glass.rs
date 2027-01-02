//! Glass: what is behind a surface's glass is drawn again on its own, as
//! far out as the blur reaches, blurred, and shown under the surface cut to
//! each shape it asked for. The overview's blurred wallpaper goes through
//! the same blur.

mod backdrop;
mod bake;
mod cluster;
mod collect;
mod cull;
mod fallback;
mod panels;
mod panes;

use std::{cell::RefCell, time::Instant};

use meridian_kms::drm::buffer::DrmFourcc;
use meridian_renderer::glass::pane::{Optics, pane_params};
use meridian_vulkan::{Renderer, Texture, VulkanError};
use wayland_server::{Resource, protocol::wl_surface::WlSurface};

pub use meridian_renderer::glass::pane::{Contrast, Shape};

pub use self::{
    backdrop::{gauge, tint},
    fallback::fallback_canvas_panes,
    panels::panels,
    panes::Panes,
};

/// Completed gauge and tint GPU readbacks ready to send to clients.
#[derive(Default)]
pub struct ReadyGauges {
    pub behind: Vec<(WlSurface, u8)>,
    pub tints: Vec<(WlSurface, [u8; 3])>,
}

#[cfg(not(test))]
use self::cull::outward_sample;
#[cfg(test)]
use self::{
    backdrop::gauge_behind_index,
    bake::{BakeKey, PaneStyle, WindowClip, build_pane},
    collect::place,
    cull::{needed_area_clipped, outward_sample},
    panels::title_pill_min_backdrop,
    panes::{BackdropView, FitContext, backdrop_area},
};
use self::{
    backdrop::{WallpaperCtx, WaveCtx, glaze_waves},
    cluster::{
        Prepared, build_clusters, mark_intra_overlaps_behind_window, prepare_found,
        resolve_behind_window_spatial,
    },
    collect::{
        Found, at_edge, collect_deferred_canvases, collect_surfaces, fill_element_index_map,
    },
    cull::cull_occluded_prepared,
};
use super::{OutputElement, target::Target, wallpaper};
use crate::{
    geometry::{Logical, Physical, Point, Rectangle, Size},
    glass::Glass,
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
use crate::{
    geometry::{Scale, Transform},
    renderer::programs::{box_shadow, rounded_rect, rounded_texture},
    scene::{Draw, Sampled},
};
#[cfg(test)]
use meridian_renderer::glass::{
    backdrop::Backdrop,
    cluster::{pixels, uniform_solid_below},
    gauge::{Gauge, Measure},
    grown,
    pane::{Pane, Placed},
    pool::{MAX_SPARE_BACKDROPS, MAX_SPARE_PIXELS, moved_over},
    reach, thinned,
};

pub(super) const WALLPAPER_FROST: u32 = 5;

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

/// Output target, surfaces, optical settings, and viewport for [`frost`].
#[derive(Clone, Copy)]
pub struct FrostScene<'a> {
    pub output: &'a Output,
    pub target: &'a Target,
    pub glazed: &'a [WlSurface],
    pub canvases: &'a [WlSurface],
    pub pictured: &'a [Pictured<'a>],
    pub clear: [f32; 4],
    pub optics: GlassOptics,
    pub loupe_view: Option<View>,
}

/// Target format, dimensions, surfaces, and optics for standalone window frosting.
#[derive(Clone, Copy)]
pub struct AloneFrost<'a> {
    pub target: &'a Target,
    pub size: Size<i32, Physical>,
    pub scale: f64,
    pub glazed: &'a [WlSurface],
    pub canvases: &'a [WlSurface],
    pub optics: Optics,
}

#[derive(Clone, Copy)]
struct SceneFrame<'a> {
    target: &'a Target,
    whole: Rectangle<i32, Physical>,
    scale: f64,
    clear: [f32; 4],
    optics: GlassOptics,
    loupe_view: Option<View>,
    output: Option<&'a Output>,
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
pub fn frost(
    renderer: &mut Renderer,
    scene: FrostScene<'_>,
    panes: &mut Panes,
    elements: &mut Vec<OutputElement>,
) {
    let Some(size) = scene.output.current_mode().map(|mode| mode.size) else {
        return;
    };
    panes.tracks_scratch = true;
    let whole = Rectangle::from_size(scene.output.current_transform().transform_size(size));
    fill_element_index_map(elements, &mut panes.index_by_id);
    let mut found = collect_surfaces(
        (scene.glazed, scene.canvases),
        scene.pictured,
        elements,
        &panes.index_by_id,
        true,
    );
    panes.index_by_id.clear();
    for shape in found.iter_mut().flat_map(|found| &mut found.placed) {
        let screen = at_edge(shape.rect, whole);
        for (attached, at_screen) in shape.at_edge.iter_mut().zip(screen) {
            *attached |= at_screen;
        }
    }
    let deferred_canvases = collect_deferred_canvases(scene.canvases);
    glaze_scene(
        renderer,
        SceneFrame {
            target: scene.target,
            whole,
            scale: scene.output.current_scale(),
            clear: scene.clear,
            optics: scene.optics,
            loupe_view: scene.loupe_view,
            output: Some(scene.output),
        },
        found,
        panes,
        elements,
        deferred_canvases,
    );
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
            AloneFrost {
                target,
                size,
                scale,
                glazed,
                canvases,
                optics,
            },
            panes,
            elements,
        );
    });
}

/// As [`frost_alone`], reusing caller-supplied `panes`.
pub fn frost_alone_with(
    renderer: &mut Renderer,
    frost: AloneFrost<'_>,
    panes: &mut Panes,
    elements: &mut Vec<OutputElement>,
) {
    fill_element_index_map(elements, &mut panes.index_by_id);
    let found = collect_surfaces(
        (frost.glazed, frost.canvases),
        &[],
        elements,
        &panes.index_by_id,
        false,
    );
    panes.index_by_id.clear();
    let deferred_canvases = collect_deferred_canvases(frost.canvases);
    if found.is_empty() {
        panes.let_go_of_own_spare(Instant::now());
        finish_canvas_corners(renderer, frost.canvases, elements);
        return;
    }
    glaze_scene(
        renderer,
        SceneFrame {
            target: frost.target,
            whole: Rectangle::from_size(frost.size),
            scale: frost.scale,
            clear: [0.0; 4],
            optics: GlassOptics {
                shell: frost.optics,
                app: frost.optics,
            },
            loupe_view: None,
            output: None,
        },
        found,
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
            AloneFrost {
                target,
                size,
                scale,
                glazed,
                canvases,
                optics,
            },
            clear,
            window_len,
            panes,
            elements,
        );
    });
}

/// As [`frost_with_backdrop`], reusing caller-supplied `panes`.
pub fn frost_with_backdrop_with(
    renderer: &mut Renderer,
    frost: AloneFrost<'_>,
    clear: [f32; 4],
    window_len: usize,
    panes: &mut Panes,
    elements: &mut Vec<OutputElement>,
) {
    fill_element_index_map(&elements[..window_len], &mut panes.index_by_id);
    let found = collect_surfaces(
        (frost.glazed, frost.canvases),
        &[],
        elements,
        &panes.index_by_id,
        true,
    );
    panes.index_by_id.clear();
    let deferred_canvases = collect_deferred_canvases(frost.canvases);
    if found.is_empty() {
        panes.let_go_of_own_spare(Instant::now());
        finish_canvas_corners(renderer, frost.canvases, elements);
        return;
    }
    glaze_scene(
        renderer,
        SceneFrame {
            target: frost.target,
            whole: Rectangle::from_size(frost.size),
            scale: frost.scale,
            clear,
            optics: GlassOptics {
                shell: frost.optics,
                app: frost.optics,
            },
            loupe_view: None,
            output: None,
        },
        found,
        panes,
        elements,
        deferred_canvases,
    );
}

fn glaze_scene(
    renderer: &mut Renderer,
    frame: SceneFrame<'_>,
    mut found: Vec<Found>,
    panes: &mut Panes,
    elements: &mut Vec<OutputElement>,
    deferred_canvases: Vec<DeferredCanvas>,
) {
    found.sort_by_key(|found| std::cmp::Reverse(found.index));
    let mut prepared: Vec<Prepared> = found
        .into_iter()
        .map(|item| prepare_found(item, elements, frame.whole, frame.scale, frame.optics))
        .collect();
    resolve_behind_window_spatial(&mut prepared, elements);
    mark_intra_overlaps_behind_window(&mut prepared);
    let prepared = cull_occluded_prepared(prepared, elements, frame.whole);
    let clusters = build_clusters(prepared, elements, panes);
    panes.active_panes.clear();
    panes.active_panes.extend(
        clusters
            .iter()
            .flat_map(|cluster| cluster.members.iter().map(|member| member.key)),
    );
    panes.active_backdrops.clear();
    panes
        .active_backdrops
        .extend(clusters.iter().map(|cluster| cluster.anchor));

    let now = Instant::now();
    panes.gone.clear();
    panes.gone.extend(
        panes
            .surfaces
            .keys()
            .filter(|key| !panes.active_backdrops.contains(key))
            .copied(),
    );
    let gone = std::mem::take(&mut panes.gone);
    for &key in &gone {
        if let Some(glazed) = panes.surfaces.remove(&key) {
            panes.keep(glazed.backdrop, now);
        }
    }
    panes.gone = gone;
    panes
        .atlas_surfaces
        .retain(|key, _| panes.active_backdrops.contains(key));
    panes
        .slots
        .retain(|key, _| panes.active_panes.contains(key));
    panes.let_go_of_spare(now);
    let visible_source = frame
        .loupe_view
        .and_then(|view| view.to_source_rect(frame.whole, frame.whole.size));
    let wallpaper_info = frame
        .output
        .and_then(|output| wallpaper::painted_info(renderer, output));
    let wallpaper = frame
        .output
        .zip(wallpaper_info.as_ref())
        .map(|(output, info)| WallpaperCtx { output, info });

    glaze_waves(
        renderer,
        WaveCtx {
            target: frame.target,
            output_whole: frame.whole,
            now,
            wallpaper,
            clear: frame.clear,
            visible_source,
        },
        panes,
        elements,
        clusters,
        deferred_canvases,
    );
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
    encode(renderer, blurred, &encoded, scrim)?;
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

/// Draws `blurred`, in light, into `encoded`, encoded again with optional
/// premultiplied `scrim` composited in the same pass.
///
/// # Errors
/// When the GPU refuses the pass.
fn encode(
    renderer: &mut Renderer,
    blurred: &Texture,
    encoded: &Texture,
    scrim: [f32; 4],
) -> Result<(), VulkanError> {
    let (width, height) = encoded.size();
    let size = Size::<f64, Physical>::from((f64::from(width), f64::from(height)));
    let mut params = pane_params(
        size,
        (0.0, 0.0),
        (size.w, size.h),
        ([0.0; 4], 0.0),
        Contrast::None,
        0.0,
        1.0,
    );
    params.surface_tint = scrim;
    scene::pass(renderer, &glass::SHADER, &params, Some(blurred), encoded)?;
    Ok(())
}

#[cfg(test)]
fn glaze_all(
    renderer: &mut Renderer,
    (target, whole, scale): (&Target, Rectangle<i32, Physical>, f64),
    found: Vec<Found>,
    (clear, optics): ([f32; 4], GlassOptics),
    (loupe_view, output): (Option<View>, Option<&Output>),
    panes: &mut Panes,
    elements: &mut Vec<OutputElement>,
) {
    glaze_scene(
        renderer,
        SceneFrame {
            target,
            whole,
            scale,
            clear,
            optics,
            loupe_view,
            output,
        },
        found,
        panes,
        elements,
        Vec::new(),
    );
}

#[cfg(test)]
mod tests;
