use std::{
    collections::{HashMap, HashSet},
    fmt,
    os::fd::OwnedFd,
    rc::Rc,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};

use meridian_canvas::Transform;

use super::{
    ReleaseCallback,
    dmabuf::{MAX_DMABUF_PLANES, OwnedDmabuf},
    shm::{MAX_PENDING_DAMAGE_RECTS, validate_shm_geometry},
    shm_slot::OwnedShm,
    sink::{DamageRect, FrameSink},
};

const PIXEL_POOL_CAPACITY: usize = 3;

/// Bounded, thread-safe pool of reusable CPU pixel buffers for
/// [`FramePusher::push_pixels_pooled`] and
/// [`FramePusher::push_pixels_damaged_pooled`].
///
/// Cloning a `PixelBufferPool` shares the same underlying pool across threads.
/// Up to three buffers are retained so high-rate producers reuse allocations
/// across frames without unbounded memory growth.
#[derive(Clone, Default)]
pub struct PixelBufferPool(Arc<Mutex<Vec<Vec<u8>>>>);

impl fmt::Debug for PixelBufferPool {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let pooled = self.len();
        formatter
            .debug_struct("PixelBufferPool")
            .field("pooled", &pooled)
            .finish()
    }
}

impl PixelBufferPool {
    /// Creates an empty pixel buffer pool.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Takes a buffer resized to `len` bytes, reusing a pooled allocation when
    /// available.
    #[must_use]
    pub fn take(&self, len: usize) -> Vec<u8> {
        let mut buf = self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop()
            .unwrap_or_default();
        buf.resize(len, 0);
        buf
    }

    /// Returns `buf` to the pool for reuse when below capacity.
    pub fn recycle(&self, buf: Vec<u8>) {
        if buf.capacity() == 0 {
            return;
        }
        let mut guard = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if guard.len() < PIXEL_POOL_CAPACITY {
            guard.push(buf);
        }
    }

    /// Number of buffers currently waiting in the pool.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).len()
    }

    /// Whether the pool currently holds no buffers.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

struct PendingPixels {
    width: u32,
    height: u32,
    stride: u32,
    pixels: Vec<u8>,
    damage: Vec<DamageRect>,
    recycle: Option<PixelBufferPool>,
}

impl Drop for PendingPixels {
    fn drop(&mut self) {
        if let Some(pool) = self.recycle.take() {
            let buf = std::mem::take(&mut self.pixels);
            pool.recycle(buf);
        }
    }
}

pub(super) struct PendingDmabuf {
    pub(super) slot_key: Option<u64>,
    pub(super) dmabuf: OwnedDmabuf,
    pub(super) transform: Transform,
    pub(super) acquire_sync_file: Option<OwnedFd>,
    pub(super) released: Option<ReleaseCallback>,
}

impl Drop for PendingDmabuf {
    fn drop(&mut self) {
        if let Some(released) = self.released.take() {
            released();
        }
    }
}

pub(super) struct PendingSlotPresent {
    pub(super) slot_key: u64,
    pub(super) transform: Transform,
    pub(super) acquire_sync_file: Option<OwnedFd>,
    pub(super) released: Option<ReleaseCallback>,
}

impl Drop for PendingSlotPresent {
    fn drop(&mut self) {
        if let Some(released) = self.released.take() {
            released();
        }
    }
}

struct PendingShmSlotPresent {
    slot_key: u64,
    released: Option<ReleaseCallback>,
}

impl Drop for PendingShmSlotPresent {
    fn drop(&mut self) {
        if let Some(released) = self.released.take() {
            released();
        }
    }
}

enum PendingFrame {
    Pixels(PendingPixels),
    Dmabuf(PendingDmabuf),
    PresentSlot(PendingSlotPresent),
    PresentShmSlot(PendingShmSlotPresent),
    Clear,
}

fn merge_pixel_damage(
    existing: Option<&PendingFrame>,
    width: u32,
    height: u32,
    damage: Vec<DamageRect>,
) -> Vec<DamageRect> {
    match existing {
        Some(PendingFrame::Pixels(prev))
            if prev.width == width
                && prev.height == height
                && !prev.damage.is_empty()
                && !damage.is_empty()
                && prev.damage.len() + damage.len() <= MAX_PENDING_DAMAGE_RECTS =>
        {
            let mut combined = prev.damage.clone();
            combined.extend(damage);
            combined
        }
        Some(_) => Vec::new(),
        None if damage.len() > MAX_PENDING_DAMAGE_RECTS => Vec::new(),
        None => damage,
    }
}

