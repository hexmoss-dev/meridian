use std::{
    os::fd::{FromRawFd, OwnedFd},
    ptr,
    rc::Rc,
};

use ash::vk;

use crate::{
    gpu::{
        Called, ColorEncoding, Commands, Decoding, Gpu, GpuError, Image, Planes, Readable,
        color_range,
    },
    h264, h265,
};

use super::{
    Output, VideoDecoder,
    session::{Capabilities, Profile, format, video_image, with_profile},
    to_rgb::ToRgb,
};

const LINEAR: u64 = 0;
const NV12: u32 = u32::from_le_bytes(*b"NV12");
const P010: u32 = u32::from_le_bytes(*b"P010");
const XRGB8888: u32 = u32::from_le_bytes(*b"XR24");
const START_CODE: [u8; 3] = [0, 0, 1];
/// Display engines want rows at least this far apart in a linear buffer.
const ROW_ALIGNMENT: u32 = 256;
const PLANE_ALIGNMENT: u32 = 4096;

pub(super) struct Bitstream {
    gpu: Rc<Gpu>,
    pub(super) buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    mapped: *mut u8,
    pub(super) size: usize,
}

impl Bitstream {
    pub(super) fn new(gpu: &Rc<Gpu>, size: usize, profile_kind: Profile) -> Result<Self, GpuError> {
        let device = &gpu.device;
        let buffer = with_profile(profile_kind, |profile| {
            let profiles = std::slice::from_ref(profile);
            let mut list = vk::VideoProfileListInfoKHR::default().profiles(profiles);
            let info = vk::BufferCreateInfo::default()
                .size(size as u64)
                .usage(vk::BufferUsageFlags::VIDEO_DECODE_SRC_KHR)
                .sharing_mode(vk::SharingMode::EXCLUSIVE)
                .push_next(&mut list);
            // SAFETY: the info is valid for the call.
            unsafe { device.create_buffer(&info, None) }.called("making the decoder's input")
        })?;
        // SAFETY: the buffer was just made.
        let requirements = unsafe { device.get_buffer_memory_requirements(buffer) };
        let memory = gpu
            .allocate(
                requirements,
                vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
                "the decoder's input",
            )
            .inspect_err(|_| {
                // SAFETY: the buffer is not used.
                unsafe { device.destroy_buffer(buffer, None) };
            })?;
        let mut made = Self {
            gpu: Rc::clone(gpu),
            buffer,
            memory,
            mapped: ptr::null_mut(),
            size,
        };
        // SAFETY: the memory was allocated for this buffer, and stays mapped
        // for as long as it lives.
        unsafe {
            device
                .bind_buffer_memory(buffer, memory, 0)
                .called("making the decoder's input")?;
            made.mapped = device
                .map_memory(memory, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty())
                .called("mapping the decoder's input")?
                .cast();
        }
        Ok(made)
    }

    pub(super) fn fill(&mut self, units: &[&[u8]]) -> Option<(Vec<u32>, usize)> {
        let needed = units.iter().try_fold(0usize, |acc, unit| {
            acc.checked_add(unit.len())?.checked_add(START_CODE.len())
        })?;
        if needed > self.size {
            return None;
        }
        let mut offsets = Vec::with_capacity(units.len());
        let mut at = 0;
        for unit in units {
            offsets.push(u32::try_from(at).ok()?);
            for part in [&START_CODE[..], unit] {
                // SAFETY: the memory is mapped whole, what fits was checked and
                // the GPU reads nothing until the run after this.
                unsafe {
                    ptr::copy_nonoverlapping(part.as_ptr(), self.mapped.add(at), part.len());
                }
                at += part.len();
            }
        }
        // What is rounded up to the GPU's alignment has to be something.
        // SAFETY: as above.
        unsafe { ptr::write_bytes(self.mapped.add(at), 0, self.size - at) };
        Some((offsets, at))
    }
}

