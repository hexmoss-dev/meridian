//! Glass: what is behind a surface's glass is drawn again on its own, as
//! far out as the blur reaches, blurred, and shown under the surface cut to
//! each shape it asked for. The overview's blurred wallpaper goes through
//! the same blur.

use meridian_renderer::glass::{SLACK, backdrop, gauge, grown, pane, reach, thinned};

use std::{
    collections::{VecDeque, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
    rc::Rc,
    time::{Duration, Instant},
};

use foldhash::{HashMap, HashSet};

use meridian_kms::drm::buffer::DrmFourcc;
use meridian_vulkan::{Renderer, Texture, VulkanError};
use wayland_server::{Resource, protocol::wl_surface::WlSurface};

pub use self::pane::{Contrast, Placed, Shape};
use self::{
    backdrop::Backdrop,
    gauge::{Gauge, Measure},
    pane::{Bend, Optics, Pane, pane_params},
};
use super::{OutputElement, Place, target::Target, wallpaper};
use crate::{
    canvas::with_canvas,
    color::NamedPrimaries,
    compositor::with_states,
    geometry::{Logical, Physical, Point, Rectangle, Scale, Size, Transform},
    glass::{CardGlass, Glass, glass_of},
    outputs::Output,
    renderer::{
        self,
        programs::{box_shadow, glass, glass_inside, glass_sharp, rounded_rect, rounded_texture},
    },
    scene::{self, Content, Draw, History, Id, Input, Sampled, View},
};

const SPARE_FOR: Duration = Duration::from_secs(30);
pub(super) const WALLPAPER_FROST: u32 = 5;
// Pixel slack around a sibling glass pane's extent to accept its own
// anti-aliased border, stroke, or icon glyph painted on top of it.
const SIBLING_GLYPH_SLACK: i32 = 2;
// Upper physical thickness for a 1 logical px header divider up to 4x scale.
const BAND_HAIRLINE_MAX_PX: i32 = 4;
// Maximum compatible intra-window panes considered in one pairwise
// coalescing group, keeping worst-case clustering work bounded.
const MAX_CLUSTER_CANDIDATES: usize = 32;
// Maximum `elements` span scanned between the topmost and bottommost
// pane of a coalesced cluster.
const MAX_CLUSTER_ELEMENT_SPAN: usize = 512;
// Maximum spare full-size backdrops retained across transient closes and
// Overview card splits/merges before evicting oldest entries.
const MAX_SPARE_BACKDROPS: usize = 6;
// Total pixel budget across spare backdrops (auto-expired after SPARE_FOR and
// dropped immediately when glass is disabled).
const MAX_SPARE_PIXELS: i64 = 3_000_000;
// Pixel bucket granularity for stretched app backdrops (Overview enter/exit)
// so growing cards allocate once per 64 px step without inflating peak VRAM.
const STRETCHED_BACKDROP_BUCKET: i32 = 64;
// Outward rounding tolerance (in physical pixels) when checking whether a
// scaled intra-window backdrop's mapped valid rect still covers sample_bounds.
const SCALED_VALID_SLACK: i32 = 2;
// Grace period before shrinking an oversized app-window backdrop so Overview
// enter/exit and transient resizes avoid VM_BIND reallocations.
const SHRINK_AFTER: Duration = Duration::from_secs(5);
// Maximum cached 1x1 textures held for the uniform-solid glass fast path.
const MAX_SOLID_CACHE: usize = 16;
// Subpixel rounding slack around an intra-window backdrop so 1-2 px jitter
// on fractional-scale drags stays inside the populated valid area.
const INTRA_WINDOW_JITTER_SLACK: i32 = 2;
// Maximum uniform translucent layers composited over an opaque cover in the
// strict uniform-solid backdrop fast path.
const MAX_SOLID_LAYERS: usize = 8;
// Cap on accumulated opaque occlusion rects while culling covered glass
// clusters, keeping cross-window subtraction bounded in complex scenes.
const MAX_CULL_OPAQUE_RECTS: usize = 64;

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
    surfaces: HashMap<Id, Glazed>,
    slots: HashMap<Id, PaneSlots>,
    spare: Vec<(Backdrop, Instant)>,
    solid_cache: HashMap<SolidKey, Texture>,
    /// What is behind each canvas measured, by the canvas' floor.
    gauges: HashMap<Id, Gauge>,
    tints: HashMap<Id, Gauge>,
}

impl Panes {
    /// When a gauge wants a frame, to read or to take up its reading.
    pub fn gauge_due(&self) -> Option<Instant> {
        self.gauges
            .values()
            .chain(self.tints.values())
            .filter_map(Gauge::due)
            .min()
    }

    /// When the backdrop of glass gone is let go of, if one is kept.
    pub fn spare_until(&self) -> Option<Instant> {
        self.spare.iter().map(|(_, since)| *since + SPARE_FOR).min()
    }

    /// Lets go of the backdrop of glass gone once it was kept its while.
    pub fn let_go_of_spare(&mut self, now: Instant) {
        self.spare
            .retain(|(_, since)| now.saturating_duration_since(*since) < SPARE_FOR);
    }

    pub fn let_go_of_spare_at_once(&mut self) {
        self.spare.clear();
    }

    /// Drops all cached glass backdrops, gauges, and tints.
    pub fn clear(&mut self) {
        self.clear_backdrops();
        self.gauges.clear();
        self.tints.clear();
    }

    /// Drops cached glass backdrops, pane slots, spares, and solid textures
    /// while keeping luminance gauges and window tint samplers intact.
    pub fn clear_backdrops(&mut self) {
        self.surfaces.clear();
        self.slots.clear();
        self.spare.clear();
        self.solid_cache.clear();
    }

