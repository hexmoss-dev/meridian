use std::{any::Any, fmt, os::fd::OwnedFd, sync::Arc};

use ash::vk;

use crate::{
    Device, Dmabuf, Encoding, Exported, FOURCCS, Format, Image, Imported, Views, VulkanError,
    format::planes_of,
    format_of,
    held::Counted,
    image::{Ycbcr, features_for, makes},
    importable, modifiers,
};

use super::Renderer;

/// What a texture made from an image in memory is for.
pub(super) const MEMORY_USAGE: vk::ImageUsageFlags = vk::ImageUsageFlags::from_raw(
    vk::ImageUsageFlags::SAMPLED.as_raw()
        | vk::ImageUsageFlags::COLOR_ATTACHMENT.as_raw()
        | vk::ImageUsageFlags::TRANSFER_SRC.as_raw()
        | vk::ImageUsageFlags::TRANSFER_DST.as_raw(),
);

/// The DRM modifier of rows one after another, which each plane of such a
/// buffer is in as well.
pub(super) const LINEAR: u64 = 0;

fn splits(dmabuf: &Dmabuf<'_>) -> bool {
    dmabuf.modifier == LINEAR && dmabuf.planes.len() == 2 && planes_of(dmabuf.fourcc).is_some()
}

/// How a texture is sampled where it is drawn smaller or larger.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Filter {
    #[default]
    Linear,
    Nearest,
}

/// A rectangle of a texture's pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Region {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Region {
    pub(crate) fn within(self, (width, height): (u32, u32)) -> Self {
        let x = self.x.min(width);
        let y = self.y.min(height);
        Self {
            x,
            y,
            width: self.width.min(width - x),
            height: self.height.min(height - y),
        }
    }

    pub(super) fn offset(self) -> vk::Offset3D {
        vk::Offset3D {
            x: self.x.cast_signed(),
            y: self.y.cast_signed(),
            z: 0,
        }
    }

    pub(super) fn extent(self) -> vk::Extent3D {
        vk::Extent3D {
            width: self.width,
            height: self.height,
            depth: 1,
        }
    }
}

pub(super) enum Storage {
    Own(Image),
    Shared {
        image: Imported,
    },
    Split {
        format: Format,
        luma: Texture,
        chroma: Texture,
        block: [f32; 8],
    },
    External {
        device: Arc<Device>,
        image: vk::Image,
        views: Views,
        format: Format,
        size: (u32, u32),
        layout: vk::ImageLayout,
        _owner: Arc<dyn Any + Send + Sync>,
    },
}

pub(super) struct TextureInner {
    pub(super) storage: Storage,
    pub(super) y_inverted: bool,
    pub(super) counted: Counted,
}

/// An image the GPU draws from or into: its own, or a dmabuf shared with a
/// client or the display.
#[derive(Clone)]
pub struct Texture(pub(super) Arc<TextureInner>);

// Textures are kept with the surfaces they show, which may be handed
// between threads.
const _: () = {
    const fn shared<T: Send + Sync>() {}
    shared::<Texture>();
};

impl fmt::Debug for Texture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Texture")
            .field("size", &self.size())
            .field("format", &self.format().fourcc)
            .field("shared", &self.is_shared())
            .finish_non_exhaustive()
    }
}

impl Texture {
    pub fn size(&self) -> (u32, u32) {
        match &self.0.storage {
            Storage::Own(image) => image.size,
            Storage::Shared { image, .. } => image.size,
            Storage::Split { luma, .. } => luma.size(),
            Storage::External { size, .. } => *size,
        }
    }

    pub fn format(&self) -> Format {
        match &self.0.storage {
            Storage::Own(image) => image.format,
            Storage::Shared { image, .. } => image.format,
            Storage::Split { format, .. } | Storage::External { format, .. } => *format,
        }
    }

    pub fn y_inverted(&self) -> bool {
        self.0.y_inverted
    }

    pub fn is_shared(&self) -> bool {
        !matches!(self.0.storage, Storage::Own(_))
    }

    pub fn bytes(&self) -> u64 {
        self.0.counted.bytes()
    }

    /// Whether this texture belongs to `device`.
    pub fn on(&self, device: &Arc<Device>) -> bool {
        match &self.0.storage {
            Storage::Own(image) => Arc::ptr_eq(image.device(), device),
            Storage::Shared { image } => Arc::ptr_eq(image.device(), device),
            Storage::Split { luma, chroma, .. } => luma.on(device) && chroma.on(device),
            Storage::External { device: own, .. } => Arc::ptr_eq(own, device),
        }
    }

