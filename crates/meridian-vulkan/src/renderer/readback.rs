use std::{fmt, os::fd::BorrowedFd, sync::Arc, time::Duration};

use ash::vk;
use rustix::event::{PollFd, PollFlags, Timespec, poll};

use crate::{
    Host, Image, Mapped, Standard, VulkanError, color_range, image::optimal_features, modifiers,
};

use super::{
    Renderer,
    barriers::{Use, after, before},
    recording::{Ended, Recording},
    staging::room_for,
    texture::{Region, Storage, Texture},
};

/// A picture read back from a texture, there once the run that copies it
/// ends.
pub struct Readback {
    /// Kept between readbacks, so it may hold more than this one's bytes.
    mapped: Arc<Mapped>,
    bytes: usize,
    ended: Ended,
    width: u32,
    height: u32,
    swapped: bool,
    /// Copied from a texture whose fourth channel is padding.
    opaque: bool,
    halves: bool,
    converted: bool,
}

impl fmt::Debug for Readback {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Readback")
            .field("width", &self.width)
            .field("height", &self.height)
            .finish_non_exhaustive()
    }
}

impl Readback {
    /// Whether the GPU is done copying, without waiting.
    ///
    /// # Errors
    /// When the GPU is lost.
    pub fn ready(&self) -> Result<bool, VulkanError> {
        self.ended.reached()
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// The sync file that signals once the picture is there; none when it
    /// was there as the copy was submitted.
    pub fn sync_file(&self) -> Option<BorrowedFd<'_>> {
        self.ended.sync_file()
    }

    /// The picture as red, green, blue and alpha bytes, rows top first,
    /// waiting for the GPU to copy it.
    ///
    /// # Errors
    /// When waiting for the GPU fails.
    pub fn rgba(&self) -> Result<Vec<u8>, VulkanError> {
        if self.halves {
            return Err(VulkanError::Misuse("half floats read back as bytes"));
        }
        self.ended.wait(None)?;
        // SAFETY: `self.ended.wait(None)` completed, so the GPU copy finished
        // writing to `self.mapped`.
        let mut pixels = unsafe { self.mapped.bytes() }[..self.bytes].to_vec();
        for pixel in pixels.as_chunks_mut::<4>().0 {
            if self.swapped {
                pixel.swap(0, 2);
            }
            if self.opaque {
                pixel[3] = u8::MAX;
            }
        }
        Ok(pixels)
    }

    /// The picture's bytes as its texture holds them, rows top first,
    /// waiting for the GPU to copy it: blue first from a texture that
    /// keeps blue first, as shared memory's ARGB8888 does.
    ///
    /// # Errors
    /// When waiting for the GPU fails, or it was read as half floats or
    /// converted from another format.
    pub fn stored(&self) -> Result<&[u8], VulkanError> {
        if self.halves || self.converted {
            return Err(VulkanError::Misuse(
                "bytes read back as stored from another format",
            ));
        }
        self.ended.wait(None)?;
        // SAFETY: `self.ended.wait(None)` completed, so the GPU copy finished
        // writing to `self.mapped`.
        Ok(&unsafe { self.mapped.bytes() }[..self.bytes])
    }

    /// The picture's bytes as its texture holds them, rows top first,
    /// returning `Ok(None)` while the GPU copy is still running.
    ///
    /// # Errors
    /// When the GPU is lost, or it was read as half floats or converted from
    /// another format.
    pub fn try_stored(&self) -> Result<Option<&[u8]>, VulkanError> {
        if self.halves || self.converted {
            return Err(VulkanError::Misuse(
                "bytes read back as stored from another format",
            ));
        }
        if !self.ready()? {
            return Ok(None);
        }
        // SAFETY: `self.ready()?` returned `true`, so the GPU copy finished
        // writing to `self.mapped`.
        Ok(Some(&unsafe { self.mapped.bytes() }[..self.bytes]))
    }