    fn keep(&mut self, backdrop: Backdrop, now: Instant) {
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
        scene::draw_into(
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

    fn fit_solid(
        &mut self,
        renderer: &mut Renderer,
        key: Id,
        (area, base_within): (Rectangle<i32, Physical>, Option<Rectangle<i32, Physical>>),
        (blur, fourcc): ((u32, f32), DrmFourcc),
        (color, stamp): ([f32; 4], Option<u64>),
    ) -> Result<(), VulkanError> {
        let behind = self.solid_texture(renderer, color, fourcc, false)?;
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
    fn fit(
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
        let backdrop = &mut glazed.backdrop;
        let fits_size =
            backdrop.area.size.w >= ctx.needed.size.w && backdrop.area.size.h >= ctx.needed.size.h;
        let within_ratio = pixels(backdrop.area) <= 4 * pixels(ctx.needed);
        let in_grace = glazed
            .oversized_since
            .is_none_or(|since| ctx.now.saturating_duration_since(since) < SHRINK_AFTER);
        let oversize_ok = ctx.allow_oversize && fits_size && (within_ratio || in_grace);
        let within_whole = ctx.whole.contains_rect(backdrop.area);
        if backdrop.area.contains_rect(ctx.needed) && (within_whole || oversize_ok) {
            backdrop.set_blur(renderer, ctx.blur)?;
            glazed.oversized_since = if within_whole && within_ratio {
                None
            } else {
                glazed.oversized_since.or(Some(ctx.now))
            };
            glazed.base_within = ctx.last_within;
            glazed.display_area = None;
            return Ok(true);
        }
        let area = has_move_slack(backdrop.area, ctx.needed, ctx.whole, ctx.blur.0)
            .then(|| moved_over(backdrop.area.size, ctx.needed, ctx.whole, ctx.blur.0))
            .flatten()
            .or_else(|| {
                oversize_ok.then(|| {
                    let bounds = ctx.move_bounds.merge(ctx.whole).merge(ctx.needed);
                    moved_over(backdrop.area.size, ctx.needed, bounds, ctx.blur.0)
                        .unwrap_or_else(|| Rectangle::new(ctx.needed.loc, backdrop.area.size))
                })
            });
        let Some(area) = area else {
            return Ok(false);
        };
        backdrop.move_to(area);
        backdrop.set_blur(renderer, ctx.blur)?;
        glazed.oversized_since = if ctx.whole.contains_rect(area) && within_ratio {
            None
        } else {
            glazed.oversized_since.or(Some(ctx.now))
        };
        glazed.base_within = ctx.last_within;
        glazed.display_area = None;
        glazed.last_stamp = None;
        glazed.last_under_glass = None;
        Ok(true)
    }

    fn fit_in(
        &mut self,
        renderer: &mut Renderer,
        key: Id,
        ctx: FitContext,
    ) -> Result<(), VulkanError> {
        if self.reuse_existing(renderer, key, ctx)? {
            return Ok(());
        }
        let prev_area = self
            .surfaces
            .get(&key)
            .filter(|glazed| {
                !glazed.backdrop.is_solid()
                    && matches_backdrop(&glazed.backdrop, ctx.blur, ctx.fourcc)
                    && !glazed.backdrop.area.contains_rect(ctx.needed)
            })
            .map(|glazed| glazed.backdrop.area);
        let backdrop = if let Some(mut backdrop) = self.spare_for(ctx) {
            backdrop.set_blur(renderer, ctx.blur)?;
            backdrop
        } else {
            let (alloc_whole, min_backdrop) = if ctx.allow_oversize && ctx.stretched {
                let bounds = ctx.move_bounds.merge(ctx.whole).merge(ctx.needed);
                let bucket = stretched_bucket(ctx.needed.size, bounds.size);
                let min = ctx.min_backdrop.map_or(bucket, |prev| {
                    Size::from((prev.w.max(bucket.w), prev.h.max(bucket.h)))
                });
                (bounds, Some(min))
            } else {
                (ctx.whole, ctx.min_backdrop)
            };
            Backdrop::with_format(
                renderer,
                backdrop_area(
                    ctx.needed,
                    alloc_whole,
                    ctx.blur.0,
                    prev_area,
                    ctx.intra_window,
                    min_backdrop,
                ),
                ctx.blur,
                ctx.fourcc,
            )?
        };
        let glazed = Glazed {
            id: Id::new(),
            backdrop,
            base_within: ctx.last_within,
            display_area: None,
            oversized_since: None,
            last_stamp: None,
            last_below_len: 0,
            last_under_glass: None,
        };
        if let Some(outgrown) = self.surfaces.insert(key, glazed) {
            self.keep(outgrown.backdrop, ctx.now);
        }
        Ok(())
    }

    fn spare_for(&mut self, ctx: FitContext) -> Option<Backdrop> {
        let max_ratio = if ctx.allow_oversize { 4 } else { 2 };
        let needed_px = pixels(ctx.needed);
        let best = self
            .spare
            .iter()
            .enumerate()
            .filter(|(_, (spare, _))| {
                matches_backdrop(spare, ctx.blur, ctx.fourcc)
                    && spare.area.contains_rect(ctx.needed)
                    && (ctx.whole.contains_rect(spare.area) || ctx.allow_oversize)
                    && pixels(spare.area) <= max_ratio * needed_px
            })
            .min_by_key(|(_, (spare, _))| pixels(spare.area))
            .map(|(idx, _)| idx);
        if let Some(idx) = best {
            return Some(self.spare.swap_remove(idx).0);
        }
        let move_bounds = if ctx.allow_oversize {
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
                let area = moved_over(spare.area.size, ctx.needed, ctx.whole, ctx.blur.0).or_else(
                    || {
                        ctx.allow_oversize.then(|| {
                            moved_over(spare.area.size, ctx.needed, move_bounds, ctx.blur.0)
                                .unwrap_or_else(|| Rectangle::new(ctx.needed.loc, spare.area.size))
                        })
                    },
                )?;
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

fn blur_at_least((h_have, s_have): (u32, f32), (h_want, s_want): (u32, f32)) -> bool {
    const EPS: f32 = 1e-4;
    h_have > h_want || (h_have == h_want && s_have + EPS >= s_want)
}

fn matches_backdrop(backdrop: &Backdrop, blur: (u32, f32), fourcc: DrmFourcc) -> bool {
    backdrop.can_serve_blur(blur) && backdrop.behind().0.format().fourcc == fourcc as u32
}

fn blur_unit(halvings: u32) -> i32 {
    1_i32 << halvings.min(16)
}

fn has_move_slack(
    area: Rectangle<i32, Physical>,
    needed: Rectangle<i32, Physical>,
    whole: Rectangle<i32, Physical>,
    halvings: u32,
) -> bool {
    let unit = blur_unit(halvings);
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

fn backdrop_area(
    needed: Rectangle<i32, Physical>,
    whole: Rectangle<i32, Physical>,
    halvings: u32,
    prev_area: Option<Rectangle<i32, Physical>>,
    intra_window: bool,
    min_backdrop: Option<Size<i32, Physical>>,
) -> Rectangle<i32, Physical> {
    let unit = blur_unit(halvings);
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

fn moved_over(
    size: Size<i32, Physical>,
    needed: Rectangle<i32, Physical>,
    whole: Rectangle<i32, Physical>,
    halvings: u32,
) -> Option<Rectangle<i32, Physical>> {
    if size.w < needed.size.w
        || size.h < needed.size.h
        || size.w > whole.size.w
        || size.h > whole.size.h
    {
        return None;
    }
    let unit = blur_unit(halvings);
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

fn pixels(area: Rectangle<i32, Physical>) -> i64 {
    i64::from(area.size.w) * i64::from(area.size.h)
}

fn stretched_bucket(
    needed: Size<i32, Physical>,
    bounds: Size<i32, Physical>,
) -> Size<i32, Physical> {
    let bucket = |len: i32, max: i32| {
        (((len.max(1) + STRETCHED_BACKDROP_BUCKET - 1) / STRETCHED_BACKDROP_BUCKET)
            * STRETCHED_BACKDROP_BUCKET)
            .min(max.max(1))
    };
    Size::from((bucket(needed.w, bounds.w), bucket(needed.h, bounds.h)))
}

#[derive(Clone, Copy)]
struct FitContext {
    needed: Rectangle<i32, Physical>,
    whole: Rectangle<i32, Physical>,
    move_bounds: Rectangle<i32, Physical>,
    blur: (u32, f32),
    fourcc: DrmFourcc,
    allow_oversize: bool,
    intra_window: bool,
    stretched: bool,
    last_within: Option<Rectangle<i32, Physical>>,
    min_backdrop: Option<Size<i32, Physical>>,
    now: Instant,
}

#[derive(Debug)]
struct Glazed {
    id: Id,
    backdrop: Backdrop,
    base_within: Option<Rectangle<i32, Physical>>,
    display_area: Option<Rectangle<i32, Physical>>,
    oversized_since: Option<Instant>,
    last_stamp: Option<u64>,
    last_below_len: usize,
    last_under_glass: Option<u64>,
}

impl Glazed {
    fn display_area(&self) -> Rectangle<i32, Physical> {
        self.display_area.unwrap_or(self.backdrop.area)
    }

    fn view(&self) -> BackdropView<'_> {
        BackdropView::from_backdrop(self.id, &self.backdrop, self.display_area())
    }
}

struct BackdropView<'a> {
    id: Id,
    area: Rectangle<i32, Physical>,
    blur: Texture,
    blur_history: &'a Rc<History>,
    blur_count: u64,
    behind: (&'a Texture, &'a Rc<History>),
    is_solid: bool,
}

impl<'a> BackdropView<'a> {
    fn from_backdrop(id: Id, backdrop: &'a Backdrop, area: Rectangle<i32, Physical>) -> Self {
        Self {
            id,
            area,
            blur: backdrop.blurred().clone(),
            blur_history: &backdrop.history,
            blur_count: backdrop.history.count(),
            behind: backdrop.behind(),
            is_solid: backdrop.is_solid(),
        }
    }
}

fn wallpaper_view(
    wp: &wallpaper::BlurredWallpaper,
    area: Rectangle<i32, Physical>,
    (halvings, spread): (u32, f32),
) -> BackdropView<'_> {
    let blur_count = (u64::from(halvings) << 32) | u64::from(spread.to_bits());
    BackdropView {
        id: wp.id,
        area,
        blur: wp.blur.clone(),
        blur_history: &wp.history,
        blur_count,
        behind: (&wp.sharp, &wp.history),
        is_solid: false,
    }
}

#[derive(Debug, Default)]
struct PaneSlots {
    ids: Vec<Id>,
    insides: Vec<Id>,
    behinds: Vec<Id>,
    baked: Vec<Option<BakedPane>>,
}

#[derive(Debug)]
struct BakedPane {
    key: BakeKey,
    texture: Texture,
    history: Rc<History>,
    opaque: Vec<Rectangle<i32, Physical>>,
}

#[derive(Debug, Clone, Copy)]
struct WindowClip {
    clip: Option<(Rectangle<f64, Physical>, [f64; 4])>,
    normalize_alpha: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BakeKey {
    area: Rectangle<i32, Physical>,
    backdrop_id: Id,
    backdrop_area: Rectangle<i32, Physical>,
    blur_count: u64,
    behind_count: u64,
    fourcc: u32,
    rect: [u64; 4],
    radii: [u64; 4],
    opacity: u32,
    fade: u64,
    scale: u64,
    at_edge: [bool; 4],
    contrast: Contrast,
    clarity: u32,
    refraction: u32,
    bend: Bend,
    white: u32,
    rimmed: bool,
    lens: bool,
    clip: Option<([u64; 4], [u64; 4])>,
    normalize_alpha: bool,
    bt2020: bool,
    simple_corners: bool,
}

impl BakeKey {
    #[expect(
        clippy::too_many_arguments,
        reason = "captures every parameter that determines a baked 1x glass pane texture"
    )]
    fn of(
        area: Rectangle<i32, Physical>,
        (backdrop_id, backdrop_area, blur_count, behind_count): (
            Id,
            Rectangle<i32, Physical>,
            u64,
            u64,
        ),
        fourcc: DrmFourcc,
        shape: &Placed,
        glass: &Glass,
        (optics, refraction, rimmed): (Optics, f32, bool),
        window_clip: WindowClip,
        target: &Target,
        simple_corners: bool,
    ) -> Self {
        let bt2020 = target.description.named == Some(NamedPrimaries::Bt2020)
            || target.description.primaries == NamedPrimaries::Bt2020.primaries();
        Self {
            area,
            backdrop_id,
            backdrop_area,
            blur_count,
            behind_count,
            fourcc: fourcc as u32,
            rect: [
                shape.rect.loc.x.to_bits(),
                shape.rect.loc.y.to_bits(),
                shape.rect.size.w.to_bits(),
                shape.rect.size.h.to_bits(),
            ],
            radii: shape.radii.map(f64::to_bits),
            opacity: shape.opacity.to_bits(),
            fade: shape.fade.to_bits(),
            scale: shape.scale.to_bits(),
            at_edge: shape.at_edge,
            contrast: glass.contrast,
            clarity: (optics.clarity as f32).to_bits(),
            refraction: refraction.to_bits(),
            bend: optics.bend,
            white: target.white().to_bits(),
            rimmed,
            lens: glass.frost == 0,
            clip: window_clip.clip.map(|(rect, radii)| {
                (
                    [
                        rect.loc.x.to_bits(),
                        rect.loc.y.to_bits(),
                        rect.size.w.to_bits(),
                        rect.size.h.to_bits(),
                    ],
                    radii.map(f64::to_bits),
                )
            }),
            normalize_alpha: window_clip.normalize_alpha,
            bt2020,
            simple_corners,
        }
    }
}

/// A panel Meridian draws on glass itself, as Alt+Tab's, the snap layouts',
/// the performance numbers' and the preview of where a window held at an
/// edge goes are: its tint's element, its glass and its size.
pub struct Panel<'a> {
    pub id: &'a Id,
    pub glass: Glass,
    pub size: Size<f64, Logical>,
    /// All it covers while it grows, in the output's pixels, so that what
    /// is behind is kept and blurred for all of it once.
    pub room: Option<Rectangle<i32, Physical>>,
    /// Minimum allocated backdrop size so panels that move and resize across
    /// items (such as the overview title pill) reuse one backdrop without
    /// expanding the per-frame blur region.
    pub min_backdrop: Option<Size<i32, Physical>>,
}

fn card_panel<'a>(
    card: &mut Option<CardGlass>,
    look: &crate::settings::Look,
    id: &'a Id,
    size: Size<f64, Logical>,
    radius: i32,
    room: Option<Rectangle<i32, Physical>>,
) -> Panel<'a> {
    let card = *card.get_or_insert_with(|| CardGlass::for_look(look));
    Panel {
        id,
        glass: card.under(size.to_i32_round(), radius),
        size,
        room,
        min_backdrop: None,
    }
}

fn bar_panel<'a>(
    card: &mut Option<CardGlass>,
    look: &crate::settings::Look,
    id: &'a Id,
    size: Size<f64, Logical>,
    radius: i32,
    room: Option<Rectangle<i32, Physical>>,
) -> Panel<'a> {
    let card = *card.get_or_insert_with(|| CardGlass::for_look(look));
    Panel {
        id,
        glass: card.bar(size.to_i32_round(), radius),
        size,
        room,
        min_backdrop: None,
    }
}

fn title_pill_min_backdrop(height: i32, scale: Scale<f64>, optics: Optics) -> Size<i32, Physical> {
    let blur = thinned(3, optics.clarity, scale.x);
    let unit = blur_unit(blur.0);
    let pill_width = crate::overview::TITLE_MAX_WIDTH * scale.x;
    let pill_height = f64::from(height) * scale.y;
    let shape = Placed {
        rect: Rectangle::from_size((pill_width, pill_height).into()),
        radii: [pill_height / 2.0; 4],
        opacity: 1.0,
        fade: 0.0,
        scale: scale.x,
        at_edge: [false; 4],
    };
    let [top, right, bottom, left] = outward_sample(&shape, optics.refraction as f32, optics.bend);
    let blur_reach = reach(blur.0, blur.1);
    Size::from((
        pill_width.ceil() as i32 + left + right + 2 * blur_reach + 2 * unit,
        pill_height.ceil() as i32 + top + bottom + 2 * blur_reach + 2 * unit,
    ))
}

fn overview_selected_panels<'a>(
    shell: &'a crate::state::Shell,
    overview: &'a crate::overview::Overview,
    (output_rect, place, now): (Rectangle<f64, Logical>, Place, Instant),
    card: &mut Option<CardGlass>,
    panels: &mut Vec<Panel<'a>>,
) {
    let look = &shell.desktop.look;
    let Some(id) = overview.title_window() else {
        return;
    };
    let Some(window) = shell.windows.iter().find(|window| window.id == id) else {
        return;
    };
    if shell.streams.of_surface(window.wl_surface()).is_some() {
        return;
    }
    let Some(pose) = overview.pose(id, now, window.pose(now)) else {
        return;
    };
    if !pose.frame.overlaps(output_rect) {
        return;
    }
    if let Some(title) = &overview.title {
        let mut panel = bar_panel(
            card,
            look,
            &overview.title_pill,
            title.size.to_f64(),
            (title.size.h + 1) / 2,
            None,
        );
        panel.min_backdrop = Some(title_pill_min_backdrop(
            title.size.h,
            place.scale,
            shell.desktop.shell_optics,
        ));
        panels.push(panel);
    }
}

fn overview_close_panel<'a>(
    shell: &'a crate::state::Shell,
    overview: &'a crate::overview::Overview,
    (output_rect, place, now): (Rectangle<f64, Logical>, Place, Instant),
    card: &mut Option<CardGlass>,
    panels: &mut Vec<Panel<'a>>,
) {
    let Some(id) = overview.closer() else {
        return;
    };
    let Some(window) = shell.windows.iter().find(|window| window.id == id) else {
        return;
    };
    let Some(pose) = overview.pose(id, now, window.pose(now)) else {
        return;
    };
    if !pose.frame.overlaps(output_rect) {
        return;
    }
    let hovered = overview.close_hovered();
    let pressed = overview.close_pressed();
    let area = crate::overview::close_button_area(pose.frame, hovered, pressed);
    let room = overview.open_still(now).then(|| {
        let room_frame = overview.resting_frame(id).unwrap_or(pose.frame);
        let room_rect = crate::overview::close_button_area(room_frame, true, false);
        place.physical_rect(room_rect).to_i32_up()
    });
    let mut panel = bar_panel(
        card,
        &shell.desktop.look,
        &overview.close_button,
        area.size,
        (area.size.h / 2.0).round() as i32,
        room,
    );
    if hovered || pressed {
        panel.glass.contrast = Contrast::Dark;
    }
    panels.push(panel);
}

