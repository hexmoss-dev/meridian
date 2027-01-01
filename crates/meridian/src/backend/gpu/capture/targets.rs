use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use meridian_kms::drm::buffer::DrmFourcc;
use meridian_vulkan::{Renderer, Texture, VulkanError};

use crate::renderer;

/// How long an unused capture render target stays cached before idle eviction.
pub(in crate::backend::gpu) const CAPTURE_TARGET_IDLE: Duration = Duration::from_secs(30);
/// Caps distinct cached capture target `(fourcc, size)` entries across
/// multi-monitor, window, cursor, and 1x1 color-pick captures so resizes
/// cannot accumulate old textures indefinitely.
pub(in crate::backend::gpu) const MAX_CAPTURE_TARGETS: usize = 8;
/// Caps total GPU bytes held by cached capture render targets (64 MiB fits two
/// 4K 8-bit targets or three 2880x1800 targets while bounding VRAM).
pub(in crate::backend::gpu) const MAX_CAPTURE_TARGET_BYTES: u64 = 64 << 20;

struct CachedTarget {
    fourcc: DrmFourcc,
    size: (u32, u32),
    texture: Texture,
    used: Instant,
}

#[derive(Default)]
pub(in crate::backend::gpu) struct CaptureTargets {
    entries: VecDeque<CachedTarget>,
}

impl CaptureTargets {
    pub(in crate::backend::gpu) fn get_or_create(
        &mut self,
        renderer: &mut Renderer,
        fourcc: DrmFourcc,
        size: (i32, i32),
        now: Instant,
    ) -> Result<Texture, VulkanError> {
        let dims = (size.0.max(1).cast_unsigned(), size.1.max(1).cast_unsigned());
        if let Some(index) = self.entries.iter().position(|entry| {
            entry.fourcc == fourcc && entry.size == dims && entry.texture.on(renderer.device())
        }) && let Some(mut entry) = self.entries.remove(index)
        {
            entry.used = now;
            let texture = entry.texture.clone();
            self.entries.push_back(entry);
            return Ok(texture);
        }
        let texture = renderer::texture_of(renderer, "capture target", fourcc, size)?;
        if texture.bytes() <= MAX_CAPTURE_TARGET_BYTES {
            self.entries.push_back(CachedTarget {
                fourcc,
                size: dims,
                texture: texture.clone(),
                used: now,
            });
            let mut total: u64 = self.entries.iter().map(|entry| entry.texture.bytes()).sum();
            while self.entries.len() > MAX_CAPTURE_TARGETS || total > MAX_CAPTURE_TARGET_BYTES {
                let Some(dropped) = self.entries.pop_front() else {
                    break;
                };
                total = total.saturating_sub(dropped.texture.bytes());
            }
        }
        Ok(texture)
    }

    pub(in crate::backend::gpu) fn evict_size(&mut self, size: (i32, i32)) {
        let dims = (size.0.max(1).cast_unsigned(), size.1.max(1).cast_unsigned());
        self.entries.retain(|entry| entry.size != dims);
    }

    pub(in crate::backend::gpu) fn evict_idle(&mut self, now: Instant) {
        self.entries
            .retain(|entry| now.saturating_duration_since(entry.used) < CAPTURE_TARGET_IDLE);
    }

    pub(in crate::backend::gpu) fn until(&self) -> Option<Instant> {
        self.entries
            .iter()
            .map(|entry| entry.used + CAPTURE_TARGET_IDLE)
            .min()
    }

    pub(in crate::backend::gpu) fn clear(&mut self) {
        self.entries.clear();
    }

    #[cfg(test)]
    pub(in crate::backend::gpu) fn len(&self) -> usize {
        self.entries.len()
    }
}