    /// The picture as red, green, blue and alpha, rows top first, as the
    /// half floats it was read from held them, waiting for the GPU to copy
    /// it.
    ///
    /// # Errors
    /// When waiting for the GPU fails, or it was read as bytes.
    pub fn halves(&self) -> Result<Vec<[f32; 4]>, VulkanError> {
        if !self.halves {
            return Err(VulkanError::Misuse("bytes read back as half floats"));
        }
        self.ended.wait(None)?;
        // SAFETY: `self.ended.wait(None)` completed, so the GPU copy finished
        // writing to `self.mapped`.
        Ok(unsafe { self.mapped.bytes() }[..self.bytes]
            .as_chunks::<8>()
            .0
            .iter()
            .map(|texel| {
                let channel = |at: usize| half(u16::from_le_bytes([texel[at], texel[at + 1]]));
                [channel(0), channel(2), channel(4), channel(6)]
            })
            .collect())
    }
}

fn half(bits: u16) -> f32 {
    let sign = if bits & 0x8000 == 0 { 1.0 } else { -1.0 };
    let exponent = i32::from((bits >> 10) & 0x1f);
    let fraction = f32::from(bits & 0x3ff);
    sign * match exponent {
        0 => fraction * 2_f32.powi(-24),
        0x1f if fraction == 0.0 => f32::INFINITY,
        0x1f => f32::NAN,
        _ => (1.0 + fraction / 1024.0) * 2_f32.powi(exponent - 15),
    }
}

/// Waits for a sync file to signal, `timeout` at most.
///
/// # Errors
/// When polling it fails.
pub fn wait_for(sync_file: BorrowedFd<'_>, timeout: Option<Duration>) -> Result<bool, VulkanError> {
    let timeout = timeout.map(|timeout| Timespec {
        tv_sec: timeout.as_secs().cast_signed(),
        tv_nsec: i64::from(timeout.subsec_nanos()),
    });
    let mut fds = [PollFd::new(&sync_file, PollFlags::IN)];
    loop {
        match poll(&mut fds, timeout.as_ref()) {
            Ok(ready) => return Ok(ready > 0),
            Err(rustix::io::Errno::INTR) => {}
            Err(error) => {
                return Err(VulkanError::System(
                    "waiting for a sync file",
                    std::io::Error::from(error),
                ));
            }
        }
    }
}

impl Renderer {
    /// Copies `region` of `texture` back, as red, green, blue and alpha
    /// bytes: directly from an 8-bit texture, converted on the way from
    /// any other.
    ///
    /// # Errors
    /// When the GPU cannot copy it or there is no memory to copy it into.
    pub fn read(&mut self, texture: &Texture, region: Region) -> Result<Readback, VulkanError> {
        self.copy_back(texture, region, false)
    }

    /// Copies `region` of a texture of half floats back as it is, with
    /// none of the precision bytes would lose: for [`Readback::halves`].
    ///
    /// # Errors
    /// When the texture is not of half floats, the GPU cannot copy it or
    /// there is no memory to copy it into.
    pub fn read_halves(
        &mut self,
        texture: &Texture,
        region: Region,
    ) -> Result<Readback, VulkanError> {
        if texture.format().vk != vk::Format::R16G16B16A16_SFLOAT {
            return Err(VulkanError::Misuse("half floats read from another format"));
        }
        self.copy_back(texture, region, true)
    }

