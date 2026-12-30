mod atlas;

use std::{
    os::fd::OwnedFd,
    rc::Rc,
    time::{Duration, Instant},
};

use foldhash::HashMap;
use meridian_kms::drm::buffer::DrmFourcc;
use meridian_renderer::glass::{
    SLACK, atlas::BlurAtlas, backdrop::Backdrop, blur_unit, gauge::Gauge,
};
use meridian_vulkan::{Renderer, Texture, VulkanError};
use wayland_server::{Resource, protocol::wl_surface::WlSurface};

pub(super) use self::atlas::{AtlasGlazed, ScratchAtlas};
use super::bake::PaneSlots;
use crate::{
    geometry::{Physical, Rectangle, Size, Transform},
    render::{OutputElement, wallpaper},
    renderer,
    scene::{self, Draw, History, Id},
};

const SPARE_FOR: Duration = Duration::from_secs(30);
// Maximum spare full-size backdrops retained across transient closes and
// Overview card splits/merges before evicting oldest entries.
pub(super) const MAX_SPARE_BACKDROPS: usize = 6;
// Total pixel budget across spare backdrops (auto-expired after SPARE_FOR and
// dropped immediately when glass is disabled).
pub(super) const MAX_SPARE_PIXELS: i64 = 3_000_000;
// Pixel bucket granularity for stretched app backdrops (Overview enter/exit)
// so growing cards allocate once per 64 px step without inflating peak VRAM.
const STRETCHED_BACKDROP_BUCKET: i32 = 64;
// Pixel bucket granularity for growing or interactively resized app backdrops
// (matching canvas TILE_STEP = 128) so drags allocate 1-2 times instead of per step.
const RESIZE_BACKDROP_BUCKET: i32 = 128;
// Grace period before shrinking an oversized app-window backdrop so Overview
// enter/exit and transient resizes avoid VM_BIND reallocations.
const SHRINK_AFTER: Duration = Duration::from_secs(5);
// Maximum cached 1x1 textures held for the uniform-solid glass fast path.
const MAX_SOLID_CACHE: usize = 16;
// Subpixel rounding slack around an intra-window backdrop so 1-2 px jitter
// on fractional-scale drags stays inside the populated valid area.
pub(super) const INTRA_WINDOW_JITTER_SLACK: i32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct SolidKey {
    color: [u32; 4],
    fourcc: u32,
    linear: bool,
}

/// What an output keeps of the glass on it from frame to frame, by the
/// element of the surface it is under.
#[derive(Debug, Default)]
pub struct Panes {
    pub(super) surfaces: HashMap<Id, Glazed>,
    pub(super) atlases: Vec<ScratchAtlas>,
    pub(super) atlas_surfaces: HashMap<Id, AtlasGlazed>,
    pub(super) slots: HashMap<Id, PaneSlots>,
    pub(super) spare: Vec<(Backdrop, Instant)>,
    solid_cache: HashMap<SolidKey, Texture>,
    /// What is behind each canvas measured, by the canvas' floor.
    pub(super) gauges: HashMap<Id, Gauge>,
    pub(super) tints: HashMap<Id, Gauge>,
    pub(super) watched_gauges: HashMap<Id, u64>,
    watched_tints: HashMap<Id, u64>,
    pub(super) index_by_id: HashMap<Id, usize>,
    pub(super) tracks_scratch: bool,
}

