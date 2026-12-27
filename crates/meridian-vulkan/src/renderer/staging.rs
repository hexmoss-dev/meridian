use std::sync::Arc;

use ash::vk;

use crate::{Device, Host, Image, Mapped, Pixels, Row, VulkanError, format_of, image::Spares};

use super::{
    Renderer,
    texture::{MEMORY_USAGE, Region, Storage, Texture, TextureInner},
};

pub(super) struct Upload {
    pub(super) staging: Mapped,
    pub(super) texture: Texture,
    pub(super) regions: Vec<vk::BufferImageCopy>,
}

/// Pixels read into memory the GPU copies from, on whichever thread read
/// them, for a texture of their size and format to take.
pub struct Staged {
    device: Arc<Device>,
    staging: Option<Mapped>,
    copies: Vec<vk::BufferImageCopy>,
    fourcc: u32,
    size: (u32, u32),
    whole: bool,
}

impl Staged {
    /// Whether these pixels were staged for `device`.
    pub fn on(&self, device: &Arc<Device>) -> bool {
        Arc::ptr_eq(&self.device, device)
    }

    /// Whether the pixels are all of the image.
    pub fn whole(&self) -> bool {
        self.whole
    }

    /// Whether `texture` can take them.
    pub fn fits(&self, texture: &Texture) -> bool {
        !texture.is_shared()
            && (texture.format().fourcc, texture.size()) == (self.fourcc, self.size)
    }
}

impl std::fmt::Debug for Staged {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Staged")
            .field("fourcc", &self.fourcc)
            .field("size", &self.size)
            .field("whole", &self.whole)
            .finish_non_exhaustive()
    }
}

/// Reads pixels into memory the GPU copies from, on any thread.
#[derive(Clone)]
pub struct Stager {
    device: Arc<Device>,
    staging: Arc<Spares<Mapped>>,
}

impl Stager {
    /// Reads `regions` of the image `pixels`, `size` large in `fourcc` with
    /// rows `stride` bytes apart.
    ///
    /// # Errors
    /// When Meridian does not draw `fourcc`, the pixels cannot be read, or
    /// there is no memory to stage them in.
    pub fn stage(
        &self,
        pixels: &mut impl Pixels,
        fourcc: u32,
        size: (u32, u32),
        stride: usize,
        regions: &[Region],
    ) -> Result<Staged, VulkanError> {
        self.device.ensure_alive("staging pixels")?;
        let format = format_of(fourcc).ok_or(VulkanError::Format(fourcc))?;
        if format.yuv {
            return Err(VulkanError::Format(fourcc));
        }
        let pixel = format.bytes_per_pixel();
        let regions: Vec<Region> = regions
            .iter()
            .map(|region| region.within(size))
            .filter(|region| region.width > 0 && region.height > 0)
            .collect();
        let min_row = (size.0 as usize)
            .checked_mul(pixel)
            .ok_or(VulkanError::Misuse("staging row width overflows"))?;
        if !regions.is_empty() && stride < min_row {
            return Err(VulkanError::Misuse("stride narrower than image width"));
        }
        let whole = regions.iter().any(|region| {
            (region.x, region.y, region.width, region.height) == (0, 0, size.0, size.1)
        });
        let mut staged = Staged {
            device: Arc::clone(&self.device),
            staging: None,
            copies: Vec::with_capacity(regions.len()),
            fourcc,
            size,
            whole,
        };
        let mut total = 0_usize;
        for region in &regions {
            let padded = (region.width as usize)
                .checked_mul(region.height as usize)
                .and_then(|pixels| pixels.checked_mul(pixel))
                .and_then(|bytes| bytes.checked_next_multiple_of(8))
                .ok_or(VulkanError::Misuse("staging region size overflows"))?;
            total = total
                .checked_add(padded)
                .ok_or(VulkanError::Misuse("staging total size overflows"))?;
        }
        if total == 0 {
            return Ok(staged);
        }
        let alloc_size =
            room_for(total).ok_or(VulkanError::Misuse("staging buffer size overflows"))?;
        let usage = vk::BufferUsageFlags::TRANSFER_SRC;
        let mut staging = match self
            .staging
            .take(|kept| kept.fits(total, usage, Host::Writes))
        {
            Some(kept) => kept,
            None => Mapped::new(&self.device, alloc_size, usage, Host::Writes)?,
        };
        staging.spares = Some(Arc::clone(&self.staging));
        let mut rows = Vec::new();
        let mut offset = 0_usize;
        // SAFETY: `staging` is newly allocated or returned from `spares` after
        // its prior GPU run completed, so no GPU command is reading it.
        let mut rest = unsafe { staging.bytes_mut() };
        for region in &regions {
            let row = (region.width as usize)
                .checked_mul(pixel)
                .ok_or(VulkanError::Misuse("staging row size overflows"))?;
            let length = row
                .checked_mul(region.height as usize)
                .ok_or(VulkanError::Misuse("staging region bytes overflow"))?;
            let padded = length
                .checked_next_multiple_of(8)
                .ok_or(VulkanError::Misuse("staging padded size overflows"))?;
            let (into, after) = std::mem::take(&mut rest).split_at_mut(padded);
            rest = after;
            let x_offset = (region.x as usize)
                .checked_mul(pixel)
                .ok_or(VulkanError::Misuse("staging row offset overflows"))?;
            for (line, bytes) in into[..length].chunks_exact_mut(row).enumerate() {
                let row_offset = (region.y as usize)
                    .checked_add(line)
                    .and_then(|y| y.checked_mul(stride))
                    .and_then(|base| base.checked_add(x_offset))
                    .ok_or(VulkanError::Misuse("staging source offset overflows"))?;
                rows.push(Row {
                    offset: row_offset,
                    bytes,
                });
            }
            staged.copies.push(
                vk::BufferImageCopy::default()
                    .buffer_offset(offset as u64)
                    .image_subresource(
                        vk::ImageSubresourceLayers::default()
                            .aspect_mask(vk::ImageAspectFlags::COLOR)
                            .layer_count(1),
                    )
                    .image_offset(region.offset())
                    .image_extent(region.extent()),
            );
            offset += padded;
        }
        pixels.read(&mut rows)?;
        staging.flush(0..offset);
        staged.staging = Some(staging);
        Ok(staged)
    }
}