#[derive(Default)]
pub(super) struct PusherState {
    pub(super) slot_epoch: u64,
    pub(super) pending_registrations: Vec<(u64, OwnedDmabuf)>,
    pub(super) registered_slots: HashMap<u64, (u32, u32)>,
    pub(super) pending_shm_registrations: Vec<(u64, OwnedShm)>,
    pub(super) registered_shm_slots: HashMap<u64, (u32, u32)>,
    pending_frame: Option<PendingFrame>,
    dmabuf_formats: Option<Arc<HashSet<(u32, u64)>>>,
    #[cfg(feature = "video")]
    dmabuf_device: Option<u64>,
    #[cfg(feature = "video")]
    pub(super) dmabuf_import_failed_epoch: Option<u64>,
}

impl PusherState {
    fn supports_dmabuf(&self, fourcc: u32, modifier: u64) -> bool {
        self.dmabuf_formats
            .as_ref()
            .is_none_or(|formats| formats.contains(&(fourcc, modifier)))
    }
}

pub(super) fn valid_dmabuf(dmabuf: &OwnedDmabuf) -> bool {
    dmabuf.width > 0
        && dmabuf.height > 0
        && !dmabuf.planes.is_empty()
        && dmabuf.planes.len() <= MAX_DMABUF_PLANES
}

/// Thread-safe handle that delivers pixel or dmabuf frames to a [`FrameSink`]
/// on the main loop without sending component messages or rebuilding the view tree.
///
/// Only the latest undelivered frame is retained per sink so producers faster
/// than the display coalesce automatically without unbounded queueing.
#[derive(Clone)]
pub struct FramePusher {
    state: Arc<Mutex<PusherState>>,
    wake: async_channel::Sender<()>,
}

impl fmt::Debug for FramePusher {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("FramePusher")
            .field("connected", &self.is_connected())
            .finish()
    }
}

impl FramePusher {
    /// Queues a full premultiplied ARGB8888 frame for main-loop upload,
    /// replacing any undelivered frame and resetting any per-frame transform to
    /// [`Transform::Normal`]. Returns `false` if the sink was dropped.
    pub fn push_pixels(&self, width: u32, height: u32, stride: u32, pixels: Vec<u8>) -> bool {
        self.push_pixels_damaged(width, height, stride, pixels, Vec::new())
    }

    /// Queues a premultiplied ARGB8888 frame with optional `damage` regions
    /// for main-loop upload, resetting any per-frame transform to
    /// [`Transform::Normal`]. Returns `false` if the sink was dropped.
    pub fn push_pixels_damaged(
        &self,
        width: u32,
        height: u32,
        stride: u32,
        pixels: Vec<u8>,
        damage: Vec<DamageRect>,
    ) -> bool {
        self.queue_pixels(width, height, stride, pixels, damage, None)
    }

    /// Queues a full premultiplied ARGB8888 frame for main-loop upload and
    /// recycles `pixels` back into `pool` once uploaded, superseded, or
    /// dropped, resetting any per-frame transform to [`Transform::Normal`].
    /// Returns `false` if the sink was dropped.
    pub fn push_pixels_pooled(
        &self,
        width: u32,
        height: u32,
        stride: u32,
        pixels: Vec<u8>,
        pool: &PixelBufferPool,
    ) -> bool {
        self.push_pixels_damaged_pooled(width, height, stride, pixels, Vec::new(), pool)
    }

    /// Queues a premultiplied ARGB8888 frame with optional `damage` regions
    /// and recycles `pixels` back into `pool` once uploaded, superseded, or
    /// dropped, resetting any per-frame transform to [`Transform::Normal`].
    /// Returns `false` if the sink was dropped.
    pub fn push_pixels_damaged_pooled(
        &self,
        width: u32,
        height: u32,
        stride: u32,
        pixels: Vec<u8>,
        damage: Vec<DamageRect>,
        pool: &PixelBufferPool,
    ) -> bool {
        self.queue_pixels(width, height, stride, pixels, damage, Some(pool.clone()))
    }