    fn copy_back(
        &mut self,
        texture: &Texture,
        region: Region,
        halves: bool,
    ) -> Result<Readback, VulkanError> {
        self.device.ensure_alive("reading an image")?;
        if !texture.on(&self.device) {
            return Err(VulkanError::Misuse("a texture of another GPU"));
        }
        let region = region.within(texture.size());
        if region.width == 0 || region.height == 0 {
            return Err(VulkanError::Misuse("nothing to read back"));
        }
        let format = texture.format();
        let eight_bit = [vk::Format::R8G8B8A8_UNORM, vk::Format::B8G8R8A8_UNORM];
        let direct = halves || eight_bit.contains(&format.vk);
        if !direct && !self.can_blit_converted(texture) {
            if texture.drawable_from() && !format.yuv {
                return self.render_converted(texture, region);
            }
            return Err(VulkanError::Misuse(
                "a format or modifier that cannot be converted for readback",
            ));
        }
        if !texture.readable() {
            return Err(VulkanError::Misuse(
                "a dmabuf whose modifier cannot be copied from",
            ));
        }
        let texel = if halves { 8 } else { 4 };
        let bytes = (region.width as usize)
            .checked_mul(region.height as usize)
            .and_then(|pixels| pixels.checked_mul(texel))
            .ok_or(VulkanError::Misuse("readback size overflows"))?;
        let mapped = self.take_readback_buffer(bytes)?;
        let converted = (!direct)
            .then(|| {
                Image::new(
                    &self.device,
                    u32::from_le_bytes(*b"AB24"),
                    (region.width, region.height),
                    vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::TRANSFER_SRC,
                    &self.heap,
                )
            })
            .transpose()?;
        let mut recording = self.begin()?;
        let buffer = recording.buffer;
        recording.touch(texture, Use::CopySource);
        if let Some(barrier) = before(&mut recording, texture, Use::CopySource) {
            self.barriers(buffer, &[barrier]);
        }
        let (source, offset) = match converted {
            None => (texture.image(), region.offset()),
            Some(converted) => self.blit_converted(&mut recording, texture, region, converted),
        };
        let layers = vk::ImageSubresourceLayers::default()
            .aspect_mask(vk::ImageAspectFlags::COLOR)
            .layer_count(1);
        let raw = &self.device.device;
        let copy = vk::BufferImageCopy::default()
            .image_subresource(layers)
            .image_offset(offset)
            .image_extent(region.extent());
        let to_host = vk::MemoryBarrier2::default()
            .src_stage_mask(vk::PipelineStageFlags2::ALL_TRANSFER)
            .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
            .dst_stage_mask(vk::PipelineStageFlags2::HOST)
            .dst_access_mask(vk::AccessFlags2::HOST_READ);
        // SAFETY: the buffer is recording; the source is in the layout
        // copies read and the buffer holds the region.
        unsafe {
            raw.cmd_copy_image_to_buffer(
                buffer,
                source,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                mapped.buffer,
                &[copy],
            );
            raw.cmd_pipeline_barrier2(
                buffer,
                &vk::DependencyInfo::default().memory_barriers(&[to_host]),
            );
        }
        if let Some(release) = after(texture, Use::CopySource) {
            self.barriers(buffer, &[release]);
        }
        recording.keep(Arc::clone(&mapped));
        recording.keep(texture.clone());
        let ended = self.submit(recording, true)?;
        Ok(Readback {
            mapped,
            bytes,
            ended,
            width: region.width,
            height: region.height,
            swapped: direct && format.vk == vk::Format::B8G8R8A8_UNORM,
            opaque: !format.alpha,
            halves,
            converted: !direct,
        })
    }

    fn take_readback_buffer(&mut self, bytes: usize) -> Result<Arc<Mapped>, VulkanError> {
        let alloc_size =
            room_for(bytes).ok_or(VulkanError::Misuse("readback buffer size overflows"))?;
        // Kept between readbacks: on msm making and freeing a buffer each
        // holds back what the GPU draws next.
        let usage = vk::BufferUsageFlags::TRANSFER_DST;
        let spare = |staging: &crate::image::Spares<Mapped>| {
            staging.take(|kept| kept.fits(bytes, usage, Host::Reads))
        };
        let mut mapped = if let Some(kept) = spare(&self.staging) {
            kept
        } else {
            // Finished runs retain their staging `Arc<Mapped>` until
            // cleaned up; reclaim completed runs before allocating anew.
            self.cleanup();
            if let Some(kept) = spare(&self.staging) {
                kept
            } else {
                Mapped::new(&self.device, alloc_size, usage, Host::Reads)?
            }
        };
        mapped.spares = Some(Arc::clone(&self.staging));
        Ok(Arc::new(mapped))
    }