impl Panes {
    /// When a gauge wants a frame, to read or to take up an unwatched reading.
    pub fn gauge_due(&self) -> Option<Instant> {
        let earliest = |gauges: &HashMap<Id, Gauge>, watched: &HashMap<Id, u64>| {
            gauges
                .iter()
                .filter_map(|(id, gauge)| {
                    if let Some(seq) = gauge.reading_seq()
                        && watched.get(id) == Some(&seq)
                    {
                        gauge.next_measure_due()
                    } else {
                        gauge.due()
                    }
                })
                .min()
        };
        [
            earliest(&self.gauges, &self.watched_gauges),
            earliest(&self.tints, &self.watched_tints),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// Clones sync files for any newly started in-flight gauge or tint readbacks
    /// so the event loop can wake as soon as the GPU finishes copying.
    pub fn take_gauge_fences(&mut self) -> Vec<OwnedFd> {
        let mut fences = Vec::new();
        collect_gauge_fences(&self.gauges, &mut self.watched_gauges, &mut fences);
        collect_gauge_fences(&self.tints, &mut self.watched_tints, &mut fences);
        fences
    }

    /// Harvests completed GPU readbacks for live canvases without rendering a
    /// new output frame.
    pub fn harvest_ready_gauges(&mut self, canvases: &[WlSurface]) -> super::ReadyGauges {
        let any_gauge = self.gauges.values().any(|g| g.reading_seq().is_some());
        let any_tint = self.tints.values().any(|g| g.reading_seq().is_some());
        if !any_gauge && !any_tint {
            return super::ReadyGauges::default();
        }
        let mut ready = super::ReadyGauges::default();
        for surface in canvases.iter().filter(|surface| surface.is_alive()) {
            let Some((floor, _)) = crate::canvas::floor_ids(surface) else {
                continue;
            };
            if any_gauge
                && let Some(gauge) = self.gauges.get_mut(&floor)
                && let Some([light, ..]) = gauge.poll_ready()
            {
                ready.behind.push((surface.clone(), light));
            }
            if any_tint
                && let Some(gauge) = self.tints.get_mut(&floor)
                && let Some(color) = gauge.poll_ready()
            {
                ready.tints.push((surface.clone(), color));
            }
        }
        prune_watched(&self.gauges, &mut self.watched_gauges);
        prune_watched(&self.tints, &mut self.watched_tints);
        ready
    }

    pub(super) fn retain_gauges(&mut self, seen: &[Id]) {
        self.gauges.retain(|key, _| seen.contains(key));
        prune_watched(&self.gauges, &mut self.watched_gauges);
    }

    pub(super) fn retain_tints(&mut self, seen: &[Id]) {
        self.tints.retain(|key, _| seen.contains(key));
        prune_watched(&self.tints, &mut self.watched_tints);
    }

    pub(super) fn own_spare_until(&self) -> Option<Instant> {
        self.spare
            .iter()
            .map(|(_, since)| *since + SPARE_FOR)
            .chain(self.atlases.iter().filter_map(|scratch| {
                if scratch.in_use {
                    scratch
                        .underutilized_since
                        .map(|since| since + SHRINK_AFTER)
                } else {
                    Some(scratch.last_used + SPARE_FOR)
                }
            }))
            .chain(
                self.surfaces
                    .values()
                    .filter_map(|glazed| glazed.oversized_since.map(|since| since + SHRINK_AFTER)),
            )
            .min()
    }

    /// When the backdrop of glass gone is let go of, if one is kept.
    pub fn spare_until(&self) -> Option<Instant> {
        let scratch = self
            .tracks_scratch
            .then(super::scratch_spare_until)
            .flatten();
        [self.own_spare_until(), scratch]
            .into_iter()
            .flatten()
            .min()
    }

    pub(super) fn let_go_of_own_spare(&mut self, now: Instant) -> bool {
        let retired_atlases = self.retire_underutilized_atlases(now);
        let surfaces_before = self.surfaces.len();
        self.surfaces.retain(|_, glazed| {
            glazed
                .oversized_since
                .is_none_or(|since| now.saturating_duration_since(since) < SHRINK_AFTER)
        });
        let retired_surfaces = self.surfaces.len() < surfaces_before;
        self.spare
            .retain(|(_, since)| now.saturating_duration_since(*since) < SPARE_FOR);
        self.atlases.retain(|scratch| {
            scratch.in_use || now.saturating_duration_since(scratch.last_used) < SPARE_FOR
        });
        if self.surfaces.is_empty() && self.spare.is_empty() && self.atlases.is_empty() {
            self.solid_cache.clear();
        }
        retired_atlases || retired_surfaces
    }

    /// Lets go of the backdrop of glass gone once it was kept its while.
    /// Returns whether any active glass backdrop or blur atlas retired for
    /// shrinking and needs a frame to replace it.
    pub fn let_go_of_spare(&mut self, now: Instant) -> bool {
        let retired = self.let_go_of_own_spare(now);
        super::let_go_of_scratch_spare(now);
        retired
    }

    pub(super) fn let_go_of_own_spare_at_once(&mut self) {
        self.spare.clear();
        self.atlases.retain(|scratch| scratch.in_use);
    }

    pub fn let_go_of_spare_at_once(&mut self) {
        self.let_go_of_own_spare_at_once();
        super::let_go_of_scratch_spare_at_once();
    }

    /// Drops all cached glass backdrops, gauges, and tints.
    pub fn clear(&mut self) {
        self.clear_backdrops();
        self.gauges.clear();
        self.tints.clear();
        self.watched_gauges.clear();
        self.watched_tints.clear();
    }

    pub(super) fn clear_own_backdrops(&mut self) {
        self.surfaces.clear();
        self.atlas_surfaces.clear();
        self.atlases.clear();
        self.slots.clear();
        self.spare.clear();
        self.solid_cache.clear();
        self.index_by_id.clear();
    }

    /// Drops cached glass backdrops, pane slots, spares, and solid textures
    /// while keeping luminance gauges and window tint samplers intact.
    pub fn clear_backdrops(&mut self) {
        self.clear_own_backdrops();
        super::clear_scratch_panes();
    }

    pub(super) fn retain_for_device(&mut self, renderer: &Renderer) {
        let device = renderer.device();
        let stale = self.spare.iter().any(|(b, _)| !b.behind().0.on(device))
            || self
                .surfaces
                .values()
                .any(|g| !g.backdrop.behind().0.on(device))
            || self.solid_cache.values().any(|t| !t.on(device))
            || self.atlases.iter().any(|a| !a.atlas.blurred().on(device));
        if stale {
            self.clear_own_backdrops();
        }
    }

    pub(super) fn release_scratch(&mut self, now: Instant) {
        let surfaces = std::mem::take(&mut self.surfaces);
        for (_, glazed) in surfaces {
            self.keep(glazed.backdrop, now);
        }
        self.atlas_surfaces.clear();
        self.slots.clear();
        self.refresh_atlas_usage(now);
    }

    pub(super) fn keep(&mut self, backdrop: Backdrop, now: Instant) {
        if backdrop.is_solid() {
            return;
        }
        self.spare.push((backdrop, now));
        let mut total: i64 = self.spare.iter().map(|(b, _)| pixels(b.area)).sum();
        while self.spare.len() > MAX_SPARE_BACKDROPS || total > MAX_SPARE_PIXELS {
            let Some((drop_idx, _)) = self
                .spare
                .iter()
                .enumerate()
                .min_by_key(|(_, (b, since))| (*since, pixels(b.area)))
            else {
                break;
            };
            let (removed, _) = self.spare.swap_remove(drop_idx);
            total -= pixels(removed.area);
        }
    }

    fn solid_texture(
        &mut self,
        renderer: &mut Renderer,
        color: [f32; 4],
        fourcc: DrmFourcc,
        linear: bool,
    ) -> Result<Texture, VulkanError> {
        let key = SolidKey {
            color: color.map(f32::to_bits),
            fourcc: fourcc as u32,
            linear,
        };
        if let Some(texture) = self.solid_cache.get(&key)
            && texture.on(renderer.device())
        {
            return Ok(texture.clone());
        }
        if self.solid_cache.len() >= MAX_SOLID_CACHE {
            self.solid_cache.clear();
        }
        let fill = if linear { srgb_to_light(color) } else { color };
        let texture = renderer::texture_of(renderer, "solid glass", fourcc, (1, 1))?;
        let rect = Rectangle::from_size((1, 1).into());
        scene::record_into(
            renderer,
            &texture,
            vec![OutputElement::new(Id::new(), rect, Draw::Solid(fill))],
            Size::from((1, 1)),
            Transform::Normal,
            [0.0; 4],
        )?;
        self.solid_cache.insert(key, texture.clone());
        Ok(texture)
    }

    pub(super) fn fit_solid(
        &mut self,
        renderer: &mut Renderer,
        key: Id,
        (area, base_within): (Rectangle<i32, Physical>, Option<Rectangle<i32, Physical>>),
        (blur, fourcc): ((u32, f32), DrmFourcc),
        (color, stamp): ([f32; 4], Option<u64>),
    ) -> Result<(), VulkanError> {
        let behind = self.solid_texture(renderer, color, fourcc, false)?;
        self.atlas_surfaces.remove(&key);
        let blurred = if blur.0 == 0 && blur.1 <= 0.0 {
            behind.clone()
        } else {
            self.solid_texture(renderer, color, DrmFourcc::Abgr16161616f, true)?
        };
        if let Some(glazed) = self.surfaces.get_mut(&key)
            && glazed.backdrop.is_solid()
            && matches_backdrop(&glazed.backdrop, blur, fourcc)
        {
            glazed.backdrop.update_solid(area, color, behind, blurred);
            glazed.base_within = base_within;
            glazed.display_area = None;
            glazed.last_stamp = stamp;
            return Ok(());
        }
        let backdrop = Backdrop::solid(area, blur, color, behind, blurred);
        let glazed = Glazed {
            id: Id::new(),
            backdrop,
            base_within,
            display_area: None,
            oversized_since: None,
            last_stamp: stamp,
            last_below_len: 0,
            last_under_glass: None,
        };
        if let Some(old) = self.surfaces.insert(key, glazed) {
            self.keep(old.backdrop, Instant::now());
        }
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn fit(
        &mut self,
        renderer: &mut Renderer,
        key: Id,
        needed: Rectangle<i32, Physical>,
        whole: Rectangle<i32, Physical>,
        blur: (u32, f32),
        fourcc: DrmFourcc,
    ) -> Result<(), VulkanError> {
        self.fit_in(
            renderer,
            key,
            FitContext {
                needed,
                whole,
                move_bounds: whole,
                blur,
                fourcc,
                allow_oversize: false,
                intra_window: false,
                stretched: false,
                resizing: false,
                last_within: None,
                min_backdrop: None,
                now: Instant::now(),
            },
        )
    }

    fn reuse_existing(
        &mut self,
        renderer: &mut Renderer,
        key: Id,
        ctx: FitContext,
    ) -> Result<bool, VulkanError> {
        let Some(glazed) = self.surfaces.get_mut(&key).filter(|glazed| {
            !glazed.backdrop.is_solid() && matches_backdrop(&glazed.backdrop, ctx.blur, ctx.fourcc)
        }) else {
            return Ok(false);
        };
        if glazed.should_shrink(
            ctx.needed,
            ctx.whole,
            ctx.min_backdrop,
            (ctx.blur, ctx.resizing || ctx.stretched, ctx.now),
        ) {
            return Ok(false);
        }
        let backdrop = &mut glazed.backdrop;
        let fits_size =
            backdrop.area.size.w >= ctx.needed.size.w && backdrop.area.size.h >= ctx.needed.size.h;
        let oversize_ok = (ctx.allow_oversize || ctx.resizing) && fits_size;
        let within_whole = ctx.whole.contains_rect(backdrop.area);
        if backdrop.area.contains_rect(ctx.needed) && (within_whole || oversize_ok) {
            backdrop.set_blur(renderer, ctx.blur)?;
            glazed.base_within = ctx.last_within;
            glazed.display_area = None;
            return Ok(true);
        }
        let area = has_move_slack(backdrop.area, ctx.needed, ctx.whole, ctx.blur)
            .then(|| moved_over(backdrop.area.size, ctx.needed, ctx.whole, ctx.blur))
            .flatten()
            .or_else(|| {
                oversize_ok.then(|| {
                    let bounds = ctx.move_bounds.merge(ctx.whole).merge(ctx.needed);
                    moved_over(backdrop.area.size, ctx.needed, bounds, ctx.blur)
                        .unwrap_or_else(|| Rectangle::new(ctx.needed.loc, backdrop.area.size))
                })
            });
        let Some(area) = area else {
            return Ok(false);
        };
        backdrop.move_to(area);
        backdrop.set_blur(renderer, ctx.blur)?;
        if !ctx.whole.contains_rect(area) {
            glazed.oversized_since.get_or_insert(ctx.now);
        }
        glazed.base_within = ctx.last_within;
        glazed.display_area = None;
        glazed.last_stamp = None;
        glazed.last_under_glass = None;
        Ok(true)
    }

    pub(super) fn fit_in(
        &mut self,
        renderer: &mut Renderer,
        key: Id,
        ctx: FitContext,
    ) -> Result<(), VulkanError> {
        self.atlas_surfaces.remove(&key);
        if self.reuse_existing(renderer, key, ctx)? {
            return Ok(());
        }
        let shrinking = self.surfaces.get(&key).is_some_and(|glazed| {
            glazed
                .oversized_since
                .is_some_and(|since| ctx.now.saturating_duration_since(since) >= SHRINK_AFTER)
        });
        let prev_area = self
            .surfaces
            .get(&key)
            .filter(|glazed| {
                !glazed.backdrop.is_solid()
                    && matches_backdrop(&glazed.backdrop, ctx.blur, ctx.fourcc)
                    && !glazed.backdrop.area.contains_rect(ctx.needed)
            })
            .map(|glazed| glazed.backdrop.area);
        let spare_ctx = if shrinking {
            FitContext {
                allow_oversize: false,
                ..ctx
            }
        } else {
            ctx
        };
        let backdrop = if let Some(mut backdrop) = self.spare_for(spare_ctx) {
            backdrop.set_blur(renderer, ctx.blur)?;
            backdrop
        } else {
            let bounds = allocation_bounds(ctx, prev_area);
            Backdrop::with_format(
                renderer,
                backdrop_area(
                    ctx.needed,
                    bounds.whole,
                    ctx.blur,
                    bounds.prev_area,
                    ctx.intra_window,
                    bounds.min_backdrop,
                ),
                ctx.blur,
                ctx.fourcc,
            )?
        };
        let min_px = ctx
            .min_backdrop
            .map_or(0, |size| i64::from(size.w) * i64::from(size.h));
        let expected_px = pixels(aligned_capture_area(ctx.needed, ctx.whole, ctx.blur)).max(min_px);
        let oversized_since = (!ctx.whole.contains_rect(backdrop.area)
            || pixels(backdrop.area) > 4 * expected_px)
            .then_some(ctx.now);
        let glazed = Glazed {
            id: Id::new(),
            backdrop,
            base_within: ctx.last_within,
            display_area: None,
            oversized_since,
            last_stamp: None,
            last_below_len: 0,
            last_under_glass: None,
        };
        if let Some(outgrown) = self.surfaces.insert(key, glazed)
            && !shrinking
        {
            self.keep(outgrown.backdrop, ctx.now);
        }
        Ok(())
    }

    fn spare_for(&mut self, ctx: FitContext) -> Option<Backdrop> {
        let allow_oversize = ctx.allow_oversize || ctx.resizing;
        let max_ratio = if allow_oversize { 4 } else { 2 };
        let needed_px = pixels(ctx.needed);
        let best = self
            .spare
            .iter()
            .enumerate()
            .filter(|(_, (spare, _))| {
                matches_backdrop(spare, ctx.blur, ctx.fourcc)
                    && spare.area.contains_rect(ctx.needed)
                    && (ctx.whole.contains_rect(spare.area) || allow_oversize)
                    && pixels(spare.area) <= max_ratio * needed_px
            })
            .min_by_key(|(_, (spare, _))| pixels(spare.area))
            .map(|(idx, _)| idx);
        if let Some(idx) = best {
            return Some(self.spare.swap_remove(idx).0);
        }
        let move_bounds = if allow_oversize {
            ctx.move_bounds.merge(ctx.whole).merge(ctx.needed)
        } else {
            ctx.whole
        };
        let movable = self
            .spare
            .iter()
            .enumerate()
            .filter_map(|(idx, (spare, _))| {
                if !matches_backdrop(spare, ctx.blur, ctx.fourcc)
                    || pixels(spare.area) > max_ratio * needed_px
                {
                    return None;
                }
                let area =
                    moved_over(spare.area.size, ctx.needed, ctx.whole, ctx.blur).or_else(|| {
                        allow_oversize.then(|| {
                            moved_over(spare.area.size, ctx.needed, move_bounds, ctx.blur)
                                .unwrap_or_else(|| Rectangle::new(ctx.needed.loc, spare.area.size))
                        })
                    })?;
                let fits = spare.area.size.w >= ctx.needed.size.w
                    && spare.area.size.h >= ctx.needed.size.h;
                fits.then_some((idx, pixels(spare.area), area))
            })
            .min_by_key(|&(_, px, _)| px);
        let (idx, _, area) = movable?;
        let mut backdrop = self.spare.swap_remove(idx).0;
        backdrop.move_to(area);
        Some(backdrop)
    }
}

fn collect_gauge_fences(
    gauges: &HashMap<Id, Gauge>,
    watched: &mut HashMap<Id, u64>,
    out: &mut Vec<OwnedFd>,
) {
    prune_watched(gauges, watched);
    for (id, gauge) in gauges {
        let Some(seq) = gauge.reading_seq() else {
            continue;
        };
        if watched.get(id) == Some(&seq) {
            continue;
        }
        let Some(sync_file) = gauge.sync_file() else {
            continue;
        };
        match sync_file.try_clone_to_owned() {
            Ok(fd) => {
                watched.insert(*id, seq);
                out.push(fd);
            }
            Err(error) => tracing::warn!("could not clone gauge readback fence: {error}"),
        }
    }
}

fn prune_watched(gauges: &HashMap<Id, Gauge>, watched: &mut HashMap<Id, u64>) {
    watched.retain(|id, seq| gauges.get(id).and_then(Gauge::reading_seq) == Some(*seq));
}

fn srgb_to_light([r, g, b, a]: [f32; 4]) -> [f32; 4] {
    if a <= 0.0 {
        return [r, g, b, a];
    }
    [
        (r / a).max(0.0).powf(2.2) * a,
        (g / a).max(0.0).powf(2.2) * a,
        (b / a).max(0.0).powf(2.2) * a,
        a,
    ]
}

pub(super) fn blur_at_least((h_have, s_have): (u32, f32), (h_want, s_want): (u32, f32)) -> bool {
    const EPS: f32 = 1e-4;
    h_have > h_want || (h_have == h_want && s_have + EPS >= s_want)
}

fn matches_backdrop(backdrop: &Backdrop, blur: (u32, f32), fourcc: DrmFourcc) -> bool {
    backdrop.can_serve_blur(blur) && backdrop.behind().0.format().fourcc == fourcc as u32
}

fn has_move_slack(
    area: Rectangle<i32, Physical>,
    needed: Rectangle<i32, Physical>,
    whole: Rectangle<i32, Physical>,
    blur: (u32, f32),
) -> bool {
    let unit = blur_unit(blur.0, blur.1);
    let axis_ready = |start: i32, size: i32, req_start: i32, req_size: i32, room: i32| {
        let fits = req_start >= start && req_start + req_size <= start + size;
        fits || size >= req_size + 2 * unit || size + unit > room
    };
    axis_ready(
        area.loc.x,
        area.size.w,
        needed.loc.x,
        needed.size.w,
        whole.size.w,
    ) && axis_ready(
        area.loc.y,
        area.size.h,
        needed.loc.y,
        needed.size.h,
        whole.size.h,
    )
}

pub(super) fn aligned_capture_area(
    needed: Rectangle<i32, Physical>,
    whole: Rectangle<i32, Physical>,
    blur: (u32, f32),
) -> Rectangle<i32, Physical> {
    let unit = blur_unit(blur.0, blur.1);
    let (x, w) = aligned_span(needed.loc.x, needed.size.w, whole.loc.x, whole.size.w, unit);
    let (y, h) = aligned_span(needed.loc.y, needed.size.h, whole.loc.y, whole.size.h, unit);
    Rectangle::new((x, y).into(), (w, h).into())
}

fn aligned_span(start: i32, size: i32, low: i32, length: i32, unit: i32) -> (i32, i32) {
    let clamped_start = start.clamp(low, low + length);
    let clamped_end = (start + size).clamp(clamped_start, low + length);
    let aligned_start = low + ((clamped_start - low) / unit) * unit;
    let wanted = (((clamped_end - aligned_start + unit - 1) / unit) * unit).min(length);
    (aligned_start.min(low + length - wanted), wanted)
}

fn axis_slack(
    (start, len): (i32, i32),
    prev: Option<(i32, i32)>,
    unit: i32,
    intra_window: bool,
) -> i32 {
    match prev {
        Some((_, prev_len)) if len > prev_len => (len / 8).max(SLACK),
        Some((prev_start, prev_len))
            if start < prev_start || start + len > prev_start + prev_len =>
        {
            SLACK.max(unit)
        }
        None if intra_window => INTRA_WINDOW_JITTER_SLACK,
        Some(_) | None => 0,
    }
}

fn expand_aligned(
    start: i32,
    size: i32,
    min_size: i32,
    low: i32,
    room: i32,
    unit: i32,
) -> (i32, i32) {
    let target = (((min_size.max(size) + unit - 1) / unit) * unit).min(room);
    if target <= size {
        return (start, size);
    }
    let moved = moved_axis(start, size, target, low, room, unit)
        .unwrap_or_else(|| start.min(low + room - target).max(low));
    (moved, target)
}

pub(super) fn backdrop_area(
    needed: Rectangle<i32, Physical>,
    whole: Rectangle<i32, Physical>,
    blur: (u32, f32),
    prev_area: Option<Rectangle<i32, Physical>>,
    intra_window: bool,
    min_backdrop: Option<Size<i32, Physical>>,
) -> Rectangle<i32, Physical> {
    let unit = blur_unit(blur.0, blur.1);
    let across = axis_slack(
        (needed.loc.x, needed.size.w),
        prev_area.map(|a| (a.loc.x, a.size.w)),
        unit,
        intra_window,
    );
    let down = axis_slack(
        (needed.loc.y, needed.size.h),
        prev_area.map(|a| (a.loc.y, a.size.h)),
        unit,
        intra_window,
    );
    let room = Rectangle::new(
        (needed.loc.x - across, needed.loc.y - down).into(),
        (needed.size.w + 2 * across, needed.size.h + 2 * down).into(),
    );
    let area = room.intersection(whole).unwrap_or(needed);
    let (mut x, mut w) = aligned_span(area.loc.x, area.size.w, whole.loc.x, whole.size.w, unit);
    let (mut y, mut h) = aligned_span(area.loc.y, area.size.h, whole.loc.y, whole.size.h, unit);
    if let Some(min) = min_backdrop {
        (x, w) = expand_aligned(x, w, min.w, whole.loc.x, whole.size.w, unit);
        (y, h) = expand_aligned(y, h, min.h, whole.loc.y, whole.size.h, unit);
    }
    Rectangle::new((x, y).into(), (w, h).into())
}

fn moved_axis(start: i32, length: i32, wanted: i32, low: i32, room: i32, unit: i32) -> Option<i32> {
    let min_pos = low.max(start + length - wanted);
    let max_pos = start.min(low + room - wanted);
    if min_pos > max_pos {
        return None;
    }
    let ideal = (start - (wanted - length) / 2).clamp(min_pos, max_pos);
    let grid_min = low + ((min_pos - low + unit - 1) / unit) * unit;
    let grid_max = low + ((max_pos - low) / unit) * unit;
    if grid_min <= grid_max {
        let rounded = low + ((ideal - low + unit / 2) / unit) * unit;
        return Some(rounded.clamp(grid_min, grid_max));
    }
    (wanted + unit > room).then_some(ideal)
}

pub(super) fn moved_over(
    size: Size<i32, Physical>,
    needed: Rectangle<i32, Physical>,
    whole: Rectangle<i32, Physical>,
    blur: (u32, f32),
) -> Option<Rectangle<i32, Physical>> {
    if size.w < needed.size.w
        || size.h < needed.size.h
        || size.w > whole.size.w
        || size.h > whole.size.h
    {
        return None;
    }
    let unit = blur_unit(blur.0, blur.1);
    let x = moved_axis(
        needed.loc.x,
        needed.size.w,
        size.w,
        whole.loc.x,
        whole.size.w,
        unit,
    )?;
    let y = moved_axis(
        needed.loc.y,
        needed.size.h,
        size.h,
        whole.loc.y,
        whole.size.h,
        unit,
    )?;
    let area = Rectangle::new((x, y).into(), size);
    area.contains_rect(needed).then_some(area)
}

pub(super) fn pixels(area: Rectangle<i32, Physical>) -> i64 {
    i64::from(area.size.w) * i64::from(area.size.h)
}

fn bucket_axis(len: i32, max: i32, step: i32) -> i32 {
    (((len.max(1) + step - 1) / step) * step).min(max.max(1))
}

struct AllocationBounds {
    whole: Rectangle<i32, Physical>,
    min_backdrop: Option<Size<i32, Physical>>,
    prev_area: Option<Rectangle<i32, Physical>>,
}

fn allocation_bounds(
    ctx: FitContext,
    prev_area: Option<Rectangle<i32, Physical>>,
) -> AllocationBounds {
    let allow_oversize = ctx.allow_oversize || ctx.resizing;
    if ctx.allow_oversize && ctx.stretched && !ctx.resizing {
        let bounds = ctx.move_bounds.merge(ctx.whole).merge(ctx.needed);
        let bucket = Size::from((
            bucket_axis(ctx.needed.size.w, bounds.size.w, STRETCHED_BACKDROP_BUCKET),
            bucket_axis(ctx.needed.size.h, bounds.size.h, STRETCHED_BACKDROP_BUCKET),
        ));
        let min = ctx.min_backdrop.map_or(bucket, |prev| {
            Size::from((prev.w.max(bucket.w), prev.h.max(bucket.h)))
        });
        return AllocationBounds {
            whole: bounds,
            min_backdrop: Some(min),
            prev_area,
        };
    }
    let growing_w = prev_area.is_some_and(|prev| ctx.needed.size.w > prev.size.w);
    let growing_h = prev_area.is_some_and(|prev| ctx.needed.size.h > prev.size.h);
    if ctx.resizing || growing_w || growing_h {
        let bounds = if allow_oversize {
            ctx.move_bounds.merge(ctx.whole).merge(ctx.needed)
        } else {
            ctx.whole
        };
        let w = if ctx.resizing || growing_w {
            bucket_axis(ctx.needed.size.w, bounds.size.w, RESIZE_BACKDROP_BUCKET)
        } else {
            ctx.needed.size.w
        };
        let h = if ctx.resizing || growing_h {
            bucket_axis(ctx.needed.size.h, bounds.size.h, RESIZE_BACKDROP_BUCKET)
        } else {
            ctx.needed.size.h
        };
        let bucket = Size::from((w, h));
        let min = ctx.min_backdrop.map_or(bucket, |prev| {
            Size::from((prev.w.max(bucket.w), prev.h.max(bucket.h)))
        });
        return AllocationBounds {
            whole: bounds,
            min_backdrop: Some(min),
            prev_area: None,
        };
    }
    AllocationBounds {
        whole: ctx.whole,
        min_backdrop: ctx.min_backdrop,
        prev_area,
    }
}

#[derive(Clone, Copy)]
pub(super) struct FitContext {
    pub(super) needed: Rectangle<i32, Physical>,
    pub(super) whole: Rectangle<i32, Physical>,
    pub(super) move_bounds: Rectangle<i32, Physical>,
    pub(super) blur: (u32, f32),
    pub(super) fourcc: DrmFourcc,
    pub(super) allow_oversize: bool,
    pub(super) intra_window: bool,
    pub(super) stretched: bool,
    pub(super) resizing: bool,
    pub(super) last_within: Option<Rectangle<i32, Physical>>,
    pub(super) min_backdrop: Option<Size<i32, Physical>>,
    pub(super) now: Instant,
}

#[derive(Debug)]
pub(super) struct Glazed {
    pub(super) id: Id,
    pub(super) backdrop: Backdrop,
    pub(super) base_within: Option<Rectangle<i32, Physical>>,
    pub(super) display_area: Option<Rectangle<i32, Physical>>,
    pub(super) oversized_since: Option<Instant>,
    pub(super) last_stamp: Option<u64>,
    pub(super) last_below_len: usize,
    pub(super) last_under_glass: Option<u64>,
}

impl Glazed {
    fn display_area(&self) -> Rectangle<i32, Physical> {
        self.display_area.unwrap_or(self.backdrop.area)
    }

    pub(super) fn should_shrink(
        &mut self,
        needed: Rectangle<i32, Physical>,
        whole: Rectangle<i32, Physical>,
        min_backdrop: Option<Size<i32, Physical>>,
        (blur, hold_grace, now): ((u32, f32), bool, Instant),
    ) -> bool {
        if self.backdrop.is_solid() {
            self.oversized_since = None;
            return false;
        }
        let min_px = min_backdrop.map_or(0, |size| i64::from(size.w) * i64::from(size.h));
        let expected_px = pixels(aligned_capture_area(needed, whole, blur)).max(min_px);
        let within_whole = whole.contains_rect(self.backdrop.area);
        let within_ratio = pixels(self.backdrop.area) <= 4 * expected_px;
        if within_whole && within_ratio {
            self.oversized_since = None;
            return false;
        }
        if hold_grace {
            self.oversized_since = Some(now);
            return false;
        }
        let since = *self.oversized_since.get_or_insert(now);
        now.saturating_duration_since(since) >= SHRINK_AFTER
    }

    pub(super) fn view(&self) -> BackdropView<'_> {
        BackdropView::from_backdrop(self.id, &self.backdrop, self.display_area())
    }
}

pub(super) struct BackdropView<'a> {
    pub(super) id: Id,
    pub(super) area: Rectangle<i32, Physical>,
    pub(super) content_area: Rectangle<i32, Physical>,
    pub(super) blur: Texture,
    pub(super) blur_history: &'a Rc<History>,
    pub(super) blur_count: u64,
    pub(super) blur_spec: u64,
    pub(super) behind: (&'a Texture, &'a Rc<History>),
}

impl<'a> BackdropView<'a> {
    pub(super) fn from_backdrop(
        id: Id,
        backdrop: &'a Backdrop,
        area: Rectangle<i32, Physical>,
    ) -> Self {
        Self {
            id,
            area,
            content_area: area,
            blur: backdrop.blurred().clone(),
            blur_history: &backdrop.history,
            blur_count: backdrop.history.count(),
            blur_spec: 0,
            behind: backdrop.behind(),
        }
    }

    pub(super) fn from_atlas(
        id: Id,
        atlas: &'a BlurAtlas,
        area: Rectangle<i32, Physical>,
        content_area: Rectangle<i32, Physical>,
    ) -> Self {
        Self {
            id,
            area,
            content_area,
            blur: atlas.blurred().clone(),
            blur_history: atlas.history(),
            blur_count: atlas.history().count(),
            blur_spec: 0,
            behind: atlas.behind(),
        }
    }
}

pub(super) fn wallpaper_view(
    wp: &wallpaper::BlurredWallpaper,
    area: Rectangle<i32, Physical>,
    (halvings, spread): (u32, f32),
) -> BackdropView<'_> {
    let blur_spec = (u64::from(halvings) << 32) | u64::from(spread.to_bits());
    BackdropView {
        id: wp.id,
        area,
        content_area: area,
        blur: wp.blur.clone(),
        blur_history: &wp.history,
        blur_count: wp.history.count(),
        blur_spec,
        behind: (&wp.sharp, &wp.history),
    }
}