    fn queue_pixels(
        &self,
        width: u32,
        height: u32,
        stride: u32,
        pixels: Vec<u8>,
        damage: Vec<DamageRect>,
        recycle: Option<PixelBufferPool>,
    ) -> bool {
        let mut pending = PendingPixels {
            width,
            height,
            stride,
            pixels,
            damage: Vec::new(),
            recycle,
        };
        if self.wake.is_closed() {
            return false;
        }
        let Ok(mut state) = self.state.lock() else {
            return false;
        };
        // Merge partial damage rects up to MAX_PENDING_DAMAGE_RECTS when frame
        // dimensions match; otherwise collapse to a full upload so coalesced
        // frames never leave stale regions behind.
        pending.damage = merge_pixel_damage(state.pending_frame.as_ref(), width, height, damage);
        let replaced = state.pending_frame.replace(PendingFrame::Pixels(pending));
        drop(state);
        drop(replaced);
        self.notify_main()
    }

    /// Queues a multi-plane GPU [`OwnedDmabuf`] frame for main-loop presentation
    /// with [`Transform::Normal`] (resetting any previous per-frame transform).
    ///
    /// `released` always runs once the frame is superseded, dropped, or
    /// finished being read by the GPU/compositor. Returns `false` if the sink
    /// was dropped.
    pub fn push_dmabuf(
        &self,
        dmabuf: OwnedDmabuf,
        acquire_sync_file: Option<OwnedFd>,
        released: impl FnOnce() + Send + 'static,
    ) -> bool {
        self.push_dmabuf_transformed(dmabuf, Transform::Normal, acquire_sync_file, released)
    }

    /// Queues a multi-plane GPU [`OwnedDmabuf`] frame with a per-frame
    /// orthogonal [`Transform`] applied before any view-level
    /// [`crate::WidgetLook::image_transform`].
    ///
    /// `released` always runs once the frame is superseded, dropped, or
    /// finished being read by the GPU/compositor. Returns `false` if the sink
    /// was dropped.
    pub fn push_dmabuf_transformed(
        &self,
        dmabuf: OwnedDmabuf,
        transform: Transform,
        acquire_sync_file: Option<OwnedFd>,
        released: impl FnOnce() + Send + 'static,
    ) -> bool {
        self.queue_dmabuf(
            None,
            dmabuf,
            transform,
            acquire_sync_file,
            Box::new(released),
        )
    }

    /// Queues a pooled multi-plane GPU [`OwnedDmabuf`] identified by `slot_key`
    /// (for example a camera or V4L2 ring-buffer index) with
    /// [`Transform::Normal`].
    ///
    /// The sink caches the imported [`super::FrameSlot`] per `slot_key` across frames
    /// to avoid per-frame dmabuf import overhead. `released` always runs once
    /// the frame is superseded, dropped, or finished being read.
    pub fn push_dmabuf_slot(
        &self,
        slot_key: u64,
        dmabuf: OwnedDmabuf,
        acquire_sync_file: Option<OwnedFd>,
        released: impl FnOnce() + Send + 'static,
    ) -> bool {
        self.push_dmabuf_slot_transformed(
            slot_key,
            dmabuf,
            Transform::Normal,
            acquire_sync_file,
            released,
        )
    }

    /// Queues a pooled multi-plane GPU [`OwnedDmabuf`] identified by `slot_key`
    /// with a per-frame orthogonal [`Transform`] applied before any view-level
    /// [`crate::WidgetLook::image_transform`].
    ///
    /// The sink caches the imported [`super::FrameSlot`] per `slot_key` across
    /// frames. `released` always runs once the frame is superseded, dropped, or
    /// finished being read.
    pub fn push_dmabuf_slot_transformed(
        &self,
        slot_key: u64,
        dmabuf: OwnedDmabuf,
        transform: Transform,
        acquire_sync_file: Option<OwnedFd>,
        released: impl FnOnce() + Send + 'static,
    ) -> bool {
        self.queue_dmabuf(
            Some(slot_key),
            dmabuf,
            transform,
            acquire_sync_file,
            Box::new(released),
        )
    }

    /// Registers a pooled multi-plane GPU [`OwnedDmabuf`] under `slot_key` so
    /// subsequent frames can be presented by key via [`Self::present_dmabuf_slot`]
    /// without duplicating plane file descriptors on every frame.
    ///
    /// Returns `false` if the dmabuf geometry is invalid or the sink was dropped.
    pub fn register_dmabuf_slot(&self, slot_key: u64, dmabuf: OwnedDmabuf) -> bool {
        if !valid_dmabuf(&dmabuf) || self.wake.is_closed() {
            return false;
        }
        let Ok(mut state) = self.state.lock() else {
            return false;
        };
        if !state.supports_dmabuf(dmabuf.fourcc, dmabuf.modifier) {
            return false;
        }
        state
            .registered_slots
            .insert(slot_key, (dmabuf.width, dmabuf.height));
        state
            .pending_registrations
            .retain(|(existing, _)| *existing != slot_key);
        state.pending_registrations.push((slot_key, dmabuf));
        drop(state);
        self.notify_main()
    }