    /// Whether it can be read back: a dmabuf whose modifier does not let
    /// it be copied from cannot.
    pub fn readable(&self) -> bool {
        match &self.0.storage {
            Storage::Own(_) => true,
            Storage::Shared { image, .. } => {
                image.usage.contains(vk::ImageUsageFlags::TRANSFER_SRC)
            }
            Storage::Split { .. } | Storage::External { .. } => false,
        }
    }

    /// Whether it can be drawn from: a dmabuf drawn into whose modifier
    /// does not let it be sampled cannot.
    pub fn drawable_from(&self) -> bool {
        match &self.0.storage {
            Storage::Own(_) | Storage::Split { .. } | Storage::External { .. } => true,
            Storage::Shared { image, .. } => image.usage.contains(vk::ImageUsageFlags::SAMPLED),
        }
    }

    pub(crate) fn split(&self) -> Option<(&Self, &Self, &[f32; 8])> {
        match &self.0.storage {
            Storage::Split {
                luma,
                chroma,
                block,
                ..
            } => Some((luma, chroma, block)),
            _ => None,
        }
    }

    /// Whether both are the same image.
    pub fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    pub(crate) fn image(&self) -> vk::Image {
        match &self.0.storage {
            Storage::Own(image) => image.image,
            Storage::Shared { image, .. } => image.image,
            Storage::Split { luma, .. } => luma.image(),
            Storage::External { image, .. } => *image,
        }
    }

    fn views(&self) -> Views {
        match &self.0.storage {
            Storage::Own(image) => image.views,
            Storage::Shared { image, .. } => image.views,
            Storage::Split { luma, .. } => luma.views(),
            Storage::External { views, .. } => *views,
        }
    }

    pub(crate) fn ycbcr(&self) -> Option<Ycbcr> {
        match &self.0.storage {
            Storage::Own(_) | Storage::Split { .. } | Storage::External { .. } => None,
            Storage::Shared { image } => image.ycbcr,
        }
    }

    pub(crate) fn sampled_view(&self) -> vk::ImageView {
        self.views().sampled
    }

    pub(crate) fn drawn_view(&self) -> vk::ImageView {
        self.views().drawn
    }

    pub(super) fn files(&self) -> &[OwnedFd] {
        match &self.0.storage {
            Storage::Own(_) | Storage::Split { .. } | Storage::External { .. } => &[],
            Storage::Shared { image } => &image.files,
        }
    }
}

/// A format and modifier a dmabuf may have, and how many planes it has
/// in them: one for each of the format's, and those the modifier adds, as
/// for compression.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DmabufFormat {
    pub fourcc: u32,
    pub modifier: u64,
    pub planes: u32,
}

impl Renderer {
    /// The formats and modifiers dmabufs are taken in with for `usage`.
    pub fn dmabuf_formats(&self, usage: vk::ImageUsageFlags) -> Vec<DmabufFormat> {
        let mut formats = Vec::new();
        for fourcc in crate::format::FOURCCS {
            let Some(format) = format_of(fourcc) else {
                continue;
            };
            let whole = if format.yuv && !self.device.ycbcr {
                Vec::new()
            } else {
                modifiers(&self.device, format.vk)
            };
            for modifier in whole {
                let features = modifier.drm_format_modifier_tiling_features;
                if features.contains(features_for(usage))
                    && (!format.yuv
                        || Ycbcr::of(format.vk, Encoding::default(), features).is_some())
                    && importable(
                        &self.device,
                        format.vk,
                        modifier.drm_format_modifier,
                        usage,
                        false,
                        (1, 1),
                    )
                {
                    formats.push(DmabufFormat {
                        fourcc,
                        modifier: modifier.drm_format_modifier,
                        planes: modifier.drm_format_modifier_plane_count,
                    });
                }
            }
            let planes = DmabufFormat {
                fourcc,
                modifier: LINEAR,
                planes: 2,
            };
            if usage == vk::ImageUsageFlags::SAMPLED
                && !formats.contains(&planes)
                && self.takes_planes(fourcc)
            {
                formats.push(planes);
            }
        }
        formats
    }

    fn takes_planes(&self, fourcc: u32) -> bool {
        let Some((luma, chroma, _)) = planes_of(fourcc) else {
            return false;
        };
        let needed = features_for(vk::ImageUsageFlags::SAMPLED)
            | vk::FormatFeatureFlags2::SAMPLED_IMAGE_FILTER_LINEAR;
        [luma, chroma].into_iter().all(|plane| {
            format_of(plane).is_some_and(|plane| {
                modifiers(&self.device, plane.vk).iter().any(|modifier| {
                    modifier.drm_format_modifier == LINEAR
                        && modifier
                            .drm_format_modifier_tiling_features
                            .contains(needed)
                }) && importable(
                    &self.device,
                    plane.vk,
                    LINEAR,
                    vk::ImageUsageFlags::SAMPLED,
                    false,
                    (1, 1),
                )
            })
        })
    }