fn overview_strip_panels<'a>(
    shell: &'a crate::state::Shell,
    overview: &'a crate::overview::Overview,
    output: &Output,
    card: &mut Option<CardGlass>,
    panels: &mut Vec<Panel<'a>>,
) {
    let look = &shell.desktop.look;
    for thumbnail in overview
        .strip
        .iter()
        .filter(|thumbnail| &thumbnail.output == output && thumbnail.texture.is_some())
    {
        let Some(stream) = shell.streams.of_workspace(thumbnail.workspace) else {
            continue;
        };
        if overview.stream_closer() == Some(thumbnail.workspace) {
            let close = crate::render::stream::close_button(thumbnail.frame);
            panels.push(bar_panel(
                card,
                look,
                &stream.ids.close,
                close.size,
                (close.size.h / 2.0).round() as i32,
                None,
            ));
        }
        if !shell.workspaces.is_active(thumbnail.workspace) {
            let chip = crate::render::stream::chip_rect(stream, thumbnail.frame, true);
            panels.push(bar_panel(
                card,
                look,
                &stream.ids.chip,
                chip.size,
                (chip.size.h / 2.0).round() as i32,
                None,
            ));
        }
    }
}

fn pill_panel<'a>(
    card: &mut Option<CardGlass>,
    look: &crate::settings::Look,
    id: &'a Id,
    rect: Rectangle<f64, Logical>,
    contrast: Option<Contrast>,
) -> Panel<'a> {
    let mut panel = bar_panel(
        card,
        look,
        id,
        rect.size,
        (rect.size.h / 2.0).round() as i32,
        None,
    );
    if let Some(contrast) = contrast {
        panel.glass.contrast = contrast;
    }
    panel
}

fn stream_window_panels<'a>(
    shell: &'a crate::state::Shell,
    output: &Output,
    (output_rect, now): (Rectangle<f64, Logical>, Instant),
    card: &mut Option<CardGlass>,
    panels: &mut Vec<Panel<'a>>,
) {
    let look = &shell.desktop.look;
    let overview = shell.overview.as_ref();
    for window in &shell.windows {
        let Some(stream) = shell.streams.of_surface(window.wl_surface()) else {
            continue;
        };
        let (frame, scale, active_overview) = if let Some(overview) = overview {
            if overview.progress(now) <= 0.0 {
                continue;
            }
            let Some(pose) = overview.pose(window.id, now, window.pose(now)) else {
                continue;
            };
            let w = f64::from(window.frame().size.w);
            (
                pose.frame,
                if w > 0.0 { pose.frame.size.w / w } else { 1.0 },
                true,
            )
        } else if shell
            .workspaces
            .window_offset(window, output, now)
            .is_some()
            && window.drawn()
        {
            (window.pose(now).frame, 1.0, false)
        } else {
            continue;
        };
        if !frame.overlaps(output_rect) {
            continue;
        }
        if active_overview && shell.workspaces.is_active(window.workspace) {
            let chip = crate::render::stream::chip_rect(stream, frame, false);
            panels.push(pill_panel(card, look, &stream.ids.chip, chip, None));
        }
        if let Some(lost) = &stream.lost {
            let places = lost.places(frame, scale);
            panels.push(pill_panel(
                card,
                look,
                &stream.ids.lost_close,
                places.close,
                Some(Contrast::Dark),
            ));
            panels.push(pill_panel(
                card,
                look,
                &stream.ids.connect,
                places.connect,
                Some(Contrast::Dark),
            ));
        }
    }
}

fn stream_glass_panels<'a>(
    shell: &'a crate::state::Shell,
    output: &Output,
    (output_rect, now): (Rectangle<f64, Logical>, Instant),
    card: &mut Option<CardGlass>,
    panels: &mut Vec<Panel<'a>>,
) {
    let look = &shell.desktop.look;
    if let Some(overview) = shell.overview.as_ref().filter(|o| o.progress(now) > 0.0)
        && let Some((workspace, card_rect, _)) = overview.asking(output, now)
        && let Some(stream) = shell.streams.of_workspace(workspace)
        && let Some(question) = &stream.question
    {
        let places = question.places(card_rect);
        panels.push(pill_panel(card, look, &stream.ids.keep, places.keep, None));
        panels.push(pill_panel(
            card,
            look,
            &stream.ids.end,
            places.end,
            Some(Contrast::Dark),
        ));
    }
    stream_window_panels(shell, output, (output_rect, now), card, panels);
}

fn overview_panels<'a>(
    shell: &'a crate::state::Shell,
    output: &Output,
    now: Instant,
    card: &mut Option<CardGlass>,
    panels: &mut Vec<Panel<'a>>,
) {
    let output_rect = crate::shell::output_area(output).to_f64();
    stream_glass_panels(shell, output, (output_rect, now), card, panels);
    let Some(overview) = shell.overview.as_ref().filter(|o| o.progress(now) > 0.0) else {
        return;
    };
    let place = Place::of(output);
    overview_selected_panels(shell, overview, (output_rect, place, now), card, panels);
    overview_close_panel(shell, overview, (output_rect, place, now), card, panels);
    overview_strip_panels(shell, overview, output, card, panels);
}

/// The panels Meridian draws on glass on `output`, while glass is on.
pub fn panels<'a>(shell: &'a crate::state::Shell, output: &Output, now: Instant) -> Vec<Panel<'a>> {
    if !shell.desktop.glass {
        return Vec::new();
    }
    let look = &shell.desktop.look;
    let corner_scale = shell.corner_scale(now);
    let rounded = |radius: f64| (radius * f64::from(corner_scale)).round() as i32;
    let mut card = None;
    let mut panels = Vec::new();
    for switcher in [&shell.switcher, &shell.switcher_leaving]
        .into_iter()
        .flatten()
        .filter(|switcher| &switcher.output == output)
    {
        panels.push(Panel {
            id: &switcher.card.fill,
            glass: switcher.glass(look, corner_scale),
            size: switcher.panel.size,
            room: None,
            min_backdrop: None,
        });
    }
    for layouts in [&shell.snap_layouts, &shell.snap_layouts_leaving]
        .into_iter()
        .flatten()
        .filter(|layouts| &layouts.output == output)
    {
        panels.push(card_panel(
            &mut card,
            look,
            &layouts.card.fill,
            layouts.panel.size,
            rounded(crate::snap_layouts::PANEL_RADIUS),
            None,
        ));
    }
    if shell
        .workspaces
        .scratchpad_shown(&output.name(), now)
        .is_some()
    {
        let size = crate::shell::output_area(output).size;
        let card = *card.get_or_insert_with(|| CardGlass::for_look(look));
        panels.push(Panel {
            id: &shell.scratchpad.pane,
            glass: card.across(size),
            size: size.to_f64(),
            room: None,
            min_backdrop: None,
        });
    }
    if let Some(snapping) = shell
        .snapping
        .as_ref()
        .filter(|snapping| &snapping.output == output)
    {
        let size = snapping.preview(now).size;
        let place = Place {
            origin: crate::shell::output_area(output).loc,
            scale: Scale::from(output.current_scale()),
            area: None,
        };
        panels.push(card_panel(
            &mut card,
            look,
            &snapping.id,
            size,
            rounded(f64::from(crate::window::CORNER_RADIUS)),
            Some(place.physical_rect(snapping.room()).to_i32_up()),
        ));
    }
    if let Some(panel) = &shell.performance.panel {
        panels.push(card_panel(
            &mut card,
            look,
            &panel.ids.tint,
            panel.card_size(),
            rounded(crate::performance::RADIUS),
            None,
        ));
    }
    if let Some(area) = shell.rotate_button.shown(output, now) {
        panels.push(card_panel(
            &mut card,
            look,
            &shell.rotate_button.ids.fill,
            area.size,
            (crate::sensors::rotation::SIZE / 2.0) as i32,
            None,
        ));
    }
    overview_panels(shell, output, now, &mut card, &mut panels);
    panels
}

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