    /// Presents a registered dmabuf slot identified by `slot_key` (registered
    /// via [`Self::register_dmabuf_slot`] or [`Self::push_dmabuf_slot`])
    /// without duplicating plane file descriptors per frame, displaying with
    /// [`Transform::Normal`].
    ///
    /// `released` always runs once the frame is superseded, dropped, rejected,
    /// or finished being read by the GPU/compositor. Returns `false` if
    /// `slot_key` is unregistered or the sink was dropped.
    pub fn present_dmabuf_slot(
        &self,
        slot_key: u64,
        acquire_sync_file: Option<OwnedFd>,
        released: impl FnOnce() + Send + 'static,
    ) -> bool {
        self.present_dmabuf_slot_transformed(
            slot_key,
            Transform::Normal,
            acquire_sync_file,
            released,
        )
    }

    /// Presents a registered dmabuf slot identified by `slot_key` with a
    /// per-frame orthogonal [`Transform`] applied before any view-level
    /// [`crate::WidgetLook::image_transform`], without duplicating plane file
    /// descriptors per frame.
    ///
    /// `released` always runs once the frame is superseded, dropped, rejected,
    /// or finished being read by the GPU/compositor. Returns `false` if
    /// `slot_key` is unregistered or the sink was dropped.
    pub fn present_dmabuf_slot_transformed(
        &self,
        slot_key: u64,
        transform: Transform,
        acquire_sync_file: Option<OwnedFd>,
        released: impl FnOnce() + Send + 'static,
    ) -> bool {
        let pending = PendingSlotPresent {
            slot_key,
            transform,
            acquire_sync_file,
            released: Some(Box::new(released)),
        };
        if self.wake.is_closed() {
            return false;
        }
        let Ok(mut state) = self.state.lock() else {
            return false;
        };
        if !state.registered_slots.contains_key(&slot_key) {
            return false;
        }
        let replaced = state
            .pending_frame
            .replace(PendingFrame::PresentSlot(pending));
        drop(state);
        drop(replaced);
        self.notify_main()
    }

    /// Registers a pooled shared-memory `XRGB8888` buffer (`memfd`) under
    /// `slot_key` so subsequent frames can be presented via
    /// [`Self::present_shm_slot`] without intermediate CPU copies.
    ///
    /// Returns `false` if the buffer geometry is invalid or the sink was dropped.
    pub fn register_shm_slot(
        &self,
        slot_key: u64,
        fd: OwnedFd,
        width: u32,
        height: u32,
        stride: u32,
    ) -> bool {
        if validate_shm_geometry(width, height, stride).is_err() || self.wake.is_closed() {
            return false;
        }
        let Ok(mut state) = self.state.lock() else {
            return false;
        };
        state.registered_shm_slots.insert(slot_key, (width, height));
        state
            .pending_shm_registrations
            .retain(|(existing, _)| *existing != slot_key);
        state.pending_shm_registrations.push((
            slot_key,
            OwnedShm {
                fd,
                width,
                height,
                stride,
            },
        ));
        drop(state);
        self.notify_main()
    }

    /// Presents a registered shared-memory slot identified by `slot_key`,
    /// resetting any per-frame transform to [`Transform::Normal`].
    ///
    /// `released` always runs once the frame is superseded, dropped, rejected,
    /// or released by the compositor (`wl_buffer.release`). Returns `false` if
    /// `slot_key` is unregistered or the sink was dropped.
    pub fn present_shm_slot(
        &self,
        slot_key: u64,
        released: impl FnOnce() + Send + 'static,
    ) -> bool {
        let pending = PendingShmSlotPresent {
            slot_key,
            released: Some(Box::new(released)),
        };
        if self.wake.is_closed() {
            return false;
        }
        let Ok(mut state) = self.state.lock() else {
            return false;
        };
        if !state.registered_shm_slots.contains_key(&slot_key) {
            return false;
        }
        let replaced = state
            .pending_frame
            .replace(PendingFrame::PresentShmSlot(pending));
        drop(state);
        drop(replaced);
        self.notify_main()
    }

