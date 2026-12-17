use meridian_kms::{Commit, Device, Format, MOD_INVALID, Request, Swapchain};
use meridian_vulkan::{self as vulkan, Texture};
use tracing::warn;

use super::{super::super::gpu::Gpu, Screen, XR24, renders};
use crate::{
    geometry::{Physical, Rectangle, Size, Transform},
    outputs::Output,
};

impl Screen {
    /// Re-imports existing KMS swapchain buffers on a recreated `gpu`, or
    /// builds a fresh swapchain when switching to software or when re-import fails.
    pub fn rebind_gpu(
        &mut self,
        device: &Device,
        gpu: &mut Gpu,
        fourccs: &[u32],
        active: bool,
    ) -> anyhow::Result<()> {
        self.rebind_cursor_gpu(gpu);
        if gpu.node().is_some()
            && let Some(swapchain) = &self.swapchain
            && !swapchain.is_in_memory()
            && let Ok(targets) = import_all(gpu, swapchain)
        {
            self.targets = targets;
            self.damage.reset();
            self.frames.forget();
            return Ok(());
        }
        if self.wanted.mode.is_none() {
            return Ok(());
        }
        self.refused.clear();
        self.make_swapchain(device, gpu, fourccs, active)
    }

    /// Makes the swapchain its frames are drawn into, at the mode wanted, in
    /// the first of `fourccs` that the plane shows, the GPU draws into, and,
    /// while the card is Meridian's to ask, the card takes in a commit.
    ///
    /// # Errors
    /// When no format of them gives buffers that can be drawn and shown.
    pub fn make_swapchain(
        &mut self,
        device: &Device,
        gpu: &mut Gpu,
        fourccs: &[u32],
        ask: bool,
    ) -> anyhow::Result<()> {
        let mode = self
            .wanted
            .mode
            .ok_or_else(|| anyhow::anyhow!("{} is off", self.output.name()))?;
        let (width, height) = mode.size();
        let size = (u32::from(width), u32::from(height));
        if gpu.node().is_none() {
            return self.make_memory_swapchain(device, gpu, size, ask);
        }
        let drawn = gpu.render_formats();
        let mut refused = std::mem::take(&mut self.refused);
        let built = select_swapchain(
            &self.output.name(),
            &self.plane.formats,
            &drawn,
            &mut refused,
            fourccs,
            |fourcc, modifiers| {
                let swapchain = Swapchain::new(device, size, fourcc, modifiers)
                    .map_err(|error| CandidateError::Allocate(anyhow::Error::new(error)))?;
                let targets = import_all(gpu, &swapchain)
                    .map_err(|error| CandidateError::Refused(swapchain.format(), error))?;
                if ask && !self.takes(device, &swapchain) {
                    let format = swapchain.format();
                    return Err(CandidateError::Refused(
                        format,
                        anyhow::anyhow!("the card would not show {format:?}"),
                    ));
                }
                Ok((swapchain, targets))
            },
        );
        self.refused = refused;
        let (swapchain, targets) = built?;
        if let Some(previous) = self.swapchain.replace(swapchain) {
            self.retired.push(previous);
        }
        self.ahead = None;
        self.targets = targets;
        self.frames.forget();
        self.damage.reset();
        self.proven = false;
        self.layout_proven = false;
        Ok(())
    }

    fn make_memory_swapchain(
        &mut self,
        device: &Device,
        gpu: &mut Gpu,
        size: (u32, u32),
        ask: bool,
    ) -> anyhow::Result<()> {
        let swapchain = Swapchain::in_memory(device, size)?;
        if ask && !self.takes(device, &swapchain) {
            anyhow::bail!("the card would not show buffers in memory");
        }
        let targets = (0..swapchain.len())
            .map(|_| {
                gpu.renderer
                    .create_texture(XR24, size, "display drawn in software")
                    .map(Some)
            })
            .collect::<Result<Vec<_>, _>>()?;
        if let Some(previous) = self.swapchain.replace(swapchain) {
            self.retired.push(previous);
        }
        self.ahead = None;
        self.targets = targets;
        self.frames.forget();
        self.damage.reset();
        self.proven = false;
        self.layout_proven = false;
        Ok(())
    }

    /// Whether the card accepts the current swapchain with `self.wanted` as a
    /// modeset.
    pub fn test_wanted(&self, device: &Device) -> bool {
        self.swapchain
            .as_ref()
            .is_some_and(|swapchain| self.takes(device, swapchain))
    }

    fn takes(&self, device: &Device, swapchain: &Swapchain) -> bool {
        let mut request = Request::new();
        let (width, height) = swapchain.size();
        let first = (
            swapchain.slot(0).framebuffer(),
            [0, 0, u64::from(width) << 16, u64::from(height) << 16],
        );
        let Ok(_blobs) = self.build(&mut request, device, Some(first), None, None) else {
            return false;
        };
        device.test(
            &request,
            Commit {
                modeset: true,
                ..Commit::default()
            },
        )
    }
}

pub(super) enum CandidateError {
    Allocate(anyhow::Error),
    Refused(Format, anyhow::Error),
}

