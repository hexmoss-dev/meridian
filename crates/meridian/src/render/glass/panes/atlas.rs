use std::time::Instant;

use foldhash::{HashMap, HashSet};
use meridian_kms::drm::buffer::DrmFourcc;
use meridian_renderer::glass::atlas::{
    AtlasLayout, BlurAtlas, MIN_ATLAS_REGIONS, PackedSlot, pack_regions,
};
use meridian_vulkan::{Renderer, VulkanError};

use super::{BackdropView, Panes, SHRINK_AFTER};
use crate::{
    geometry::{Physical, Rectangle, Size},
    render::{OutputElement, glass::bake::PaneSlots},
    scene::Id,
};

// Maximum cached multi-region scratch blur atlases retained across frames
// (one per active blur bucket/format, expiring after SPARE_FOR when unused).
const MAX_BLUR_ATLASES: usize = 3;

#[derive(Debug)]
pub(in crate::render::glass) struct ScratchAtlas {
    pub(in crate::render::glass) id: Id,
    pub(in crate::render::glass) atlas: BlurAtlas,
    pub(in crate::render::glass) last_used: Instant,
    pub(in crate::render::glass) in_use: bool,
    pub(in crate::render::glass) packed_slots: usize,
    pub(in crate::render::glass) packed_px: i64,
    pub(in crate::render::glass) underutilized_since: Option<Instant>,
}

#[derive(Debug)]
pub(in crate::render::glass) struct AtlasGlazed {
    pub(in crate::render::glass) atlas_id: Id,
    pub(in crate::render::glass) generation: u64,
    pub(in crate::render::glass) slot: PackedSlot,
    pub(in crate::render::glass) blur: (u32, f32),
    pub(in crate::render::glass) fourcc: DrmFourcc,
    pub(in crate::render::glass) last_elements: Vec<OutputElement>,
    pub(in crate::render::glass) last_clear: [u32; 4],
    pub(in crate::render::glass) base_within: Option<Rectangle<i32, Physical>>,
    pub(in crate::render::glass) display_area: Option<Rectangle<i32, Physical>>,
    pub(in crate::render::glass) display_content: Option<Rectangle<i32, Physical>>,
    pub(in crate::render::glass) last_stamp: Option<u64>,
    pub(in crate::render::glass) last_below_len: usize,
    pub(in crate::render::glass) last_under_glass: Option<u64>,
}

impl Panes {
    pub(in crate::render::glass) fn note_atlas_packed(
        &mut self,
        atlas_id: Id,
        packed_slots: usize,
        packed_size: Size<i32, Physical>,
    ) {
        if let Some(scratch) = self.atlases.iter_mut().find(|s| s.id == atlas_id) {
            scratch.packed_slots = packed_slots;
            scratch.packed_px = i64::from(packed_size.w) * i64::from(packed_size.h);
            scratch.underutilized_since = None;
        }
    }

    fn atlas_is_underutilized(&self, scratch: &ScratchAtlas) -> bool {
        let generation = scratch.atlas.generation();
        let live_count = self
            .atlas_surfaces
            .values()
            .filter(|entry| entry.atlas_id == scratch.id && entry.generation == generation)
            .count();
        if live_count == 0 {
            return false;
        }
        if live_count < MIN_ATLAS_REGIONS {
            return true;
        }
        let size = scratch.atlas.size();
        let atlas_px = i64::from(size.w) * i64::from(size.h);
        if live_count >= scratch.packed_slots {
            return scratch.packed_px > 0
                && scratch.packed_px.saturating_mul(4) <= atlas_px.saturating_mul(3);
        }
        let mut live_blur = None;
        let live_areas: Vec<_> = self
            .atlas_surfaces
            .values()
            .filter(|entry| entry.atlas_id == scratch.id && entry.generation == generation)
            .map(|entry| {
                live_blur = Some(entry.blur);
                entry.slot.output_area
            })
            .collect();
        let Some(blur) = live_blur else {
            return false;
        };
        pack_regions(&live_areas, blur).is_some_and(|layout| {
            let packed_px = i64::from(layout.texture_size.w) * i64::from(layout.texture_size.h);
            packed_px.saturating_mul(4) <= atlas_px.saturating_mul(3)
        })
    }

