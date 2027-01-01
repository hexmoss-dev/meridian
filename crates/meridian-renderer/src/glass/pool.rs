//! Shared glass backdrop reuse pool, 1x1 solid texture cache, and phase-locked
//! backdrop placement helpers.

use std::time::{Duration, Instant};

use drm_fourcc::DrmFourcc;
use foldhash::HashMap;
use meridian_vulkan::{Renderer, Texture, VulkanError};

use super::{backdrop::Backdrop, blur_unit, cluster::pixels};
use crate::{
    OutputElement,
    geometry::{Physical, Rectangle, Size, Transform},
    gpu,
    scene::{self, Draw, Id},
};

/// How long an unused spare backdrop stays pooled before eviction.
pub const SPARE_FOR: Duration = Duration::from_secs(30);
/// Grace period before an oversized active backdrop shrinks back down.
pub const SHRINK_AFTER: Duration = Duration::from_secs(5);
/// Maximum spare full-size backdrops retained across transient closes and
/// cluster splits/merges before evicting oldest entries.
pub const MAX_SPARE_BACKDROPS: usize = 6;
/// Total pixel budget across spare backdrops before evicting oldest entries.
pub const MAX_SPARE_PIXELS: i64 = 3_000_000;
/// Maximum cached 1x1 textures held for the uniform-solid glass fast path.
pub const MAX_SOLID_CACHE: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct SolidKey {
    color: [u32; 4],
    fourcc: u32,
    linear: bool,
}

/// Cache of 1x1 solid-color textures for the uniform-solid glass fast path.
#[derive(Debug, Default)]
pub struct SolidCache {
    entries: HashMap<SolidKey, Texture>,
}

impl SolidCache {
    /// Returns a cached 1x1 texture for `(color, fourcc, linear)`, creating and
    /// filling it on demand.
    ///
    /// # Errors
    /// When the GPU cannot allocate or record the 1x1 texture.
    pub fn texture(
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
        if let Some(texture) = self.entries.get(&key)
            && texture.on(renderer.device())
        {
            return Ok(texture.clone());
        }
        if self.entries.len() >= MAX_SOLID_CACHE {
            self.entries.clear();
        }
        let fill = if linear { srgb_to_light(color) } else { color };
        let texture = gpu::texture_of(renderer, "solid glass", fourcc, (1, 1))?;
        let rect = Rectangle::from_size((1, 1).into());
        scene::record_into(
            renderer,
            &texture,
            vec![OutputElement::new(Id::new(), rect, Draw::Solid(fill))],
            Size::from((1, 1)),
            Transform::Normal,
            [0.0; 4],
        )?;
        self.entries.insert(key, texture.clone());
        Ok(texture)
    }

    /// Drops every cached 1x1 solid texture.
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Whether every cached texture belongs to `renderer`'s current Vulkan
    /// device.
    pub fn all_on(&self, renderer: &Renderer) -> bool {
        let device = renderer.device();
        self.entries.values().all(|texture| texture.on(device))
    }
}

