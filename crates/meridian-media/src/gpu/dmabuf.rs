//! Dmabuf modifier filtering and single- or multi-plane Vulkan image import.

use std::{
    os::fd::{AsRawFd, IntoRawFd, OwnedFd},
    rc::Rc,
};

use ash::vk;
use meridian_vulkan::{importable, modifiers};
use rustix::fs::{SeekFrom, fstat, seek};

use super::{Called, Gpu, GpuError, view};

/// Vulkan DRM format modifiers support at most four memory planes.
const MAX_DMABUF_PLANES: usize = 4;

const PLANE_ASPECTS: [vk::ImageAspectFlags; MAX_DMABUF_PLANES] = [
    vk::ImageAspectFlags::MEMORY_PLANE_0_EXT,
    vk::ImageAspectFlags::MEMORY_PLANE_1_EXT,
    vk::ImageAspectFlags::MEMORY_PLANE_2_EXT,
    vk::ImageAspectFlags::MEMORY_PLANE_3_EXT,
];

/// YUV-to-RGB color matrix used when sampling multi-plane YUV dmabufs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum YuvMatrix {
    #[default]
    Bt709,
    Bt601,
    Bt2020,
}

/// Color matrix and range for sampling YUV dmabufs (ignored for RGB formats).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct ColorEncoding {
    pub matrix: YuvMatrix,
    pub full_range: bool,
}

impl ColorEncoding {
    /// Creates a YUV color encoding with `matrix` and `full_range`.
    #[must_use]
    pub const fn new(matrix: YuvMatrix, full_range: bool) -> Self {
        Self { matrix, full_range }
    }

    /// Limited-range BT.709 (standard HD video).
    pub const LIMITED_BT709: Self = Self {
        matrix: YuvMatrix::Bt709,
        full_range: false,
    };
    /// Limited-range BT.601 (standard SD video).
    pub const LIMITED_BT601: Self = Self {
        matrix: YuvMatrix::Bt601,
        full_range: false,
    };
    /// Full-range BT.601 (JPEG / camera sensor YUV output).
    pub const FULL_BT601: Self = Self {
        matrix: YuvMatrix::Bt601,
        full_range: true,
    };
    /// Full-range BT.709.
    pub const FULL_BT709: Self = Self {
        matrix: YuvMatrix::Bt709,
        full_range: true,
    };
    /// Limited-range BT.2020 (HDR / 10-bit video).
    pub const LIMITED_BT2020: Self = Self {
        matrix: YuvMatrix::Bt2020,
        full_range: false,
    };
    /// Full-range BT.2020.
    pub const FULL_BT2020: Self = Self {
        matrix: YuvMatrix::Bt2020,
        full_range: true,
    };

    /// Resolves color encoding from `libavutil` `AVColorSpace` and `AVColorRange`
    /// enum values, falling back to BT.709 for HD (`height >= 720` or `0`) and
    /// BT.601 for SD (`height < 720`) when colorspace is unspecified.
    #[must_use]
    pub const fn from_av_color(colorspace: i32, color_range: i32, height: u32) -> Self {
        // AVColorSpace values from libavutil/pixfmt.h (ISO/IEC 23091-2 / H.273).
        let matrix = match colorspace {
            1 => YuvMatrix::Bt709,
            4..=6 => YuvMatrix::Bt601,
            9 | 10 => YuvMatrix::Bt2020,
            _ if height > 0 && height < 720 => YuvMatrix::Bt601,
            _ => YuvMatrix::Bt709,
        };
        // AVColorRange: 0 = unspecified, 1 = MPEG (limited), 2 = JPEG (full).
        let full_range = color_range == 2;
        Self { matrix, full_range }
    }
}

/// A buffer on the GPU, as the compositor takes it.
pub struct Planes {
    pub fourcc: u32,
    pub modifier: u64,
    pub width: u32,
    pub height: u32,
    /// Each plane's memory, with its offset and stride.
    pub planes: Vec<(OwnedFd, u32, u32)>,
    /// YUV color matrix and range when sampling multi-plane YUV buffers.
    pub encoding: ColorEncoding,
}

/// A dmabuf the compositor copies frames into, as an image to sample.
pub struct Imported {
    gpu: Rc<Gpu>,
    image: vk::Image,
    memories: Vec<vk::DeviceMemory>,
    view: vk::ImageView,
}

