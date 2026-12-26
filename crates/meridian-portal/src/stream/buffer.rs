use std::{
    fs::File,
    os::fd::{AsFd, AsRawFd, OwnedFd},
    rc::Rc,
};

use drm::control::{Device as _, syncobj};
use pipewire::spa::sys as spa_sys;
use wayland_client::protocol::wl_buffer::WlBuffer;
use wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_buffer_params_v1;

use super::{
    Inner,
    format::{MOD_INVALID, Memory, checked_shm_layout},
    session::{BUSY_RETRY, with_inner},
};
use crate::{
    gpu::Gpu,
    params,
    pointer::Pointer,
    spa::{Cursor, CursorImage, Plane, RawBuffer},
};

#[derive(Debug, thiserror::Error)]
enum AllocateError {
    #[error("the app wants memory of a kind not offered")]
    KindNotOffered,
    #[error("no shared memory format")]
    NoShmFormat,
    #[error("no memory for a {width}x{height} frame: {source}")]
    Memory {
        width: i32,
        height: i32,
        #[source]
        source: std::io::Error,
    },
    #[error(transparent)]
    Descriptor(std::io::Error),
    #[error("no GPU to allocate on")]
    NoGpu,
    #[error("{0:#x} is no format the GPU knows")]
    Fourcc(u32),
    #[error("cannot allocate a {width}x{height} GPU buffer: {source}")]
    Gpu {
        width: i32,
        height: i32,
        #[source]
        source: std::io::Error,
    },
    #[error("a GPU buffer has {0} planes where the stream has room for {1}")]
    Planes(usize, usize),
    #[error("cannot share plane {0} of a GPU buffer")]
    Plane(usize),
    #[error("a GPU buffer has no room for its timelines")]
    NoRoomForTimeline,
    #[error("cannot make a timeline for a GPU buffer: {0}")]
    Timeline(#[source] std::io::Error),
    #[error("cannot share a timeline: {0}")]
    ShareTimeline(#[source] std::io::Error),
}

// Caps accumulated damage rectangles per frame before collapsing to one
// bounding box so a burst of damage events cannot grow memory unboundedly.
const MAX_FRAME_DAMAGE: usize = params::DAMAGE_REGIONS * 4;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Damage {
    pub(super) x1: i32,
    pub(super) y1: i32,
    pub(super) x2: i32,
    pub(super) y2: i32,
}

impl Damage {
    pub(super) fn from_rect(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            x1: x,
            y1: y,
            x2: x.saturating_add(width.max(0)),
            y2: y.saturating_add(height.max(0)),
        }
    }

    pub(super) fn empty(self) -> bool {
        self.x1 >= self.x2 || self.y1 >= self.y2
    }

    pub(super) fn size(self) -> (u32, u32) {
        let width = i64::from(self.x2) - i64::from(self.x1);
        let height = i64::from(self.y2) - i64::from(self.y1);
        (
            u32::try_from(width.max(0)).unwrap_or(u32::MAX),
            u32::try_from(height.max(0)).unwrap_or(u32::MAX),
        )
    }

    pub(super) fn add(&mut self, other: Self) {
        if other.empty() {
            return;
        }
        if self.empty() {
            *self = other;
            return;
        }
        self.x1 = self.x1.min(other.x1);
        self.y1 = self.y1.min(other.y1);
        self.x2 = self.x2.max(other.x2);
        self.y2 = self.y2.max(other.y2);
    }

    pub(super) fn whole(width: i32, height: i32) -> Self {
        Self {
            x1: 0,
            y1: 0,
            x2: width,
            y2: height,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct TimelineState {
    point: u64,
    awaiting_release: Option<u64>,
    last_was_metadata: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TimelineMetaUpdate {
    acquire_point: u64,
    release_point: u64,
    signal_acquire: Option<u64>,
}

impl TimelineState {
    fn pending_release(&mut self, unscheduled: bool) -> Option<u64> {
        if !self.last_was_metadata && unscheduled {
            self.awaiting_release = None;
            return None;
        }
        self.awaiting_release
    }

    fn release_signaled(&mut self) {
        self.awaiting_release = None;
    }

    fn describe(&mut self, metadata_only: bool, unscheduled: bool) -> TimelineMetaUpdate {
        if metadata_only {
            if !self.last_was_metadata && unscheduled {
                self.awaiting_release = None;
            }
            self.last_was_metadata = true;
            return TimelineMetaUpdate {
                acquire_point: 0,
                release_point: 0,
                signal_acquire: None,
            };
        }
        self.point += 1;
        let point = self.point;
        self.awaiting_release = Some(point);
        self.last_was_metadata = false;
        TimelineMetaUpdate {
            acquire_point: point,
            release_point: point,
            signal_acquire: Some(point),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FallbackAction {
    ReannounceShm,
    WaitPendingFallback,
    EndStream,
}

fn gpu_fallback_action(memory: Memory, has_shm: bool, gpu_failed: &mut bool) -> FallbackAction {
    if matches!(memory, Memory::Gpu { .. }) && has_shm {
        if std::mem::replace(gpu_failed, true) {
            FallbackAction::WaitPendingFallback
        } else {
            FallbackAction::ReannounceShm
        }
    } else {
        FallbackAction::EndStream
    }
}

struct Timeline {
    gpu: Rc<Gpu>,
    acquire: syncobj::Handle,
    release: syncobj::Handle,
    state: TimelineState,
}

impl Drop for Timeline {
    fn drop(&mut self) {
        for handle in [self.acquire, self.release] {
            let _ = self.gpu.gbm.destroy_syncobj(handle);
        }
    }
}

pub(super) struct Buffer {
    pub(super) id: u64,
    pub(super) proxy: WlBuffer,
    _descriptors: Vec<OwnedFd>,
    pub(super) size: (i32, i32),
    /// What has changed since the compositor last wrote to this buffer.
    pub(super) outdated: Damage,
    pub(super) changed: Vec<Damage>,
    pub(super) transform: u32,
    pub(super) metadata_only: bool,
    sizes: Vec<u32>,
    timeline: Option<Timeline>,
}

impl Drop for Buffer {
    fn drop(&mut self) {
        self.proxy.destroy();
    }
}

impl Inner {
    pub(super) fn add_buffer(&mut self, buffer: Option<RawBuffer>) {
        let Some(mut buffer) = buffer else {
            return;
        };
        let types = buffer.data_types();
        let allocated = match self.memory {
            Memory::Gpu { modifier } if types & (1 << spa_sys::SPA_DATA_DmaBuf) != 0 => {
                self.allocate_gpu(&mut buffer, modifier)
            }
            Memory::Shared if types & (1 << spa_sys::SPA_DATA_MemFd) != 0 => {
                self.allocate_shared(&mut buffer)
            }
            _ => Err(AllocateError::KindNotOffered),
        };
        match allocated {
            Ok(held) => self.buffers.add(buffer, held),
            Err(error) => {
                tracing::warn!("{error}");
                buffer.forget_planes();
                match gpu_fallback_action(
                    self.memory,
                    self.shm_layout.is_some(),
                    &mut self.gpu_failed,
                ) {
                    FallbackAction::ReannounceShm => self.announce(None),
                    FallbackAction::WaitPendingFallback => {}
                    FallbackAction::EndStream => self.end(),
                }
            }
        }
    }

    fn new_buffer_id(&mut self) -> u64 {
        self.next_buffer += 1;
        self.next_buffer
    }

    fn allocate_shared(&mut self, buffer: &mut RawBuffer) -> Result<Buffer, AllocateError> {
        let layout = self.shm_layout.ok_or(AllocateError::NoShmFormat)?;
        let (width, height) = self.size;
        let no_memory = |source| AllocateError::Memory {
            width,
            height,
            source,
        };
        let (stride, size) = checked_shm_layout(width, height).ok_or_else(|| {
            no_memory(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "shared buffer dimensions overflow",
            ))
        })?;
        let fd = rustix::fs::memfd_create("meridian-screencast", rustix::fs::MemfdFlags::CLOEXEC)
            .map_err(|error| no_memory(error.into()))?;
        File::from(fd.try_clone().map_err(AllocateError::Descriptor)?)
            .set_len(u64::from(size.unsigned_abs()))
            .map_err(no_memory)?;
        let handle = self.wayland.handle();
        let pool = self
            .wayland
            .globals
            .shm
            .create_pool(fd.as_fd(), size, &handle, ());
        let proxy = pool.create_buffer(0, width, height, stride, layout.shm, &handle, ());
        pool.destroy();
        buffer.set_plane(
            0,
            &Plane {
                kind: spa_sys::SPA_DATA_MemFd,
                fd: fd.as_raw_fd(),
                offset: 0,
                size: size.unsigned_abs(),
                stride,
                mappable: true,
            },
        );
        Ok(Buffer {
            id: self.new_buffer_id(),
            proxy,
            _descriptors: vec![fd],
            size: self.size,
            outdated: Damage::whole(width, height),
            changed: Vec::new(),
            transform: 0,
            metadata_only: false,
            sizes: vec![size.unsigned_abs()],
            timeline: None,
        })
    }

    fn allocate_gpu(
        &mut self,
        buffer: &mut RawBuffer,
        modifier: u64,
    ) -> Result<Buffer, AllocateError> {
        let (Some(gpu), Some(layout), Some(dmabuf)) = (
            self.gpu.clone(),
            self.gpu_layout,
            self.wayland.globals.dmabuf.clone(),
        ) else {
            return Err(AllocateError::NoGpu);
        };
        let (width, height) = self.size;
        let fourcc = gbm::Format::try_from(layout.fourcc)
            .map_err(|_| AllocateError::Fourcc(layout.fourcc))?;
        let flags = gbm::BufferObjectFlags::RENDERING;
        let (w, h) = (width.unsigned_abs(), height.unsigned_abs());
        let object = if modifier == MOD_INVALID {
            gpu.gbm.create_buffer_object::<()>(w, h, fourcc, flags)
        } else {
            gpu.gbm.create_buffer_object_with_modifiers2::<()>(
                w,
                h,
                fourcc,
                std::iter::once(gbm::Modifier::from(modifier)),
                flags,
            )
        }
        .map_err(|source| AllocateError::Gpu {
            width,
            height,
            source,
        })?;
        let planes = object.plane_count() as usize;
        if planes == 0 || planes > buffer.planes() {
            return Err(AllocateError::Planes(planes, buffer.planes()));
        }
        let handle = self.wayland.handle();
        let params = dmabuf.create_params(&handle, ());
        let mut descriptors = Vec::new();
        let mut sizes = Vec::new();
        for plane in 0..planes {
            let index = i32::try_from(plane).unwrap_or(0);
            let fd = object
                .fd_for_plane(index)
                .map_err(|_| AllocateError::Plane(plane))?;
            let (offset, stride) = (object.offset(index), object.stride_for_plane(index));
            params.add(
                fd.as_fd(),
                plane as u32,
                offset,
                stride,
                (modifier >> 32) as u32,
                modifier as u32,
            );
            let size = rustix::fs::seek(&fd, rustix::fs::SeekFrom::End(0))
                .map_or(0, |end| u32::try_from(end).unwrap_or(0));
            buffer.set_plane(
                plane,
                &Plane {
                    kind: spa_sys::SPA_DATA_DmaBuf,
                    fd: fd.as_raw_fd(),
                    offset,
                    size,
                    stride: stride.cast_signed(),
                    mappable: false,
                },
            );
            sizes.push(size);
            descriptors.push(fd);
        }
        let proxy = params.create_immed(
            width,
            height,
            layout.fourcc,
            zwp_linux_buffer_params_v1::Flags::empty(),
            &handle,
            (),
        );
        params.destroy();

        let timeline = if buffer.timeline().is_some() {
            match Self::share_timeline(&gpu, buffer, planes, &mut descriptors) {
                Ok(timeline) => Some(timeline),
                Err(error) => {
                    proxy.destroy();
                    return Err(error);
                }
            }
        } else {
            None
        };
        Ok(Buffer {
            id: self.new_buffer_id(),
            proxy,
            _descriptors: descriptors,
            size: self.size,
            outdated: Damage::whole(width, height),
            changed: Vec::new(),
            transform: 0,
            metadata_only: false,
            sizes,
            timeline,
        })
    }

    fn share_timeline(
        gpu: &Rc<Gpu>,
        buffer: &mut RawBuffer,
        planes: usize,
        descriptors: &mut Vec<OwnedFd>,
    ) -> Result<Timeline, AllocateError> {
        if buffer.planes() < planes + 2 {
            return Err(AllocateError::NoRoomForTimeline);
        }
        let timeline = Self::timeline(gpu).map_err(AllocateError::Timeline)?;
        for (index, handle) in [(planes, timeline.acquire), (planes + 1, timeline.release)] {
            let fd = gpu
                .gbm
                .syncobj_to_fd(handle, false)
                .map_err(AllocateError::ShareTimeline)?;
            buffer.set_plane(
                index,
                &Plane {
                    kind: spa_sys::SPA_DATA_SyncObj,
                    fd: fd.as_raw_fd(),
                    offset: 0,
                    size: 0,
                    stride: 0,
                    mappable: false,
                },
            );
            descriptors.push(fd);
        }
        Ok(timeline)
    }

    fn timeline(gpu: &Rc<Gpu>) -> std::io::Result<Timeline> {
        let acquire = gpu.gbm.create_syncobj(false)?;
        let release = gpu.gbm.create_syncobj(false).inspect_err(|_| {
            let _ = gpu.gbm.destroy_syncobj(acquire);
        })?;
        Ok(Timeline {
            gpu: Rc::clone(gpu),
            acquire,
            release,
            state: TimelineState::default(),
        })
    }

    pub(super) fn remove_buffer(&mut self, buffer: *mut pipewire::sys::pw_buffer) {
        let Some((mut raw, held)) = self.buffers.remove(buffer) else {
            return;
        };
        if self.current == Some(held.id) {
            self.drop_frame();
            self.current = None;
            self.release_watch.take();
        }
        if self.filled == Some(held.id) {
            self.filled = None;
        }
        if self.spare == Some(held.id) {
            self.spare = None;
        }
        raw.forget_planes();
    }

    pub(super) fn index_of(&mut self, id: u64) -> Option<usize> {
        self.buffers.iter_mut().position(|(_, held)| held.id == id)
    }

    pub(super) fn held(&mut self, id: u64) -> Option<&mut Buffer> {
        self.buffers
            .iter_mut()
            .find(|(_, held)| held.id == id)
            .map(|(_, held)| held)
    }

    pub(super) fn dequeue(&mut self) -> Option<u64> {
        let stream = self.stream.clone()?;
        let index = self.buffers.dequeue(&stream)?;
        self.buffers.get_mut(index).map(|(_, held)| held.id)
    }

    pub(super) fn wait_for_release(&mut self, id: u64) -> bool {
        let Some(index) = self.index_of(id) else {
            return false;
        };
        let Some((raw, held)) = self.buffers.get_mut(index) else {
            return false;
        };
        let Some(timeline) = &mut held.timeline else {
            return false;
        };
        let unscheduled = raw.timeline().is_none_or(|meta| {
            meta.flags & spa_sys::SPA_META_SYNC_TIMELINE_UNSCHEDULED_RELEASE != 0
        });
        let Some(point) = timeline.state.pending_release(unscheduled) else {
            return false;
        };
        let (gpu, release) = (Rc::clone(&timeline.gpu), timeline.release);
        if gpu
            .gbm
            .syncobj_timeline_wait(&[release], &[point], 0, true, false, false)
            .is_ok()
        {
            timeline.state.release_signaled();
            return false;
        }
        if self.release_watch.is_some() {
            return true;
        }
        let event = match self.release_event.as_ref() {
            Some(event) => event.try_clone(),
            None => rustix::event::eventfd(
                0,
                rustix::event::EventfdFlags::CLOEXEC | rustix::event::EventfdFlags::NONBLOCK,
            )
            .map_err(std::io::Error::from)
            .inspect(|event| {
                self.release_event = event.try_clone().ok();
            }),
        };
        let watched = event.and_then(|event| {
            gpu.gbm
                .syncobj_eventfd(release, point, event.as_fd(), false)?;
            Ok(event)
        });
        let event = match watched {
            Ok(event) => event,
            Err(error) => {
                tracing::warn!("cannot wait for the app to be done with a buffer: {error}");
                self.retry_later(BUSY_RETRY);
                return true;
            }
        };
        let weak = self.weak.clone();
        let watched = event.try_clone().and_then(|ready| {
            meridian_loop::readable(ready, move || {
                let mut count = [0; 8];
                if rustix::io::read(&event, &mut count).is_err() {
                    return true;
                }
                with_inner(&weak, |inner| {
                    inner.release_watch = None;
                    inner.capture();
                });
                false
            })
        });
        match watched {
            Ok(watch) => self.release_watch = Some(watch),
            Err(error) => {
                tracing::warn!("cannot wait for the app to be done with a buffer: {error}");
                self.retry_later(BUSY_RETRY);
            }
        }
        true
    }

    pub(super) fn describe(&mut self, id: u64) {
        let Some(index) = self.index_of(id) else {
            return;
        };
        let cursor = cursor_update(self.pointer.as_ref(), self.sent_cursor_image);
        let Some((raw, held)) = self.buffers.get_mut(index) else {
            return;
        };
        if let Some(timeline) = &mut held.timeline {
            let unscheduled = raw.timeline().is_none_or(|meta| {
                meta.flags & spa_sys::SPA_META_SYNC_TIMELINE_UNSCHEDULED_RELEASE != 0
            });
            let update = timeline.state.describe(held.metadata_only, unscheduled);
            if let Some(meta) = raw.timeline() {
                meta.acquire_point = update.acquire_point;
                meta.release_point = update.release_point;
                meta.flags |= spa_sys::SPA_META_SYNC_TIMELINE_UNSCHEDULED_RELEASE;
            }
            if let Some(point) = update.signal_acquire {
                // The compositor only says a frame is ready once the GPU is
                // done writing it, so the acquire point is reached already.
                if let Err(error) = timeline
                    .gpu
                    .gbm
                    .syncobj_timeline_signal(&[timeline.acquire], &[point])
                {
                    tracing::warn!("cannot mark a frame written: {error}");
                }
            }
        }
        if held.metadata_only {
            raw.set_filled(&[]);
        } else {
            raw.set_filled(&held.sizes);
        }
        let sent_image = match &cursor {
            Some((cursor, serial)) => raw.set_cursor(cursor).then_some(*serial).flatten(),
            None => None,
        };
        raw.set_transform(held.transform);
        let mut changed = held.changed.clone();
        if changed.len() > params::DAMAGE_REGIONS {
            let mut around = Damage::default();
            for rectangle in &changed {
                around.add(*rectangle);
            }
            changed = vec![around];
        }
        let regions: Vec<_> = changed
            .iter()
            .map(|rectangle| {
                let (width, height) = rectangle.size();
                (rectangle.x1, rectangle.y1, width, height)
            })
            .collect();
        raw.set_damage(&regions);
        match (cursor, sent_image) {
            (Some((Cursor::Hidden, _)), _) => self.sent_cursor_image = 0,
            (_, Some(serial)) => self.sent_cursor_image = serial,
            _ => {}
        }
    }
}

fn cursor_update(pointer: Option<&Pointer>, sent_image: u64) -> Option<(Cursor<'_>, Option<u64>)> {
    let pointer = pointer?;
    if !pointer.shown() {
        return Some((Cursor::Hidden, None));
    }
    let image = &pointer.image;
    let new = image.serial != sent_image;
    Some((
        Cursor::Shown {
            position: pointer.position,
            hotspot: pointer.hotspot,
            image: new.then_some(CursorImage {
                format: image.format,
                size: (image.width, image.height),
                stride: image.stride,
                pixels: &image.pixels,
            }),
        },
        new.then_some(image.serial),
    ))
}
pub(super) fn push_damage(damage: &mut Vec<Damage>, rect: Damage) {
    if rect.empty() {
        return;
    }
    if damage.len() >= MAX_FRAME_DAMAGE {
        let mut around = Damage::default();
        for existing in damage.drain(..) {
            around.add(existing);
        }
        around.add(rect);
        damage.push(around);
        return;
    }
    damage.push(rect);
}

#[cfg(test)]
mod tests;
