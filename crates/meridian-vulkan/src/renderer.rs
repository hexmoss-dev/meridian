//! Drawing on the GPU: textures, the runs of commands that fill them, draw
//! into them and read them back, and the fences each run hands out.

#![expect(unsafe_code, reason = "Vulkan is called through raw function pointers")]

mod barriers;
mod readback;
mod recording;
mod staging;
mod texture;

use std::{
    collections::VecDeque,
    os::fd::OwnedFd,
    sync::Arc,
    time::{Duration, Instant},
};

use ash::{khr, vk};

use crate::{
    Called, Device, Mapped, Pass, Shader, Timeline, VulkanError,
    frame::FrameScratch,
    heap::Heap,
    held::{Held, Holding},
    image::{Released, Spares},
    pipeline::{Pipelines, Standard},
};

#[cfg(test)]
use crate::{Access, image::ImageState};

pub(crate) use self::{
    barriers::{Use, after, before},
    recording::Recording,
};
pub use self::{
    readback::{Readback, wait_for},
    recording::{Ended, Fenced, UPLOADS},
    staging::{Staged, Stager},
    texture::{DmabufFormat, Filter, Region, Texture},
};
use self::{recording::Run, staging::Upload};

#[cfg(test)]
use self::{
    recording::is_implicit_sync_unsupported,
    texture::{LINEAR, Storage, TextureInner},
};

pub struct Renderer {
    // Pending recordings, submitted runs, and deferred dmabuf releases drop
    // before pipelines and device-owned allocators.
    open: Option<Recording>,
    runs: Vec<Run>,
    uploads: Vec<Upload>,
    waits: Vec<OwnedFd>,
    pub(crate) frame_scratch: FrameScratch,
    released: Arc<Released>,
    staging: Arc<Spares<Mapped>>,
    heap: Arc<Heap>,
    shared_image_memory_bits: Option<u32>,
    held: Arc<Held>,
    timeline: Arc<Timeline>,
    pub(crate) pipelines: Pipelines,
    samplers: [vk::Sampler; 4],
    pub(crate) push: khr::push_descriptor::Device,
    pub(crate) uniform_align: usize,
    pub downscale: Filter,
    pub upscale: Filter,
    /// Whether rounded corners are drawn as circular arcs, not continuous
    /// curves, in every draw recorded while it is set.
    pub simple_corners: bool,
    implicit_sync: bool,
    timing_gpu: bool,
    finished: VecDeque<(u64, crate::Took)>,
    timing_passes: bool,
    passes: Vec<(Pass, Duration)>,
    device: Arc<Device>,
}