struct Found {
    index: usize,
    behind: usize,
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
    stretched: bool,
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
    let whole = Rectangle::from_size(output.current_transform().transform_size(size));
    let index_by_id = element_index_map(elements);
    let mut found: Vec<Found> = glazed
        .iter()
        .filter(|surface| surface.is_alive())
        .filter_map(|surface| find(surface, elements, &index_by_id))
        .chain(
            pictured
                .iter()
                .filter_map(|pictured| find_pictured(pictured, elements, &index_by_id)),
        )
        .chain(
            canvases
                .iter()
                .filter(|surface| surface.is_alive())
                .flat_map(|surface| find_in_canvas(surface, elements, &index_by_id, true)),
        )
        .collect();
    for shape in found.iter_mut().flat_map(|found| &mut found.placed) {
        let screen = at_edge(shape.rect, whole);
        for (attached, at_screen) in shape.at_edge.iter_mut().zip(screen) {
            *attached |= at_screen;
        }
    }
    glaze_all(
        renderer,
        (target, whole, output.current_scale()),
        found,
        (clear, optics),
        (loupe_view, Some(output)),
        panes,
        elements,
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
    let index_by_id = element_index_map(elements);
    let found: Vec<Found> = glazed
        .iter()
        .filter(|surface| surface.is_alive())
        .filter_map(|surface| find(surface, elements, &index_by_id))
        .chain(
            canvases
                .iter()
                .filter(|surface| surface.is_alive())
                .flat_map(|surface| find_in_canvas(surface, elements, &index_by_id, false)),
        )
        .collect();
    glaze_all(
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
        &mut Panes::default(),
        elements,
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
    let index_by_id = element_index_map(&elements[..window_len]);
    let found: Vec<Found> = glazed
        .iter()
        .filter(|surface| surface.is_alive())
        .filter_map(|surface| find(surface, elements, &index_by_id))
        .chain(
            canvases
                .iter()
                .filter(|surface| surface.is_alive())
                .flat_map(|surface| find_in_canvas(surface, elements, &index_by_id, true)),
        )
        .collect();
    glaze_all(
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
        &mut Panes::default(),
        elements,
    );
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ClusterScope {
    Local {
        behind_end: Option<usize>,
        within: Option<Rectangle<i32, Physical>>,
        clip: Option<Rectangle<i32, Physical>>,
        overlaps_behind_window: bool,
    },
    BehindWindow,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ClusterKey {
    scope: ClusterScope,
    frost: u32,
    bends: bool,
    app: bool,
}

struct Prepared {
    found: Found,
    raw_behind: usize,
    key: Id,
    optics: Optics,
    blur: (u32, f32),
    refraction: f32,
    needed: Option<Rectangle<i32, Physical>>,
    sample_bounds: Option<Rectangle<i32, Physical>>,
    extents: Vec<Rectangle<i32, Physical>>,
    cluster_key: Option<ClusterKey>,
}

struct Cluster {
    anchor: Id,
    members: Vec<Prepared>,
    needed: Option<Rectangle<i32, Physical>>,
    sample_bounds: Option<Rectangle<i32, Physical>>,
    optics: Optics,
    blur: (u32, f32),
    within: Option<Rectangle<i32, Physical>>,
    min_backdrop: Option<Size<i32, Physical>>,
    app: bool,
    content_stamp: Option<u64>,
    stretched: bool,
}

impl Cluster {
    fn max_index(&self) -> usize {
        self.members
            .iter()
            .map(|member| member.found.index)
            .max()
            .unwrap_or(0)
    }
}

fn effective_whole(
    within: Option<Rectangle<i32, Physical>>,
    output_whole: Rectangle<i32, Physical>,
    intra_window: bool,
) -> Rectangle<i32, Physical> {
    match within {
        // Keep intra-window backdrops in full window coordinates when the
        // window fits on the output so sliding across output edges during
        // workspace swipes preserves exact local coordinates without re-blur.
        Some(win)
            if intra_window
                && win.size.w <= output_whole.size.w
                && win.size.h <= output_whole.size.h =>
        {
            win
        }
        Some(within) => within.intersection(output_whole).unwrap_or(output_whole),
        None => output_whole,
    }
}

fn pane_needed_area(
    found: &Found,
    extents: &[Rectangle<i32, Physical>],
    visible_clip: Option<Rectangle<i32, Physical>>,
    blur: (u32, f32),
    (refraction, bend): (f32, Bend),
    whole: Rectangle<i32, Physical>,
) -> Option<Rectangle<i32, Physical>> {
    if visible_clip.is_some()
        && extents
            .iter()
            .all(|&ext| clipped_extent(ext, visible_clip).is_none())
    {
        return None;
    }
    needed_area_clipped(
        &found.placed,
        visible_clip,
        found.room,
        reach(blur.0, blur.1),
        (refraction, bend),
        whole,
    )
}

fn prepare_found(
    found: Found,
    elements: &[OutputElement],
    whole: Rectangle<i32, Physical>,
    scale: f64,
    optics: GlassOptics,
) -> Prepared {
    let optics = optics.of(found.app);
    let key = elements[found.index].id;
    let clip = elements[found.index].clip;
    let intra_window = found.behind_end.is_some();
    let whole_effective = effective_whole(found.within, whole, intra_window);
    let refraction = if found.glass.bends {
        optics.refraction as f32
    } else {
        0.0
    };
    let blur = thinned(found.glass.frost, optics.clarity, scale);
    let extents: Vec<Rectangle<i32, Physical>> = found
        .placed
        .iter()
        .map(|shape| shape.extent().to_i32_up())
        .collect();
    let visible_clip = intra_window.then_some(clip).flatten();
    let needed = pane_needed_area(
        &found,
        &extents,
        visible_clip,
        blur,
        (refraction, optics.bend),
        whole_effective,
    );
    let sample_bounds = needed.and_then(|_| {
        needed_area_clipped(
            &found.placed,
            visible_clip,
            found.room,
            0,
            (refraction, optics.bend),
            whole_effective,
        )
    });
    // Intra-window panes inside horizontal scroll clips (such as tab bars and
    // path bars) share the window backdrop while keeping per-member clip in
    // `emit_cluster_member`.
    let cluster_clip = if intra_window { None } else { clip };
    let cluster_key = (!found.behind_window
        && found.behind == found.index + 1
        && found.room.is_none()
        && needed.is_some()
        && !extents.is_empty())
    .then_some(ClusterKey {
        scope: ClusterScope::Local {
            behind_end: found.behind_end,
            within: found.within,
            clip: cluster_clip,
            overlaps_behind_window: false,
        },
        frost: found.glass.frost,
        bends: found.glass.bends,
        app: found.app,
    });
    let raw_behind = found.behind;
    Prepared {
        found,
        raw_behind,
        key,
        optics,
        blur,
        refraction,
        needed,
        sample_bounds,
        extents,
        cluster_key,
    }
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

fn efficient_merge(a: Rectangle<i32, Physical>, b: Rectangle<i32, Physical>) -> bool {
    let merged = a.merge(b);
    let merged_px = pixels(merged);
    let separate_px = pixels(a) + pixels(b);
    if merged_px <= separate_px * 2 {
        return true;
    }
    let max_h = a.size.h.max(b.size.h);
    i64::from(merged.size.h) * 20 <= i64::from(max_h) * 27 && merged_px * 10 <= separate_px * 22
}

fn is_backdrop_band(item: &Prepared) -> bool {
    item.found.glass.contrast == Contrast::None
        && !item.found.placed.is_empty()
        && item
            .found
            .placed
            .iter()
            .all(|shape| shape.fade > 0.0 || shape.at_edge == [true; 4])
}

fn shapes_compatible(a: &[usize], b: &[usize], prepared: &[Prepared]) -> bool {
    for &ia in a {
        for &ib in b {
            let pa = &prepared[ia];
            let pb = &prepared[ib];
            let band_under = (is_backdrop_band(pa) && pa.found.index > pb.found.index)
                || (is_backdrop_band(pb) && pb.found.index > pa.found.index);
            if band_under {
                continue;
            }
            for ea in &pa.extents {
                if pb.extents.iter().any(|eb| ea.overlaps(*eb)) {
                    return false;
                }
            }
        }
    }
    true
}

fn element_on_sibling(
    element_index: usize,
    area: Rectangle<i32, Physical>,
    owner: usize,
    members: &[usize],
    prepared: &[Prepared],
) -> bool {
    members
        .iter()
        .copied()
        .filter(|&other| {
            other != owner
                && !is_backdrop_band(&prepared[other])
                && element_index < prepared[other].found.index
        })
        .any(|other| {
            prepared[other]
                .extents
                .iter()
                .any(|&extent| grown(extent, SIBLING_GLYPH_SLACK).contains_rect(area))
        })
}

fn is_member_shadow(
    element_index: usize,
    element: &OutputElement,
    members: &[usize],
    prepared: &[Prepared],
    elements: &[OutputElement],
) -> bool {
    let Draw::Effect { shader, .. } = &element.draw else {
        return false;
    };
    if shader.name != box_shadow::SHADER.name {
        return false;
    }
    members.iter().any(|&member| {
        let member_index = prepared[member].found.index;
        element_index < member_index
            && elements[element_index..member_index].iter().all(|el| {
                matches!(&el.draw, Draw::Effect { shader, .. } if shader.name == box_shadow::SHADER.name)
            })
    })
}

fn overlaps_foreground_member(
    area: Rectangle<i32, Physical>,
    members: &[usize],
    prepared: &[Prepared],
) -> bool {
    members.iter().copied().any(|member| {
        !is_backdrop_band(&prepared[member])
            && prepared[member]
                .extents
                .iter()
                .any(|&extent| extent.overlaps(area))
    })
}

fn is_pictured_band_layer(element: &OutputElement) -> bool {
    if !element.opaque.is_empty() {
        return false;
    }
    match &element.draw {
        Draw::Texture(_) => true,
        Draw::Effect { shader, .. } => shader.name == rounded_texture::SHADER.name,
        Draw::Solid(_) => false,
    }
}

fn band_edge_flags(area: Rectangle<i32, Physical>, visible: Rectangle<i32, Physical>) -> [bool; 4] {
    let slack = SIBLING_GLYPH_SLACK;
    [
        area.loc.y <= visible.loc.y + slack,
        area.loc.x + area.size.w >= visible.loc.x + visible.size.w - slack,
        area.loc.y + area.size.h >= visible.loc.y + visible.size.h - slack,
        area.loc.x <= visible.loc.x + slack,
    ]
}

fn is_cut_band_slice(
    area: Rectangle<i32, Physical>,
    visible: Rectangle<i32, Physical>,
    translucent_solid: bool,
    members: &[usize],
    prepared: &[Prepared],
) -> bool {
    let slack = SIBLING_GLYPH_SLACK;
    if !grown(visible, slack).contains_rect(area) {
        return false;
    }
    let [top, right, bottom, left] = band_edge_flags(area, visible);
    let full_width = area.size.w >= visible.size.w - slack;
    let full_height = area.size.h >= visible.size.h - slack;
    if full_width && full_height {
        return true;
    }
    if translucent_solid {
        if full_width {
            return true;
        }
        let left_inset = area.loc.x - visible.loc.x;
        let right_inset = (visible.loc.x + visible.size.w) - (area.loc.x + area.size.w);
        let trimmed_strip =
            (top || bottom) && (left || right || (left_inset - right_inset).abs() <= slack);
        if trimmed_strip {
            return true;
        }
        let hairline = area.size.h <= BAND_HAIRLINE_MAX_PX || area.size.w <= BAND_HAIRLINE_MAX_PX;
        return hairline && !overlaps_foreground_member(area, members, prepared);
    }
    // Rounded window corner pictures cut from the band touch one horizontal
    // and one vertical edge of the band's visible rectangle.
    (top || bottom) && (left || right)
}

fn is_translucent_band_fill(element: &OutputElement) -> bool {
    if !element.opaque.is_empty() {
        return false;
    }
    match &element.draw {
        Draw::Solid(color) => color[3] * element.alpha < 1.0,
        Draw::Effect { shader, .. } => shader.name == rounded_rect::SHADER.name,
        Draw::Texture(_) => false,
    }
}

fn element_on_backdrop_band(
    element_index: usize,
    element: &OutputElement,
    area: Rectangle<i32, Physical>,
    members: &[usize],
    prepared: &[Prepared],
    elements: &[OutputElement],
) -> bool {
    let translucent_fill = is_translucent_band_fill(element);
    let pictured_band = !translucent_fill && is_pictured_band_layer(element);
    if !translucent_fill && !pictured_band {
        return false;
    }
    members.iter().copied().any(|other| {
        let band = &prepared[other];
        if !is_backdrop_band(band) || element_index >= band.found.index {
            return false;
        }
        let clip = elements[band.found.index].clip;
        band.extents.iter().any(|&extent| {
            let visible = clipped_extent(extent, clip).unwrap_or(extent);
            is_cut_band_slice(area, visible, translucent_fill, members, prepared)
        })
    })
}

fn pane_intervening_clean(
    owner: usize,
    max_behind: usize,
    members: &[usize],
    prepared: &[Prepared],
    elements: &[OutputElement],
) -> bool {
    let Some(needed) = prepared[owner].needed else {
        return false;
    };
    let start = prepared[owner].found.index + 1;
    for (elem_idx, element) in elements.iter().enumerate().take(max_behind).skip(start) {
        if members.iter().any(|&m| prepared[m].found.index == elem_idx) {
            continue;
        }
        let Some(area) = element.area() else {
            continue;
        };
        if area.overlaps(needed)
            && !element_on_sibling(elem_idx, area, owner, members, prepared)
            && !is_member_shadow(elem_idx, element, members, prepared, elements)
            && !element_on_backdrop_band(elem_idx, element, area, members, prepared, elements)
        {
            return false;
        }
    }
    !prepared.iter().enumerate().any(|(other_idx, other)| {
        !members.contains(&other_idx)
            && other.found.index >= start
            && other.found.index < max_behind
            && other.extents.iter().any(|&ext| {
                clipped_extent(ext, elements[other.found.index].clip)
                    .is_some_and(|area| area.overlaps(needed))
            })
    })
}

fn can_coalesce_group(
    members: &[usize],
    prepared: &[Prepared],
    elements: &[OutputElement],
) -> bool {
    let Some(min_index) = members.iter().map(|&m| prepared[m].found.index).min() else {
        return false;
    };
    let Some(max_behind) = members.iter().map(|&m| prepared[m].found.behind).max() else {
        return false;
    };
    if max_behind.saturating_sub(min_index) > MAX_CLUSTER_ELEMENT_SPAN {
        return false;
    }
    members
        .iter()
        .all(|&owner| pane_intervening_clean(owner, max_behind, members, prepared, elements))
}

fn pair_coalesces(
    a: &[usize],
    b: &[usize],
    prepared: &[Prepared],
    elements: &[OutputElement],
    combined: &mut Vec<usize>,
) -> bool {
    combined.clear();
    combined.extend_from_slice(a);
    combined.extend_from_slice(b);
    can_coalesce_group(combined, prepared, elements)
}

fn behind_window_interval_valid(a: &[usize], b: &[usize], prepared: &[Prepared]) -> bool {
    let low = a
        .iter()
        .chain(b)
        .map(|&idx| prepared[idx].raw_behind)
        .max()
        .unwrap_or(0);
    let high = a
        .iter()
        .chain(b)
        .map(|&idx| prepared[idx].found.behind)
        .min()
        .unwrap_or(0);
    low <= high
}

fn best_merge_pair(
    groups: &[(Vec<usize>, Rectangle<i32, Physical>)],
    prepared: &[Prepared],
    elements: &[OutputElement],
    (behind_window, allow_wide): (bool, bool),
    combined: &mut Vec<usize>,
) -> Option<(usize, usize)> {
    let mut best: Option<(usize, usize, i128, i128)> = None;
    for i in 0..groups.len() {
        for j in (i + 1)..groups.len() {
            let (rect_i, rect_j) = (groups[i].1, groups[j].1);
            if (!allow_wide && !efficient_merge(rect_i, rect_j))
                || !shapes_compatible(&groups[i].0, &groups[j].0, prepared)
            {
                continue;
            }
            let merged_px = i128::from(pixels(rect_i.merge(rect_j)));
            let separate_px = i128::from(pixels(rect_i) + pixels(rect_j));
            if best.is_some_and(|(_, _, bm, bs)| merged_px * bs >= bm * separate_px) {
                continue;
            }
            let valid = if behind_window {
                behind_window_interval_valid(&groups[i].0, &groups[j].0, prepared)
            } else {
                pair_coalesces(&groups[i].0, &groups[j].0, prepared, elements, combined)
            };
            if !valid {
                continue;
            }
            best = Some((i, j, merged_px, separate_px));
        }
    }
    best.map(|(i, j, _, _)| (i, j))
}

fn merge_key_chunk(
    chunk: &[usize],
    prepared: &[Prepared],
    elements: &[OutputElement],
    behind_window: bool,
) -> Vec<Vec<usize>> {
    let mut groups: Vec<(Vec<usize>, Rectangle<i32, Physical>)> = chunk
        .iter()
        .filter_map(|&idx| Some((vec![idx], prepared[idx].needed?)))
        .collect();
    let allow_wide = behind_window && groups.len() >= 3;
    let mut combined = Vec::new();
    while let Some((i, j)) = best_merge_pair(
        &groups,
        prepared,
        elements,
        (behind_window, allow_wide),
        &mut combined,
    ) {
        let (other_members, other_rect) = groups.swap_remove(j);
        groups[i].0.extend(other_members);
        groups[i].1 = groups[i].1.merge(other_rect);
    }
    groups.into_iter().map(|(members, _)| members).collect()
}

fn build_cluster(mut members: Vec<Prepared>, panes: &Panes) -> Cluster {
    members.sort_by_key(|member| std::cmp::Reverse(member.found.index));
    let anchor = members
        .iter()
        .filter(|member| panes.surfaces.contains_key(&member.key))
        .max_by_key(|member| {
            (
                pixels(panes.surfaces[&member.key].backdrop.area),
                member.found.index,
            )
        })
        .unwrap_or(&members[0])
        .key;
    let needed = members
        .iter()
        .filter_map(|member| member.needed)
        .reduce(Rectangle::merge);
    let sample_bounds = members
        .iter()
        .filter_map(|member| member.sample_bounds)
        .reduce(Rectangle::merge);
    let optics = members[0].optics;
    let blur = members[0].blur;
    let within = if members.len() > 1 && members[0].found.behind_window {
        None
    } else {
        members[0].found.within
    };
    let app = members[0].found.app;
    let first_stamp = members[0].found.content_stamp;
    let content_stamp = first_stamp.filter(|_| {
        members
            .iter()
            .all(|member| member.found.content_stamp == first_stamp)
    });
    let stretched = members.iter().any(|member| member.found.stretched);
    let min_backdrop = members
        .iter()
        .filter_map(|member| member.found.min_backdrop)
        .reduce(|a, b| Size::from((a.w.max(b.w), a.h.max(b.h))));
    Cluster {
        anchor,
        members,
        needed,
        sample_bounds,
        optics,
        blur,
        within,
        min_backdrop,
        app,
        content_stamp,
        stretched,
    }
}

fn build_clusters(
    prepared: Vec<Prepared>,
    elements: &[OutputElement],
    panes: &Panes,
) -> Vec<Cluster> {
    let mut keyed: Vec<(ClusterKey, Vec<usize>)> = Vec::new();
    let mut index_groups: Vec<Vec<usize>> = Vec::new();
    for (idx, item) in prepared.iter().enumerate() {
        let Some(key) = item.cluster_key else {
            index_groups.push(vec![idx]);
            continue;
        };
        if let Some((_, bucket)) = keyed.iter_mut().find(|(existing, _)| *existing == key) {
            bucket.push(idx);
        } else {
            keyed.push((key, vec![idx]));
        }
    }
    for (key, bucket) in keyed {
        let behind_window = matches!(key.scope, ClusterScope::BehindWindow);
        for chunk in bucket.chunks(MAX_CLUSTER_CANDIDATES) {
            index_groups.extend(merge_key_chunk(chunk, &prepared, elements, behind_window));
        }
    }
    let mut slots: Vec<Option<Prepared>> = prepared.into_iter().map(Some).collect();
    let mut clusters: Vec<Cluster> = index_groups
        .into_iter()
        .filter_map(|group| {
            let members: Vec<Prepared> = group
                .into_iter()
                .filter_map(|idx| slots[idx].take())
                .collect();
            (!members.is_empty()).then(|| build_cluster(members, panes))
        })
        .collect();
    clusters.sort_by_key(|cluster| std::cmp::Reverse(cluster.max_index()));
    clusters
}

fn shift_clusters(clusters: &mut VecDeque<Cluster>, spliced: &[(usize, usize)]) {
    for &(splice_index, added) in spliced {
        for cluster in clusters.iter_mut() {
            for member in &mut cluster.members {
                if member.found.index > splice_index {
                    member.found.index += added;
                }
                if member.found.behind > splice_index {
                    member.found.behind += added;
                }
                if let Some(end) = &mut member.found.behind_end
                    && *end > splice_index
                {
                    *end += added;
                }
            }
        }
    }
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

fn spatial_behind(
    elements: &[OutputElement],
    glass_extents: &[(usize, Rectangle<i32, Physical>)],
    start: usize,
    needed: Rectangle<i32, Physical>,
) -> usize {
    let mut index = start;
    while let Some(element) = elements.get(index) {
        let overlaps_element = element.area().is_some_and(|area| area.overlaps(needed));
        let overlaps_glass = glass_extents
            .iter()
            .any(|&(glass_idx, ext)| glass_idx == index && ext.overlaps(needed));
        if overlaps_element || overlaps_glass {
            break;
        }
        index += 1;
    }
    index
}

fn resolve_behind_window_spatial(prepared: &mut [Prepared], elements: &[OutputElement]) {
    let glass_extents: Vec<(usize, Rectangle<i32, Physical>)> = prepared
        .iter()
        .flat_map(|item| {
            let idx = item.found.index;
            let clip = elements[idx].clip;
            item.extents
                .iter()
                .filter_map(move |&ext| Some((idx, clipped_extent(ext, clip)?)))
        })
        .collect();
    for item in prepared.iter_mut() {
        if !item.found.behind_window || item.found.room.is_some() || item.extents.is_empty() {
            continue;
        }
        let Some(needed) = item.needed else {
            continue;
        };
        let effective = spatial_behind(elements, &glass_extents, item.found.behind, needed);
        item.found.behind = effective;
        item.cluster_key = Some(ClusterKey {
            scope: ClusterScope::BehindWindow,
            frost: item.found.glass.frost,
            bends: item.found.glass.bends,
            app: item.found.app,
        });
    }
}

fn mark_intra_overlaps_behind_window(prepared: &mut [Prepared]) {
    let bw_extents: Vec<(usize, Rectangle<i32, Physical>)> = prepared
        .iter()
        .filter(|item| item.found.behind_window)
        .flat_map(|item| {
            let idx = item.found.index;
            item.extents.iter().copied().map(move |ext| (idx, ext))
        })
        .collect();
    if bw_extents.is_empty() {
        return;
    }
    for item in prepared.iter_mut() {
        let Some(ClusterKey {
            scope:
                ClusterScope::Local {
                    behind_end: Some(end),
                    overlaps_behind_window,
                    ..
                },
            ..
        }) = &mut item.cluster_key
        else {
            continue;
        };
        *overlaps_behind_window = bw_extents.iter().any(|&(bw_idx, bw_ext)| {
            bw_idx > item.found.index
                && bw_idx < *end
                && item.extents.iter().any(|ext| bw_ext.overlaps(*ext))
        });
    }
}

fn prepared_visible_extents(
    item: &Prepared,
    elements: &[OutputElement],
    whole: Rectangle<i32, Physical>,
) -> Vec<Rectangle<i32, Physical>> {
    let clip = elements[item.found.index].clip;
    item.extents
        .iter()
        .filter_map(|&ext| clipped_extent(ext, clip).and_then(|rect| rect.intersection(whole)))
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

fn glaze_all(
    renderer: &mut Renderer,
    (target, whole, scale): (&Target, Rectangle<i32, Physical>, f64),
    mut found: Vec<Found>,
    (clear, optics): ([f32; 4], GlassOptics),
    (loupe_view, output): (Option<View>, Option<&Output>),
    panes: &mut Panes,
    elements: &mut Vec<OutputElement>,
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
    panes.slots.retain(|key, _| active_panes.contains(key));
    panes.let_go_of_spare(now);
    let visible_source = loupe_view.and_then(|view| view.to_source_rect(whole, whole.size));
    let wallpaper_info = output.and_then(|output| wallpaper::painted_info(renderer, output));
    let wallpaper_ctx = output
        .zip(wallpaper_info.as_ref())
        .map(|(output, info)| WallpaperCtx { output, info });

    let mut clusters = VecDeque::from(clusters);
    while let Some(cluster) = clusters.pop_front() {
        let spliced = glaze_cluster(
            renderer,
            (target, whole, now, wallpaper_ctx),
            clear,
            visible_source,
            panes,
            elements,
            &cluster,
        );
        if !spliced.is_empty() {
            shift_clusters(&mut clusters, &spliced);
        }
    }
}

/// Measures what is behind each canvas with a gauge on `output`, among
/// its `elements` before any glass goes in: the canvases to tell, and the
/// lightness to tell each.
pub fn gauge(
    renderer: &mut Renderer,
    output: &Output,
    canvases: &[WlSurface],
    clear: [f32; 4],
    panes: &mut Panes,
    elements: &[OutputElement],
) -> Vec<(WlSurface, u8)> {
    if renderer.device_lost() {
        return Vec::new();
    }
    let Some(size) = output.current_mode().map(|mode| mode.size) else {
        return Vec::new();
    };
    let whole = Rectangle::from_size(output.current_transform().transform_size(size));
    let now = Instant::now();
    let mut seen = Vec::new();
    let mut told = Vec::new();
    for surface in canvases.iter().filter(|surface| surface.is_alive()) {
        let found = with_states(surface, |states| {
            with_canvas(states, |canvas| {
                let placed = canvas.model.gauge.as_ref()?.placed?;
                let floor = elements
                    .iter()
                    .position(|element| element.id == canvas.model.floor)?;
                Some((canvas.model.floor, floor, placed))
            })
            .flatten()
        });
        let Some((key, floor, placed)) = found else {
            continue;
        };
        let Some(area) = placed.to_i32_up().intersection(whole) else {
            continue;
        };
        seen.push(key);
        if panes
            .gauges
            .get(&key)
            .is_none_or(|gauge| gauge.area() != area)
        {
            match Gauge::new(renderer, area, Measure::Light) {
                Ok(gauge) => {
                    panes.gauges.insert(key, gauge);
                }
                Err(error) => {
                    if !error.is_device_lost() {
                        tracing::warn!("cannot measure what is behind a canvas: {error}");
                    }
                    continue;
                }
            }
        }
        let Some(gauge) = panes.gauges.get_mut(&key) else {
            continue;
        };
        if let Some([light, ..]) = gauge.measure(renderer, &elements[floor + 1..], clear, now) {
            told.push((surface.clone(), light));
        }
    }
    panes.gauges.retain(|key, _| seen.contains(key));
    told
}

/// Reads the color along the top of the window each canvas on `output`
/// asks about, among its `elements` before any glass goes in, `rows`
/// telling which rows of which window, if any, a canvas' rectangle in the
/// layout is over: the canvases to tell, and what to tell each.
pub fn tint(
    renderer: &mut Renderer,
    output: &Output,
    canvases: &[WlSurface],
    (clear, elements): ([f32; 4], &[OutputElement]),
    panes: &mut Panes,
    rows: impl Fn(&WlSurface, Rectangle<f64, Logical>) -> Option<Rectangle<f64, Logical>>,
) -> Vec<(WlSurface, Option<[u8; 3]>)> {
    if renderer.device_lost() {
        return Vec::new();
    }
    let Some(size) = output.current_mode().map(|mode| mode.size) else {
        return Vec::new();
    };
    let whole = Rectangle::from_size(output.current_transform().transform_size(size));
    let (scale, origin) = (output.current_scale(), output.current_location().to_f64());
    let now = Instant::now();
    let mut seen = Vec::new();
    let mut told = Vec::new();
    for surface in canvases.iter().filter(|surface| surface.is_alive()) {
        let found = with_states(surface, |states| {
            with_canvas(states, |canvas| {
                let placed = canvas.model.tint.as_ref()?.placed?;
                let floor = elements
                    .iter()
                    .position(|element| element.id == canvas.model.floor)?;
                Some((canvas.model.floor, floor, placed))
            })
            .flatten()
        });
        let Some((key, floor, placed)) = found else {
            continue;
        };
        let at = placed.to_logical(scale);
        let at = Rectangle::new(at.loc + origin, at.size);
        let area = rows(surface, at).and_then(|rows| {
            Rectangle::new(rows.loc - origin, rows.size)
                .to_physical_precise_round(scale)
                .intersection(whole)
        });
        let Some(area) = area else {
            told.push((surface.clone(), None));
            continue;
        };
        seen.push(key);
        if panes
            .tints
            .get(&key)
            .is_none_or(|gauge| gauge.area() != area)
        {
            match Gauge::new(renderer, area, Measure::Tint) {
                Ok(gauge) => {
                    panes.tints.insert(key, gauge);
                }
                Err(error) => {
                    if !error.is_device_lost() {
                        tracing::warn!("cannot read the colour of a window: {error}");
                    }
                    continue;
                }
            }
        }
        let Some(gauge) = panes.tints.get_mut(&key) else {
            continue;
        };
        if let Some(color) = gauge.measure(renderer, &elements[floor + 1..], clear, now) {
            told.push((surface.clone(), Some(color)));
        }
    }
    panes.tints.retain(|key, _| seen.contains(key));
    told
}

fn uniform_element_fill(
    element: &OutputElement,
    area: Rectangle<i32, Physical>,
    needed: Rectangle<i32, Physical>,
) -> Option<[f32; 4]> {
    if !area.contains_rect(needed) || element.hole.is_some_and(|hole| hole.overlaps(needed)) {
        return None;
    }
    if let Draw::Solid(color) = &element.draw {
        return Some(color.map(|c| c * element.alpha));
    }
    let (color, is_square) = meridian_renderer::rounded::uniform_rounded_fill(&element.draw)?;
    let covers = is_square
        || element
            .opaque
            .iter()
            .any(|opaque| opaque.contains_rect(needed));
    covers.then_some(color.map(|c| c * element.alpha))
}

fn composite_over(top: [f32; 4], bottom: [f32; 4]) -> [f32; 4] {
    let inv = (1.0 - top[3]).max(0.0);
    [
        top[0] + bottom[0] * inv,
        top[1] + bottom[1] * inv,
        top[2] + bottom[2] * inv,
        top[3] + bottom[3] * inv,
    ]
}

fn uniform_solid_below(
    below: &[OutputElement],
    needed: Rectangle<i32, Physical>,
    clear: [f32; 4],
) -> Option<[f32; 4]> {
    let mut layers = [[0.0_f32; 4]; MAX_SOLID_LAYERS];
    let mut layer_count = 0usize;
    let mut base = None;
    for element in below {
        let Some(area) = element.area() else {
            continue;
        };
        if !area.overlaps(needed) {
            continue;
        }
        let color = uniform_element_fill(element, area, needed)?;
        if color[3] >= 1.0 {
            base = Some(color);
            break;
        }
        if color[3] <= 0.0 {
            continue;
        }
        if layer_count >= MAX_SOLID_LAYERS {
            return None;
        }
        layers[layer_count] = color;
        layer_count += 1;
    }
    let mut combined = base.or_else(|| (clear[3] >= 1.0).then_some(clear))?;
    for layer in layers[..layer_count].iter().rev() {
        combined = composite_over(*layer, combined);
    }
    Some(combined)
}

fn map_rect(
    rect: Rectangle<i32, Physical>,
    from: Rectangle<i32, Physical>,
    to: Rectangle<i32, Physical>,
) -> Rectangle<i32, Physical> {
    if from.size == to.size {
        return Rectangle::new(rect.loc + (to.loc - from.loc), rect.size);
    }
    let sx = f64::from(to.size.w) / f64::from(from.size.w.max(1));
    let sy = f64::from(to.size.h) / f64::from(from.size.h.max(1));
    let x0 = f64::from(to.loc.x) + f64::from(rect.loc.x - from.loc.x) * sx;
    let y0 = f64::from(to.loc.y) + f64::from(rect.loc.y - from.loc.y) * sy;
    let x1 = f64::from(to.loc.x) + f64::from(rect.loc.x + rect.size.w - from.loc.x) * sx;
    let y1 = f64::from(to.loc.y) + f64::from(rect.loc.y + rect.size.h - from.loc.y) * sy;
    let loc = Point::from((x0.round() as i32, y0.round() as i32));
    let width = (x1.round() as i32 - loc.x).max(1);
    let height = (y1.round() as i32 - loc.y).max(1);
    Rectangle::new(loc, (width, height).into())
}

fn is_glass_shader(name: &str) -> bool {
    name == glass::SHADER.name
        || name == glass_sharp::SHADER.name
        || name == glass_inside::SHADER.name
}

fn hash_sampled_under_glass(sampled: &Sampled<Texture>, hasher: &mut impl Hasher) {
    sampled.image.size().hash(hasher);
    [
        sampled.src.loc.x,
        sampled.src.loc.y,
        sampled.src.size.w,
        sampled.src.size.h,
    ]
    .map(f64::to_bits)
    .hash(hasher);
    if let Some(content) = &sampled.content {
        (Rc::as_ptr(&content.history) as usize).hash(hasher);
        content.count.hash(hasher);
    }
}

fn under_glass_stamp(below: &[OutputElement], area: Rectangle<i32, Physical>) -> Option<u64> {
    let mut hasher = DefaultHasher::new();
    let mut found = false;
    for element in below {
        let Draw::Effect {
            shader,
            params,
            input,
        } = &element.draw
        else {
            continue;
        };
        if !is_glass_shader(shader.name)
            || !element.area().is_some_and(|bounds| bounds.overlaps(area))
        {
            continue;
        }
        found = true;
        element.id.hash(&mut hasher);
        (
            element.geometry.loc.x,
            element.geometry.loc.y,
            element.geometry.size.w,
            element.geometry.size.h,
            element.alpha.to_bits(),
        )
            .hash(&mut hasher);
        params.hash(&mut hasher);
        match input {
            Input::Texture(sampled) => hash_sampled_under_glass(sampled, &mut hasher),
            Input::DualTexture { primary, secondary } => {
                hash_sampled_under_glass(primary, &mut hasher);
                hash_sampled_under_glass(secondary, &mut hasher);
            }
            Input::Space { .. } => {}
        }
    }
    found.then(|| hasher.finish())
}

fn reuse_scaled_intra_window_backdrop(
    glazed: &mut Glazed,
    cluster: &Cluster,
    (cluster_needed, base_within, new_within): (
        Rectangle<i32, Physical>,
        Rectangle<i32, Physical>,
        Rectangle<i32, Physical>,
    ),
    below: &[OutputElement],
) -> bool {
    if !cluster.stretched
        || cluster.content_stamp.is_none()
        || glazed.last_stamp != cluster.content_stamp
        || !glazed.backdrop.is_drawn()
    {
        return false;
    }
    let Some(sample_bounds) = cluster.sample_bounds else {
        return false;
    };
    if under_glass_stamp(below, sample_bounds) != glazed.last_under_glass {
        return false;
    }
    if glazed.backdrop.is_solid() {
        glazed.display_area = Some(cluster_needed);
        return true;
    }
    let mapped_valid = map_rect(glazed.backdrop.valid_area(), base_within, new_within);
    let slack_valid = grown(mapped_valid, SCALED_VALID_SLACK)
        .intersection(new_within)
        .unwrap_or(mapped_valid);
    if !slack_valid.contains_rect(sample_bounds) {
        return false;
    }
    glazed.display_area = Some(map_rect(glazed.backdrop.area, base_within, new_within));
    true
}

fn shift_intra_window_backdrop(
    panes: &mut Panes,
    cluster: &Cluster,
    (cluster_needed, tracked_within): (Rectangle<i32, Physical>, Option<Rectangle<i32, Physical>>),
    fourcc: DrmFourcc,
    below: &[OutputElement],
) -> bool {
    let Some(new_within) = tracked_within else {
        return false;
    };
    let Some(glazed) = panes.surfaces.get_mut(&cluster.anchor) else {
        return false;
    };
    if glazed.backdrop.behind().0.format().fourcc != fourcc as u32 {
        return false;
    }
    let Some(base_within) = glazed.base_within else {
        return false;
    };
    if new_within.size != base_within.size {
        return blur_at_least(
            (glazed.backdrop.halvings, glazed.backdrop.spread),
            cluster.blur,
        ) && reuse_scaled_intra_window_backdrop(
            glazed,
            cluster,
            (cluster_needed, base_within, new_within),
            below,
        );
    }
    if (glazed.backdrop.halvings, glazed.backdrop.spread) != cluster.blur
        || glazed.backdrop.is_solid()
    {
        return false;
    }
    let delta = new_within.loc - base_within.loc;
    if delta != Point::default() {
        glazed.backdrop.shift_by(delta);
        glazed.base_within = Some(new_within);
    }
    glazed.display_area = None;
    let under_bounds = cluster.sample_bounds.unwrap_or(cluster_needed);
    cluster.content_stamp.is_some()
        && glazed.last_stamp == cluster.content_stamp
        && glazed.backdrop.is_drawn()
        && glazed.last_below_len == below.len()
        && under_glass_stamp(below, under_bounds) == glazed.last_under_glass
        && glazed.backdrop.valid_area().contains_rect(cluster_needed)
}

fn cluster_update_within(
    cluster_needed: Rectangle<i32, Physical>,
    whole: Rectangle<i32, Physical>,
    backdrop_area: Rectangle<i32, Physical>,
    intra_window: bool,
) -> Rectangle<i32, Physical> {
    if !intra_window {
        return cluster_needed;
    }
    let slack = INTRA_WINDOW_JITTER_SLACK;
    Rectangle::new(
        (cluster_needed.loc.x - slack, cluster_needed.loc.y - slack).into(),
        (
            cluster_needed.size.w + 2 * slack,
            cluster_needed.size.h + 2 * slack,
        )
            .into(),
    )
    .intersection(whole)
    .and_then(|rect| rect.intersection(backdrop_area))
    .unwrap_or(cluster_needed)
}

fn prepare_cluster_backdrop(
    renderer: &mut Renderer,
    panes: &mut Panes,
    cluster: &Cluster,
    (cluster_needed, whole, output_whole): (
        Rectangle<i32, Physical>,
        Rectangle<i32, Physical>,
        Rectangle<i32, Physical>,
    ),
    below: &[OutputElement],
    (clear, fourcc, intra_window, now): ([f32; 4], DrmFourcc, bool, Instant),
) -> bool {
    let tracked_within = intra_window.then_some(cluster.within).flatten();
    let solid_clear = if intra_window { [0.0; 4] } else { clear };
    if fourcc == DrmFourcc::Abgr8888
        && let Some(solid_color) = uniform_solid_below(below, cluster_needed, solid_clear)
    {
        let stamp = intra_window.then_some(cluster.content_stamp).flatten();
        return log_glass_err(
            panes.fit_solid(
                renderer,
                cluster.anchor,
                (cluster_needed, tracked_within),
                (cluster.blur, fourcc),
                (solid_color, stamp),
            ),
            "cannot draw solid glass",
        );
    }
    if shift_intra_window_backdrop(
        panes,
        cluster,
        (cluster_needed, tracked_within),
        fourcc,
        below,
    ) {
        return true;
    }
    let fit = FitContext {
        needed: cluster_needed,
        whole,
        move_bounds: output_whole,
        blur: cluster.blur,
        fourcc,
        allow_oversize: cluster.app,
        intra_window,
        stretched: cluster.stretched,
        last_within: tracked_within,
        min_backdrop: cluster.min_backdrop,
        now,
    };
    if !log_glass_err(
        panes.fit_in(renderer, cluster.anchor, fit),
        "cannot draw glass",
    ) {
        return false;
    }
    let Some(glazed) = panes.surfaces.get_mut(&cluster.anchor) else {
        return false;
    };
    let oversized = !whole.contains_rect(glazed.backdrop.area);
    let update_clear = if intra_window || oversized {
        [0.0; 4]
    } else {
        clear
    };
    let update_within =
        cluster_update_within(cluster_needed, whole, glazed.backdrop.area, intra_window);
    let ok = log_glass_err(
        glazed
            .backdrop
            .update(renderer, below, update_within, update_clear)
            .map(|_| ()),
        "cannot blur what is behind glass",
    );
    if ok {
        let under_bounds = cluster.sample_bounds.unwrap_or(cluster_needed);
        glazed.last_stamp = intra_window.then_some(cluster.content_stamp).flatten();
        glazed.last_below_len = below.len();
        glazed.last_under_glass = intra_window
            .then(|| under_glass_stamp(below, under_bounds))
            .flatten();
    }
    ok
}

fn log_glass_err(result: Result<(), VulkanError>, context: &str) -> bool {
    match result {
        Ok(()) => true,
        Err(error) => {
            if !error.is_device_lost() {
                tracing::warn!("{context}: {error}");
            }
            false
        }
    }
}

fn is_whole_wallpaper_draw(draw: &Draw<Texture>, texture: &Texture) -> bool {
    let sampled = match draw {
        Draw::Texture(sampled) => sampled,
        Draw::Effect {
            shader,
            input: Input::Texture(sampled),
            ..
        } if shader.name == rounded_texture::SHADER.name => sampled,
        _ => return false,
    };
    let (w, h) = texture.size();
    let whole = Rectangle::from_size((f64::from(w), f64::from(h)).into());
    sampled.image.same(texture) && sampled.transform == Transform::Normal && sampled.src == whole
}

fn is_transparent_noop(element: &OutputElement) -> bool {
    element.alpha <= 0.0
        || matches!(element.draw, Draw::Solid([_, _, _, a]) if a * element.alpha <= 0.0)
}

fn wallpaper_scale_blur(
    geometry: Rectangle<i32, Physical>,
    tex_size: (u32, u32),
    (halvings, spread): (u32, f32),
) -> Option<(u32, f32)> {
    if halvings == 0
        || spread <= 0.0
        || geometry.size.w <= 0
        || geometry.size.h <= 0
        || tex_size.0 == 0
        || tex_size.1 == 0
    {
        return None;
    }
    let sx = f64::from(geometry.size.w) / f64::from(tex_size.0);
    let sy = f64::from(geometry.size.h) / f64::from(tex_size.1);
    if (sx - sy).abs() > sx.max(sy) * 0.05 {
        return None;
    }
    let scale = (sx * sy).sqrt();
    let eff = f64::from(halvings) + f64::from(spread).log2();
    let mut wp_eff = eff - scale.log2();
    if !wp_eff.is_finite() {
        return None;
    }
    if (wp_eff - wp_eff.round()).abs() < 1e-4 {
        wp_eff = wp_eff.round();
    }
    if wp_eff <= 1.0 || wp_eff > 16.0 {
        return None;
    }
    let whole = wp_eff.ceil();
    Some((whole as u32, 2f64.powf(wp_eff - whole) as f32))
}

fn wallpaper_covers_members(element: &OutputElement, cluster: &Cluster) -> bool {
    if element.alpha < 1.0 || element.opaque.is_empty() {
        return false;
    }
    cluster.members.iter().all(|member| {
        let Some(needed) = member.needed else {
            return true;
        };
        !element.hole.is_some_and(|hole| hole.overlaps(needed))
            && Rectangle::subtract_rects_many([needed], element.opaque.iter().copied()).is_empty()
    })
}

fn wallpaper_only_below(
    below: &[OutputElement],
    cluster: &Cluster,
    info: &wallpaper::PaintedInfo,
) -> Option<(Rectangle<i32, Physical>, (u32, f32))> {
    if info.fading || cluster.blur.0 == 0 {
        return None;
    }
    let tex_size = info.texture.size();
    for element in below {
        if is_transparent_noop(element) {
            continue;
        }
        let Some(area) = element.area() else {
            continue;
        };
        let overlaps = cluster
            .members
            .iter()
            .filter_map(|member| member.needed)
            .any(|needed| area.overlaps(needed));
        if !overlaps {
            continue;
        }
        let is_wp = (element.id == info.desktop || info.cards.contains(&element.id))
            && is_whole_wallpaper_draw(&element.draw, &info.texture);
        if !is_wp || !wallpaper_covers_members(element, cluster) {
            return None;
        }
        let blur = wallpaper_scale_blur(element.geometry, tex_size, cluster.blur)?;
        return Some((element.geometry, blur));
    }
    None
}

#[derive(Clone, Copy)]
struct WallpaperCtx<'a> {
    output: &'a Output,
    info: &'a wallpaper::PaintedInfo,
}

struct WallpaperBackdrop {
    sampled: wallpaper::BlurredWallpaper,
    area: Rectangle<i32, Physical>,
    blur: (u32, f32),
}

fn try_wallpaper_backdrop(
    renderer: &mut Renderer,
    wallpaper_ctx: Option<WallpaperCtx<'_>>,
    panes: &mut Panes,
    cluster: &Cluster,
    below: &[OutputElement],
    (target, intra_window, now): (&Target, bool, Instant),
) -> Option<WallpaperBackdrop> {
    if intra_window || *target != Target::SDR {
        return None;
    }
    let WallpaperCtx { output, info } = wallpaper_ctx?;
    let (area, blur) = wallpaper_only_below(below, cluster, info)?;
    let sampled = match wallpaper::sample_blur(renderer, output, blur, now) {
        Ok(Some(sampled)) => sampled,
        Ok(None) => return None,
        Err(error) => {
            if !error.is_device_lost() {
                tracing::warn!("cannot blur wallpaper pyramid: {error}");
            }
            return None;
        }
    };
    if let Some(stale) = panes.surfaces.remove(&cluster.anchor) {
        panes.keep(stale.backdrop, now);
    }
    Some(WallpaperBackdrop {
        sampled,
        area,
        blur,
    })
}

fn emit_cluster_members(
    renderer: &mut Renderer,
    view: &BackdropView<'_>,
    slots: &mut HashMap<Id, PaneSlots>,
    cluster: &Cluster,
    visible_source: Option<Rectangle<i32, Physical>>,
    ctx: (
        &Target,
        Rectangle<i32, Physical>,
        [f32; 4],
        Optics,
        bool,
        bool,
        bool,
    ),
    elements: &mut Vec<OutputElement>,
) -> Vec<(usize, usize)> {
    cluster
        .members
        .iter()
        .filter(|member| {
            visible_source
                .is_none_or(|visible| member.needed.is_some_and(|needed| needed.overlaps(visible)))
        })
        .filter_map(|member| {
            let added = emit_cluster_member(renderer, view, slots, member, ctx, elements);
            (added > 0).then_some((member.found.index, added))
        })
        .collect()
}

fn glaze_cluster(
    renderer: &mut Renderer,
    (target, output_whole, now, wallpaper_ctx): (
        &Target,
        Rectangle<i32, Physical>,
        Instant,
        Option<WallpaperCtx<'_>>,
    ),
    clear: [f32; 4],
    visible_source: Option<Rectangle<i32, Physical>>,
    panes: &mut Panes,
    elements: &mut Vec<OutputElement>,
    cluster: &Cluster,
) -> Vec<(usize, usize)> {
    let Some(cluster_needed) = cluster.needed else {
        return Vec::new();
    };
    let hidden = !cluster_needed.overlaps(output_whole)
        || visible_source.is_some_and(|visible| !cluster_needed.overlaps(visible));
    if hidden || renderer.device_lost() {
        return Vec::new();
    }
    let behind_window = cluster.members[0].found.behind_window;
    let cluster_behind = if behind_window {
        cluster.members.iter().map(|m| m.found.behind).min()
    } else {
        cluster.members.iter().map(|m| m.found.behind).max()
    };
    let Some(cluster_behind) = cluster_behind else {
        return Vec::new();
    };
    let behind_end = cluster.members[0].found.behind_end;
    let intra_window = behind_end.is_some();
    let whole = effective_whole(cluster.within, output_whole, intra_window);
    let below = behind_end.map_or(&elements[cluster_behind..], |end| {
        &elements[cluster_behind..end]
    });
    let single_member = cluster.members.len() == 1;
    if let Some(wp) = try_wallpaper_backdrop(
        renderer,
        wallpaper_ctx,
        panes,
        cluster,
        below,
        (target, intra_window, now),
    ) {
        let view = wallpaper_view(&wp.sampled, wp.area, wp.blur);
        let ctx = (
            target,
            whole,
            clear,
            cluster.optics,
            visible_source.is_some(),
            single_member,
            false,
        );
        return emit_cluster_members(
            renderer,
            &view,
            &mut panes.slots,
            cluster,
            visible_source,
            ctx,
            elements,
        );
    }
    if !prepare_cluster_backdrop(
        renderer,
        panes,
        cluster,
        (cluster_needed, whole, output_whole),
        below,
        (clear, backdrop_fourcc(target), intra_window, now),
    ) {
        return Vec::new();
    }
    let Some(glazed) = panes.surfaces.get(&cluster.anchor) else {
        return Vec::new();
    };
    let view = glazed.view();
    let oversized = !whole.contains_rect(view.area);
    let ctx = (
        target,
        whole,
        clear,
        cluster.optics,
        visible_source.is_some(),
        single_member,
        oversized,
    );
    emit_cluster_members(
        renderer,
        &view,
        &mut panes.slots,
        cluster,
        visible_source,
        ctx,
        elements,
    )
}

fn emit_cluster_member(
    renderer: &mut Renderer,
    view: &BackdropView<'_>,
    all_slots: &mut HashMap<Id, PaneSlots>,
    member: &Prepared,
    (target, whole, clear, optics, magnified, single_member, oversized): (
        &Target,
        Rectangle<i32, Physical>,
        [f32; 4],
        Optics,
        bool,
        bool,
        bool,
    ),
    elements: &mut Vec<OutputElement>,
) -> usize {
    let index = member.found.index;
    let clip = elements[index].clip;
    let slots = all_slots.entry(member.key).or_default();
    let count = member.found.placed.len();
    slots.ids.resize_with(count.max(slots.ids.len()), Id::new);
    slots
        .insides
        .resize_with(count.max(slots.insides.len()), Id::new);
    slots
        .behinds
        .resize_with(count.max(slots.behinds.len()), Id::new);
    let rimmed = member.found.glass.bends
        && (member.found.glass.contrast != Contrast::None || member.found.glass.frost == 0);
    let window_clip = WindowClip {
        clip: member.found.clip,
        normalize_alpha: member.found.behind_end.is_some() || oversized,
    };
    let can_cull_behind = single_member
        && !oversized
        && count == 1
        && member.found.behind == index + 1
        && member.found.behind_end.is_none()
        && clear[3] >= 1.0
        && *target == Target::SDR;
    let built = build_glazed_elements(
        renderer,
        view,
        slots,
        &member.found.placed,
        &member.found.glass,
        (optics, member.refraction, rimmed),
        window_clip,
        (target, whole, magnified),
        can_cull_behind,
    );
    let pane_els: Vec<OutputElement> = built
        .into_iter()
        .map(|element| match clip {
            Some(clip) => element.clipped(clip),
            None => element,
        })
        .collect();
    let added = pane_els.len();
    elements.splice(index + 1..=index, pane_els);
    added
}

#[expect(
    clippy::too_many_arguments,
    reason = "selects baked or live shader glass elements for one surface"
)]
fn build_glazed_elements(
    renderer: &mut Renderer,
    view: &BackdropView<'_>,
    slots: &mut PaneSlots,
    placed: &[Placed],
    glass: &Glass,
    (optics, refraction, rimmed): (Optics, f32, bool),
    window_clip: WindowClip,
    (target, whole, magnified): (&Target, Rectangle<i32, Physical>, bool),
    can_cull_behind: bool,
) -> Vec<OutputElement> {
    if magnified
        && let Some(baked) = baked_pane_elements(
            renderer,
            view,
            slots,
            placed,
            glass,
            (optics, refraction, rimmed),
            window_clip,
            (target, whole),
        )
    {
        return baked;
    }
    if !magnified {
        slots.baked.clear();
    }
    pane_elements(
        view,
        slots,
        placed,
        glass,
        (optics, refraction),
        window_clip,
        (target, can_cull_behind),
    )
}

fn backdrop_fourcc(target: &Target) -> DrmFourcc {
    if *target == Target::SDR {
        DrmFourcc::Abgr8888
    } else {
        DrmFourcc::Abgr16161616f
    }
}

/// Outward pixels beyond `shape.extent()` sampled by `glass.frag` on `[top, right, bottom, left]`.
fn outward_sample(shape: &Placed, refraction: f32, bend: Bend) -> [i32; 4] {
    let (bezel, bend_px) = shape.bevel(refraction, bend);
    if bend_px <= 0.0 || bezel <= 0.0 {
        return [0; 4];
    }
    let extra = match bend {
        Bend::Outward => shape.bend_reach(refraction, bend),
        // Inward bevel rays fold back into the pane; only edge spill (4 logical px)
        // plus bilinear and 4-tap supersampling footprint reach outside.
        Bend::Inward => (4.0 * shape.scale.max(1.0)).ceil() as i32 + 2,
    };
    shape
        .runs_on()
        .map(|runs_on| if runs_on { 0 } else { extra })
}

fn needed_area_clipped(
    placed: &[Placed],
    clip: Option<Rectangle<i32, Physical>>,
    room: Option<Rectangle<i32, Physical>>,
    blur_reach: i32,
    (refraction, bend): (f32, Bend),
    whole: Rectangle<i32, Physical>,
) -> Option<Rectangle<i32, Physical>> {
    let mut max_outward = 0;
    let mut merged: Option<Rectangle<i32, Physical>> = None;
    for shape in placed {
        let [top, right, bottom, left] = outward_sample(shape, refraction, bend);
        max_outward = max_outward.max(top).max(right).max(bottom).max(left);
        let Some(ext) = clipped_extent(shape.extent().to_i32_up(), clip) else {
            continue;
        };
        let rect = Rectangle::new(
            (ext.loc.x - left - blur_reach, ext.loc.y - top - blur_reach).into(),
            (
                ext.size.w + left + right + 2 * blur_reach,
                ext.size.h + top + bottom + 2 * blur_reach,
            )
                .into(),
        );
        merged = Some(merged.map_or(rect, |acc| acc.merge(rect)));
    }
    if let Some(room) = room {
        let rect = grown(room, blur_reach + max_outward);
        merged = Some(merged.map_or(rect, |acc| acc.merge(rect)));
    }
    merged?.intersection(whole)
}

fn sharp_backdrop(view: &BackdropView<'_>, frost: u32) -> Option<(Texture, Rc<History>)> {
    (!view.is_solid && frost > 0).then(|| (view.behind.0.clone(), view.behind.1.clone()))
}

#[expect(
    clippy::too_many_arguments,
    reason = "constructs one Pane with backdrop, optics, and optional window clip"
)]
fn build_pane(
    view: &BackdropView<'_>,
    (id, inside_id): (Id, Id),
    shape: Placed,
    glass: &Glass,
    (optics, refraction, rimmed): (Optics, f32, bool),
    window_clip: WindowClip,
    white: f32,
    behind: Option<(Id, Texture, Rc<History>)>,
) -> Pane {
    Pane {
        id,
        inside_id,
        blur: view.blur.clone(),
        history: view.blur_history.clone(),
        area: view.area,
        shape,
        contrast: glass.contrast,
        clarity: optics.clarity as f32,
        refraction,
        bend: optics.bend,
        white,
        rimmed,
        lens: glass.frost == 0,
        clip: window_clip.clip,
        normalize_alpha: window_clip.normalize_alpha,
        behind,
    }
}

fn pane_elements(
    view: &BackdropView<'_>,
    slots: &PaneSlots,
    placed: &[Placed],
    glass: &Glass,
    (optics, refraction): (Optics, f32),
    window_clip: WindowClip,
    (target, can_cull_behind): (&Target, bool),
) -> Vec<OutputElement> {
    let rimmed = glass.bends && (glass.contrast != Contrast::None || glass.frost == 0);
    placed
        .iter()
        .zip(slots.ids.iter().zip(&slots.insides).zip(&slots.behinds))
        .rev()
        .flat_map(|(shape, ((id, inside_id), behind_id))| {
            let sharp_behind = (can_cull_behind && shape.opacity > 0.0 && shape.opacity < 1.0)
                .then(|| (*behind_id, view.behind.0.clone(), view.behind.1.clone()));
            build_pane(
                view,
                (*id, *inside_id),
                *shape,
                glass,
                (optics, refraction, rimmed),
                window_clip,
                target.white(),
                sharp_behind,
            )
            .elements_for_sharp(target, sharp_backdrop(view, glass.frost))
        })
        .collect()
}

/// Bakes each glass shape at 1x resolution into a cached texture so magnified
/// views sample a plain texture instead of running the refraction shader per
/// magnified screen fragment.
#[expect(
    clippy::too_many_arguments,
    reason = "bakes magnified 1x glass textures for a pane using its shared backdrop and slots"
)]
fn baked_pane_elements(
    renderer: &mut Renderer,
    view: &BackdropView<'_>,
    slots: &mut PaneSlots,
    placed: &[Placed],
    glass: &Glass,
    (optics, refraction, rimmed): (Optics, f32, bool),
    window_clip: WindowClip,
    (target, whole): (&Target, Rectangle<i32, Physical>),
) -> Option<Vec<OutputElement>> {
    let fourcc = backdrop_fourcc(target);
    let blur_count = view.blur_count;
    let behind_count = view.behind.1.count();
    let backdrop_area = view.area;
    let simple_corners = renderer.simple_corners;
    slots.baked.resize_with(placed.len(), || None);
    let mut elements = Vec::with_capacity(placed.len());
    for (slot_idx, shape) in placed.iter().enumerate().rev() {
        let Some(area) = (shape.opacity > 0.0)
            .then(|| shape.extent().to_i32_up().intersection(whole))
            .flatten()
        else {
            slots.baked[slot_idx] = None;
            continue;
        };
        let key = BakeKey::of(
            area,
            (view.id, backdrop_area, blur_count, behind_count),
            fourcc,
            shape,
            glass,
            (optics, refraction, rimmed),
            window_clip,
            target,
            simple_corners,
        );
        if slots.baked[slot_idx]
            .as_ref()
            .is_none_or(|cached| cached.key != key)
            && let Err(error) = bake_pane_slot(
                renderer,
                view,
                slots,
                slot_idx,
                key,
                shape,
                glass,
                (optics, refraction, rimmed),
                window_clip,
                (target, fourcc),
            )
        {
            if !error.is_device_lost() {
                tracing::warn!("cannot cache magnified glass pane: {error}");
            }
            slots.baked[slot_idx] = None;
            return None;
        }
        if let Some(baked) = &slots.baked[slot_idx] {
            elements.push(baked_element(slots.ids[slot_idx], baked));
        }
    }
    Some(elements)
}

