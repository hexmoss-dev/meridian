use std::{
    collections::VecDeque,
    fs::File,
    io,
    os::{fd::AsFd, unix::fs::FileExt},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle,
    protocol::{
        wl_buffer::WlBuffer,
        wl_compositor::WlCompositor,
        wl_pointer::WlPointer,
        wl_shm::{self, WlShm},
        wl_surface::{self, WlSurface},
    },
};

use crate::{display::Heard, view::CursorBitmap};

/// Double-buffered `wl_shm` cursor slots so rapid cursor updates can write into
/// a free buffer while the compositor still reads the previous frame.
const MAX_CURSOR_BUFFER_SLOTS: usize = 2;
/// Upper bound on mismatched-size cursor buffers kept alive while awaiting
/// `wl_buffer::release` from the compositor.
const MAX_RETIRED_CURSOR_BUFFERS: usize = 4;

pub(super) struct CursorSurfaceTag;

impl Dispatch<WlSurface, CursorSurfaceTag> for Heard {
    fn event(
        _: &mut Self,
        _: &WlSurface,
        _: wl_surface::Event,
        _: &CursorSurfaceTag,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

struct CursorShmBuffer {
    file: File,
    buffer: WlBuffer,
    width: u32,
    height: u32,
    busy: Arc<AtomicBool>,
}

impl Drop for CursorShmBuffer {
    fn drop(&mut self) {
        self.buffer.destroy();
    }
}

impl CursorShmBuffer {
    fn allocate(
        shm: &WlShm,
        handle: &QueueHandle<Heard>,
        width: u32,
        height: u32,
    ) -> io::Result<Self> {
        let stride = width
            .checked_mul(4)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "cursor stride overflow"))?;
        let byte_len = stride
            .checked_mul(height)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "cursor size overflow"))?;
        let w = i32::try_from(width)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "cursor width overflow"))?;
        let h = i32::try_from(height)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "cursor height overflow"))?;
        let row = i32::try_from(stride)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "cursor stride overflow"))?;
        let len = i32::try_from(byte_len)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "cursor length overflow"))?;
        let file = File::from(rustix::fs::memfd_create(
            "cursor-bitmap",
            rustix::fs::MemfdFlags::CLOEXEC,
        )?);
        file.set_len(u64::from(byte_len))?;
        let busy = Arc::new(AtomicBool::new(false));
        let pool = shm.create_pool(file.as_fd(), len, handle, ());
        let buffer = pool.create_buffer(
            0,
            w,
            h,
            row,
            wl_shm::Format::Argb8888,
            handle,
            Arc::clone(&busy),
        );
        pool.destroy();
        Ok(Self {
            file,
            buffer,
            width,
            height,
            busy,
        })
    }

    fn is_busy(&self) -> bool {
        self.busy.load(Ordering::Acquire)
    }
}

pub(super) struct BitmapCursorSurface {
    surface: WlSurface,
    committed_scale: i32,
    slots: VecDeque<CursorShmBuffer>,
    retired: VecDeque<CursorShmBuffer>,
}

impl std::fmt::Debug for BitmapCursorSurface {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BitmapCursorSurface")
            .field("committed_scale", &self.committed_scale)
            .field("slots", &self.slots.len())
            .field("retired", &self.retired.len())
            .finish_non_exhaustive()
    }
}

impl Drop for BitmapCursorSurface {
    fn drop(&mut self) {
        self.slots.clear();
        self.retired.clear();
        self.surface.destroy();
    }
}

impl BitmapCursorSurface {
    pub(super) fn new(compositor: &WlCompositor, handle: &QueueHandle<Heard>) -> Self {
        let surface = compositor.create_surface(handle, CursorSurfaceTag);
        Self {
            surface,
            committed_scale: 1,
            slots: VecDeque::new(),
            retired: VecDeque::new(),
        }
    }

    pub(super) fn present(
        &mut self,
        pointer: &WlPointer,
        serial: u32,
        bitmap: &CursorBitmap,
        shm: &WlShm,
        handle: &QueueHandle<Heard>,
    ) -> bool {
        let (width, height) = (bitmap.width(), bitmap.height());
        self.reclaim_retired(width, height);
        let slot_index = match self.acquire_slot(shm, handle, width, height) {
            Ok(index) => index,
            Err(error) => {
                tracing::warn!("cannot allocate shm buffer for cursor bitmap: {error}");
                return false;
            }
        };
        let slot = &self.slots[slot_index];
        if let Err(error) = slot.file.write_all_at(bitmap.argb8888(), 0) {
            tracing::warn!("cannot write cursor bitmap pixels: {error}");
            return false;
        }
        slot.busy.store(true, Ordering::Release);
        let scale = i32::try_from(bitmap.scale().max(1)).unwrap_or(1);
        if self.surface.version() >= 3 && self.committed_scale != scale {
            self.surface.set_buffer_scale(scale);
            self.committed_scale = scale;
        }
        self.surface.attach(Some(&slot.buffer), 0, 0);
        let w = i32::try_from(width).unwrap_or(i32::MAX);
        let h = i32::try_from(height).unwrap_or(i32::MAX);
        if self.surface.version() >= 4 {
            self.surface.damage_buffer(0, 0, w, h);
        } else {
            self.surface.damage(0, 0, w / scale, h / scale);
        }
        self.surface.commit();
        let (hx, hy) = bitmap.logical_hotspot();
        pointer.set_cursor(serial, Some(&self.surface), hx, hy);
        true
    }

    fn reclaim_retired(&mut self, width: u32, height: u32) {
        self.retired.retain(CursorShmBuffer::is_busy);
        let mut kept = VecDeque::with_capacity(self.slots.len());
        for slot in std::mem::take(&mut self.slots) {
            if slot.width == width && slot.height == height {
                kept.push_back(slot);
            } else if slot.is_busy() {
                self.push_retired(slot);
            }
        }
        self.slots = kept;
    }

    fn push_retired(&mut self, slot: CursorShmBuffer) {
        while self.retired.len() >= MAX_RETIRED_CURSOR_BUFFERS {
            self.retired.pop_front();
        }
        self.retired.push_back(slot);
    }

    fn acquire_slot(
        &mut self,
        shm: &WlShm,
        handle: &QueueHandle<Heard>,
        width: u32,
        height: u32,
    ) -> io::Result<usize> {
        if let Some(index) = self.slots.iter().position(|slot| !slot.is_busy()) {
            return Ok(index);
        }
        let fresh = CursorShmBuffer::allocate(shm, handle, width, height)?;
        if self.slots.len() >= MAX_CURSOR_BUFFER_SLOTS
            && let Some(evicted) = self.slots.pop_front()
            && evicted.is_busy()
        {
            self.push_retired(evicted);
        }
        self.slots.push_back(fresh);
        Ok(self.slots.len() - 1)
    }
}