    /// An image of the GPU's own, to draw into, draw from and read back.
    ///
    /// # Errors
    /// When Meridian does not draw `fourcc`, or the GPU cannot make it.
    pub fn create_texture(
        &mut self,
        fourcc: u32,
        size: (u32, u32),
        what: &'static str,
    ) -> Result<Texture, VulkanError> {
        tracing::debug!(what, width = size.0, height = size.1, "texture made");
        let usage = vk::ImageUsageFlags::SAMPLED
            | vk::ImageUsageFlags::COLOR_ATTACHMENT
            | vk::ImageUsageFlags::TRANSFER_SRC
            | vk::ImageUsageFlags::TRANSFER_DST;
        let image = Image::new(&self.device, fourcc, size, usage, &self.heap)?;
        Ok(Texture(Arc::new(TextureInner {
            counted: self.held.count(what, image.bytes()),
            storage: Storage::Own(image),
            y_inverted: false,
        })))
    }

    /// Takes a dmabuf in, to draw from or, with `target`, into.
    ///
    /// # Errors
    /// When the GPU does not take it, or its planes cannot be kept.
    pub fn import_dmabuf(
        &mut self,
        dmabuf: &Dmabuf<'_>,
        y_inverted: bool,
        target: bool,
    ) -> Result<Texture, VulkanError> {
        self.device.ensure_alive("taking in a dmabuf")?;
        // Read back, and a target drawn from as well, if the modifier
        // allows; else only what it is for.
        let wanted = [
            vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_SRC,
            vk::ImageUsageFlags::SAMPLED,
            vk::ImageUsageFlags::TRANSFER_SRC,
            vk::ImageUsageFlags::empty(),
        ];
        let usages = if target {
            wanted.map(|usage| usage | vk::ImageUsageFlags::COLOR_ATTACHMENT)
        } else {
            wanted.map(|usage| usage | vk::ImageUsageFlags::SAMPLED)
        };
        let conversions = |ycbcr| self.pipelines.conversion(ycbcr);
        // Copying out of YUV into anything else is no copy Vulkan does: it
        // is only ever drawn from.
        let usages = if format_of(dmabuf.fourcc).is_some_and(|format| format.yuv) {
            &[vk::ImageUsageFlags::SAMPLED][..]
        } else {
            &usages[..]
        };
        let mut made = Imported::converted(&self.device, dmabuf, usages[0], &conversions);
        for &usage in &usages[1..] {
            if made.is_ok() || made.as_ref().is_err_and(VulkanError::is_device_lost) {
                break;
            }
            made = Imported::converted(&self.device, dmabuf, usage, &conversions);
        }
        if made.as_ref().is_err_and(|error| !error.is_device_lost()) && !target && splits(dmabuf) {
            return self.import_split(dmabuf, y_inverted);
        }
        let mut image = made?;
        image.released = Some(Arc::clone(&self.released));
        let mut files: Vec<OwnedFd> = Vec::new();
        let mut seen = Vec::new();
        for plane in dmabuf.planes {
            let id = rustix::fs::fstat(plane.fd)
                .map(|stat| (stat.st_dev, stat.st_ino))
                .ok();
            if id.is_some() && seen.contains(&id) {
                continue;
            }
            seen.push(id);
            files.push(plane.fd.try_clone_to_owned().map_err(|_| {
                VulkanError::Call("keeping a dmabuf", vk::Result::ERROR_TOO_MANY_OBJECTS)
            })?);
        }
        image.files = files;
        let bytes = u64::from(image.size.0)
            * u64::from(image.size.1)
            * image.format.bytes_per_pixel() as u64;
        let what = if target {
            "drawn into, shared"
        } else {
            "shared by clients"
        };
        Ok(Texture(Arc::new(TextureInner {
            counted: self.held.count(what, bytes),
            storage: Storage::Shared { image },
            y_inverted,
        })))
    }