impl Imported {
    /// # Errors
    /// When Vulkan does not take the buffer.
    pub fn new(gpu: &Rc<Gpu>, planes: &Planes) -> Result<Self, GpuError> {
        let format = vk::Format::B8G8R8A8_UNORM;
        let disjoint = validate_dmabuf_import(gpu, format, planes)?;
        let layouts: Vec<_> = planes
            .planes
            .iter()
            .map(|(_, offset, stride)| vk::SubresourceLayout {
                offset: u64::from(*offset),
                row_pitch: u64::from(*stride),
                ..Default::default()
            })
            .collect();
        let mut explicit = vk::ImageDrmFormatModifierExplicitCreateInfoEXT::default()
            .drm_format_modifier(planes.modifier)
            .plane_layouts(&layouts);
        let mut external = vk::ExternalMemoryImageCreateInfo::default()
            .handle_types(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
        let flags = if disjoint {
            vk::ImageCreateFlags::DISJOINT
        } else {
            vk::ImageCreateFlags::empty()
        };
        let info = vk::ImageCreateInfo::default()
            .flags(flags)
            .image_type(vk::ImageType::TYPE_2D)
            .format(format)
            .extent(vk::Extent3D {
                width: planes.width,
                height: planes.height,
                depth: 1,
            })
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1)
            .tiling(vk::ImageTiling::DRM_FORMAT_MODIFIER_EXT)
            .usage(vk::ImageUsageFlags::SAMPLED)
            .sharing_mode(vk::SharingMode::EXCLUSIVE)
            .initial_layout(vk::ImageLayout::UNDEFINED)
            .push_next(&mut explicit)
            .push_next(&mut external);
        let device = &gpu.device;
        // SAFETY: the info and its chain are valid for the call.
        let image =
            unsafe { device.create_image(&info, None) }.called("taking in a frame buffer")?;
        let mut imported = Self {
            gpu: Rc::clone(gpu),
            image,
            memories: Vec::new(),
            view: vk::ImageView::null(),
        };
        let memories = if disjoint { planes.planes.len() } else { 1 };
        let mut binds = Vec::with_capacity(memories);
        for ((fd, _, _), aspect) in planes.planes.iter().zip(PLANE_ASPECTS).take(memories) {
            let memory = imported.import_plane(fd, disjoint.then_some(aspect))?;
            imported.memories.push(memory);
            binds.push((memory, aspect));
        }
        let mut plane_infos: Vec<vk::BindImagePlaneMemoryInfo<'_>> = binds
            .iter()
            .map(|&(_, aspect)| vk::BindImagePlaneMemoryInfo::default().plane_aspect(aspect))
            .collect();
        let infos: Vec<vk::BindImageMemoryInfo<'_>> = binds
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
        // SAFETY: each memory was imported for this image or its disjoint plane.
        unsafe { device.bind_image_memory2(&infos) }.called("taking in a frame buffer")?;
        imported.view = view(device, image, format, "taking in a frame buffer")?;
        Ok(imported)
    }

    fn import_plane(
        &self,
        fd: &OwnedFd,
        aspect: Option<vk::ImageAspectFlags>,
    ) -> Result<vk::DeviceMemory, GpuError> {
        let device = &self.gpu.device;
        let owned = fd.try_clone().map_err(|_| {
            GpuError::Call(
                "taking in a frame buffer",
                vk::Result::ERROR_TOO_MANY_OBJECTS,
            )
        })?;
        let mut fd_properties = vk::MemoryFdPropertiesKHR::default();
        // SAFETY: the descriptor is a dmabuf, open through the call.
        unsafe {
            self.gpu.memory_fd.get_memory_fd_properties(
                vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT,
                owned.as_raw_fd(),
                &mut fd_properties,
            )
        }
        .called("taking in a frame buffer")?;
        let requirements = match aspect {
            Some(aspect) => {
                let mut plane =
                    vk::ImagePlaneMemoryRequirementsInfo::default().plane_aspect(aspect);
                let info = vk::ImageMemoryRequirementsInfo2::default()
                    .image(self.image)
                    .push_next(&mut plane);
                let mut requirements = vk::MemoryRequirements2::default();
                // SAFETY: the image is disjoint, so each plane has its own requirements.
                unsafe { device.get_image_memory_requirements2(&info, &mut requirements) };
                requirements.memory_requirements
            }
            // SAFETY: the image was just made.
            None => unsafe { device.get_image_memory_requirements(self.image) },
        };
        let backing_size = seek(&owned, SeekFrom::End(0)).ok();
        let _ = seek(&owned, SeekFrom::Start(0));
        if let Some(backing_size) = backing_size
            && backing_size < requirements.size
        {
            return Err(GpuError::Call(
                "taking in a frame buffer",
                vk::Result::ERROR_INVALID_EXTERNAL_HANDLE,
            ));
        }
        let index = self
            .gpu
            .memory_type(
                requirements.memory_type_bits & fd_properties.memory_type_bits,
                vk::MemoryPropertyFlags::empty(),
            )
            .ok_or(GpuError::NoMemory("a frame buffer"))?;
        let mut dedicated = vk::MemoryDedicatedAllocateInfo::default().image(self.image);
        let mut import = vk::ImportMemoryFdInfoKHR::default()
            .handle_type(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT)
            .fd(owned.as_raw_fd());
        let mut allocate = vk::MemoryAllocateInfo::default()
            .allocation_size(requirements.size)
            .memory_type_index(index)
            .push_next(&mut import);
        // Dedicated allocations apply to the whole image, never a single disjoint plane.
        if aspect.is_none() {
            allocate = allocate.push_next(&mut dedicated);
        }
        // SAFETY: the chain is valid for the call; Vulkan owns `owned` once allocation succeeds.
        let memory = unsafe { device.allocate_memory(&allocate, None) }
            .called("taking in a frame buffer")?;
        let _ = owned.into_raw_fd();
        Ok(memory)
    }