/// Converts a premultiplied sRGB color into premultiplied linear light using
/// the glass shader's gamma 2.2 transfer curve.
pub fn srgb_to_light([r, g, b, a]: [f32; 4]) -> [f32; 4] {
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

/// Places a span of width `wanted` covering `[start, start + length]` inside
/// `[low, low + room]`, phase-locked to `unit` when room permits.
pub fn moved_axis(
    start: i32,
    length: i32,
    wanted: i32,
    low: i32,
    room: i32,
    unit: i32,
) -> Option<i32> {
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

/// Repositions a backdrop of `size` to cover `needed` within `whole`, aligned
/// to the blur tier's texel grid.
pub fn moved_over(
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
    let unit = blur_unit(blur.0, blur.1).max(1);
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

/// Stores a retired non-solid `backdrop` in `spare`, evicting the oldest
/// entries while exceeding [`MAX_SPARE_BACKDROPS`] or [`MAX_SPARE_PIXELS`].
pub fn keep_spare(spare: &mut Vec<(Backdrop, Instant)>, backdrop: Backdrop, now: Instant) {
    if backdrop.is_solid() {
        return;
    }
    spare.push((backdrop, now));
    let mut total: i64 = spare.iter().map(|(b, _)| pixels(b.area)).sum();
    while spare.len() > MAX_SPARE_BACKDROPS || total > MAX_SPARE_PIXELS {
        let Some((drop_idx, _)) = spare
            .iter()
            .enumerate()
            .min_by_key(|(_, (b, since))| (*since, pixels(b.area)))
        else {
            break;
        };
        let (removed, _) = spare.swap_remove(drop_idx);
        total -= pixels(removed.area);
    }
}

/// Lookup criteria for reclaiming a pooled spare [`Backdrop`].
#[derive(Debug, Clone, Copy)]
pub struct SpareQuery {
    pub needed: Rectangle<i32, Physical>,
    pub whole: Rectangle<i32, Physical>,
    pub move_bounds: Rectangle<i32, Physical>,
    pub blur: (u32, f32),
    pub fourcc: DrmFourcc,
    pub allow_oversize: bool,
}

fn matches_spare(backdrop: &Backdrop, query: &SpareQuery) -> bool {
    backdrop.can_serve_blur(query.blur)
        && backdrop.behind().0.format().fourcc == query.fourcc as u32
}

fn exact_spare_index(
    spare: &[(Backdrop, Instant)],
    query: &SpareQuery,
    max_pixels: i64,
) -> Option<usize> {
    spare
        .iter()
        .enumerate()
        .filter(|(_, (candidate, _))| {
            matches_spare(candidate, query)
                && candidate.area.contains_rect(query.needed)
                && (query.whole.contains_rect(candidate.area) || query.allow_oversize)
                && pixels(candidate.area) <= max_pixels
        })
        .min_by_key(|(_, (candidate, _))| pixels(candidate.area))
        .map(|(idx, _)| idx)
}

fn movable_spare_match(
    spare: &[(Backdrop, Instant)],
    query: &SpareQuery,
    max_pixels: i64,
) -> Option<(usize, Rectangle<i32, Physical>)> {
    spare
        .iter()
        .enumerate()
        .filter_map(|(idx, (candidate, _))| {
            if !matches_spare(candidate, query)
                || candidate.area.size.w < query.needed.size.w
                || candidate.area.size.h < query.needed.size.h
                || pixels(candidate.area) > max_pixels
            {
                return None;
            }
            let area = moved_over(candidate.area.size, query.needed, query.whole, query.blur)
                .or_else(|| {
                    query.allow_oversize.then(|| {
                        moved_over(
                            candidate.area.size,
                            query.needed,
                            query.move_bounds,
                            query.blur,
                        )
                        .unwrap_or_else(|| Rectangle::new(query.needed.loc, candidate.area.size))
                    })
                })?;
            Some((idx, pixels(candidate.area), area))
        })
        .min_by_key(|&(_, px, _)| px)
        .map(|(idx, _, area)| (idx, area))
}

/// Reclaims the smallest compatible [`Backdrop`] from `spare` (moving it to
/// cover `query.needed` when necessary).
pub fn take_spare(spare: &mut Vec<(Backdrop, Instant)>, query: SpareQuery) -> Option<Backdrop> {
    let max_ratio = if query.allow_oversize { 4 } else { 2 };
    let max_pixels = max_ratio * pixels(query.needed).max(1);
    if let Some(idx) = exact_spare_index(spare, &query, max_pixels) {
        return Some(spare.swap_remove(idx).0);
    }
    let (idx, area) = movable_spare_match(spare, &query, max_pixels)?;
    let mut backdrop = spare.swap_remove(idx).0;
    backdrop.move_to(area);
    Some(backdrop)
}

#[cfg(test)]
mod tests;
