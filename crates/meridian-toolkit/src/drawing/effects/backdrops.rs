//! Frosted backdrop storage for a self-drawn canvas: active cluster backdrops,
//! 1x1 uniform-solid cache, spare backdrop reuse pool, and resize `move_to`.

use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

use drm_fourcc::DrmFourcc;
use meridian_renderer::{
    OutputElement,
    geometry::{Physical, Rectangle, Size, Transform},
    glass::{SLACK, backdrop::Backdrop, blur_unit, evened, grown},
    gpu,
    scene::{self, Draw, Id},
};
use meridian_vulkan::{Renderer, Texture, VulkanError};

use super::cluster::pixels;

const SPARE_FOR: Duration = Duration::from_secs(30);
const SHRINK_AFTER: Duration = Duration::from_secs(5);
// Bounds spare full-size backdrops retained across transient closes and
// cluster splits/merges before evicting oldest entries.
const MAX_SPARE_BACKDROPS: usize = 6;
// Total pixel cap across spare backdrops before evicting oldest entries.
const MAX_SPARE_PIXELS: i64 = 3_000_000;
// Bounds cached 1x1 textures held for the uniform-solid glass fast path.
const MAX_SOLID_CACHE: usize = 16;
// Bucket step for growing or resized backdrops so interactive drags allocate
// once per 128 px step instead of every frame.
const RESIZE_BACKDROP_BUCKET: i32 = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct SolidKey {
    color: [u32; 4],
    fourcc: u32,
    linear: bool,
}

struct FrostedEntry {
    backdrop: Backdrop,
    oversized_since: Option<Instant>,
}

#[derive(Default)]
pub(crate) struct FrostState {
    backdrops: HashMap<Id, FrostedEntry>,
    insides: HashMap<Id, Id>,
    spare: Vec<(Backdrop, Instant)>,
    solid_cache: HashMap<SolidKey, Texture>,
    frosted_panes: HashSet<Id>,
}

impl FrostState {
    pub(super) fn existing_areas(&self) -> HashMap<Id, Rectangle<i32, Physical>> {
        self.backdrops
            .iter()
            .filter(|(_, entry)| !entry.backdrop.is_solid())
            .map(|(&id, entry)| (id, entry.backdrop.area))
            .collect()
    }

    pub(super) fn inside_id(&mut self, pane_id: Id) -> Id {
        *self.insides.entry(pane_id).or_default()
    }

    pub(super) fn clear_frosted_panes(&mut self) {
        self.frosted_panes.clear();
    }

    pub(super) fn mark_frosted(&mut self, pane_id: Id) {
        self.frosted_panes.insert(pane_id);
    }

    pub(super) fn contains_pane(&self, pane_id: Id) -> bool {
        self.frosted_panes.contains(&pane_id)
    }

    pub(super) fn retain_active(
        &mut self,
        active_anchors: &HashSet<Id>,
        active_panes: &HashSet<Id>,
        now: Instant,
    ) {
        let stale: Vec<Id> = self
            .backdrops
            .keys()
            .copied()
            .filter(|id| !active_anchors.contains(id))
            .collect();
        for id in stale {
            if let Some(entry) = self.backdrops.remove(&id) {
                self.keep_spare(entry.backdrop, now);
            }
        }
        self.insides.retain(|id, _| active_panes.contains(id));
    }

    pub(crate) fn spare_until(&self) -> Option<Instant> {
        self.spare
            .iter()
            .map(|(_, since)| *since + SPARE_FOR)
            .chain(
                self.backdrops
                    .values()
                    .filter_map(|entry| entry.oversized_since.map(|since| since + SHRINK_AFTER)),
            )
            .min()
    }

    pub(crate) fn let_go_of_spare(&mut self, now: Instant) {
        self.backdrops.retain(|_, entry| {
            entry
                .oversized_since
                .is_none_or(|since| now.saturating_duration_since(since) < SHRINK_AFTER)
        });
        self.spare
            .retain(|(_, since)| now.saturating_duration_since(*since) < SPARE_FOR);
        if self.backdrops.is_empty() && self.spare.is_empty() {
            self.solid_cache.clear();
        }
    }

    pub(crate) fn clear(&mut self) {
        self.backdrops.clear();
        self.insides.clear();
        self.spare.clear();
        self.solid_cache.clear();
        self.frosted_panes.clear();
    }

    #[cfg(test)]
    pub(crate) fn backdrop_count(&self) -> usize {
        self.backdrops.len()
    }

    #[cfg(test)]
    pub(crate) fn solid_backdrop_count(&self) -> usize {
        self.backdrops
            .values()
            .filter(|entry| entry.backdrop.is_solid())
            .count()
    }