    fn queue_dmabuf(
        &self,
        slot_key: Option<u64>,
        dmabuf: OwnedDmabuf,
        transform: Transform,
        acquire_sync_file: Option<OwnedFd>,
        released: ReleaseCallback,
    ) -> bool {
        let valid_slot = slot_key
            .filter(|_| valid_dmabuf(&dmabuf))
            .map(|key| (key, (dmabuf.width, dmabuf.height)));
        let pending = PendingDmabuf {
            slot_key,
            dmabuf,
            transform,
            acquire_sync_file,
            released: Some(released),
        };
        if self.wake.is_closed() {
            return false;
        }
        let Ok(mut state) = self.state.lock() else {
            return false;
        };
        if !state.supports_dmabuf(pending.dmabuf.fourcc, pending.dmabuf.modifier) {
            return false;
        }
        if let Some((key, size)) = valid_slot {
            state.registered_slots.insert(key, size);
        }
        let replaced = state.pending_frame.replace(PendingFrame::Dmabuf(pending));
        drop(state);
        drop(replaced);
        self.notify_main()
    }

    #[cfg(feature = "video")]
    pub(crate) fn cancel_pending_frame(&self) {
        let replaced = self
            .state
            .lock()
            .ok()
            .and_then(|mut state| state.pending_frame.take());
        drop(replaced);
    }

    /// Clears cached pre-imported dmabuf slots on the next main-loop delivery
    /// (for example when a decoder or capture ring buffer reallocates its pool).
    pub fn invalidate_slots(&self) {
        let mut replaced = None;
        if let Ok(mut state) = self.state.lock() {
            state.slot_epoch = state.slot_epoch.wrapping_add(1);
            state.pending_registrations.clear();
            state.registered_slots.clear();
            state.pending_shm_registrations.clear();
            state.registered_shm_slots.clear();
            #[cfg(feature = "video")]
            {
                state.dmabuf_import_failed_epoch = None;
            }
            if matches!(
                state.pending_frame,
                Some(PendingFrame::PresentSlot(_) | PendingFrame::PresentShmSlot(_))
            ) {
                replaced = state.pending_frame.take();
            }
        }
        drop(replaced);
        let _ = self.notify_main();
    }

    /// Clears the sink's current frame on the main loop. Returns `false` if
    /// the sink was dropped.
    pub fn clear(&self) -> bool {
        if self.wake.is_closed() {
            return false;
        }
        let Ok(mut state) = self.state.lock() else {
            return false;
        };
        let replaced = state.pending_frame.replace(PendingFrame::Clear);
        drop(state);
        drop(replaced);
        self.notify_main()
    }

    fn notify_main(&self) -> bool {
        match self.wake.try_send(()) {
            Ok(()) | Err(async_channel::TrySendError::Full(())) => true,
            Err(async_channel::TrySendError::Closed(())) => false,
        }
    }

    /// Whether the target [`FrameSink`] is still alive.
    #[must_use]
    pub fn is_connected(&self) -> bool {
        !self.wake.is_closed()
    }

    #[cfg(feature = "video")]
    pub(crate) fn supports_dmabuf(&self, fourcc: u32, modifier: u64) -> bool {
        self.state
            .lock()
            .is_ok_and(|state| state.supports_dmabuf(fourcc, modifier))
    }

    #[cfg(feature = "video")]
    pub(crate) fn dmabuf_device(&self) -> Option<u64> {
        self.state.lock().ok().and_then(|state| state.dmabuf_device)
    }

    #[cfg(feature = "video")]
    pub(crate) fn dmabuf_import_failed(&self) -> bool {
        self.state
            .lock()
            .is_ok_and(|state| state.dmabuf_import_failed_epoch == Some(state.slot_epoch))
    }

    #[cfg(all(test, feature = "video"))]
    pub(crate) fn set_dmabuf_formats_for_test(&self, formats: HashSet<(u32, u64)>) {
        if let Ok(mut state) = self.state.lock() {
            state.dmabuf_formats = Some(Arc::new(formats));
        }
    }
}

pub(super) struct PusherRelay {
    pub(super) pusher: FramePusher,
    _task: meridian_loop::Task,
}

pub(super) fn wrap_release(released: ReleaseCallback) -> (Arc<AtomicBool>, ReleaseCallback) {
    let done = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&done);
    let wrapped: ReleaseCallback = Box::new(move || {
        flag.store(true, Ordering::Release);
        released();
    });
    (done, wrapped)
}