#[expect(
    clippy::too_many_arguments,
    reason = "bakes one 1x glass pane into its cached texture slot"
)]
fn bake_pane_slot(
    renderer: &mut Renderer,
    view: &BackdropView<'_>,
    slots: &mut PaneSlots,
    slot_idx: usize,
    key: BakeKey,
    shape: &Placed,
    glass: &Glass,
    (optics, refraction, rimmed): (Optics, f32, bool),
    window_clip: WindowClip,
    (target, fourcc): (&Target, DrmFourcc),
) -> Result<(), VulkanError> {
    let area = key.area;
    let raw = build_pane(
        view,
        (slots.ids[slot_idx], slots.insides[slot_idx]),
        *shape,
        glass,
        (optics, refraction, rimmed),
        window_clip,
        target.white(),
        None,
    )
    .elements_for_sharp(target, sharp_backdrop(view, glass.frost));
    let opaque: Vec<Rectangle<i32, Physical>> = if shape.opacity >= 1.0 {
        raw.iter()
            .flat_map(|element| element.opaque.iter().copied())
            .filter_map(|rect| rect.intersection(area))
            .collect()
    } else {
        Vec::new()
    };
    let offset = Point::from((-area.loc.x, -area.loc.y));
    let shifted: Vec<OutputElement> = raw
        .into_iter()
        .map(|element| element.clipped(area).moved(offset))
        .collect();
    let wanted_size = (area.size.w.cast_unsigned(), area.size.h.cast_unsigned());
    let reused = slots.baked[slot_idx].take().filter(|cached| {
        cached.texture.size() == wanted_size && cached.texture.format().fourcc == fourcc as u32
    });
    let (texture, history) = match reused {
        Some(cached) => (cached.texture, cached.history),
        None => (
            renderer::texture_of(renderer, "baked glass", fourcc, (area.size.w, area.size.h))?,
            Rc::new(History::default()),
        ),
    };
    scene::record_into(
        renderer,
        &texture,
        shifted,
        area.size,
        Transform::Normal,
        [0.0; 4],
    )?;
    history.changed(vec![Rectangle::from_size(
        (area.size.w, area.size.h).into(),
    )]);
    slots.baked[slot_idx] = Some(BakedPane {
        key,
        texture,
        history,
        opaque,
    });
    Ok(())
}

