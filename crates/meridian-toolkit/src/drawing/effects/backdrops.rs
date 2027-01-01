//! Frosted backdrop storage for a self-drawn canvas: active cluster backdrops,
//! 1x1 uniform-solid cache, spare backdrop reuse pool, and resize `move_to`.

use std::{
    collections::{HashMap, HashSet},
    time::Instant,
};

use drm_fourcc::DrmFourcc;
use meridian_renderer::{
    geometry::{Physical, Rectangle},
    glass::{
        SLACK,
        backdrop::Backdrop,
        blur_unit,
        cluster::pixels,
        evened, grown,
        pool::{
            SHRINK_AFTER, SPARE_FOR, SolidCache, SpareQuery, keep_spare, moved_over, take_spare,
        },
    },
    scene::Id,
};
use meridian_vulkan::{Renderer, VulkanError};

// Bucket step for growing or resized backdrops so interactive drags allocate
// once per 128 px step instead of every frame.
const RESIZE_BACKDROP_BUCKET: i32 = 128;

#[derive(Clone, Copy)]
pub(super) struct BackdropFit {
    pub(super) needed: Rectangle<i32, Physical>,
    pub(super) window: Rectangle<i32, Physical>,
    pub(super) blur: (u32, f32),
    pub(super) resizing: bool,
    pub(super) now: Instant,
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
    solid_cache: SolidCache,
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
                keep_spare(&mut self.spare, entry.backdrop, now);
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
        let behind = self
            .solid_cache
            .texture(renderer, color, DrmFourcc::Abgr8888, false)?;
        let blurred = if blur.0 == 0 && blur.1 <= 0.0 {
            behind.clone()
        } else {
            self.solid_cache
                .texture(renderer, color, DrmFourcc::Abgr16161616f, true)?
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
            keep_spare(&mut self.spare, old.backdrop, now);
        }
        Ok(&self.backdrops[&anchor].backdrop)
    }

    pub(super) fn fit_backdrop(
        &mut self,
        renderer: &mut Renderer,
        anchor: Id,
        fit: BackdropFit,
    ) -> Result<&mut Backdrop, VulkanError> {
        if self.reuse_existing(renderer, anchor, fit)? {
            return Ok(&mut self
                .backdrops
                .get_mut(&anchor)
                .expect("reused entry exists")
                .backdrop);
        }
        let shrinking = !fit.resizing
            && self.backdrops.get(&anchor).is_some_and(|entry| {
                entry
                    .oversized_since
                    .is_some_and(|since| fit.now.saturating_duration_since(since) >= SHRINK_AFTER)
            });
        let prev_area = self
            .backdrops
            .get(&anchor)
            .filter(|entry| !entry.backdrop.is_solid() && entry.backdrop.can_serve_blur(fit.blur))
            .map(|entry| entry.backdrop.area);
        let allow_oversize = fit.resizing && !shrinking;
        let query = SpareQuery {
            needed: fit.needed,
            whole: fit.window,
            move_bounds: fit.window.merge(fit.needed),
            blur: fit.blur,
            fourcc: DrmFourcc::Abgr8888,
            allow_oversize,
        };
        let backdrop = if let Some(mut spare) = take_spare(&mut self.spare, query) {
            spare.set_blur(renderer, fit.blur)?;
            spare
        } else {
            let area = allocate_area(fit.needed, fit.window, fit.blur, prev_area, allow_oversize);
            Backdrop::new(renderer, area, fit.blur)?
        };
        let expected_px = pixels(evened(
            fit.needed,
            blur_unit(fit.blur.0, fit.blur.1),
            fit.window,
        ))
        .max(1);
        let oversized_since = (!fit.window.contains_rect(backdrop.area)
            || pixels(backdrop.area) > 4 * expected_px)
            .then_some(fit.now);
        if let Some(old) = self.backdrops.insert(
            anchor,
            FrostedEntry {
                backdrop,
                oversized_since,
            },
        ) && !shrinking
        {
            keep_spare(&mut self.spare, old.backdrop, fit.now);
        }
        Ok(&mut self
            .backdrops
            .get_mut(&anchor)
            .expect("inserted entry exists")
            .backdrop)
    }

    fn reuse_existing(
        &mut self,
        renderer: &mut Renderer,
        anchor: Id,
        fit: BackdropFit,
    ) -> Result<bool, VulkanError> {
        let Some(entry) = self
            .backdrops
            .get_mut(&anchor)
            .filter(|entry| !entry.backdrop.is_solid() && entry.backdrop.can_serve_blur(fit.blur))
        else {
            return Ok(false);
        };
        if !fit.resizing
            && entry
                .oversized_since
                .is_some_and(|since| fit.now.saturating_duration_since(since) >= SHRINK_AFTER)
        {
            return Ok(false);
        }
        let backdrop = &mut entry.backdrop;
        let fits_size =
            backdrop.area.size.w >= fit.needed.size.w && backdrop.area.size.h >= fit.needed.size.h;
        let within_window = fit.window.contains_rect(backdrop.area);
        let oversize_ok = (fit.resizing || entry.oversized_since.is_some()) && fits_size;
        if backdrop.area.contains_rect(fit.needed) && (within_window || oversize_ok) {
            backdrop.set_blur(renderer, fit.blur)?;
            if !within_window {
                entry.oversized_since.get_or_insert(fit.now);
            }
            return Ok(true);
        }
        if !fits_size {
            return Ok(false);
        }
        let area = moved_over(backdrop.area.size, fit.needed, fit.window, fit.blur).or_else(|| {
            oversize_ok.then(|| {
                let bounds = fit.window.merge(fit.needed);
                moved_over(backdrop.area.size, fit.needed, bounds, fit.blur)
                    .unwrap_or_else(|| Rectangle::new(fit.needed.loc, backdrop.area.size))
            })
        });
        let Some(area) = area else {
            return Ok(false);
        };
        backdrop.move_to(area);
        backdrop.set_blur(renderer, fit.blur)?;
        if !fit.window.contains_rect(area) {
            entry.oversized_since.get_or_insert(fit.now);
        }
        Ok(true)
    }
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