impl FrameSink {
    /// Returns a `Send + Sync + Clone` handle for pushing pixel frames from
    /// background decode threads directly to this sink on the main loop
    /// without rebuilding the app's view tree.
    pub fn pusher(&self) -> FramePusher {
        let mut live = self.0.borrow_mut();
        if let Some(relay) = &live.pusher {
            return relay.pusher.clone();
        }
        let dmabuf_formats = live
            .display
            .as_ref()
            .map(crate::display::Display::dmabuf_formats_snapshot);
        #[cfg(feature = "video")]
        let dmabuf_device = live
            .display
            .as_ref()
            .and_then(crate::display::Display::dmabuf_main_device);
        let state = Arc::new(Mutex::new(PusherState {
            dmabuf_formats,
            #[cfg(feature = "video")]
            dmabuf_device,
            ..PusherState::default()
        }));
        let (wake, woken) = async_channel::bounded::<()>(1);
        let pusher = FramePusher {
            state: Arc::clone(&state),
            wake,
        };
        let weak = Rc::downgrade(&self.0);
        let task = meridian_loop::Task::start(async move {
            while woken.recv().await.is_ok() {
                let Some(rc) = weak.upgrade() else {
                    break;
                };
                FrameSink(rc).deliver_pusher_batch(&state);
            }
        });
        live.pusher = Some(PusherRelay {
            pusher: pusher.clone(),
            _task: task,
        });
        pusher
    }

    fn deliver_pusher_batch(&self, state: &Mutex<PusherState>) {
        // Snapshot `slot_epoch` under the same lock that drains pending
        // registrations so a concurrent `invalidate_slots()` +
        // `register_dmabuf_slot()` cannot retire the newer epoch's slots.
        let (epoch, registrations, shm_registrations, frame) = state
            .lock()
            .map(|mut guard| {
                (
                    guard.slot_epoch,
                    std::mem::take(&mut guard.pending_registrations),
                    std::mem::take(&mut guard.pending_shm_registrations),
                    guard.pending_frame.take(),
                )
            })
            .unwrap_or_default();
        {
            let mut live = self.0.borrow_mut();
            if live.pushed_slot_epoch != epoch {
                live.retire_all_pushed_slots();
                live.prune_retired_slots();
                live.pushed_slot_epoch = epoch;
            }
        }
        for (slot_key, dmabuf) in registrations {
            self.deliver_registered_dmabuf_slot(slot_key, &dmabuf, epoch, state);
        }
        self.deliver_shm_registrations(shm_registrations, epoch, state);
        let Some(frame) = frame else {
            return;
        };
        match frame {
            PendingFrame::Clear => self.clear(),
            PendingFrame::Pixels(pending) => {
                self.update_pixels_damaged(
                    pending.width,
                    pending.height,
                    pending.stride,
                    &pending.pixels,
                    &pending.damage,
                );
            }
            PendingFrame::Dmabuf(pending) => {
                self.deliver_pushed_dmabuf(pending, epoch, state);
            }
            PendingFrame::PresentSlot(pending) => {
                self.deliver_present_dmabuf_slot(pending);
            }
            PendingFrame::PresentShmSlot(pending) => {
                self.deliver_pushed_shm_slot(pending);
            }
        }
    }

    fn deliver_pushed_shm_slot(&self, mut pending: PendingShmSlotPresent) {
        let Some(released) = pending.released.take() else {
            return;
        };
        let had_slot = {
            let live = self.0.borrow();
            if live.display.is_none() {
                live.headless_pushed_shm_slots
                    .contains_key(&pending.slot_key)
            } else {
                live.pushed_shm_slots.contains_key(&pending.slot_key)
            }
        };
        self.deliver_present_shm_slot(pending.slot_key, released);
        if had_slot {
            self.reset_frame_transform();
        }
    }

    fn deliver_shm_registrations(
        &self,
        shm_registrations: Vec<(u64, OwnedShm)>,
        epoch: u64,
        state: &Mutex<PusherState>,
    ) {
        for (slot_key, shm) in shm_registrations {
            let remove_key = match self.deliver_registered_shm_slot(slot_key, shm) {
                Ok(evicted_key) => evicted_key,
                Err(error) => {
                    tracing::warn!("cannot register shm slot {slot_key}: {error}");
                    Some(slot_key)
                }
            };
            if let Some(key) = remove_key
                && let Ok(mut guard) = state.lock()
                && guard.slot_epoch == epoch
            {
                guard.registered_shm_slots.remove(&key);
            }
        }
    }
}