    pub(in crate::render::glass) fn retire_underutilized_atlases(&mut self, now: Instant) -> bool {
        if self.atlases.is_empty() {
            return false;
        }
        let mut underutilized = [false; MAX_BLUR_ATLASES];
        for (slot, scratch) in underutilized.iter_mut().zip(&self.atlases) {
            *slot = scratch.in_use && self.atlas_is_underutilized(scratch);
        }
        let mut retired = Vec::new();
        for (scratch, is_underutilized) in self.atlases.iter_mut().zip(underutilized) {
            if is_underutilized {
                let since = *scratch.underutilized_since.get_or_insert(now);
                if now.saturating_duration_since(since) >= SHRINK_AFTER {
                    retired.push(scratch.id);
                }
            } else {
                scratch.underutilized_since = None;
            }
        }
        if retired.is_empty() {
            return false;
        }
        self.atlas_surfaces
            .retain(|_, entry| !retired.contains(&entry.atlas_id));
        self.atlases
            .retain(|scratch| !retired.contains(&scratch.id));
        true
    }

    pub(in crate::render::glass) fn refresh_atlas_usage(&mut self, now: Instant) {
        for scratch in &mut self.atlases {
            let active = self.atlas_surfaces.values().any(|entry| {
                entry.atlas_id == scratch.id && entry.generation == scratch.atlas.generation()
            });
            if scratch.in_use && !active {
                scratch.last_used = now;
                scratch.underutilized_since = None;
            }
            scratch.in_use = active;
        }
        self.let_go_of_spare(now);
    }

    pub(in crate::render::glass) fn acquire_atlas(
        &mut self,
        renderer: &mut Renderer,
        layout: &AtlasLayout,
        blur: (u32, f32),
        fourcc: DrmFourcc,
        protected: &HashSet<Id>,
        now: Instant,
    ) -> Result<Option<usize>, VulkanError> {
        let reusable = self
            .atlases
            .iter()
            .enumerate()
            .filter(|(_, scratch)| {
                !protected.contains(&scratch.id)
                    && scratch.atlas.can_reuse(renderer, layout, blur, fourcc)
            })
            .min_by_key(|(_, scratch)| {
                let sz = scratch.atlas.size();
                i64::from(sz.w) * i64::from(sz.h)
            })
            .map(|(idx, _)| idx);
        if let Some(idx) = reusable {
            let scratch = &mut self.atlases[idx];
            scratch.last_used = now;
            scratch.in_use = true;
            scratch.underutilized_since = None;
            return Ok(Some(idx));
        }
        if self.atlases.len() < MAX_BLUR_ATLASES {
            let atlas = BlurAtlas::new(renderer, layout.texture_size, blur, fourcc)?;
            self.atlases.push(ScratchAtlas {
                id: Id::new(),
                atlas,
                last_used: now,
                in_use: true,
                packed_slots: 0,
                packed_px: 0,
                underutilized_since: None,
            });
            return Ok(Some(self.atlases.len() - 1));
        }
        let Some((evict_idx, _)) = self
            .atlases
            .iter()
            .enumerate()
            .filter(|(_, scratch)| !protected.contains(&scratch.id))
            .min_by_key(|(_, scratch)| (scratch.in_use, scratch.last_used))
        else {
            return Ok(None);
        };
        let atlas = BlurAtlas::new(renderer, layout.texture_size, blur, fourcc)?;
        self.atlases[evict_idx] = ScratchAtlas {
            id: Id::new(),
            atlas,
            last_used: now,
            in_use: true,
            packed_slots: 0,
            packed_px: 0,
            underutilized_since: None,
        };
        Ok(Some(evict_idx))
    }

    pub(in crate::render::glass) fn atlas_view_and_slots(
        &mut self,
        anchor: Id,
    ) -> Option<(BackdropView<'_>, &mut HashMap<Id, PaneSlots>)> {
        let entry = self.atlas_surfaces.get(&anchor)?;
        let scratch = self
            .atlases
            .iter()
            .find(|s| s.id == entry.atlas_id && s.atlas.generation() == entry.generation)?;
        let view = BackdropView::from_atlas(
            scratch.id,
            &scratch.atlas,
            entry.display_area.unwrap_or(entry.slot.virtual_area),
            entry.display_content.unwrap_or(entry.slot.output_area),
        );
        Some((view, &mut self.slots))
    }
}