    /// Wraps an external `vk::Image` and `vk::ImageView` created on `self.device()`.
    /// `owner` keeps the underlying image and memory alive while the returned `Texture` lives.
    ///
    /// # Safety
    /// Whenever the returned `Texture` is used in GPU operations, `image` and `view` must be
    /// valid Vulkan handles created on `self.device()` matching `format` and `size`, `image`
    /// must be in `layout` when sampled, and `owner` must keep both handles and their backing
    /// memory alive until all GPU work referencing the `Texture` completes.
    #[expect(
        clippy::too_many_arguments,
        reason = "external Vulkan image import takes raw handles and metadata"
    )]
    pub unsafe fn import_external_image(
        &self,
        image: vk::Image,
        view: vk::ImageView,
        format: Format,
        size: (u32, u32),
        layout: vk::ImageLayout,
        y_inverted: bool,
        owner: Arc<dyn Any + Send + Sync>,
    ) -> Texture {
        let bytes = u64::from(size.0) * u64::from(size.1) * format.bytes_per_pixel() as u64;
        Texture(Arc::new(TextureInner {
            counted: self.held.count("external on shared device", bytes),
            storage: Storage::External {
                device: Arc::clone(&self.device),
                image,
                views: Views {
                    sampled: view,
                    drawn: vk::ImageView::null(),
                },
                format,
                size,
                layout,
                _owner: owner,
            },
            y_inverted,
        }))
    }

    /// A new texture `size` large to draw into, shared as a dmabuf of
    /// `fourcc` in whichever of `modifiers` the driver lays it out best:
    /// the texture, and how the dmabuf lies. Where it fits, it is bound
    /// into the memory of `reusing`, another texture made this way that
    /// nothing draws into or reads any more; the dmabuf is then the same.
    ///
    /// # Safety
    /// When `reusing` is `Some`, all GPU and external work accessing the reused
    /// texture must have completed, and no caller may draw into or read from
    /// `reusing` after this call while the returned texture or its exported
    /// dmabuf is in use.
    ///
    /// # Errors
    /// When `reusing` belongs to another device, the GPU shares no such image
    /// in any of `modifiers`, or it has no memory for it.
    pub unsafe fn export_dmabuf(
        &mut self,
        fourcc: u32,
        size: (u32, u32),
        modifiers: &[u64],
        reusing: Option<&Texture>,
    ) -> Result<(Texture, Exported), VulkanError> {
        if let Some(texture) = reusing
            && !texture.on(&self.device)
        {
            return Err(VulkanError::Misuse("the reused texture is on another GPU"));
        }
        let memory = reusing.and_then(|texture| match &texture.0.storage {
            Storage::Shared { image } => image.shared.as_ref(),
            _ => None,
        });
        let (mut image, exported) = Imported::exported(
            &self.device,
            fourcc,
            size,
            modifiers,
            vk::ImageUsageFlags::COLOR_ATTACHMENT,
            memory,
        )?;
        image.released = Some(Arc::clone(&self.released));
        let bytes = u64::from(size.0) * u64::from(size.1) * image.format.bytes_per_pixel() as u64;
        let texture = Texture(Arc::new(TextureInner {
            counted: self.held.count("drawn into, shared", bytes),
            storage: Storage::Shared { image },
            y_inverted: false,
        }));
        Ok((texture, exported))
    }

    fn import_split(
        &mut self,
        dmabuf: &Dmabuf<'_>,
        y_inverted: bool,
    ) -> Result<Texture, VulkanError> {
        let (Some(format), Some((luma, chroma, bits)), [luma_plane, chroma_plane]) = (
            format_of(dmabuf.fourcc),
            planes_of(dmabuf.fourcc),
            dmabuf.planes,
        ) else {
            return Err(VulkanError::Unimportable(dmabuf.fourcc, dmabuf.modifier));
        };
        let plane = |renderer: &mut Self, fourcc, plane, (width, height)| {
            let plane = Dmabuf {
                width,
                height,
                fourcc,
                modifier: dmabuf.modifier,
                planes: std::slice::from_ref(plane),
                encoding: Encoding::default(),
            };
            renderer.import_dmabuf(&plane, y_inverted, false)
        };
        let (width, height) = (dmabuf.width, dmabuf.height);
        let luma = plane(self, luma, luma_plane, (width, height))?;
        let chroma = plane(
            self,
            chroma,
            chroma_plane,
            (width.div_ceil(2), height.div_ceil(2)),
        )?;
        Ok(Texture(Arc::new(TextureInner {
            // Its planes count what they hold.
            counted: self.held.count("YUV taken in plane by plane", 0),
            storage: Storage::Split {
                format,
                luma,
                chroma,
                block: dmabuf.encoding.planes_block(bits),
            },
            y_inverted,
        })))
    }

    /// The formats textures are made from images in memory in.
    pub fn memory_formats(&self) -> Vec<u32> {
        FOURCCS
            .into_iter()
            .filter(|&fourcc| {
                format_of(fourcc).is_some_and(|format| {
                    !format.yuv && makes(&self.device, format.vk, MEMORY_USAGE)
                })
            })
            .collect()
    }
}