impl Drop for Bitstream {
    fn drop(&mut self) {
        let device = &self.gpu.device;
        // SAFETY: the decoder waits for every run before dropping this.
        unsafe {
            if !self.mapped.is_null() {
                device.unmap_memory(self.memory);
            }
            device.destroy_buffer(self.buffer, None);
            device.free_memory(self.memory, None);
        }
    }
}

pub(super) struct Exported {
    gpu: Rc<Gpu>,
    pub(super) buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    pub(super) size: u64,
}

impl Exported {
    fn new(
        gpu: &Rc<Gpu>,
        size: u64,
        usage: vk::BufferUsageFlags,
        export: bool,
    ) -> Result<(Self, Option<OwnedFd>), GpuError> {
        let device = &gpu.device;
        let handles = if export {
            vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT
        } else {
            vk::ExternalMemoryHandleTypeFlags::empty()
        };
        let mut external = vk::ExternalMemoryBufferCreateInfo::default().handle_types(handles);
        let info = vk::BufferCreateInfo::default()
            .size(size)
            .usage(usage)
            .sharing_mode(vk::SharingMode::EXCLUSIVE)
            .push_next(&mut external);
        // SAFETY: the info is valid for the call.
        let buffer = unsafe { device.create_buffer(&info, None) }
            .called("making a decoded picture's buffer")?;
        // SAFETY: the buffer was just made.
        let requirements = unsafe { device.get_buffer_memory_requirements(buffer) };
        let destroy = |error| {
            // SAFETY: the buffer is not used.
            unsafe { device.destroy_buffer(buffer, None) };
            error
        };
        let index = gpu
            .memory_type(
                requirements.memory_type_bits,
                vk::MemoryPropertyFlags::DEVICE_LOCAL,
            )
            .or_else(|| {
                gpu.memory_type(
                    requirements.memory_type_bits,
                    vk::MemoryPropertyFlags::empty(),
                )
            })
            .ok_or_else(|| destroy(GpuError::NoMemory("a decoded picture")))?;
        let mut dedicated = vk::MemoryDedicatedAllocateInfo::default().buffer(buffer);
        let mut exporting = vk::ExportMemoryAllocateInfo::default().handle_types(handles);
        let allocate = vk::MemoryAllocateInfo::default()
            .allocation_size(requirements.size)
            .memory_type_index(index)
            .push_next(&mut dedicated)
            .push_next(&mut exporting);
        // SAFETY: the chain is valid for the call.
        let memory = unsafe { device.allocate_memory(&allocate, None) }
            .called("making a decoded picture's buffer")
            .map_err(destroy)?;
        let made = Self {
            gpu: Rc::clone(gpu),
            buffer,
            memory,
            size,
        };
        // SAFETY: the memory was allocated for this buffer.
        unsafe { device.bind_buffer_memory(buffer, memory, 0) }
            .called("making a decoded picture's buffer")?;
        let fd = if export {
            let info = vk::MemoryGetFdInfoKHR::default()
                .memory(memory)
                .handle_type(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
            // SAFETY: the memory was made to be exported so, and the descriptor
            // is ours to own.
            let fd = unsafe { gpu.memory_fd.get_memory_fd(&info) }
                .called("handing over a decoded picture's buffer")?;
            // SAFETY: as above.
            Some(unsafe { OwnedFd::from_raw_fd(fd) })
        } else {
            None
        };
        Ok((made, fd))
    }
}

impl Drop for Exported {
    fn drop(&mut self) {
        let device = &self.gpu.device;
        // SAFETY: the decoder waits for every run before dropping this.
        unsafe {
            device.destroy_buffer(self.buffer, None);
            device.free_memory(self.memory, None);
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Layout {
    pub(super) shown: (u32, u32),
    pub(super) bytes: u32,
    pub(super) offset: (u32, u32),
    pub(super) stride: u32,
    pub(super) chroma_at: u32,
    pub(super) size: u64,
}

pub(super) fn h265_crop_offset(sps: &h265::Sps) -> (u32, u32) {
    sps.crop
        .map_or((0, 0), |[left, _, top, _]| (2 * left, 2 * top))
}

impl Layout {
    pub(super) fn of_parts(shown: (u32, u32), offset: (u32, u32), bytes: u32) -> Option<Self> {
        if shown.0 == 0 || shown.1 == 0 {
            return None;
        }
        let stride = shown
            .0
            .checked_mul(bytes)?
            .checked_next_multiple_of(ROW_ALIGNMENT)?;
        let luma_bytes = stride.checked_mul(shown.1)?;
        let chroma_at = luma_bytes.checked_next_multiple_of(PLANE_ALIGNMENT)?;
        let chroma_bytes = u64::from(stride).checked_mul(u64::from(shown.1.div_ceil(2)))?;
        let size = u64::from(chroma_at).checked_add(chroma_bytes)?;
        Some(Self {
            shown,
            bytes,
            offset,
            stride,
            chroma_at,
            size,
        })
    }

    pub(super) fn of(sps: &h265::Sps) -> Option<Self> {
        Self::of_parts(sps.shown_size(), h265_crop_offset(sps), sps.depth().bytes())
    }

    pub(super) fn of_h264(sps: &h264::Sps) -> Option<Self> {
        Self::of_parts(sps.shown_size(), sps.crop_offset(), 1)
    }
}

pub(super) struct Slots {
    gpu: Rc<Gpu>,
    pub(super) images: Vec<Image>,
    pub(super) views: Vec<vk::ImageView>,
    pub(super) apart: Option<Image>,
}

impl Slots {
    pub(super) fn image_and_layer(&self, slot: usize) -> (vk::Image, u32) {
        match self.images.as_slice() {
            [one] => (one.image, slot as u32),
            images => (images[slot].image, 0),
        }
    }
}

impl Drop for Slots {
    fn drop(&mut self) {
        for view in self.views.drain(..) {
            // SAFETY: views were created on `self.gpu` and destroyed before `self.images`.
            unsafe { self.gpu.device.destroy_image_view(view, None) };
        }
    }
}

pub(super) fn make_slots(
    gpu: &Rc<Gpu>,
    (decoding, profile_kind): (&Decoding, Profile),
    capabilities: &Capabilities,
    coded: (u32, u32),
    count: usize,
) -> Result<Slots, GpuError> {
    let dpb = vk::ImageUsageFlags::VIDEO_DECODE_DPB_KHR;
    let written = vk::ImageUsageFlags::VIDEO_DECODE_DST_KHR | vk::ImageUsageFlags::TRANSFER_SRC;
    let slot_usage = if capabilities.coincide {
        dpb | written
    } else {
        dpb
    };
    let slot_format = format(gpu, decoding, profile_kind, slot_usage)?;
    let images = if capabilities.separate_references {
        (0..count)
            .map(|_| {
                video_image(
                    gpu,
                    (decoding, profile_kind),
                    &slot_format,
                    slot_usage,
                    coded,
                    1,
                )
            })
            .collect::<Result<Vec<_>, _>>()?
    } else {
        vec![video_image(
            gpu,
            (decoding, profile_kind),
            &slot_format,
            slot_usage,
            coded,
            count as u32,
        )?]
    };
    let apart = if capabilities.coincide {
        None
    } else {
        let format = format(gpu, decoding, profile_kind, written)?;
        Some(video_image(
            gpu,
            (decoding, profile_kind),
            &format,
            written,
            coded,
            1,
        )?)
    };
    let mut slots = Slots {
        gpu: Rc::clone(gpu),
        images,
        views: Vec::with_capacity(count),
        apart,
    };
    for slot in 0..count {
        let (image, layer) = slots.image_and_layer(slot);
        let info = vk::ImageViewCreateInfo::default()
            .image(image)
            .view_type(vk::ImageViewType::TYPE_2D)
            .format(slot_format.format)
            .subresource_range(color_range().base_array_layer(layer));
        // SAFETY: the info is valid for the call.
        let view = unsafe { gpu.device.create_image_view(&info, None) }
            .called("making the decoder's slots")?;
        slots.views.push(view);
    }
    Ok(slots)
}

pub(super) type Outputs = (Vec<Exported>, Vec<Planes>, Option<(Exported, ToRgb)>);

pub(super) fn make_outputs(
    gpu: &Rc<Gpu>,
    layout: Layout,
    output: Output,
    signal: h265::Signal,
    count: usize,
) -> Result<Outputs, GpuError> {
    let (width, height) = layout.shown;
    let rgb_stride = width
        .checked_mul(4)
        .and_then(|row| row.checked_next_multiple_of(ROW_ALIGNMENT))
        .ok_or(GpuError::TooLarge(layout.shown))?;
    let rgb_size = u64::from(rgb_stride)
        .checked_mul(u64::from(height))
        .ok_or(GpuError::TooLarge(layout.shown))?;
    let (size, usage) = match output {
        Output::Yuv => (
            layout.size,
            vk::BufferUsageFlags::TRANSFER_DST | vk::BufferUsageFlags::TRANSFER_SRC,
        ),
        Output::Rgb => (
            rgb_size,
            vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::TRANSFER_SRC,
        ),
    };
    let mut outputs = Vec::with_capacity(count);
    let mut buffers = Vec::with_capacity(count);
    for _ in 0..count {
        let (exported, fd) = Exported::new(gpu, size, usage, true)?;
        let fd = fd.ok_or(GpuError::NoMemory("a decoded picture"))?;
        let cloned = |fd: &OwnedFd| {
            fd.try_clone().map_err(|_| {
                GpuError::Call(
                    "handing over a decoded picture's buffer",
                    vk::Result::ERROR_TOO_MANY_OBJECTS,
                )
            })
        };
        let planes = match output {
            Output::Yuv => vec![
                (cloned(&fd)?, 0, layout.stride),
                (fd, layout.chroma_at, layout.stride),
            ],
            Output::Rgb => vec![(fd, 0, rgb_stride)],
        };
        buffers.push(Planes {
            fourcc: match (output, layout.bytes) {
                (Output::Yuv, 1) => NV12,
                (Output::Yuv, _) => P010,
                (Output::Rgb, _) => XRGB8888,
            },
            modifier: LINEAR,
            width,
            height,
            planes,
            encoding: ColorEncoding::default(),
        });
        outputs.push(exported);
    }
    let converting = match output {
        Output::Yuv => None,
        Output::Rgb => {
            let (nv12, _) = Exported::new(
                gpu,
                layout.size,
                vk::BufferUsageFlags::TRANSFER_DST | vk::BufferUsageFlags::STORAGE_BUFFER,
                false,
            )?;
            let targets: Vec<_> = outputs.iter().map(|output| output.buffer).collect();
            let to_rgb = ToRgb::new(
                gpu,
                nv12.buffer,
                &targets,
                layout.shown,
                (layout.stride, layout.chroma_at, rgb_stride / 4),
                signal,
            )?;
            Some((nv12, to_rgb))
        }
    };
    Ok((outputs, buffers, converting))
}

impl VideoDecoder {
    /// Copies the decoded output buffer at `slot` from device memory into a
    /// host-readable `Vec<u8>` via a GPU staging copy. Works even when exported
    /// DMABUFs reside in non-mappable `DEVICE_LOCAL` VRAM.
    ///
    /// # Errors
    /// When `slot` is out of range or the GPU copy fails.
    pub fn read_back_slot(&self, slot: usize) -> Result<Vec<u8>, GpuError> {
        let exported = self.outputs.get(slot).ok_or(GpuError::NoDecoder)?;
        let size = exported.size;
        let readable = Readable::new(&self.gpu, size as usize, vk::BufferUsageFlags::TRANSFER_DST)?;
        let commands = Commands::new(&self.gpu, self.gpu.family)?;
        // SAFETY: `commands` is freshly created and idle.
        let cmd = unsafe { commands.begin()? };
        let region = vk::BufferCopy::default().size(size);
        let acquire = vk::BufferMemoryBarrier2::default()
            .src_stage_mask(vk::PipelineStageFlags2::TOP_OF_PIPE)
            .dst_stage_mask(vk::PipelineStageFlags2::COPY)
            .dst_access_mask(vk::AccessFlags2::TRANSFER_READ)
            .src_queue_family_index(vk::QUEUE_FAMILY_FOREIGN_EXT)
            .dst_queue_family_index(self.gpu.family)
            .buffer(exported.buffer)
            .size(vk::WHOLE_SIZE);
        let release = vk::BufferMemoryBarrier2::default()
            .src_stage_mask(vk::PipelineStageFlags2::COPY)
            .src_access_mask(vk::AccessFlags2::TRANSFER_READ)
            .dst_stage_mask(vk::PipelineStageFlags2::BOTTOM_OF_PIPE)
            .src_queue_family_index(self.gpu.family)
            .dst_queue_family_index(vk::QUEUE_FAMILY_FOREIGN_EXT)
            .buffer(exported.buffer)
            .size(vk::WHOLE_SIZE);
        let to_host = vk::MemoryBarrier2::default()
            .src_stage_mask(vk::PipelineStageFlags2::COPY)
            .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
            .dst_stage_mask(vk::PipelineStageFlags2::HOST)
            .dst_access_mask(vk::AccessFlags2::HOST_READ);
        // SAFETY: `exported.buffer` was created with `TRANSFER_SRC` and previous
        // decode/copy submissions have already completed before `take()`.
        unsafe {
            self.gpu.device.cmd_pipeline_barrier2(
                cmd,
                &vk::DependencyInfo::default()
                    .buffer_memory_barriers(std::slice::from_ref(&acquire)),
            );
            self.gpu
                .device
                .cmd_copy_buffer(cmd, exported.buffer, readable.buffer, &[region]);
            self.gpu.device.cmd_pipeline_barrier2(
                cmd,
                &vk::DependencyInfo::default()
                    .memory_barriers(std::slice::from_ref(&to_host))
                    .buffer_memory_barriers(std::slice::from_ref(&release)),
            );
        }
        // SAFETY: `cmd` was recorded for `self.gpu.queue` and resources outlive `wait()`.
        unsafe { commands.run(self.gpu.queue, &[], &[])? };
        commands.wait()?;
        // SAFETY: `commands.wait()` completed above, so the copy finished.
        Ok(unsafe { readable.bytes() }.to_vec())
    }

    fn copy_source(&self, slot: usize) -> (vk::Image, u32, vk::ImageLayout) {
        if let Some(apart) = &self.slots.apart {
            (apart.image, 0, vk::ImageLayout::VIDEO_DECODE_DST_KHR)
        } else {
            let (image, layer) = self.slots.image_and_layer(slot);
            (image, layer, vk::ImageLayout::VIDEO_DECODE_DPB_KHR)
        }
    }

    fn handover_barrier(&self, target: vk::Buffer) -> vk::BufferMemoryBarrier2<'static> {
        let (from_stage, from_access) = if self.converting.is_some() {
            (
                vk::PipelineStageFlags2::COMPUTE_SHADER,
                vk::AccessFlags2::SHADER_WRITE,
            )
        } else {
            (
                vk::PipelineStageFlags2::COPY,
                vk::AccessFlags2::TRANSFER_WRITE,
            )
        };
        vk::BufferMemoryBarrier2::default()
            .src_stage_mask(from_stage)
            .src_access_mask(from_access)
            .src_queue_family_index(self.gpu.family)
            .dst_queue_family_index(vk::QUEUE_FAMILY_FOREIGN_EXT)
            .buffer(target)
            .size(vk::WHOLE_SIZE)
    }

    pub(super) fn record_copying(&mut self, slot: usize, output: usize) -> Result<(), GpuError> {
        let device = &self.gpu.device;
        let (image, layer, resting) = self.copy_source(slot);
        let picture_range = color_range().base_array_layer(layer);
        let readable = vk::ImageMemoryBarrier2::default()
            .src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
            .dst_stage_mask(vk::PipelineStageFlags2::COPY)
            .dst_access_mask(vk::AccessFlags2::TRANSFER_READ)
            .old_layout(resting)
            .new_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL)
            .image(image)
            .subresource_range(picture_range);
        let regions = plane_copy_regions(self.layout, layer);
        let target = self.outputs[output].buffer;
        let copied_to = self
            .converting
            .as_ref()
            .map_or(target, |(nv12, _)| nv12.buffer);
        // The compositor reads the buffer next, and the slot may be referred
        // to or decoded over.
        let handed_over = self.handover_barrier(target);
        let back = vk::ImageMemoryBarrier2::default()
            .src_stage_mask(vk::PipelineStageFlags2::COPY)
            .dst_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
            .old_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL)
            .new_layout(resting)
            .image(image)
            .subresource_range(picture_range);
        // SAFETY: previous copy run was awaited before recording again.
        let commands = unsafe { self.copying.begin()? };
        // SAFETY: the commands are recording on the family that copies and
        // computes, and all they refer to lives through the run.
        unsafe {
            device.cmd_pipeline_barrier2(
                commands,
                &vk::DependencyInfo::default()
                    .image_memory_barriers(std::slice::from_ref(&readable)),
            );
            device.cmd_copy_image_to_buffer(
                commands,
                image,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                copied_to,
                &regions,
            );
            if let Some((_, to_rgb)) = &self.converting {
                let read = vk::MemoryBarrier2::default()
                    .src_stage_mask(vk::PipelineStageFlags2::COPY)
                    .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
                    .dst_stage_mask(vk::PipelineStageFlags2::COMPUTE_SHADER)
                    .dst_access_mask(vk::AccessFlags2::SHADER_READ);
                device.cmd_pipeline_barrier2(
                    commands,
                    &vk::DependencyInfo::default().memory_barriers(std::slice::from_ref(&read)),
                );
                to_rgb.record(commands, output);
            }
            device.cmd_pipeline_barrier2(
                commands,
                &vk::DependencyInfo::default()
                    .buffer_memory_barriers(std::slice::from_ref(&handed_over))
                    .image_memory_barriers(std::slice::from_ref(&back)),
            );
        }
        let stage = vk::PipelineStageFlags2::ALL_COMMANDS;
        let wait = [self.timeline.at(self.value, stage)];
        self.value += 1;
        // SAFETY: `commands` was recorded for `self.gpu.queue` with valid timeline semaphores.
        unsafe {
            self.copying.run(
                self.gpu.queue,
                &wait,
                &[self.timeline.at(self.value, stage)],
            )
        }
    }
}

fn plane_copy_regions(layout: Layout, layer: u32) -> [vk::BufferImageCopy; 2] {
    let plane = |aspect, at: u32, row: u32, divisor: u32| {
        vk::BufferImageCopy::default()
            .buffer_offset(u64::from(at))
            .buffer_row_length(row)
            .image_subresource(
                vk::ImageSubresourceLayers::default()
                    .aspect_mask(aspect)
                    .base_array_layer(layer)
                    .layer_count(1),
            )
            .image_offset(vk::Offset3D {
                x: (layout.offset.0 / divisor).cast_signed(),
                y: (layout.offset.1 / divisor).cast_signed(),
                z: 0,
            })
            .image_extent(vk::Extent3D {
                width: layout.shown.0 / divisor,
                height: layout.shown.1 / divisor,
                depth: 1,
            })
    };
    // Rows are told in texels: a sample of luma, a pair of chroma's.
    [
        plane(
            vk::ImageAspectFlags::PLANE_0,
            0,
            layout.stride / layout.bytes,
            1,
        ),
        plane(
            vk::ImageAspectFlags::PLANE_1,
            layout.chroma_at,
            layout.stride / (2 * layout.bytes),
            2,
        ),
    ]
}
