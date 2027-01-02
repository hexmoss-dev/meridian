//! Images: the GPU's own, and dmabufs other processes and the display share
//! with it.

#![expect(unsafe_code, reason = "Vulkan is called through raw function pointers")]

mod dmabuf;
mod mapped;

use std::{
    collections::VecDeque,
    os::fd::BorrowedFd,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicU8, Ordering},
    },
    time::{Duration, Instant},
};

use ash::vk;

use crate::{
    Called, Device, Encoding, Format, VulkanError, format_of,
    heap::{Bound, Heap},
};

#[cfg(test)]
use std::os::fd::OwnedFd;

#[cfg(test)]
use crate::commands::Timeline;

#[cfg(test)]
pub(crate) use self::dmabuf::test_released_placeholder;
pub(crate) use self::dmabuf::{
    MAX_RELEASED, Released, features_for, freed_now, makes, optimal_features,
};
#[cfg(test)]
use self::mapped::atoms;
pub use self::{
    dmabuf::{Exported, Imported, importable, modifiers},
    mapped::{Host, Mapped},
};

/// One plane of a dmabuf, as its exporter describes it.
#[derive(Debug, Clone, Copy)]
pub struct Plane<'a> {
    pub fd: BorrowedFd<'a>,
    pub offset: u32,
    pub stride: u32,
}

/// A buffer shared as dmabufs: its size, DRM format and modifier, and the
/// planes the modifier lays it out in.
#[derive(Debug, Clone, Copy)]
pub struct Dmabuf<'a> {
    pub width: u32,
    pub height: u32,
    pub fourcc: u32,
    pub modifier: u64,
    pub planes: &'a [Plane<'a>],
    /// How its colors are held, if it is YUV.
    pub encoding: Encoding,
}

/// A way of reading a YUV image: what its colors are held in, and what its
/// modifier lets the GPU do with chroma, which has fewer samples than pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Ycbcr {
    pub format: vk::Format,
    pub encoding: Encoding,
    /// Chroma is blended between its samples, not taken from the nearest.
    pub linear: bool,
    /// Chroma samples lie between luma's, not on them.
    pub midpoint: bool,
}

impl Ycbcr {
    pub(crate) fn of(
        format: vk::Format,
        encoding: Encoding,
        features: vk::FormatFeatureFlags2,
    ) -> Option<Self> {
        let midpoint = features.contains(vk::FormatFeatureFlags2::MIDPOINT_CHROMA_SAMPLES);
        let cosited = features.contains(vk::FormatFeatureFlags2::COSITED_CHROMA_SAMPLES);
        let linear = features.contains(
            vk::FormatFeatureFlags2::SAMPLED_IMAGE_YCBCR_CONVERSION_LINEAR_FILTER
                | vk::FormatFeatureFlags2::SAMPLED_IMAGE_FILTER_LINEAR,
        );
        (midpoint || cosited).then_some(Self {
            format,
            encoding,
            linear,
            midpoint,
        })
    }
}

pub fn color_range() -> vk::ImageSubresourceRange {
    vk::ImageSubresourceRange::default()
        .aspect_mask(vk::ImageAspectFlags::COLOR)
        .level_count(1)
        .layer_count(1)
}

/// The views to sample the image through and to draw into it, each null
/// when `usage` has no such use. They differ for a format with padding,
/// sampled as opaque, which a view drawn into cannot swizzle.
fn views(
    device: &Device,
    image: vk::Image,
    format: Format,
    usage: vk::ImageUsageFlags,
    conversion: Option<vk::SamplerYcbcrConversion>,
    what: &'static str,
) -> Result<Views, VulkanError> {
    let raw = &device.device;
    let make = |components| {
        let mut converted = conversion
            .map(|conversion| vk::SamplerYcbcrConversionInfo::default().conversion(conversion));
        let mut info = vk::ImageViewCreateInfo::default()
            .image(image)
            .view_type(vk::ImageViewType::TYPE_2D)
            .format(format.vk)
            .components(components)
            .subresource_range(color_range());
        if let Some(converted) = &mut converted {
            info = info.push_next(converted);
        }
        // SAFETY: the info is valid for the call.
        unsafe { raw.create_image_view(&info, None) }.called_on(device, what)
    };
    let mut views = Views::default();
    if usage.contains(vk::ImageUsageFlags::SAMPLED) {
        views.sampled = make(format.components())?;
    }
    if usage.contains(vk::ImageUsageFlags::COLOR_ATTACHMENT) {
        views.drawn = make(vk::ComponentMapping::default()).inspect_err(|_| {
            // SAFETY: the view was just made and is not used; a null one is
            // ignored.
            unsafe { raw.destroy_image_view(views.sampled, None) };
        })?;
    }
    Ok(views)
}