fn try_explicit_modifiers<T>(
    fourcc: u32,
    mut shared: Vec<u64>,
    refused: &mut Vec<Format>,
    try_make: &mut impl FnMut(u32, Option<&[u64]>) -> Result<T, CandidateError>,
    last: &mut Option<anyhow::Error>,
) -> Option<T> {
    while !shared.is_empty() {
        match try_make(fourcc, Some(&shared)) {
            Ok(built) => return Some(built),
            Err(CandidateError::Allocate(error)) => {
                *last = Some(error);
                return None;
            }
            Err(CandidateError::Refused(format, error)) => {
                if !refused.contains(&format) {
                    refused.push(format);
                }
                *last = Some(error);
                let before = shared.len();
                shared.retain(|&modifier| modifier != format.modifier);
                if shared.len() == before {
                    return None;
                }
            }
        }
    }
    None
}

pub(super) fn select_swapchain<T>(
    output_name: &str,
    plane_formats: &[Format],
    drawn: &[Format],
    refused: &mut Vec<Format>,
    fourccs: &[u32],
    mut try_make: impl FnMut(u32, Option<&[u64]>) -> Result<T, CandidateError>,
) -> anyhow::Result<T> {
    let mut last = None;
    for &fourcc in fourccs {
        let shared: Vec<u64> = plane_formats
            .iter()
            .filter(|format| {
                format.fourcc == fourcc
                    && format.modifier != MOD_INVALID
                    && !refused.contains(format)
                    && renders(drawn, **format)
            })
            .map(|format| format.modifier)
            .collect();
        if let Some(built) =
            try_explicit_modifiers(fourcc, shared, refused, &mut try_make, &mut last)
        {
            return Ok(built);
        }
        let implicit = Format {
            fourcc,
            modifier: MOD_INVALID,
        };
        if plane_formats.binary_search(&implicit).is_ok() && !refused.contains(&implicit) {
            match try_make(fourcc, None) {
                Ok(built) => return Ok(built),
                Err(CandidateError::Allocate(error)) => last = Some(error),
                Err(CandidateError::Refused(format, error)) => {
                    if !refused.contains(&format) {
                        refused.push(format);
                    }
                    last = Some(error);
                }
            }
        }
    }
    Err(last.unwrap_or_else(|| anyhow::anyhow!("{output_name} has no format to be shown in")))
}

pub(super) fn import_all(
    gpu: &mut Gpu,
    swapchain: &Swapchain,
) -> anyhow::Result<Vec<Option<Texture>>> {
    let format = swapchain.format();
    let (width, height) = swapchain.size();
    (0..swapchain.len())
        .map(|index| {
            let planes = swapchain.slot(index).planes()?;
            let borrowed: Vec<vulkan::Plane<'_>> = planes
                .iter()
                .map(|plane| vulkan::Plane {
                    fd: std::os::fd::AsFd::as_fd(&plane.fd),
                    offset: plane.offset,
                    stride: plane.stride,
                })
                .collect();
            let texture = gpu.renderer.import_dmabuf(
                &vulkan::Dmabuf {
                    width,
                    height,
                    fourcc: format.fourcc,
                    modifier: format.modifier,
                    planes: &borrowed,
                    encoding: vulkan::Encoding::default(),
                },
                false,
                true,
            )?;
            Ok(Some(texture))
        })
        .collect()
}

pub(super) fn copied(
    swapchain: Option<&mut Swapchain>,
    output: &Output,
    gpu: &mut Gpu,
    target: &Texture,
    slot: usize,
    damage: &[Rectangle<i32, Physical>],
) -> bool {
    let Some(swapchain) = swapchain.filter(|swapchain| swapchain.is_in_memory()) else {
        return true;
    };
    copy_out(
        gpu,
        target,
        swapchain,
        slot,
        output.current_transform(),
        damage,
    )
    .inspect_err(|error| {
        if !gpu.renderer.device_lost() {
            warn!("{} could not be handed its frame: {error:#}", output.name());
        }
    })
    .is_ok()
}

pub(super) fn raw_damage_bounds(
    damage: &[Rectangle<i32, Physical>],
    raw_size: (u32, u32),
    transform: Transform,
) -> Option<Rectangle<i32, Physical>> {
    let bounds = damage.iter().copied().reduce(Rectangle::merge)?;
    let raw = Size::from((raw_size.0.cast_signed(), raw_size.1.cast_signed()));
    let shown = transform.transform_size(raw);
    let mapped = transform.invert().transform_rect_in(bounds, &shown);
    Rectangle::from_size(raw)
        .intersection(mapped)
        .filter(|rect| !rect.is_empty())
}

fn copy_out(
    gpu: &mut Gpu,
    target: &Texture,
    swapchain: &mut Swapchain,
    slot: usize,
    transform: Transform,
    damage: &[Rectangle<i32, Physical>],
) -> anyhow::Result<()> {
    let Some(bounds) = raw_damage_bounds(damage, target.size(), transform) else {
        return Ok(());
    };
    let mut image = crate::renderer::read(&mut gpu.renderer, target, bounds)?;
    crate::renderer::rgba_to_bgra_in_place(&mut image.pixels, true);
    let at = (
        bounds.loc.x.max(0).cast_unsigned(),
        bounds.loc.y.max(0).cast_unsigned(),
    );
    swapchain.write(slot, at, image.width, &image.pixels)?;
    Ok(())
}