    #[cfg(test)]
    pub(crate) fn spare_count(&self) -> usize {
        self.spare.len()
    }

    pub(super) fn fit_solid(
        &mut self,
        renderer: &mut Renderer,
        anchor: Id,
        area: Rectangle<i32, Physical>,
        blur: (u32, f32),
        color: [f32; 4],
        now: Instant,
    ) -> Result<&Backdrop, VulkanError> {
        let behind = self.solid_texture(renderer, color, DrmFourcc::Abgr8888, false)?;
        let blurred = if blur.0 == 0 && blur.1 <= 0.0 {
            behind.clone()
        } else {
            self.solid_texture(renderer, color, DrmFourcc::Abgr16161616f, true)?
        };
        let reuse = self
            .backdrops
            .get(&anchor)
            .is_some_and(|entry| entry.backdrop.is_solid() && entry.backdrop.can_serve_blur(blur));
        if reuse {
            let entry = self
                .backdrops
                .get_mut(&anchor)
                .expect("checked solid backdrop above");
            entry.backdrop.update_solid(area, color, behind, blurred);
            entry.oversized_since = None;
            return Ok(&entry.backdrop);
        }
        let backdrop = Backdrop::solid(area, blur, color, behind, blurred);
        if let Some(old) = self.backdrops.insert(
            anchor,
            FrostedEntry {
                backdrop,
                oversized_since: None,
            },
        ) {
            self.keep_spare(old.backdrop, now);
        }
        Ok(&self.backdrops[&anchor].backdrop)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "fits or allocates a frosted backdrop for a cluster area and blur state"
    )]
    pub(super) fn fit_backdrop(
        &mut self,
        renderer: &mut Renderer,
        anchor: Id,
        needed: Rectangle<i32, Physical>,
        window: Rectangle<i32, Physical>,
        blur: (u32, f32),
        resizing: bool,
        now: Instant,
    ) -> Result<&mut Backdrop, VulkanError> {
        if self.reuse_existing(renderer, anchor, needed, window, blur, resizing, now)? {
            return Ok(&mut self
                .backdrops
                .get_mut(&anchor)
                .expect("reused entry exists")
                .backdrop);
        }
        let shrinking = !resizing
            && self.backdrops.get(&anchor).is_some_and(|entry| {
                entry
                    .oversized_since
                    .is_some_and(|since| now.saturating_duration_since(since) >= SHRINK_AFTER)
            });
        let prev_area = self
            .backdrops
            .get(&anchor)
            .filter(|entry| !entry.backdrop.is_solid() && entry.backdrop.can_serve_blur(blur))
            .map(|entry| entry.backdrop.area);
        let allow_oversize = resizing && !shrinking;
        let backdrop = if let Some(mut spare) = self.spare_for(needed, window, blur, allow_oversize)
        {
            spare.set_blur(renderer, blur)?;
            spare
        } else {
            let area = allocate_area(needed, window, blur, prev_area, resizing && !shrinking);
            Backdrop::new(renderer, area, blur)?
        };
        let expected_px = pixels(evened(needed, blur_unit(blur.0, blur.1), window)).max(1);
        let oversized_since = (!window.contains_rect(backdrop.area)
            || pixels(backdrop.area) > 4 * expected_px)
            .then_some(now);
        if let Some(old) = self.backdrops.insert(
            anchor,
            FrostedEntry {
                backdrop,
                oversized_since,
            },
        ) && !shrinking
        {
            self.keep_spare(old.backdrop, now);
        }
        Ok(&mut self
            .backdrops
            .get_mut(&anchor)
            .expect("inserted entry exists")
            .backdrop)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "checks existing backdrop fit, move_to slack, and resize shrink timing"
    )]
    fn reuse_existing(
        &mut self,
        renderer: &mut Renderer,
        anchor: Id,
        needed: Rectangle<i32, Physical>,
        window: Rectangle<i32, Physical>,
        blur: (u32, f32),
        resizing: bool,
        now: Instant,
    ) -> Result<bool, VulkanError> {
        let Some(entry) = self
            .backdrops
            .get_mut(&anchor)
            .filter(|entry| !entry.backdrop.is_solid() && entry.backdrop.can_serve_blur(blur))
        else {
            return Ok(false);
        };
        if !resizing
            && entry
                .oversized_since
                .is_some_and(|since| now.saturating_duration_since(since) >= SHRINK_AFTER)
        {
            return Ok(false);
        }
        let backdrop = &mut entry.backdrop;
        let fits_size =
            backdrop.area.size.w >= needed.size.w && backdrop.area.size.h >= needed.size.h;
        let within_window = window.contains_rect(backdrop.area);
        let oversize_ok = (resizing || entry.oversized_since.is_some()) && fits_size;
        if backdrop.area.contains_rect(needed) && (within_window || oversize_ok) {
            backdrop.set_blur(renderer, blur)?;
            if !within_window {
                entry.oversized_since.get_or_insert(now);
            }
            return Ok(true);
        }
        if !fits_size {
            return Ok(false);
        }
        let area = moved_over(backdrop.area.size, needed, window, blur).or_else(|| {
            oversize_ok.then(|| {
                let bounds = window.merge(needed);
                moved_over(backdrop.area.size, needed, bounds, blur)
                    .unwrap_or_else(|| Rectangle::new(needed.loc, backdrop.area.size))
            })
        });
        let Some(area) = area else {
            return Ok(false);
        };
        backdrop.move_to(area);
        backdrop.set_blur(renderer, blur)?;
        if !window.contains_rect(area) {
            entry.oversized_since.get_or_insert(now);
        }
        Ok(true)
    }

    fn spare_for(
        &mut self,
        needed: Rectangle<i32, Physical>,
        window: Rectangle<i32, Physical>,
        blur: (u32, f32),
        allow_oversize: bool,
    ) -> Option<Backdrop> {
        let max_ratio = if allow_oversize { 4 } else { 2 };
        let needed_px = pixels(needed).max(1);
        let exact = self
            .spare
            .iter()
            .enumerate()
            .filter(|(_, (spare, _))| {
                spare.can_serve_blur(blur)
                    && spare.area.contains_rect(needed)
                    && (window.contains_rect(spare.area) || allow_oversize)
                    && pixels(spare.area) <= max_ratio * needed_px
            })
            .min_by_key(|(_, (spare, _))| pixels(spare.area))
            .map(|(idx, _)| idx);
        if let Some(idx) = exact {
            return Some(self.spare.swap_remove(idx).0);
        }
        let move_bounds = window.merge(needed);
        let (idx, _, area) = self
            .spare
            .iter()
            .enumerate()
            .filter_map(|(idx, (spare, _))| {
                if !spare.can_serve_blur(blur)
                    || spare.area.size.w < needed.size.w
                    || spare.area.size.h < needed.size.h
                    || pixels(spare.area) > max_ratio * needed_px
                {
                    return None;
                }
                let area = moved_over(spare.area.size, needed, window, blur).or_else(|| {
                    allow_oversize.then(|| {
                        moved_over(spare.area.size, needed, move_bounds, blur)
                            .unwrap_or_else(|| Rectangle::new(needed.loc, spare.area.size))
                    })
                })?;
                Some((idx, pixels(spare.area), area))
            })
            .min_by_key(|&(_, px, _)| px)?;
        let mut backdrop = self.spare.swap_remove(idx).0;
        backdrop.move_to(area);
        Some(backdrop)
    }

    fn keep_spare(&mut self, backdrop: Backdrop, now: Instant) {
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
        self.solid_cache.insert(key, texture.clone());
        Ok(texture)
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

fn round_up_pos(value: i32, step: i32) -> i32 {
    let value = value.max(1);
    let step = step.max(1);
    value
        .cast_unsigned()
        .checked_next_multiple_of(step.cast_unsigned())
        .and_then(|aligned| i32::try_from(aligned).ok())
        .unwrap_or(value)
}

fn allocate_area(
    needed: Rectangle<i32, Physical>,
    window: Rectangle<i32, Physical>,
    blur: (u32, f32),
    prev_area: Option<Rectangle<i32, Physical>>,
    resizing: bool,
) -> Rectangle<i32, Physical> {
    let unit = blur_unit(blur.0, blur.1).max(1);
    let growing =
        prev_area.is_some_and(|prev| needed.size.w > prev.size.w || needed.size.h > prev.size.h);
    if resizing || growing {
        let bucket = RESIZE_BACKDROP_BUCKET.max(unit);
        let w = round_up_pos(needed.size.w.saturating_add(unit), bucket);
        let h = round_up_pos(needed.size.h.saturating_add(unit), bucket);
        let x = window.loc.x + ((needed.loc.x - window.loc.x).max(0) / unit) * unit;
        let y = window.loc.y + ((needed.loc.y - window.loc.y).max(0) / unit) * unit;
        let x = x.min(needed.loc.x);
        let y = y.min(needed.loc.y);
        let w = round_up_pos(w.max(needed.loc.x + needed.size.w - x), unit);
        let h = round_up_pos(h.max(needed.loc.y + needed.size.h - y), unit);
        return Rectangle::new((x, y).into(), (w, h).into());
    }
    let area = grown(needed, SLACK).intersection(window).unwrap_or(needed);
    evened(area, unit, window)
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