/// The views of an image, null for a use it was not made for.
#[derive(Debug, Default, Clone, Copy)]
pub struct Views {
    pub sampled: vk::ImageView,
    pub drawn: vk::ImageView,
}

impl Views {
    /// # Safety
    /// The GPU is done with the views.
    unsafe fn destroy(self, device: &ash::Device) {
        // SAFETY: as the caller promises; a null view is ignored.
        unsafe {
            device.destroy_image_view(self.sampled, None);
            device.destroy_image_view(self.drawn, None);
        }
    }
}

/// The layout and last usage an image was recorded in.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum ImageState {
    #[default]
    Undefined = 0,
    Sampled = 1,
    Target = 2,
    CopySource = 3,
    CopyTarget = 4,
}

impl ImageState {
    fn from_u8(raw: u8) -> Self {
        match raw {
            1 => Self::Sampled,
            2 => Self::Target,
            3 => Self::CopySource,
            4 => Self::CopyTarget,
            _ => Self::Undefined,
        }
    }

    pub(crate) fn layout(self) -> vk::ImageLayout {
        match self {
            Self::Undefined => vk::ImageLayout::UNDEFINED,
            Self::Sampled => vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
            Self::Target => vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
            Self::CopySource => vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
            Self::CopyTarget => vk::ImageLayout::TRANSFER_DST_OPTIMAL,
        }
    }

    /// Source stage and write access mask for a transition leaving this state.
    pub(crate) fn source_sync(self) -> (vk::PipelineStageFlags2, vk::AccessFlags2) {
        match self {
            Self::Undefined => (vk::PipelineStageFlags2::NONE, vk::AccessFlags2::NONE),
            Self::Sampled => (
                vk::PipelineStageFlags2::FRAGMENT_SHADER,
                vk::AccessFlags2::NONE,
            ),
            Self::Target => (
                vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT,
                vk::AccessFlags2::COLOR_ATTACHMENT_WRITE,
            ),
            Self::CopySource => (
                vk::PipelineStageFlags2::ALL_TRANSFER,
                vk::AccessFlags2::NONE,
            ),
            Self::CopyTarget => (
                vk::PipelineStageFlags2::ALL_TRANSFER,
                vk::AccessFlags2::TRANSFER_WRITE,
            ),
        }
    }
}

/// The layout and last usage an image is in, as recorded so far.
#[derive(Debug, Default)]
pub struct Layout(AtomicU8);

impl Layout {
    /// Notes that the image is in `state` from now on: returns the prior state.
    pub(crate) fn replace(&self, state: ImageState) -> ImageState {
        ImageState::from_u8(self.0.swap(state as u8, Ordering::Relaxed))
    }

    #[cfg(test)]
    pub(crate) fn get(&self) -> vk::ImageLayout {
        self.state().layout()
    }

    #[cfg(test)]
    pub(crate) fn state(&self) -> ImageState {
        ImageState::from_u8(self.0.load(Ordering::Relaxed))
    }
}

/// An image in memory of the GPU's own, tiled as the GPU likes best.
pub struct Image {
    device: Arc<Device>,
    pub image: vk::Image,
    memory: Option<Bound>,
    pub views: Views,
    pub format: Format,
    pub size: (u32, u32),
    /// The layout the last command recorded on it left it in.
    pub layout: Layout,
}

