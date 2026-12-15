//! The buffers a window on the host is drawn into in turn, each shared
//! with the host from its commit until the host lets go of it.

use std::{
    fs::File,
    io,
    os::fd::{AsRawFd, OwnedFd},
    ptr::NonNull,
};

use gbm::BufferObjectFlags;
use meridian_vulkan::Texture;
use rustix::fs::MemfdFlags;
use wayland_client::protocol::wl_buffer::WlBuffer;

use crate::{backend::gpu::Gpu, dmabuf::Dmabuf};

const MOST: usize = 4;

/// What the buffers of every window are made as.
pub enum Allocation {
    /// On the GPU, drawn into as they are.
    Gpu {
        device: gbm::Device<File>,
        fourcc: u32,
        /// The modifiers both the GPU draws and the host takes.
        modifiers: Vec<u64>,
    },
    /// In memory, as ARGB8888, a frame drawn in software copied in.
    Memory,
}

/// What a window's frame is drawn into and handed over in.
pub enum Picture {
    Dmabuf(Dmabuf),
    Memory(Shared),
}

/// Validated `wl_shm` dimensions and byte counts for a 4-byte-per-pixel buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShmLayout {
    pub width: i32,
    pub height: i32,
    pub stride: i32,
    pub size: i32,
}

/// Validates that a 4-byte-per-pixel buffer fits in `wl_shm`'s signed 32-bit
/// width, height, stride, and pool size fields.
pub fn checked_shm_layout((width, height): (u32, u32)) -> io::Result<ShmLayout> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidInput, "shared buffer size overflows");
    let width = i32::try_from(width)
        .ok()
        .filter(|&width| width > 0)
        .ok_or_else(invalid)?;
    let height = i32::try_from(height)
        .ok()
        .filter(|&height| height > 0)
        .ok_or_else(invalid)?;
    let stride = width.checked_mul(4).ok_or_else(invalid)?;
    let size = stride.checked_mul(height).ok_or_else(invalid)?;
    Ok(ShmLayout {
        width,
        height,
        stride,
        size,
    })
}

/// Writable shared mapping of an owned memfd buffer.
pub struct Mapping {
    ptr: NonNull<u8>,
    len: usize,
}

impl Mapping {
    #[expect(
        unsafe_code,
        reason = "memfd shared with host is mapped for pixel writes"
    )]
    fn new(file: &OwnedFd, len: usize) -> io::Result<Self> {
        // SAFETY: `file` is a freshly truncated private memfd of `len` bytes
        // owned by this process and never shrunk.
        let at = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                file.as_raw_fd(),
                0,
            )
        };
        if at == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        let ptr = NonNull::new(at.cast()).ok_or_else(io::Error::last_os_error)?;
        Ok(Self { ptr, len })
    }

    #[expect(
        unsafe_code,
        reason = "exposes owned memfd mapping as a mutable byte slice"
    )]
    fn as_mut_slice(&mut self) -> &mut [u8] {
        // SAFETY: `self.ptr` points to a valid `MAP_SHARED` mapping of `self.len`
        // bytes; `&mut self` guarantees exclusive access while the slot is free.
        unsafe { std::slice::from_raw_parts_mut(self.ptr.as_ptr(), self.len) }
    }
}

impl Drop for Mapping {
    #[expect(unsafe_code, reason = "unmaps memfd mapping created by libc::mmap")]
    fn drop(&mut self) {
        // SAFETY: `self.ptr` and `self.len` came from `libc::mmap` in `Mapping::new`.
        unsafe {
            let _ = libc::munmap(self.ptr.as_ptr().cast(), self.len);
        }
    }
}

/// Memory the host reads a frame from, and the texture it is drawn into
/// first; rows `4 * width` bytes apart.
pub struct Shared {
    pub file: OwnedFd,
    mapping: Mapping,
    pub layout: ShmLayout,
    pub texture: Texture,
}

impl Shared {
    /// Copies packed BGRA rows of `width` pixels into the mapped buffer at `(x, y)`.
    pub fn write_region(&mut self, (x, y): (usize, usize), width: usize, pixels: &[u8]) {
        write_mapped_region(
            self.mapping.as_mut_slice(),
            self.layout,
            (x, y),
            width,
            pixels,
        );
    }
}

fn write_mapped_region(
    dst: &mut [u8],
    layout: ShmLayout,
    (x, y): (usize, usize),
    width: usize,
    pixels: &[u8],
) {
    let stride = layout.stride.cast_unsigned() as usize;
    let height = layout.height.cast_unsigned() as usize;
    let Some(row_bytes) = width.checked_mul(4).filter(|&bytes| bytes > 0) else {
        return;
    };
    let Some(x_bytes) = x.checked_mul(4) else {
        return;
    };
    if x_bytes
        .checked_add(row_bytes)
        .is_none_or(|end| end > stride)
    {
        return;
    }
    for (line, row) in pixels.chunks_exact(row_bytes).enumerate() {
        let Some(target_row) = y.checked_add(line).filter(|&target| target < height) else {
            break;
        };
        let at = target_row * stride + x_bytes;
        dst[at..at + row_bytes].copy_from_slice(row);
    }
}

impl Allocation {
    fn allocate(&self, gpu: &mut Gpu, (width, height): (u32, u32)) -> io::Result<Picture> {
        match self {
            Self::Gpu {
                device,
                fourcc,
                modifiers,
            } => Dmabuf::allocate(
                device,
                (width, height),
                *fourcc,
                modifiers,
                BufferObjectFlags::RENDERING,
            )
            .map(Picture::Dmabuf),
            Self::Memory => {
                let layout = checked_shm_layout((width, height))?;
                let file = rustix::fs::memfd_create(c"meridian-window", MemfdFlags::CLOEXEC)?;
                let byte_len = layout.size.cast_unsigned() as usize;
                rustix::fs::ftruncate(&file, byte_len as u64)?;
                let mapping = Mapping::new(&file, byte_len)?;
                let texture = gpu
                    .renderer
                    .create_texture(MEMORY_FOURCC, (width, height), "window on the host")
                    .map_err(io::Error::other)?;
                Ok(Picture::Memory(Shared {
                    file,
                    mapping,
                    layout,
                    texture,
                }))
            }
        }
    }
}