    fn can_blit_converted(&self, texture: &Texture) -> bool {
        let src_ok = match &texture.0.storage {
            Storage::Own(image) => optimal_features(&self.device, image.format.vk)
                .contains(vk::FormatFeatureFlags2::BLIT_SRC),
            Storage::Shared { image } => modifiers(&self.device, image.format.vk)
                .into_iter()
                .find(|props| props.drm_format_modifier == image.modifier)
                .is_some_and(|props| {
                    props
                        .drm_format_modifier_tiling_features
                        .contains(vk::FormatFeatureFlags2::BLIT_SRC)
                }),
            Storage::Split { .. } | Storage::External { .. } => false,
        };
        let dst_ok = optimal_features(&self.device, vk::Format::R8G8B8A8_UNORM)
            .contains(vk::FormatFeatureFlags2::BLIT_DST);
        src_ok && dst_ok
    }

    fn render_converted(
        &mut self,
        texture: &Texture,
        region: Region,
    ) -> Result<Readback, VulkanError> {
        let format = texture.format();
        let (tw, th) = texture.size();
        let (rw, rh) = (region.width as f32, region.height as f32);
        let temp = self.create_texture(
            u32::from_le_bytes(*b"AB24"),
            (region.width, region.height),
            "readback conversion",
        )?;
        let mut frame = self.frame(&temp, (region.width, region.height))?;
        let standard = Standard {
            matrix: [[2.0 / rw, 0.0], [0.0, 2.0 / rh], [-1.0, -1.0]],
            tex_matrix: [
                [1.0 / tw as f32, 0.0],
                [0.0, 1.0 / th as f32],
                [region.x as f32 / tw as f32, region.y as f32 / th as f32],
            ],
            alpha: 1.0,
            ..Standard::default()
        };
        frame.texture(texture, standard, &[[0.0, 0.0, rw, rh]], false)?;
        frame.record()?;
        let mut readback = self.copy_back(
            &temp,
            Region {
                x: 0,
                y: 0,
                width: region.width,
                height: region.height,
            },
            false,
        )?;
        readback.converted = true;
        readback.opaque = !format.alpha;
        Ok(readback)
    }

    fn blit_converted(
        &self,
        recording: &mut Recording,
        texture: &Texture,
        region: Region,
        converted: Image,
    ) -> (vk::Image, vk::Offset3D) {
        let buffer = recording.buffer;
        let layers = vk::ImageSubresourceLayers::default()
            .aspect_mask(vk::ImageAspectFlags::COLOR)
            .layer_count(1);
        let into = |old, new, src_stage, src_access, dst_access| {
            vk::ImageMemoryBarrier2::default()
                .src_stage_mask(src_stage)
                .src_access_mask(src_access)
                .dst_stage_mask(vk::PipelineStageFlags2::ALL_TRANSFER)
                .dst_access_mask(dst_access)
                .old_layout(old)
                .new_layout(new)
                .image(converted.image)
                .subresource_range(color_range())
        };
        self.barriers(
            buffer,
            &[into(
                vk::ImageLayout::UNDEFINED,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                vk::PipelineStageFlags2::NONE,
                vk::AccessFlags2::NONE,
                vk::AccessFlags2::TRANSFER_WRITE,
            )],
        );
        let far = |region: Region| vk::Offset3D {
            x: (region.x + region.width).cast_signed(),
            y: (region.y + region.height).cast_signed(),
            z: 1,
        };
        let whole = Region {
            x: 0,
            y: 0,
            width: region.width,
            height: region.height,
        };
        let blit = vk::ImageBlit::default()
            .src_subresource(layers)
            .src_offsets([region.offset(), far(region)])
            .dst_subresource(layers)
            .dst_offsets([whole.offset(), far(whole)]);
        // SAFETY: the buffer is recording; both images are in the layouts
        // named.
        unsafe {
            self.device.device.cmd_blit_image(
                buffer,
                texture.image(),
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                converted.image,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &[blit],
                vk::Filter::NEAREST,
            );
        }
        self.barriers(
            buffer,
            &[into(
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                vk::PipelineStageFlags2::ALL_TRANSFER,
                vk::AccessFlags2::TRANSFER_WRITE,
                vk::AccessFlags2::TRANSFER_READ,
            )],
        );
        let image = converted.image;
        recording.keep(converted);
        (image, whole.offset())
    }
}
