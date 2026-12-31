//! The buffers a canvas is drawn into, shared with the compositor or in
//! shared memory.

use std::{
    cmp::Reverse,
    fs::File,
    io,
    os::{
        fd::{AsFd, BorrowedFd, OwnedFd},
        unix::fs::FileExt,
    },
    sync::{
        Arc, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use drm_fourcc::DrmFourcc;
use meridian_renderer::geometry::{Buffer, Physical, Rectangle, Size};
use meridian_vulkan::{Pixels, Region, Renderer, Row, Texture, VulkanError};
use rustix::fs::MemfdFlags;
use wayland_client::protocol::wl_shm;
use wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_buffer_params_v1::Flags as DmabufFlags;

use super::{CanvasBuffer, DrawError, MAX_BUFFERS, Memory, OwnCanvas, OwnDrawing, presented};

struct FdPixels<'a>(&'a OwnedFd);

impl Pixels for FdPixels<'_> {
    fn read(&mut self, rows: &mut [Row<'_>]) -> Result<(), VulkanError> {
        for row in rows {
            let mut filled = 0;
            while filled < row.bytes.len() {
                let at = u64::try_from(row.offset.saturating_add(filled))
                    .map_err(|_| VulkanError::Misuse("pixel offset overflow"))?;
                match rustix::io::pread(self.0.as_fd(), &mut row.bytes[filled..], at) {
                    Ok(0) => {
                        return Err(VulkanError::Misuse("the pixels are fewer than the texture"));
                    }
                    Ok(read) => filled += read,
                    Err(rustix::io::Errno::INTR) => {}
                    Err(_) => {
                        return Err(VulkanError::Misuse("cannot read shared pixel buffer"));
                    }
                }
            }
        }
        Ok(())
    }
}

impl OwnDrawing {
    pub(crate) fn upload_slot_shm_fd(
        &self,
        slot: u32,
        fd: &OwnedFd,
        (width, height): (u32, u32),
        stride: u32,
    ) -> Result<(), VulkanError> {
        let fourcc = DrmFourcc::Xrgb8888 as u32;
        let existing = self
            .resources
            .borrow()
            .image(meridian_canvas::ImageId(slot))
            .filter(|img| {
                img.texture.size() == (width, height)
                    && img.texture.format().fourcc == fourcc
                    && !img.texture.is_shared()
            })
            .map(|img| img.texture.clone());
        let mut pixels = FdPixels(fd);
        let texture = if let Some(texture) = existing {
            let whole = Region {
                x: 0,
                y: 0,
                width,
                height,
            };
            self.renderer.borrow_mut().upload_pixels(
                &texture,
                &mut pixels,
                stride as usize,
                &[whole],
            )?;
            texture
        } else {
            self.renderer.borrow_mut().import_pixels(
                &mut pixels,
                fourcc,
                (width, height),
                stride as usize,
                false,
            )?
        };
        self.resources
            .borrow_mut()
            .update_slot_texture(slot, texture, None, Vec::new());
        self.arm_idle_cleanup(Instant::now());
        Ok(())
    }
}

// Maximum step when bucket-sizing dmabufs during resize so each drag step
// reuses existing memory via `wp_viewport` instead of allocating every frame.
const DMABUF_RESIZE_BUCKET: i32 = 256;
// Idle settle period after resize ends before shrinking oversized bucketed
// dmabufs back to exact physical dimensions.
pub(super) const SHRINK_OVERSIZED_AFTER: Duration = Duration::from_secs(2);

pub(super) fn bucket_dmabuf_size((width, height): (i32, i32)) -> (i32, i32) {
    (bucket_axis(width), bucket_axis(height))
}

fn bucket_axis(side: i32) -> i32 {
    if side < 48 {
        return side.max(1);
    }
    let max_step = (side / 3).min(DMABUF_RESIZE_BUCKET);
    let step = (1_i32 << (31 - max_step.leading_zeros())).clamp(16, DMABUF_RESIZE_BUCKET);
    side.cast_unsigned()
        .checked_next_multiple_of(step.cast_unsigned())
        .and_then(|aligned| i32::try_from(aligned).ok())
        .unwrap_or(side)
}

pub(super) fn buffer_covers_within_ratio(
    buf: (i32, i32),
    phys: (i32, i32),
    allow_oversize: bool,
) -> bool {
    if buf == phys {
        return true;
    }
    if !allow_oversize || buf.0 < phys.0 || buf.1 < phys.1 {
        return false;
    }
    let buf_area = i64::from(buf.0) * i64::from(buf.1);
    let phys_area = i64::from(phys.0) * i64::from(phys.1);
    buf_area <= phys_area.saturating_mul(2)
}

pub(super) fn clamp_damage_to_size(
    damage: &[Rectangle<i32, Physical>],
    (width, height): (i32, i32),
) -> Vec<Rectangle<i32, Physical>> {
    let bounds = Rectangle::from_size(Size::from((width.max(0), height.max(0))));
    damage
        .iter()
        .filter_map(|rect| rect.intersection(bounds))
        .collect()
}

fn want_signalled_by(sync_file: BorrowedFd<'_>, by: Instant) {
    static UNSUPPORTED: AtomicBool = AtomicBool::new(false);
    if UNSUPPORTED.load(Ordering::Relaxed) {
        return;
    }
    if let Err(error) = meridian_vulkan::set_deadline(sync_file, by) {
        if matches!(
            rustix::io::Errno::from_io_error(&error),
            Some(
                rustix::io::Errno::NOTTY | rustix::io::Errno::NOSYS | rustix::io::Errno::OPNOTSUPP
            )
        ) {
            UNSUPPORTED.store(true, Ordering::Relaxed);
            tracing::info!("fences take no deadlines here: {error}");
        } else {
            tracing::warn!("a frame's fence took no deadline: {error}");
        }
    }
}

impl OwnCanvas {
    pub(super) fn copy_behind(
        &self,
        renderer: &mut Renderer,
        target: &Texture,
        file: &File,
        count: u64,
    ) -> Result<(), DrawError> {
        let (width, height) = target.size();
        let size = Size::<i32, Physical>::from((width.cast_signed(), height.cast_signed()));
        let whole = vec![Rectangle::<i32, Buffer>::from_size(Size::from((
            size.w, size.h,
        )))];
        let behind = self
            .history
            .borrow()
            .since(count)
            .filter(|_| count > 0)
            .unwrap_or(whole);
        let (top, bottom) = behind.iter().fold((size.h, 0), |(top, bottom), rect| {
            (top.min(rect.loc.y), bottom.max(rect.loc.y + rect.size.h))
        });
        let (top, bottom) = (top.clamp(0, size.h), bottom.clamp(0, size.h));
        if bottom > top {
            let readback = renderer.read(
                target,
                Region {
                    x: 0,
                    y: top.cast_unsigned(),
                    width,
                    height: (bottom - top).cast_unsigned(),
                },
            )?;
            let stride = u64::from(width) * 4;
            file.write_all_at(readback.stored()?, u64::from(top.cast_unsigned()) * stride)?;
        }
        Ok(())
    }

    pub(super) fn attach(
        &self,
        buffer: &mut CanvasBuffer,
        phys: (i32, i32),
        damage: &[Rectangle<i32, Physical>],
        fence: Option<BorrowedFd<'_>>,
        renderer: &Renderer,
    ) {
        if let Some(fence) = fence
            && let Some(deadline) = self
                .presented
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .deadline(Instant::now())
        {
            want_signalled_by(fence, deadline);
        }
        self.sync(buffer, fence, renderer);
        buffer.busy.store(true, Ordering::Relaxed);
        self.surface.attach(Some(&buffer.buffer), 0, 0);
        for rect in clamp_damage_to_size(damage, phys) {
            self.surface
                .damage_buffer(rect.loc.x, rect.loc.y, rect.size.w, rect.size.h);
        }
        self.framed.ask(&self.surface, &self.drawing.handle);
        if let (Some((presentation, clock)), Some(aiming)) =
            (&self.drawing.bound.presentation, self.aiming.take())
            && let Some(&clock) = clock.get()
        {
            presented::ask(
                (presentation, clock),
                &self.surface,
                &self.drawing.handle,
                aiming,
                &self.presented,
            );
        }
        self.attached.set(true);
    }

    fn sync(&self, buffer: &mut CanvasBuffer, fence: Option<BorrowedFd<'_>>, renderer: &Renderer) {
        let drawing = &*self.drawing;
        let synced = {
            let explicit = drawing.explicit.borrow();
            explicit
                .as_ref()
                .zip(buffer.release.as_mut())
                .map(|(explicit, release)| {
                    let mut synced = self.synced.borrow_mut();
                    let synced = synced
                        .get_or_insert_with(|| explicit.surface(&self.surface, &drawing.handle));
                    explicit.sync(synced, release, fence)
                })
        };
        match synced {
            Some(Ok(())) => return,
            Some(Err(error)) => {
                tracing::warn!("dmabufs are synced by their fences: {error}");
                if let (Memory::Shared(texture), Some(fence)) = (&buffer.memory, fence) {
                    renderer.import_dmabuf_sync_file(texture, fence);
                }
                drawing.explicit.replace(None);
            }
            None => {}
        }
        if let Some(synced) = self.synced.take() {
            synced.destroy();
        }
        buffer.release = None;
    }

    pub(super) fn find_free_buffer(
        &self,
        buffers: &mut Vec<CanvasBuffer>,
        phys: (i32, i32),
        exact_only: bool,
    ) -> Option<usize> {
        let allow_oversize = self.viewport.is_some() && !exact_only;
        let compatible = |buffer: &CanvasBuffer| {
            let can_crop = allow_oversize && matches!(buffer.memory, Memory::Shared(_));
            buffer_covers_within_ratio(buffer.size, phys, can_crop)
        };
        if buffers.iter().any(|b| compatible(b) && b.free()) {
            buffers.retain(|b| compatible(b) || !b.free());
            return buffers
                .iter()
                .enumerate()
                .filter(|(_, b)| compatible(b) && b.free())
                .min_by_key(|(_, b)| (i64::from(b.size.0) * i64::from(b.size.1), Reverse(b.count)))
                .map(|(at, _)| at);
        }
        None
    }

    pub(super) fn next_slot(buffers: &[CanvasBuffer]) -> usize {
        (0..=buffers.len())
            .find(|&slot| buffers.iter().all(|b| b.slot != slot))
            .unwrap_or(buffers.len())
    }

    pub(super) fn allocate_buffer(
        &self,
        buffers: &mut Vec<CanvasBuffer>,
        renderer: &mut Renderer,
        phys: (i32, i32),
        slot: usize,
        bucketed: bool,
    ) -> Result<usize, DrawError> {
        let free = CanvasBuffer::free;
        // The oldest buffer of another size let go of gives up its memory,
        // where the driver lets an image of the new size take it.
        let replaced = buffers.iter().position(free).map(|at| buffers.remove(at));
        let reusing = replaced.as_ref().and_then(|buffer| match &buffer.memory {
            Memory::Shared(texture) => Some(texture),
            Memory::Shm(_) => None,
        });
        // Past the most, the oldest let go of goes first.
        while buffers.len() >= MAX_BUFFERS {
            let Some(oldest) = buffers.iter().position(free) else {
                break;
            };
            buffers.remove(oldest);
        }
        let alloc_size = if bucketed && self.viewport.is_some() {
            bucket_dmabuf_size(phys)
        } else {
            phys
        };
        let shared = self
            .shared_buffer(renderer, alloc_size, reusing, slot)
            .transpose();
        let buffer = match shared {
            Some(Ok(buffer)) => buffer,
            Some(Err(error)) => {
                tracing::warn!("canvases are drawn into shared memory: {error}");
                self.drawing.shareable.borrow_mut().clear();
                self.shm_buffer(phys, slot)?
            }
            None => self.shm_buffer(phys, slot)?,
        };
        buffers.push(buffer);
        Ok(buffers.len() - 1)
    }

    fn shared_buffer(
        &self,
        renderer: &mut Renderer,
        (width, height): (i32, i32),
        reusing: Option<&Texture>,
        slot: usize,
    ) -> Result<Option<CanvasBuffer>, VulkanError> {
        let drawing = &*self.drawing;
        let shareable = drawing.shareable.borrow();
        let Some(dmabuf) = drawing
            .bound
            .dmabuf
            .as_ref()
            .filter(|_| !shareable.is_empty())
        else {
            return Ok(None);
        };
        let fourcc = DrmFourcc::Argb8888 as u32;
        #[expect(
            unsafe_code,
            reason = "reusing memory from an idle buffer removed from the pool"
        )]
        // SAFETY: `reusing` was removed from `buffers` only after `CanvasBuffer::free`
        // confirmed compositor release and is dropped without further GPU access.
        let (texture, exported) = unsafe {
            renderer.export_dmabuf(
                fourcc,
                (width.cast_unsigned(), height.cast_unsigned()),
                &shareable,
                reusing,
            )?
        };
        let params = dmabuf.create_params(&drawing.handle, ());
        for (plane, &(offset, stride)) in (0..).zip(&exported.planes) {
            params.add(
                exported.file.as_fd(),
                plane,
                offset,
                stride,
                (exported.modifier >> 32) as u32,
                (exported.modifier & 0xffff_ffff) as u32,
            );
        }
        let busy = Arc::new(AtomicBool::new(false));
        let buffer = params.create_immed(
            width,
            height,
            fourcc,
            DmabufFlags::empty(),
            &drawing.handle,
            Arc::clone(&busy),
        );
        params.destroy();
        let release = drawing.explicit.borrow().as_ref().and_then(|explicit| {
            explicit
                .release(&drawing.handle)
                .inspect_err(|error| tracing::warn!("a dmabuf is synced by its fences: {error}"))
                .ok()
        });
        Ok(Some(CanvasBuffer {
            buffer,
            memory: Memory::Shared(texture),
            size: (width, height),
            busy,
            release,
            slot,
            drawn: false,
            count: 0,
        }))
    }

    fn shm_buffer(&self, size: (i32, i32), slot: usize) -> Result<CanvasBuffer, DrawError> {
        let drawing = &*self.drawing;
        let shm = drawing.bound.shm.as_ref().ok_or(DrawError::NoShm)?;
        let (width, height) = size;
        let stride = width.checked_mul(4);
        let length = stride.and_then(|stride| stride.checked_mul(height));
        let (Some(stride), Some(length)) = (stride, length) else {
            return Err(DrawError::TooLarge(
                width.cast_unsigned(),
                height.cast_unsigned(),
                120,
            ));
        };
        let file = File::from(
            rustix::fs::memfd_create("canvas", MemfdFlags::CLOEXEC).map_err(io::Error::from)?,
        );
        file.set_len(u64::from(length.cast_unsigned()))?;
        let pool = shm.create_pool(file.as_fd(), length, &drawing.handle, ());
        let busy = Arc::new(AtomicBool::new(false));
        let buffer = pool.create_buffer(
            0,
            width,
            height,
            stride,
            wl_shm::Format::Argb8888,
            &drawing.handle,
            Arc::clone(&busy),
        );
        pool.destroy();
        Ok(CanvasBuffer {
            buffer,
            memory: Memory::Shm(file),
            size,
            busy,
            release: None,
            slot,
            drawn: false,
            count: 0,
        })
    }
}

impl CanvasBuffer {
    pub(super) fn free(&self) -> bool {
        match &self.release {
            Some(release) => release.given_back(),
            None => !self.busy.load(Ordering::Relaxed),
        }
    }
}

impl Drop for CanvasBuffer {
    fn drop(&mut self) {
        self.buffer.destroy();
    }
}