    pub fn image(&self) -> vk::Image {
        self.image
    }

    pub fn view(&self) -> vk::ImageView {
        self.view
    }
}

impl Drop for Imported {
    fn drop(&mut self) {
        let device = &self.gpu.device;
        // SAFETY: the GPU is done with it before anything holding it drops.
        unsafe {
            if self.view != vk::ImageView::null() {
                device.destroy_image_view(self.view, None);
            }
            if self.image != vk::Image::null() {
                device.destroy_image(self.image, None);
            }
            for memory in self.memories.drain(..) {
                device.free_memory(memory, None);
            }
        }
    }
}

pub(super) fn is_sampled_modifier_importable(
    modifier: &vk::DrmFormatModifierProperties2EXT,
    can_import: impl Fn(bool) -> bool,
) -> bool {
    let planes = modifier.drm_format_modifier_plane_count as usize;
    if planes == 0 || planes > MAX_DMABUF_PLANES {
        return false;
    }
    let features = modifier.drm_format_modifier_tiling_features;
    if !features.contains(vk::FormatFeatureFlags2::SAMPLED_IMAGE) {
        return false;
    }
    if planes == 1 {
        return can_import(false);
    }
    can_import(false) || (features.contains(vk::FormatFeatureFlags2::DISJOINT) && can_import(true))
}

fn one_file(planes: &[(OwnedFd, u32, u32)]) -> bool {
    let ids: Vec<Option<(u64, u64)>> = planes
        .iter()
        .map(|(fd, _, _)| fstat(fd).ok().map(|stat| (stat.st_dev, stat.st_ino)))
        .collect();
    ids.first()
        .is_some_and(|first| first.is_some() && ids.iter().all(|id| id == first))
}

fn validate_dmabuf_import(
    gpu: &Gpu,
    format: vk::Format,
    planes: &Planes,
) -> Result<bool, GpuError> {
    let unsupported = || {
        GpuError::Call(
            "taking in a frame buffer",
            vk::Result::ERROR_FORMAT_NOT_SUPPORTED,
        )
    };
    if planes.width == 0
        || planes.height == 0
        || planes.planes.is_empty()
        || planes.planes.len() > MAX_DMABUF_PLANES
    {
        return Err(GpuError::Call(
            "taking in a frame buffer",
            vk::Result::ERROR_INVALID_EXTERNAL_HANDLE,
        ));
    }
    let modifier = modifiers(&gpu.shared, format)
        .into_iter()
        .find(|modifier| modifier.drm_format_modifier == planes.modifier)
        .ok_or_else(unsupported)?;
    if modifier.drm_format_modifier_plane_count as usize != planes.planes.len() {
        return Err(unsupported());
    }
    let size = (planes.width, planes.height);
    let usage = vk::ImageUsageFlags::SAMPLED;
    select_import_disjoint(
        planes.planes.len(),
        one_file(&planes.planes),
        modifier.drm_format_modifier_tiling_features,
        importable(&gpu.shared, format, planes.modifier, usage, false, size),
        importable(&gpu.shared, format, planes.modifier, usage, true, size),
    )
}

pub(super) fn select_import_disjoint(
    plane_count: usize,
    same_file: bool,
    features: vk::FormatFeatureFlags2,
    contiguous_importable: bool,
    disjoint_importable: bool,
) -> Result<bool, GpuError> {
    let unsupported = || {
        GpuError::Call(
            "taking in a frame buffer",
            vk::Result::ERROR_FORMAT_NOT_SUPPORTED,
        )
    };
    if !features.contains(vk::FormatFeatureFlags2::SAMPLED_IMAGE) {
        return Err(unsupported());
    }
    if plane_count == 1 {
        return contiguous_importable
            .then_some(false)
            .ok_or_else(unsupported);
    }
    if same_file && contiguous_importable {
        return Ok(false);
    }
    if features.contains(vk::FormatFeatureFlags2::DISJOINT) && disjoint_importable {
        return Ok(true);
    }
    Err(unsupported())
}