impl Image {
    /// One bound into `heap`.
    ///
    /// # Errors
    /// When Meridian does not draw `fourcc`, or the GPU cannot make it.
    pub(crate) fn new(
        device: &Arc<Device>,
        fourcc: u32,
        (width, height): (u32, u32),
        usage: vk::ImageUsageFlags,
        heap: &Arc<Heap>,
    ) -> Result<Self, VulkanError> {
        device.ensure_alive("making an image")?;
        let format = format_of(fourcc).ok_or(VulkanError::Format(fourcc))?;
        // An image larger than the format allows, or empty, is no error
        // Vulkan reports: making one is undefined.
        // SAFETY: the physical device comes from this instance.
        let allowed = unsafe {
            device.instance.get_physical_device_image_format_properties(
                device.physical,
                format.vk,
                vk::ImageType::TYPE_2D,
                vk::ImageTiling::OPTIMAL,
                usage,
                vk::ImageCreateFlags::empty(),
            )
        }
        .called("asking what images the GPU makes")?
        .max_extent;
        if width == 0 || height == 0 || width > allowed.width || height > allowed.height {
            return Err(VulkanError::Size(width, height));
        }
        let info = vk::ImageCreateInfo::default()
            .image_type(vk::ImageType::TYPE_2D)
            .format(format.vk)
            .extent(vk::Extent3D {
                width,
                height,
                depth: 1,
            })
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1)
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(usage)
            .initial_layout(vk::ImageLayout::UNDEFINED);
        let raw = &device.device;
        // SAFETY: the info is valid for the call.
        let image =
            unsafe { raw.create_image(&info, None) }.called_on(device, "making an image")?;
        let mut dedicated = vk::MemoryDedicatedRequirements::default();
        let mut requirements = vk::MemoryRequirements2::default().push_next(&mut dedicated);
        let info = vk::ImageMemoryRequirementsInfo2::default().image(image);
        // SAFETY: the image was just made, and the chain is valid for the
        // call.
        unsafe { raw.get_image_memory_requirements2(&info, &mut requirements) };
        let requirements = requirements.memory_requirements;
        let own = (dedicated.requires_dedicated_allocation == vk::TRUE).then_some(image);
        let memory = match heap.bind(requirements, own) {
            Ok(memory) => memory,
            Err(error) => {
                // SAFETY: the image is not used.
                unsafe { raw.destroy_image(image, None) };
                return Err(error);
            }
        };
        let (bound, offset) = (memory.memory, memory.offset);
        let mut made = Self {
            device: Arc::clone(device),
            image,
            memory: Some(memory),
            views: Views::default(),
            format,
            size: (width, height),
            layout: Layout::default(),
        };
        // SAFETY: the range is of a type, size and alignment the image takes,
        // and no other image is bound to it.
        unsafe { raw.bind_image_memory(image, bound, offset) }
            .called_on(device, "making an image")?;
        made.views = views(device, image, format, usage, None, "making an image")?;
        Ok(made)
    }

    pub(crate) fn device(&self) -> &Arc<Device> {
        &self.device
    }

    pub(crate) fn bytes(&self) -> u64 {
        self.memory.as_ref().map_or(0, |memory| memory.size)
    }
}

impl Drop for Image {
    fn drop(&mut self) {
        let device = &self.device.device;
        // SAFETY: whoever drops it waited for the GPU to be done with it.
        unsafe {
            self.views.destroy(device);
            device.destroy_image(self.image, None);
        }
        // Given back only once the image bound into it is gone.
        drop(self.memory.take());
    }
}

/// How long a buffer let go of, or memory no image is in any more, is kept
/// for the next one asked for, unless memory runs short first.
pub(crate) const SPARE_FOR: Duration = Duration::from_secs(30);
/// The most bytes kept in each set of spares, the oldest let go of first.
const MAX_SPARE_BYTES: usize = 64 << 20;

pub(crate) trait Spare {
    fn bytes(&self) -> usize;
}