fn baked_element(id: Id, baked: &BakedPane) -> OutputElement {
    let (width, height) = baked.texture.size();
    let mut element = OutputElement::new(
        id,
        baked.key.area,
        Draw::Texture(Sampled {
            image: baked.texture.clone(),
            src: Rectangle::from_size((f64::from(width), f64::from(height)).into()),
            transform: Transform::Normal,
            content: Some(Content::of(&baked.history)),
        }),
    );
    element.opaque.clone_from(&baked.opaque);
    element
}

fn element_index_map(elements: &[OutputElement]) -> HashMap<Id, usize> {
    let mut map =
        HashMap::with_capacity_and_hasher(elements.len(), foldhash::fast::RandomState::default());
    for (index, element) in elements.iter().enumerate() {
        map.entry(element.id).or_insert(index);
    }
    map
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
    place(
        index,
        &elements[index],
        glass,
        Point::default(),
        view.dst.to_f64(),
    )
}

fn is_app_canvas(surface: &WlSurface, has_window: bool) -> bool {
    if has_window {
        return true;
    }
    let mut current = Some(surface.clone());
    for _ in 0..64 {
        let Some(popup) = current.as_ref().and_then(crate::xdg::popup_of) else {
            break;
        };
        current = popup.parent();
    }
    current.is_some_and(|root| crate::xdg::toplevel_of(&root).is_some())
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
    let app = is_app_canvas(surface, has_window);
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
                    let behind = if pane.behind_window {
                        floor.map_or(index + 1, |floor| floor + 1)
                    } else {
                        index + 1
                    };
                    let behind_end = (!pane.behind_window && canvas.model.window.is_some())
                        .then_some(content_floor)
                        .flatten()
                        .filter(|&end| end > behind);
                    Some(Found {
                        index,
                        behind,
                        behind_end,
                        behind_window: pane.behind_window,
                        glass: Glass {
                            shapes: Vec::new(),
                            contrast: pane.contrast,
                            frost: pane.frost,
                            bends: true,
                        },
                        placed: vec![Placed {
                            opacity: pane.placed.opacity * elements[index].alpha,
                            ..pane.placed
                        }],
                        room: None,
                        min_backdrop: None,
                        within,
                        clip: pane.clip,
                        app,
                        content_stamp: canvas.model.content_stamp,
                        stretched: canvas.model.stretched,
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
        behind_end: None,
        behind_window: false,
        glass,
        placed,
        room: None,
        within: None,
        clip: None,
        app: false,
        content_stamp: None,
        stretched: false,
        min_backdrop: None,
    })
}

/// Encodes a linear `blurred` wallpaper texture into an 8-bit texture for
/// what shows behind the overview's cards.
///
/// # Errors
/// When the GPU refuses a texture or a pass.
pub fn frosted_from_texture(
    renderer: &mut Renderer,
    blurred: &Texture,
) -> Result<Texture, VulkanError> {
    let (width, height) = blurred.size();
    let encoded = renderer::texture(
        renderer,
        "frosted wallpaper",
        (width.max(1).cast_signed(), height.max(1).cast_signed()),
    )?;
    encode(renderer, blurred, &encoded)?;
    Ok(encoded)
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
mod tests;