/// The format of windows drawn in software: the one every host takes.
pub const MEMORY_FOURCC: u32 = meridian_kms::drm::buffer::DrmFourcc::Argb8888 as u32;

/// A buffer and the host's side of it, which goes with it.
pub struct Slot {
    pub picture: Picture,
    pub buffer: WlBuffer,
    held: bool,
    drawn: u64,
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.buffer.destroy();
    }
}

#[derive(Default)]
pub struct Buffers {
    size: (u32, u32),
    slots: Vec<Slot>,
    retired: Vec<Slot>,
    frames: u64,
}

impl Buffers {
    pub fn new(size: (u32, u32)) -> Self {
        Self {
            size,
            ..Self::default()
        }
    }

    /// A buffer the host does not hold to draw the next frame into, made
    /// with `share` when there is none, and how many frames old what it
    /// holds is: 1 for the last frame, 0 for nothing to build on. The one
    /// holding the most recent frame is taken, so that the least is drawn
    /// again. None when the host holds them all.
    ///
    /// # Errors
    /// When a buffer cannot be made.
    pub fn acquire(
        &mut self,
        gpu: &mut Gpu,
        allocation: &Allocation,
        share: impl FnOnce(&Picture) -> WlBuffer,
    ) -> io::Result<Option<(usize, usize)>> {
        let free = (0..self.slots.len())
            .filter(|&index| !self.slots[index].held)
            .max_by_key(|&index| self.slots[index].drawn);
        if let Some(index) = free {
            let drawn = self.slots[index].drawn;
            let age = if drawn == 0 {
                0
            } else {
                usize::try_from(self.frames + 1 - drawn).unwrap_or(0)
            };
            return Ok(Some((index, age)));
        }
        if self.slots.len() == MOST {
            return Ok(None);
        }
        let picture = allocation.allocate(gpu, self.size)?;
        let buffer = share(&picture);
        self.slots.push(Slot {
            picture,
            buffer,
            held: false,
            drawn: 0,
        });
        Ok(Some((self.slots.len() - 1, 0)))
    }

    pub fn slot(&self, index: usize) -> &Slot {
        &self.slots[index]
    }

    pub fn slot_mut(&mut self, index: usize) -> &mut Slot {
        &mut self.slots[index]
    }

    /// The frame drawn into `index` is committed: the host holds it.
    pub fn committed(&mut self, index: usize) {
        self.frames += 1;
        let slot = &mut self.slots[index];
        slot.drawn = self.frames;
        slot.held = true;
    }

    /// The host let go of `buffer`.
    pub fn released(&mut self, buffer: &WlBuffer) {
        if let Some(slot) = self.slots.iter_mut().find(|slot| slot.buffer == *buffer) {
            slot.held = false;
        }
        self.retired.retain(|slot| slot.buffer != *buffer);
    }

    /// Buffers of `size` from now on; those the host holds go once it lets
    /// go of them.
    pub fn resize(&mut self, size: (u32, u32)) {
        if size == self.size {
            return;
        }
        self.size = size;
        let slots = std::mem::take(&mut self.slots);
        self.retired
            .extend(slots.into_iter().filter(|slot| slot.held));
    }

    /// Releases every slot holding textures or dmabufs tied to a lost GPU device.
    pub fn drop_gpu_caches(&mut self) {
        self.slots.clear();
        self.retired.clear();
        self.frames = 0;
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::*;

    #[test]
    fn checked_shm_layout_rejects_zero_and_i32_overflow() {
        assert!(checked_shm_layout((0, 10)).is_err());
        assert!(checked_shm_layout((10, 0)).is_err());
        assert!(checked_shm_layout((u32::MAX, 1)).is_err());
        assert!(checked_shm_layout((65_536, 65_536)).is_err());
        assert_eq!(
            checked_shm_layout((100, 50)).expect("valid layout"),
            ShmLayout {
                width: 100,
                height: 50,
                stride: 400,
                size: 20_000,
            }
        );
    }

    #[test]
    fn mapping_writes_subregion_directly_to_memfd() {
        let layout = checked_shm_layout((4, 3)).expect("layout");
        let file =
            rustix::fs::memfd_create(c"nested-shm-test", MemfdFlags::CLOEXEC).expect("memfd");
        let byte_len = layout.size.cast_unsigned() as usize;
        rustix::fs::ftruncate(&file, byte_len as u64).expect("truncate");
        let mut mapping = Mapping::new(&file, byte_len).expect("mmap");
        // 2x2 patch at (1, 1): row 0 = [A, B], row 1 = [C, D].
        let patch = [
            1, 2, 3, 4, 5, 6, 7, 8, // row 0
            9, 10, 11, 12, 13, 14, 15, 16, // row 1
        ];
        write_mapped_region(mapping.as_mut_slice(), layout, (1, 1), 2, &patch);
        drop(mapping);

        let mut backing = File::from(file);
        let mut bytes = vec![0u8; byte_len];
        backing.read_exact(&mut bytes).expect("read memfd");
        assert_eq!(&bytes[0..16], &[0; 16]);
        assert_eq!(&bytes[20..28], &patch[0..8]);
        assert_eq!(&bytes[36..44], &patch[8..16]);
    }
}