struct SparesState<T> {
    kept: VecDeque<(T, Instant)>,
    pending_free: VecDeque<T>,
}

impl<T> Default for SparesState<T> {
    fn default() -> Self {
        Self {
            kept: VecDeque::new(),
            pending_free: VecDeque::new(),
        }
    }
}

/// Buffers let go of, kept a while so that one made and dropped frame after
/// frame, as the staging for a surface's every commit is, is not made anew
/// each time. Each comes back once the last run using it ended.
pub(crate) struct Spares<T>(Mutex<SparesState<T>>);

impl<T> Default for Spares<T> {
    fn default() -> Self {
        Self(Mutex::default())
    }
}

impl<T: Spare> Spares<T> {
    fn keep(&self, spare: T) {
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        state.kept.push_back((spare, Instant::now()));
        let mut total: usize = state.kept.iter().map(|(spare, _)| spare.bytes()).sum();
        while total > MAX_SPARE_BYTES {
            let Some((dropped, _)) = state.kept.pop_front() else {
                break;
            };
            total -= dropped.bytes();
            state.pending_free.push_back(dropped);
        }
    }

    pub(crate) fn take(&self, fits: impl Fn(&T) -> bool) -> Option<T> {
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let (at, _) = state
            .kept
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, (spare, _))| fits(spare))
            .min_by_key(|(_, (spare, _))| spare.bytes())?;
        state.kept.remove(at).map(|(spare, _)| spare)
    }

    pub(crate) fn until(&self) -> Option<Instant> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .kept
            .iter()
            .map(|&(_, since)| since + SPARE_FOR)
            .min()
    }

    pub(crate) fn has_pending_free(&self) -> bool {
        !self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pending_free
            .is_empty()
    }

    pub(crate) fn drain_pending(&self) {
        let to_drop: Vec<T> = self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pending_free
            .drain(..)
            .collect();
        drop(to_drop);
    }

    pub(crate) fn drain_excess_pending(&self) {
        let to_drop: Vec<T> = {
            let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            let excess = state.pending_free.len().saturating_sub(MAX_RELEASED);
            state.pending_free.drain(..excess).collect()
        };
        drop(to_drop);
    }

    pub(crate) fn free_one(&self, now: Instant) -> bool {
        let to_drop: Vec<T> = {
            let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            if state.pending_free.is_empty() {
                let oldest = state
                    .kept
                    .iter()
                    .enumerate()
                    .filter(|(_, (_, since))| now.saturating_duration_since(*since) >= SPARE_FOR)
                    .min_by_key(|(_, (_, since))| *since)
                    .map(|(at, _)| at);
                oldest
                    .and_then(|at| state.kept.remove(at))
                    .map(|(spare, _)| spare)
                    .into_iter()
                    .collect()
            } else {
                let count = freed_now(state.pending_free.len());
                state.pending_free.drain(..count).collect()
            }
        };
        let freed = !to_drop.is_empty();
        drop(to_drop);
        freed
    }

    pub(crate) fn let_go(&self, now: Instant) {
        let to_drop = {
            let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            let mut to_drop: Vec<T> = state.pending_free.drain(..).collect();
            let mut remaining = VecDeque::with_capacity(state.kept.len());
            for (spare, since) in state.kept.drain(..) {
                if now.saturating_duration_since(since) < SPARE_FOR {
                    remaining.push_back((spare, since));
                } else {
                    to_drop.push(spare);
                }
            }
            state.kept = remaining;
            to_drop
        };
        drop(to_drop);
    }

    pub(crate) fn bytes(&self) -> u64 {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .kept
            .iter()
            .map(|(spare, _)| spare.bytes() as u64)
            .sum()
    }

    pub(crate) fn let_go_of_all(&self) {
        let (kept, pending) = {
            let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            (
                std::mem::take(&mut state.kept),
                std::mem::take(&mut state.pending_free),
            )
        };
        drop((kept, pending));
    }
}

#[cfg(test)]
mod tests;