impl Renderer {
    /// # Errors
    /// When the GPU cannot make the pipelines' layout or the samplers.
    pub fn new(device: &Arc<Device>) -> Result<Self, VulkanError> {
        // SAFETY: the device comes from this instance.
        let limits = unsafe {
            device
                .instance
                .get_physical_device_properties(device.physical)
        }
        .limits;
        let mut renderer = Self {
            device: Arc::clone(device),
            pipelines: Pipelines::new(device)?,
            samplers: [vk::Sampler::null(); 4],
            push: khr::push_descriptor::Device::new(&device.instance, &device.device),
            runs: Vec::new(),
            uploads: Vec::new(),
            waits: Vec::new(),
            frame_scratch: FrameScratch::default(),
            uniform_align: limits.min_uniform_buffer_offset_alignment.max(16) as usize,
            downscale: Filter::Linear,
            upscale: Filter::Linear,
            simple_corners: false,
            implicit_sync: true,
            timing_gpu: true,
            finished: VecDeque::new(),
            timing_passes: false,
            passes: Vec::new(),
            heap: Arc::new(Heap::new(device)),
            shared_image_memory_bits: None,
            held: Arc::default(),
            staging: Arc::default(),
            released: Arc::default(),
            timeline: Timeline::new(device)?,
            open: None,
        };
        let filter = |filter: Filter| match filter {
            Filter::Linear => vk::Filter::LINEAR,
            Filter::Nearest => vk::Filter::NEAREST,
        };
        for (at, (down, up)) in [
            (Filter::Linear, Filter::Linear),
            (Filter::Linear, Filter::Nearest),
            (Filter::Nearest, Filter::Linear),
            (Filter::Nearest, Filter::Nearest),
        ]
        .into_iter()
        .enumerate()
        {
            let info = vk::SamplerCreateInfo::default()
                .min_filter(filter(down))
                .mag_filter(filter(up))
                .mipmap_mode(vk::SamplerMipmapMode::NEAREST)
                .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
                .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE)
                .address_mode_w(vk::SamplerAddressMode::CLAMP_TO_EDGE)
                .max_lod(0.25);
            // SAFETY: the info is valid for the call.
            renderer.samplers[at] =
                unsafe { device.device.create_sampler(&info, None) }.called("making a sampler")?;
        }
        Ok(renderer)
    }

    pub fn device(&self) -> &Arc<Device> {
        &self.device
    }

    /// Whether the renderer's logical device has been lost.
    pub fn device_lost(&self) -> bool {
        self.device.is_lost()
    }

    pub(crate) fn sampler(&self) -> vk::Sampler {
        let at = match (self.downscale, self.upscale) {
            (Filter::Linear, Filter::Linear) => 0,
            (Filter::Linear, Filter::Nearest) => 1,
            (Filter::Nearest, Filter::Linear) => 2,
            (Filter::Nearest, Filter::Nearest) => 3,
        };
        self.samplers[at]
    }

    pub(crate) fn linear_sampler(&self) -> vk::Sampler {
        self.samplers[0]
    }

    /// Makes `shader` known, to draw with.
    ///
    /// # Errors
    /// When the GPU refuses it.
    pub fn register(&self, shader: &Shader) -> Result<(), VulkanError> {
        self.pipelines.register(shader)
    }

    /// Has the next run wait for `sync_file` before any of its commands.
    pub fn wait(&mut self, sync_file: OwnedFd) {
        self.waits.push(sync_file);
    }

    /// Whether runs touching a dmabuf wait for its fences first.
    pub fn waits_on_dmabufs(&self) -> bool {
        self.implicit_sync
    }

    /// Whether a run submitted is not known to have ended: what it keeps
    /// alive is let go of at the first cleanup after it does.
    pub fn running(&self) -> bool {
        !self.device.is_lost() && self.runs.iter().any(|run| run.commands.ticket().is_some())
    }

    /// Whether dropped dmabufs, heap blocks, or staging buffers are waiting to
    /// be freed.
    pub fn has_released(&self) -> bool {
        self.released.has_pending()
            || self.heap.has_pending_free()
            || self.staging.has_pending_free()
    }

    /// Lets go of finished runs and, when no GPU work is in flight or recorded,
    /// frees all queued dmabufs, deferred heap/staging memory, and kept file
    /// descriptors without waiting for another frame to be submitted.
    pub fn flush_idle(&mut self) {
        self.cleanup();
        if self.device.is_lost() {
            self.released.free_all();
            self.heap.drain_pending();
            self.staging.drain_pending();
            return;
        }
        if self.open.is_some() || self.running() {
            self.released.close_reached(&self.timeline);
            return;
        }
        self.released.free_idle(&self.timeline);
        self.heap.drain_pending();
        self.staging.drain_pending();
    }

    /// When the first buffer or memory kept for reuse is let go of, for
    /// what is kept while nothing is drawn not to stay for good.
    pub fn spares_until(&self) -> Option<Instant> {
        self.staging
            .until()
            .into_iter()
            .chain(self.heap.until())
            .min()
    }

    /// What the textures alive hold, by what each is for, most first; and
    /// how many bytes are kept for reuse.
    pub fn gpu_memory(&self) -> (Vec<Holding>, u64) {
        (
            self.held.holdings(),
            self.heap.unused() + self.staging.bytes(),
        )
    }

    /// Destroys the buffers and frees the memory kept for reuse longer than
    /// they are kept for.
    pub fn let_go_of_spares(&self, now: Instant) {
        self.staging.let_go(now);
        self.heap.let_go(now);
    }

    /// Destroys the buffers kept for reuse and the memory no image is in,
    /// for memory that runs short.
    pub fn let_go_of_all_spares(&self) {
        self.heap.let_go_of_empty();
        self.staging.let_go_of_all();
    }

    /// Allocates at most one spare shared image memory block toward
    /// `target_bytes` (capped to a small fraction of device-local memory) so
    /// later small-image allocations avoid main-thread allocation stalls.
    /// Returns `true` when a block was allocated.
    ///
    /// # Errors
    /// When the device is lost or has no matching device-local memory.
    pub fn warm_shared_block(&mut self, target_bytes: u64) -> Result<bool, VulkanError> {
        let bits = self.shared_image_memory_bits()?;
        self.heap.warm_shared_block(bits, target_bytes)
    }

    fn shared_image_memory_bits(&mut self) -> Result<u32, VulkanError> {
        if let Some(bits) = self.shared_image_memory_bits {
            return Ok(bits);
        }
        self.device.ensure_alive("probing image memory")?;
        let usage = vk::ImageUsageFlags::SAMPLED
            | vk::ImageUsageFlags::COLOR_ATTACHMENT
            | vk::ImageUsageFlags::TRANSFER_SRC
            | vk::ImageUsageFlags::TRANSFER_DST;
        let info = vk::ImageCreateInfo::default()
            .image_type(vk::ImageType::TYPE_2D)
            .format(vk::Format::R8G8B8A8_UNORM)
            .extent(vk::Extent3D {
                width: 1,
                height: 1,
                depth: 1,
            })
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1)
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(usage)
            .initial_layout(vk::ImageLayout::UNDEFINED);
        let raw = &self.device.device;
        // SAFETY: the info is valid for the call.
        let image = unsafe { raw.create_image(&info, None) }
            .called_on(&self.device, "probing image memory")?;
        // SAFETY: the image was just created on this device.
        let requirements = unsafe { raw.get_image_memory_requirements(image) };
        // SAFETY: the image was never bound or used and is destroyed immediately.
        unsafe { raw.destroy_image(image, None) };
        self.shared_image_memory_bits = Some(requirements.memory_type_bits);
        Ok(requirements.memory_type_bits)
    }

    /// Lets go of what ended runs used.
    pub fn cleanup(&mut self) {
        let _ = self.timeline.read();
        for run in &self.runs {
            run.commands.known_done();
        }
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        // Wait only on this renderer's timeline runs so dropping one Renderer
        // never races concurrent queue submissions on a shared Arc<Device>.
        self.open = None;
        let mut all_idle = true;
        for run in self.runs.drain(..) {
            if let Err(error) = run.commands.wait_for_drop(Some(Duration::from_secs(1)))
                && !error.is_device_lost()
                && !self.device.is_lost()
            {
                all_idle = false;
            }
        }
        self.uploads.clear();
        if all_idle || self.device.is_lost() {
            // SAFETY: every run of this renderer finished or the device is lost.
            unsafe {
                for sampler in self.samplers {
                    self.device.device.destroy_sampler(sampler, None);
                }
            }
        }
    }
}

pub(crate) fn standard_push_bytes(
    renderer: &Renderer,
    standard: &Standard,
    format: vk::Format,
) -> [u8; size_of::<Standard>()] {
    let standard = Standard {
        simple_corners: if renderer.simple_corners { 1.0 } else { 0.0 },
        dither_step: crate::format::dither_step(format),
        ..*standard
    };
    standard.bytes()
}

pub(crate) fn push_standard_bytes(
    renderer: &Renderer,
    buffer: vk::CommandBuffer,
    layout: vk::PipelineLayout,
    bytes: &[u8; size_of::<Standard>()],
) {
    // SAFETY: the buffer is recording with `layout`, whose range covers the
    // standard push constants for both stages.
    unsafe {
        renderer.device.device.cmd_push_constants(
            buffer,
            layout,
            vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT,
            0,
            bytes,
        );
    }
}

#[cfg(test)]
mod tests;