/// The bytes staging for `bytes` is made with: rounded up to an eighth of
/// the power of two below, so that pixels a little larger at each commit,
/// as a window's are while it is resized, take the staging kept of the
/// commits before.
pub(super) fn room_for(bytes: usize) -> Option<usize> {
    let step = bytes
        .checked_next_power_of_two()
        .map_or(8, |power| (power / 16).max(8));
    bytes.checked_next_multiple_of(step)
}

impl Renderer {
    /// A texture holding `data`, rows `stride` bytes apart.
    ///
    /// # Errors
    /// When Meridian does not draw `fourcc`, `data` is too short, or the GPU
    /// cannot make the texture.
    pub fn import_memory(
        &mut self,
        mut data: &[u8],
        fourcc: u32,
        size: (u32, u32),
        stride: usize,
        y_inverted: bool,
    ) -> Result<Texture, VulkanError> {
        self.import_pixels(&mut data, fourcc, size, stride, y_inverted)
    }

    /// A texture holding the image `pixels`, rows `stride` bytes apart.
    ///
    /// # Errors
    /// When Meridian does not draw `fourcc`, the pixels cannot be read, or
    /// the GPU cannot make the texture.
    pub fn import_pixels(
        &mut self,
        pixels: &mut impl Pixels,
        fourcc: u32,
        size: (u32, u32),
        stride: usize,
        y_inverted: bool,
    ) -> Result<Texture, VulkanError> {
        let whole = Region {
            x: 0,
            y: 0,
            width: size.0,
            height: size.1,
        };
        let staged = self
            .stager()
            .stage(pixels, fourcc, size, stride, &[whole])?;
        self.import_staged(staged, y_inverted)
    }

    /// A texture holding `staged`, which is all of an image.
    ///
    /// # Errors
    /// When `staged` is part of an image or of another GPU, or the GPU
    /// cannot make the texture.
    pub fn import_staged(
        &mut self,
        staged: Staged,
        y_inverted: bool,
    ) -> Result<Texture, VulkanError> {
        if !staged.whole {
            return Err(VulkanError::Misuse("a texture made of part of an image"));
        }
        let image = Image::new(
            &self.device,
            staged.fourcc,
            staged.size,
            MEMORY_USAGE,
            &self.heap,
        )?;
        let texture = Texture(Arc::new(TextureInner {
            counted: self.held.count("uploaded", image.bytes()),
            storage: Storage::Own(image),
            y_inverted,
        }));
        self.upload_staged(&texture, staged)?;
        Ok(texture)
    }

    /// What reads pixels for textures of this GPU, on any thread.
    pub fn stager(&self) -> Stager {
        Stager {
            device: Arc::clone(&self.device),
            staging: Arc::clone(&self.staging),
        }
    }

    /// Copies `regions` of `data`, an image as large as `texture` with rows
    /// `stride` bytes apart, into it, before the next run draws.
    ///
    /// # Errors
    /// When the texture is a dmabuf, `data` is too short, or there is no
    /// memory to stage it in.
    pub fn upload(
        &mut self,
        texture: &Texture,
        mut data: &[u8],
        stride: usize,
        regions: &[Region],
    ) -> Result<(), VulkanError> {
        self.upload_pixels(texture, &mut data, stride, regions)
    }

    /// Copies `regions` of the image `pixels`, as large as `texture` with
    /// rows `stride` bytes apart, into it, before the next run draws.
    ///
    /// # Errors
    /// When the texture is a dmabuf, the pixels cannot be read, or there is
    /// no memory to stage them in.
    pub fn upload_pixels(
        &mut self,
        texture: &Texture,
        pixels: &mut impl Pixels,
        stride: usize,
        regions: &[Region],
    ) -> Result<(), VulkanError> {
        if texture.is_shared() {
            return Err(VulkanError::Misuse("a dmabuf is written by its owner"));
        }
        let staged = self.stager().stage(
            pixels,
            texture.format().fourcc,
            texture.size(),
            stride,
            regions,
        )?;
        self.upload_staged(texture, staged)
    }

    /// Copies `staged` into `texture`, before the next run draws.
    ///
    /// # Errors
    /// When `texture` does not fit what was staged, or is of another GPU.
    pub fn upload_staged(&mut self, texture: &Texture, staged: Staged) -> Result<(), VulkanError> {
        self.device.ensure_alive("uploading pixels")?;
        if !Arc::ptr_eq(&staged.device, &self.device) {
            return Err(VulkanError::Misuse("pixels staged for another GPU"));
        }
        if !texture.on(&self.device) {
            return Err(VulkanError::Misuse("a texture of another GPU"));
        }
        if !staged.fits(texture) {
            return Err(VulkanError::Misuse("pixels staged for another texture"));
        }
        if let Some(staging) = staged.staging {
            self.uploads.push(Upload {
                staging,
                texture: texture.clone(),
                regions: staged.copies,
            });
        }
        Ok(())
    }
}
