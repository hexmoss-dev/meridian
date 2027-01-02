use std::{
    os::fd::{AsRawFd, BorrowedFd, FromRawFd, IntoRawFd, OwnedFd},
    sync::{
        Arc, Mutex, OnceLock, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};

use ash::{ext, vk};

use crate::{
    Called, Device, Format, VulkanError, commands::Timeline, format_of, pipeline::Conversion,
};

use super::{Dmabuf, Plane, Views, Ycbcr, color_range, views};

/// A dmabuf taken in as an image. Its memory is shared with the process
/// that made it, so every use takes it over from that process
/// (`QUEUE_FAMILY_FOREIGN_EXT`) and gives it back after.
pub struct Imported {
    device: Arc<Device>,
    pub image: vk::Image,
    memory: Vec<vk::DeviceMemory>,
    pub views: Views,
    pub format: Format,
    pub size: (u32, u32),
    pub modifier: u64,
    /// What it was taken in for.
    pub usage: vk::ImageUsageFlags,
    pub(crate) files: Vec<OwnedFd>,
    pub(crate) released: Option<Arc<Released>>,
    pub(crate) ycbcr: Option<Ycbcr>,
    pub(crate) conversion: Option<Arc<Conversion>>,
    fresh: AtomicBool,
    pub(crate) shared: Option<Arc<SharedMemory>>,
}

pub(crate) struct SharedMemory {
    device: Arc<Device>,
    memory: vk::DeviceMemory,
    size: vk::DeviceSize,
    index: u32,
    file: OwnedFd,
    dedicated: bool,
}

impl SharedMemory {
    /// Whether an image with these needs can be bound into it at its start.
    /// Memory more than twice what the image needs is passed over, so a
    /// window made much smaller lets its larger memory go.
    fn fits(&self, needs: &vk::MemoryRequirements) -> bool {
        !self.dedicated
            && needs.size <= self.size
            && needs.size * 2 > self.size
            && needs.memory_type_bits & (1 << self.index) != 0
    }
}

impl Drop for SharedMemory {
    fn drop(&mut self) {
        // SAFETY: the images bound into it were destroyed before their
        // last hold on it went, after the GPU was done with them.
        unsafe { self.device.device.free_memory(self.memory, None) };
    }
}

/// How an image made to be shared lies as a dmabuf: its file, its
/// modifier, and the offset and stride of each of its planes in the file.
#[derive(Debug)]
pub struct Exported {
    pub file: OwnedFd,
    pub modifier: u64,
    pub planes: Vec<(u32, u32)>,
}

/// The modifiers of `format` the GPU tiles images in, with how many memory
/// planes each takes and what it can do with them; none on a device that
/// takes no dmabufs.
pub fn modifiers(device: &Device, format: vk::Format) -> Vec<vk::DrmFormatModifierProperties2EXT> {
    if !device.dmabufs {
        return Vec::new();
    }
    let mut list = vk::DrmFormatModifierPropertiesList2EXT::default();
    let mut properties = vk::FormatProperties2::default().push_next(&mut list);
    // SAFETY: the chain is valid for the call; this one asks the count.
    unsafe {
        device.instance.get_physical_device_format_properties2(
            device.physical,
            format,
            &mut properties,
        );
    }
    let mut modifiers = vec![
        vk::DrmFormatModifierProperties2EXT::default();
        list.drm_format_modifier_count as usize
    ];
    let mut list = vk::DrmFormatModifierPropertiesList2EXT::default()
        .drm_format_modifier_properties(&mut modifiers);
    let mut properties = vk::FormatProperties2::default().push_next(&mut list);
    // SAFETY: as above, with room for every modifier.
    unsafe {
        device.instance.get_physical_device_format_properties2(
            device.physical,
            format,
            &mut properties,
        );
    }
    let count = list.drm_format_modifier_count as usize;
    modifiers.truncate(count);
    modifiers
}

pub(crate) fn optimal_features(device: &Device, format: vk::Format) -> vk::FormatFeatureFlags2 {
    let mut features = vk::FormatProperties3::default();
    let mut properties = vk::FormatProperties2::default().push_next(&mut features);
    // SAFETY: the chain is valid for the call.
    unsafe {
        device.instance.get_physical_device_format_properties2(
            device.physical,
            format,
            &mut properties,
        );
    }
    features.optimal_tiling_features
}

pub(crate) fn makes(device: &Device, format: vk::Format, usage: vk::ImageUsageFlags) -> bool {
    optimal_features(device, format).contains(features_for(usage))
}

pub(crate) fn features_for(usage: vk::ImageUsageFlags) -> vk::FormatFeatureFlags2 {
    let mut features = vk::FormatFeatureFlags2::empty();
    if usage.contains(vk::ImageUsageFlags::SAMPLED) {
        features |= vk::FormatFeatureFlags2::SAMPLED_IMAGE;
    }
    if usage.contains(vk::ImageUsageFlags::COLOR_ATTACHMENT) {
        features |= vk::FormatFeatureFlags2::COLOR_ATTACHMENT;
    }
    if usage.contains(vk::ImageUsageFlags::TRANSFER_SRC) {
        features |= vk::FormatFeatureFlags2::TRANSFER_SRC;
    }
    if usage.contains(vk::ImageUsageFlags::TRANSFER_DST) {
        features |= vk::FormatFeatureFlags2::TRANSFER_DST;
    }
    features
}

/// Whether a dmabuf of `format` with `modifier` can be made an image of
/// `usage` as large as `size`.
pub fn importable(
    device: &Device,
    format: vk::Format,
    modifier: u64,
    usage: vk::ImageUsageFlags,
    disjoint: bool,
    size: (u32, u32),
) -> bool {
    shared_features(device, format, modifier, usage, disjoint, size)
        .contains(vk::ExternalMemoryFeatureFlags::IMPORTABLE)
}

fn copied(file: &OwnedFd) -> Result<OwnedFd, VulkanError> {
    file.try_clone()
        .map_err(|_| VulkanError::Call("making a shared image", vk::Result::ERROR_TOO_MANY_OBJECTS))
}

fn shared_features(
    device: &Device,
    format: vk::Format,
    modifier: u64,
    usage: vk::ImageUsageFlags,
    disjoint: bool,
    (width, height): (u32, u32),
) -> vk::ExternalMemoryFeatureFlags {
    if !device.dmabufs {
        return vk::ExternalMemoryFeatureFlags::empty();
    }
    let mut drm = vk::PhysicalDeviceImageDrmFormatModifierInfoEXT::default()
        .drm_format_modifier(modifier)
        .sharing_mode(vk::SharingMode::EXCLUSIVE);
    let mut external = vk::PhysicalDeviceExternalImageFormatInfo::default()
        .handle_type(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
    let flags = if disjoint {
        vk::ImageCreateFlags::DISJOINT
    } else {
        vk::ImageCreateFlags::empty()
    };
    let info = vk::PhysicalDeviceImageFormatInfo2::default()
        .format(format)
        .ty(vk::ImageType::TYPE_2D)
        .tiling(vk::ImageTiling::DRM_FORMAT_MODIFIER_EXT)
        .usage(usage)
        .flags(flags)
        .push_next(&mut drm)
        .push_next(&mut external);
    let mut external_properties = vk::ExternalImageFormatProperties::default();
    let mut properties = vk::ImageFormatProperties2::default().push_next(&mut external_properties);
    // SAFETY: the chains are valid for the call.
    let supported = unsafe {
        device
            .instance
            .get_physical_device_image_format_properties2(device.physical, &info, &mut properties)
    };
    let extent = properties.image_format_properties.max_extent;
    if supported.is_ok() && width <= extent.width && height <= extent.height {
        external_properties
            .external_memory_properties
            .external_memory_features
    } else {
        vk::ExternalMemoryFeatureFlags::empty()
    }
}

fn one_file(planes: &[Plane<'_>]) -> bool {
    let ids: Vec<Option<(u64, u64)>> = planes
        .iter()
        .map(|plane| {
            rustix::fs::fstat(plane.fd)
                .ok()
                .map(|stat| (stat.st_dev, stat.st_ino))
        })
        .collect();
    ids.first()
        .is_some_and(|first| first.is_some() && ids.iter().all(|id| id == first))
}

fn validate_plane_layouts(dmabuf: &Dmabuf<'_>, format: Format) -> Result<(), VulkanError> {
    for (index, plane) in dmabuf.planes.iter().enumerate() {
        if plane.stride == 0 {
            return Err(VulkanError::Misuse("dmabuf plane has zero stride"));
        }
        if dmabuf.modifier != 0 {
            continue;
        }
        let (min_row, plane_height) =
            linear_plane_bounds(format, dmabuf.width, dmabuf.height, index);
        let stride = u64::from(plane.stride);
        if stride < min_row {
            return Err(VulkanError::Misuse(
                "dmabuf plane stride narrower than image width",
            ));
        }
        stride
            .checked_mul(plane_height)
            .and_then(|bytes| bytes.checked_add(u64::from(plane.offset)))
            .ok_or(VulkanError::Misuse("dmabuf plane layout overflows"))?;
    }
    Ok(())
}

fn linear_plane_bounds(format: Format, width: u32, height: u32, plane: usize) -> (u64, u64) {
    let (w, h) = (u64::from(width), u64::from(height));
    if !format.yuv {
        return (w * format.bytes_per_pixel() as u64, h);
    }
    let sample_bytes = match format.vk {
        vk::Format::G10X6_B10X6R10X6_2PLANE_420_UNORM_3PACK16 => 2_u64,
        _ => 1_u64,
    };
    if plane == 0 {
        (w * sample_bytes, h)
    } else {
        (w.div_ceil(2) * 2 * sample_bytes, h.div_ceil(2))
    }
}

fn check(
    device: &Device,
    dmabuf: &Dmabuf<'_>,
    usage: vk::ImageUsageFlags,
) -> Result<(Format, bool, Option<Ycbcr>), VulkanError> {
    if dmabuf.width == 0 || dmabuf.height == 0 {
        return Err(VulkanError::Size(dmabuf.width, dmabuf.height));
    }
    let format = format_of(dmabuf.fourcc).ok_or(VulkanError::Format(dmabuf.fourcc))?;
    let unimportable = || VulkanError::Unimportable(dmabuf.fourcc, dmabuf.modifier);
    let planes = dmabuf.planes;
    if planes.is_empty() || planes.len() > 4 {
        return Err(VulkanError::Planes(planes.len()));
    }
    let modifier = modifiers(device, format.vk)
        .into_iter()
        .find(|modifier| modifier.drm_format_modifier == dmabuf.modifier)
        .ok_or_else(unimportable)?;
    if modifier.drm_format_modifier_plane_count as usize != planes.len() {
        return Err(VulkanError::Planes(planes.len()));
    }
    validate_plane_layouts(dmabuf, format)?;
    let disjoint = planes.len() > 1 && !one_file(planes);
    let needed = features_for(usage)
        | if disjoint {
            vk::FormatFeatureFlags2::DISJOINT
        } else {
            vk::FormatFeatureFlags2::empty()
        };
    if !modifier
        .drm_format_modifier_tiling_features
        .contains(needed)
        || !importable(
            device,
            format.vk,
            dmabuf.modifier,
            usage,
            disjoint,
            (dmabuf.width, dmabuf.height),
        )
    {
        return Err(unimportable());
    }
    let ycbcr = if format.yuv {
        if !device.ycbcr {
            return Err(unimportable());
        }
        let features = modifier.drm_format_modifier_tiling_features;
        Some(Ycbcr::of(format.vk, dmabuf.encoding, features).ok_or_else(unimportable)?)
    } else {
        None
    };
    Ok((format, disjoint, ycbcr))
}

impl Imported {
    pub(crate) fn device(&self) -> &Arc<Device> {
        &self.device
    }

    pub(crate) fn converted(
        device: &Arc<Device>,
        dmabuf: &Dmabuf<'_>,
        usage: vk::ImageUsageFlags,
        conversions: &dyn Fn(Ycbcr) -> Result<Arc<Conversion>, VulkanError>,
    ) -> Result<Self, VulkanError> {
        device.ensure_alive("taking in a dmabuf")?;
        let (format, disjoint, ycbcr) = check(device, dmabuf, usage)?;
        let conversion = ycbcr.map(conversions).transpose()?;
        let planes = dmabuf.planes;
        let layouts: Vec<vk::SubresourceLayout> = planes
            .iter()
            .map(|plane| vk::SubresourceLayout {
                offset: u64::from(plane.offset),
                row_pitch: u64::from(plane.stride),
                ..Default::default()
            })
            .collect();
        let mut explicit = vk::ImageDrmFormatModifierExplicitCreateInfoEXT::default()
            .drm_format_modifier(dmabuf.modifier)
            .plane_layouts(&layouts);
        let mut external = vk::ExternalMemoryImageCreateInfo::default()
            .handle_types(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
        let info = vk::ImageCreateInfo::default()
            .flags(if disjoint {
                vk::ImageCreateFlags::DISJOINT
            } else {
                vk::ImageCreateFlags::empty()
            })
            .image_type(vk::ImageType::TYPE_2D)
            .format(format.vk)
            .extent(vk::Extent3D {
                width: dmabuf.width,
                height: dmabuf.height,
                depth: 1,
            })
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1)
            .tiling(vk::ImageTiling::DRM_FORMAT_MODIFIER_EXT)
            .usage(usage)
            .sharing_mode(vk::SharingMode::EXCLUSIVE)
            .initial_layout(vk::ImageLayout::UNDEFINED)
            .push_next(&mut explicit)
            .push_next(&mut external);
        let raw = &device.device;
        // SAFETY: the info and its chain are valid for the call.
        let image =
            unsafe { raw.create_image(&info, None) }.called_on(device, "taking in a dmabuf")?;
        let mut imported = Self {
            device: Arc::clone(device),
            image,
            memory: Vec::new(),
            views: Views::default(),
            format,
            size: (dmabuf.width, dmabuf.height),
            modifier: dmabuf.modifier,
            usage,
            files: Vec::new(),
            released: None,
            ycbcr,
            conversion,
            fresh: AtomicBool::new(false),
            shared: None,
        };
        // From here a failure drops `imported`, which lets go of what was
        // made so far.
        let memories = if disjoint { planes.len() } else { 1 };
        let aspects = [
            vk::ImageAspectFlags::MEMORY_PLANE_0_EXT,
            vk::ImageAspectFlags::MEMORY_PLANE_1_EXT,
            vk::ImageAspectFlags::MEMORY_PLANE_2_EXT,
            vk::ImageAspectFlags::MEMORY_PLANE_3_EXT,
        ];
        let mut binds = Vec::with_capacity(memories);
        for (plane, aspect) in planes.iter().zip(aspects).take(memories) {
            let memory = imported.import_plane(plane.fd, disjoint.then_some(aspect))?;
            imported.memory.push(memory);
            binds.push((memory, aspect));
        }
        let mut plane_infos: Vec<vk::BindImagePlaneMemoryInfo> = binds
            .iter()
            .map(|&(_, aspect)| vk::BindImagePlaneMemoryInfo::default().plane_aspect(aspect))
            .collect();
        let infos: Vec<vk::BindImageMemoryInfo> = binds
            .iter()
            .zip(plane_infos.iter_mut())
            .map(|(&(memory, _), plane)| {
                let info = vk::BindImageMemoryInfo::default()
                    .image(image)
                    .memory(memory);
                if disjoint {
                    info.push_next(plane)
                } else {
                    info
                }
            })
            .collect();
        // SAFETY: each memory was imported for this image, or its plane.
        unsafe { raw.bind_image_memory2(&infos) }.called_on(device, "taking in a dmabuf")?;
        imported.views = views(
            device,
            image,
            format,
            usage,
            imported.conversion.as_deref().map(Conversion::handle),
            "taking in a dmabuf",
        )?;
        Ok(imported)
    }

    /// A new image of `fourcc`, `size` large, for `usage`, in whichever of
    /// `modifiers` the driver lays it out best, with its memory shared as a
    /// dmabuf: the image, and how the dmabuf lies.
    ///
    /// # Errors
    /// When the GPU shares no such image in any of `modifiers`, or has no
    /// memory for it.
    pub(crate) fn exported(
        device: &Arc<Device>,
        fourcc: u32,
        size: (u32, u32),
        modifiers: &[u64],
        usage: vk::ImageUsageFlags,
        reusing: Option<&Arc<SharedMemory>>,
    ) -> Result<(Self, Exported), VulkanError> {
        device.ensure_alive("making a shared image")?;
        if size.0 == 0 || size.1 == 0 {
            return Err(VulkanError::Size(size.0, size.1));
        }
        let format = format_of(fourcc)
            .filter(|format| !format.yuv)
            .ok_or(VulkanError::Format(fourcc))?;
        let known = self::modifiers(device, format.vk);
        let chosen: Vec<u64> = modifiers
            .iter()
            .copied()
            .filter(|&modifier| {
                known.iter().any(|known| {
                    known.drm_format_modifier == modifier
                        && known
                            .drm_format_modifier_tiling_features
                            .contains(features_for(usage))
                })
            })
            .filter(|&modifier| {
                shared_features(device, format.vk, modifier, usage, false, size)
                    .contains(vk::ExternalMemoryFeatureFlags::EXPORTABLE)
            })
            .collect();
        if chosen.is_empty() {
            return Err(VulkanError::Unshareable(fourcc));
        }
        let mut list =
            vk::ImageDrmFormatModifierListCreateInfoEXT::default().drm_format_modifiers(&chosen);
        let mut external = vk::ExternalMemoryImageCreateInfo::default()
            .handle_types(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
        let info = vk::ImageCreateInfo::default()
            .flags(vk::ImageCreateFlags::ALIAS)
            .image_type(vk::ImageType::TYPE_2D)
            .format(format.vk)
            .extent(vk::Extent3D {
                width: size.0,
                height: size.1,
                depth: 1,
            })
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1)
            .tiling(vk::ImageTiling::DRM_FORMAT_MODIFIER_EXT)
            .usage(usage)
            .sharing_mode(vk::SharingMode::EXCLUSIVE)
            .initial_layout(vk::ImageLayout::UNDEFINED)
            .push_next(&mut list)
            .push_next(&mut external);
        let raw = &device.device;
        // SAFETY: the info and its chain are valid for the call.
        let image =
            unsafe { raw.create_image(&info, None) }.called_on(device, "making a shared image")?;
        let mut made = Self {
            device: Arc::clone(device),
            image,
            memory: Vec::new(),
            views: Views::default(),
            format,
            size,
            modifier: 0,
            usage,
            files: Vec::new(),
            released: None,
            ycbcr: None,
            conversion: None,
            fresh: AtomicBool::new(true),
            shared: None,
        };
        // From here a failure drops `made`, which lets go of what was made
        // so far.
        let mut properties = vk::ImageDrmFormatModifierPropertiesEXT::default();
        let loader = ext::image_drm_format_modifier::Device::new(&device.instance, raw);
        // SAFETY: the image was made with a modifier.
        unsafe { loader.get_image_drm_format_modifier_properties(image, &mut properties) }
            .called_on(device, "making a shared image")?;
        made.modifier = properties.drm_format_modifier;
        let file = made.share_memory(reusing)?;
        let count = known
            .iter()
            .find(|known| known.drm_format_modifier == made.modifier)
            .map_or(1, |known| known.drm_format_modifier_plane_count as usize);
        let planes = made
            .memory_planes(count)
            .ok_or(VulkanError::Unshareable(fourcc))?;
        made.views = views(device, image, format, usage, None, "making a shared image")?;
        made.files.push(copied(&file)?);
        let exported = Exported {
            file,
            modifier: made.modifier,
            planes,
        };
        Ok((made, exported))
    }

    fn share_memory(
        &mut self,
        reusing: Option<&Arc<SharedMemory>>,
    ) -> Result<OwnedFd, VulkanError> {
        let device = &self.device;
        let raw = &device.device;
        let image = self.image;
        let mut dedication = vk::MemoryDedicatedRequirements::default();
        let mut asked = vk::MemoryRequirements2::default().push_next(&mut dedication);
        let info = vk::ImageMemoryRequirementsInfo2::default().image(image);
        // SAFETY: the image was just made.
        unsafe { raw.get_image_memory_requirements2(&info, &mut asked) };
        let needs = asked.memory_requirements;
        let dedicated = dedication.requires_dedicated_allocation == vk::TRUE
            || shared_features(
                device,
                self.format.vk,
                self.modifier,
                self.usage,
                false,
                self.size,
            )
            .contains(vk::ExternalMemoryFeatureFlags::DEDICATED_ONLY);
        if let Some(memory) = reusing.filter(|memory| !dedicated && memory.fits(&needs)) {
            // SAFETY: the memory is large enough and of a type the image
            // takes; what was bound into it before is no longer drawn.
            unsafe { raw.bind_image_memory(image, memory.memory, 0) }
                .called_on(device, "making a shared image")?;
            self.shared = Some(Arc::clone(memory));
            return copied(&memory.file);
        }
        let index = device
            .memory_type(
                needs.memory_type_bits,
                vk::MemoryPropertyFlags::DEVICE_LOCAL,
            )
            .ok_or(VulkanError::NoMemory("a shared image"))?;
        // Room to grow into, so a window widened by its edge allocates
        // again only every quarter more.
        let size = if dedicated {
            needs.size
        } else {
            needs.size + needs.size / 4
        };
        tracing::debug!(size, dedicated, "memory allocated to share");
        let mut alone = vk::MemoryDedicatedAllocateInfo::default().image(image);
        let mut export = vk::ExportMemoryAllocateInfo::default()
            .handle_types(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
        let mut allocate = vk::MemoryAllocateInfo::default()
            .allocation_size(size)
            .memory_type_index(index)
            .push_next(&mut export);
        if dedicated {
            allocate = allocate.push_next(&mut alone);
        }
        // SAFETY: the chain is valid for the call.
        let memory = unsafe { raw.allocate_memory(&allocate, None) }
            .called_on(device, "making a shared image")?;
        let get = vk::MemoryGetFdInfoKHR::default()
            .memory(memory)
            .handle_type(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
        // SAFETY: the memory was allocated to be exported as a dmabuf.
        let fd = match unsafe { device.memory_fd.get_memory_fd(&get) } {
            Ok(fd) => fd,
            Err(error) => {
                // SAFETY: nothing was bound into it.
                unsafe { raw.free_memory(memory, None) };
                return Err(VulkanError::Call("making a shared image", error));
            }
        };
        let shared = Arc::new(SharedMemory {
            device: Arc::clone(device),
            memory,
            size,
            index,
            // SAFETY: the call hands over a new descriptor, owned from here.
            file: unsafe { OwnedFd::from_raw_fd(fd) },
            dedicated,
        });
        // SAFETY: the memory was allocated for this image, of a type it
        // takes.
        unsafe { raw.bind_image_memory(image, memory, 0) }
            .called_on(device, "making a shared image")?;
        let file = copied(&shared.file);
        self.shared = Some(shared);
        file
    }

    fn memory_planes(&self, count: usize) -> Option<Vec<(u32, u32)>> {
        let aspects = [
            vk::ImageAspectFlags::MEMORY_PLANE_0_EXT,
            vk::ImageAspectFlags::MEMORY_PLANE_1_EXT,
            vk::ImageAspectFlags::MEMORY_PLANE_2_EXT,
            vk::ImageAspectFlags::MEMORY_PLANE_3_EXT,
        ];
        aspects
            .into_iter()
            .take(count)
            .map(|aspect| {
                let subresource = vk::ImageSubresource::default().aspect_mask(aspect);
                // SAFETY: the image has a modifier with this many memory
                // planes.
                let layout = unsafe {
                    self.device
                        .device
                        .get_image_subresource_layout(self.image, subresource)
                };
                Some((
                    u32::try_from(layout.offset).ok()?,
                    u32::try_from(layout.row_pitch).ok()?,
                ))
            })
            .collect()
    }

    /// Barrier taking the image over from the process that shares it, into
    /// `layout` for `access` at `stage`. What that process left is kept:
    /// shared memory is in the general layout outside of Vulkan. It comes
    /// after every semaphore the run waits for, which the barrier chains
    /// on by starting from all commands.
    pub fn acquiring(
        &self,
        layout: vk::ImageLayout,
        stage: vk::PipelineStageFlags2,
        access: vk::AccessFlags2,
    ) -> (vk::ImageMemoryBarrier2<'static>, bool) {
        let barrier = vk::ImageMemoryBarrier2::default()
            .src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
            .dst_stage_mask(stage)
            .dst_access_mask(access)
            .new_layout(layout)
            .image(self.image)
            .subresource_range(color_range());
        if self.fresh.swap(false, Ordering::Relaxed) {
            return (
                barrier
                    .old_layout(vk::ImageLayout::UNDEFINED)
                    .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED),
                true,
            );
        }
        (
            barrier
                .old_layout(vk::ImageLayout::GENERAL)
                .src_queue_family_index(vk::QUEUE_FAMILY_FOREIGN_EXT)
                .dst_queue_family_index(self.device.graphics.family),
            false,
        )
    }

    pub(crate) fn restore_fresh(&self) {
        self.fresh.store(true, Ordering::Relaxed);
    }

    /// Barrier giving the image back after the commands before, which left
    /// it in `layout` after `access` at `stage`.
    pub fn releasing(
        &self,
        layout: vk::ImageLayout,
        stage: vk::PipelineStageFlags2,
        access: vk::AccessFlags2,
    ) -> vk::ImageMemoryBarrier2<'static> {
        vk::ImageMemoryBarrier2::default()
            .src_stage_mask(stage)
            .src_access_mask(access)
            .dst_stage_mask(vk::PipelineStageFlags2::NONE)
            .old_layout(layout)
            .new_layout(vk::ImageLayout::GENERAL)
            .src_queue_family_index(self.device.graphics.family)
            .dst_queue_family_index(vk::QUEUE_FAMILY_FOREIGN_EXT)
            .image(self.image)
            .subresource_range(color_range())
    }

    fn import_plane(
        &self,
        fd: BorrowedFd<'_>,
        aspect: Option<vk::ImageAspectFlags>,
    ) -> Result<vk::DeviceMemory, VulkanError> {
        let device = &self.device;
        let raw = &device.device;
        let owned: OwnedFd = fd.try_clone_to_owned().map_err(|_| {
            VulkanError::Call("taking in a dmabuf", vk::Result::ERROR_TOO_MANY_OBJECTS)
        })?;
        let mut fd_properties = vk::MemoryFdPropertiesKHR::default();
        // SAFETY: the descriptor is a dmabuf, open through the call.
        unsafe {
            device.memory_fd.get_memory_fd_properties(
                vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT,
                owned.as_raw_fd(),
                &mut fd_properties,
            )
        }
        .called_on(device, "taking in a dmabuf")?;
        let requirements = match aspect {
            Some(aspect) => {
                let mut plane =
                    vk::ImagePlaneMemoryRequirementsInfo::default().plane_aspect(aspect);
                let info = vk::ImageMemoryRequirementsInfo2::default()
                    .image(self.image)
                    .push_next(&mut plane);
                let mut requirements = vk::MemoryRequirements2::default();
                // SAFETY: the image is disjoint, so each plane has its own.
                unsafe { raw.get_image_memory_requirements2(&info, &mut requirements) };
                requirements.memory_requirements
            }
            // SAFETY: the image was just made.
            None => unsafe { raw.get_image_memory_requirements(self.image) },
        };
        // Reject undersized backing buffers before binding so shaders cannot
        // read past the end of an imported GEM object and fault the GPU SMMU.
        let backing_size = rustix::fs::seek(&owned, rustix::fs::SeekFrom::End(0)).ok();
        let _ = rustix::fs::seek(&owned, rustix::fs::SeekFrom::Start(0));
        if let Some(backing_size) = backing_size
            && backing_size < requirements.size
        {
            return Err(VulkanError::Misuse(
                "a dmabuf smaller than its image requires",
            ));
        }
        let index = device
            .memory_type(
                requirements.memory_type_bits & fd_properties.memory_type_bits,
                vk::MemoryPropertyFlags::empty(),
            )
            .ok_or(VulkanError::NoMemory("a dmabuf"))?;
        let mut dedicated = vk::MemoryDedicatedAllocateInfo::default().image(self.image);
        let mut import = vk::ImportMemoryFdInfoKHR::default()
            .handle_type(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT)
            .fd(owned.as_raw_fd());
        let mut allocate = vk::MemoryAllocateInfo::default()
            .allocation_size(requirements.size)
            .memory_type_index(index)
            .push_next(&mut import);
        // A dedicated allocation names the whole image, which a disjoint
        // plane is not.
        if aspect.is_none() {
            allocate = allocate.push_next(&mut dedicated);
        }
        // SAFETY: the chain is valid for the call. Vulkan owns the
        // descriptor once the import succeeds, and only then.
        let memory = unsafe { raw.allocate_memory(&allocate, None) }
            .called_on(device, "taking in a dmabuf")?;
        let _ = owned.into_raw_fd();
        Ok(memory)
    }
}

pub(crate) const MAX_RELEASED: usize = 8;

/// Dmabufs let go of, freed once a frame's runs are all submitted, the
/// oldest one a frame. Whoever lets go of a buffer last frees its pages,
/// which on msm takes up to tens of milliseconds: done by the GPU job
/// unmapping the memory, every run after would wait for it. So a freed
/// dmabuf's files stay open until the first run submitted after it ends,
/// the GPU past the unmap then, and are closed on a thread of their own.
#[derive(Default)]
pub(crate) struct Released {
    pub(super) waiting: Mutex<Vec<Imported>>,
    pub(super) open: Mutex<Vec<(u64, Vec<OwnedFd>)>>,
    closing: OnceLock<Option<mpsc::Sender<Vec<OwnedFd>>>>,
}

impl Released {
    fn keep(&self, imported: Imported) {
        self.waiting
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(imported);
    }

    pub(crate) fn has_pending(&self) -> bool {
        !self
            .waiting
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_empty()
            || !self
                .open
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_empty()
    }

    pub(crate) fn close_reached(&self, timeline: &Timeline) {
        let passed: Vec<Vec<OwnedFd>> = self
            .open
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extract_if(.., |(after, _)| timeline.known_reached(*after))
            .map(|(_, files)| files)
            .collect();
        for files in passed {
            self.close(files);
        }
    }

    pub(crate) fn free(&self, timeline: &Timeline) -> bool {
        self.close_reached(timeline);
        let freed: Vec<Imported> = {
            let mut waiting = self.waiting.lock().unwrap_or_else(PoisonError::into_inner);
            let count = freed_now(waiting.len());
            waiting.drain(..count).collect()
        };
        let freed_any = !freed.is_empty();
        let after = timeline.upcoming();
        for mut imported in freed {
            let files = std::mem::take(&mut imported.files);
            drop(imported);
            if !files.is_empty() {
                self.open
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push((after, files));
            }
        }
        freed_any
    }

    pub(crate) fn free_idle(&self, timeline: &Timeline) {
        if !timeline.known_reached(timeline.last()) {
            self.close_reached(timeline);
            return;
        }
        self.free_all();
    }

    pub(crate) fn free_all(&self) {
        let open: Vec<Vec<OwnedFd>> = self
            .open
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drain(..)
            .map(|(_, files)| files)
            .collect();
        for files in open {
            self.close(files);
        }
        let freed: Vec<Imported> = self
            .waiting
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drain(..)
            .collect();
        for mut imported in freed {
            let files = std::mem::take(&mut imported.files);
            drop(imported);
            if !files.is_empty() {
                self.close(files);
            }
        }
    }

    fn close(&self, files: Vec<OwnedFd>) {
        let closing = self.closing.get_or_init(|| {
            let (sender, receiver) = mpsc::channel::<Vec<OwnedFd>>();
            let spawned = std::thread::Builder::new()
                .name("dmabuf-closer".into())
                .spawn(move || receiver.into_iter().for_each(drop));
            match spawned {
                Ok(_) => Some(sender),
                Err(error) => {
                    tracing::warn!("dmabufs are closed on the thread drawing: {error}");
                    None
                }
            }
        });
        match closing {
            Some(closing) => {
                let _ = closing.send(files);
            }
            None => drop(files),
        }
    }
}

pub(crate) fn freed_now(waiting: usize) -> usize {
    waiting.saturating_sub(MAX_RELEASED).max(1).min(waiting)
}

impl Drop for Imported {
    fn drop(&mut self) {
        if let Some(released) = self.released.take() {
            released.keep(Self {
                device: Arc::clone(&self.device),
                image: std::mem::take(&mut self.image),
                memory: std::mem::take(&mut self.memory),
                views: std::mem::take(&mut self.views),
                format: self.format,
                size: self.size,
                modifier: self.modifier,
                usage: self.usage,
                files: std::mem::take(&mut self.files),
                released: None,
                ycbcr: self.ycbcr,
                conversion: self.conversion.take(),
                fresh: AtomicBool::new(false),
                shared: self.shared.take(),
            });
            return;
        }
        let device = &self.device.device;
        // SAFETY: whoever drops it waited for the GPU to be done with it; a
        // null image is ignored.
        unsafe {
            self.views.destroy(device);
            device.destroy_image(self.image, None);
            for memory in self.memory.drain(..) {
                device.free_memory(memory, None);
            }
        }
    }
}

#[cfg(test)]
pub(crate) fn test_released_placeholder(
    device: &Arc<Device>,
    released: &Arc<Released>,
    file: OwnedFd,
) -> Imported {
    Imported {
        device: Arc::clone(device),
        image: vk::Image::null(),
        memory: Vec::new(),
        views: Views::default(),
        format: format_of(u32::from_le_bytes(*b"AB24")).expect("AB24 format"),
        size: (1, 1),
        modifier: 0,
        usage: vk::ImageUsageFlags::SAMPLED,
        files: vec![file],
        released: Some(Arc::clone(released)),
        ycbcr: None,
        conversion: None,
        fresh: AtomicBool::new(false),
        shared: None,
    }
}
