use std::{
    io,
    os::fd::{AsFd, OwnedFd},
    rc::{Rc, Weak},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use wayland_client::{
    Connection, Dispatch, QueueHandle,
    protocol::{
        wl_buffer::{self, WlBuffer},
        wl_shm,
    },
};

#[cfg(feature = "own-drawing")]
use super::present::populate_own_slot;
use super::{
    ReleaseCallback,
    dmabuf::fd_identity,
    dmabuf_slot::{PushedSlot, insert_bounded_slot},
    pusher::wrap_release,
    shm::{ShmUploadOutcome, upload_or_commit_shm_buffer, validate_shm_geometry},
    sink::{FrameSink, LiveFrame},
};
use crate::display::{Canvases, Display, Heard};

// Bounds cached zero-copy shared-memory decoder slots per sink, matching
// `MAX_PUSHED_DMABUF_SLOTS`.
pub(super) const MAX_PUSHED_SHM_SLOTS: usize = 16;

pub(super) struct OwnedShm {
    pub(super) fd: OwnedFd,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) stride: u32,
}

pub(super) struct ShmSlotRelease(pub(super) Arc<Mutex<Option<ReleaseCallback>>>);

impl Dispatch<WlBuffer, ShmSlotRelease> for Heard {
    fn event(
        _: &mut Self,
        _: &WlBuffer,
        event: wl_buffer::Event,
        release: &ShmSlotRelease,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event
            && let Some(released) = release.0.lock().ok().and_then(|mut guard| guard.take())
        {
            released();
        }
    }
}

pub(super) enum ShmSlotBacking {
    Compositor {
        buffer: WlBuffer,
        release: Arc<Mutex<Option<ReleaseCallback>>>,
        display: Weak<crate::display::Shared>,
    },
    #[cfg(feature = "own-drawing")]
    Own { fd: OwnedFd },
}

impl Drop for ShmSlotBacking {
    fn drop(&mut self) {
        #[cfg_attr(
            not(feature = "own-drawing"),
            expect(
                irrefutable_let_patterns,
                reason = "only Compositor exists without own-drawing"
            )
        )]
        if let Self::Compositor {
            buffer,
            release,
            display,
        } = self
        {
            buffer.destroy();
            if let Some(shared) = display.upgrade() {
                Display(shared).flush();
            }
            if let Some(cb) = release.lock().ok().and_then(|mut guard| guard.take()) {
                cb();
            }
        }
    }
}

pub(super) struct CachedShmSlot {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) stride: u32,
    pub(super) fd_id: (u64, u64),
    pub(super) backing: ShmSlotBacking,
    pub(super) last_used: u64,
    pub(super) in_flight: Option<Arc<AtomicBool>>,
}

impl PushedSlot for CachedShmSlot {
    fn is_in_flight(&self) -> bool {
        self.in_flight
            .as_ref()
            .is_some_and(|done| !done.load(Ordering::Acquire))
    }

    fn last_used(&self) -> u64 {
        self.last_used
    }
}

impl CachedShmSlot {
    fn matches(&self, shm: &OwnedShm, fd_id: (u64, u64)) -> bool {
        self.width == shm.width
            && self.height == shm.height
            && self.stride == shm.stride
            && self.fd_id == fd_id
    }
}

impl LiveFrame {
    pub(super) fn prune_retired_shm_slots(&mut self) {
        self.retired_shm_slots
            .retain(|(done, _)| !done.load(Ordering::Acquire));
    }

    fn retire_cached_shm_slot(&mut self, cached: CachedShmSlot) {
        if let Some(done) = cached.in_flight.as_ref()
            && !done.load(Ordering::Acquire)
        {
            let flag = Arc::clone(done);
            self.retired_shm_slots.push((flag, cached));
        }
    }

    pub(super) fn retire_all_pushed_shm_slots(&mut self) {
        self.active_pushed_shm_slot = None;
        self.headless_pushed_shm_slots.clear();
        let slots = std::mem::take(&mut self.pushed_shm_slots);
        for (_, cached) in slots {
            self.retire_cached_shm_slot(cached);
        }
    }

    pub(super) fn insert_pushed_shm_slot(
        &mut self,
        slot_key: u64,
        cached: CachedShmSlot,
    ) -> Option<u64> {
        self.prune_retired_shm_slots();
        let retired = &mut self.retired_shm_slots;
        insert_bounded_slot(
            &mut self.pushed_shm_slots,
            self.active_pushed_shm_slot,
            MAX_PUSHED_SHM_SLOTS,
            (slot_key, cached),
            |old| {
                if let Some(done) = old.in_flight.as_ref()
                    && !done.load(Ordering::Acquire)
                {
                    retired.push((Arc::clone(done), old));
                }
            },
        )
    }
}

fn create_compositor_shm_backing(display: &Display, shm: &OwnedShm) -> io::Result<ShmSlotBacking> {
    let (w, h, row, length) = validate_shm_geometry(shm.width, shm.height, shm.stride)?;
    let pictures = display.0.pictures.borrow();
    let shm_global = pictures
        .shm
        .as_ref()
        .ok_or_else(|| io::Error::other("no wl_shm"))?;
    let release = Arc::new(Mutex::new(None));
    let pool = shm_global.create_pool(shm.fd.as_fd(), length, &pictures.handle, ());
    let buffer = pool.create_buffer(
        0,
        w,
        h,
        row,
        wl_shm::Format::Xrgb8888,
        &pictures.handle,
        ShmSlotRelease(Arc::clone(&release)),
    );
    pool.destroy();
    Ok(ShmSlotBacking::Compositor {
        buffer,
        release,
        display: Rc::downgrade(&display.0),
    })
}

impl FrameSink {
    #[cfg_attr(
        not(feature = "own-drawing"),
        expect(
            clippy::needless_pass_by_value,
            reason = "shm.fd is moved into ShmSlotBacking::Own when own-drawing is enabled"
        )
    )]
    pub(super) fn deliver_registered_shm_slot(
        &self,
        slot_key: u64,
        shm: OwnedShm,
    ) -> Result<Option<u64>, io::Error> {
        validate_shm_geometry(shm.width, shm.height, shm.stride)?;
        let fd_id = fd_identity(shm.fd.as_fd())
            .ok_or_else(|| io::Error::other("cannot stat shared pixel buffer"))?;
        let display = self.0.borrow().display.clone();
        let Some(display) = display else {
            self.0
                .borrow_mut()
                .headless_pushed_shm_slots
                .insert(slot_key, (shm.width, shm.height));
            return Ok(None);
        };
        if self
            .0
            .borrow()
            .pushed_shm_slots
            .get(&slot_key)
            .is_some_and(|cached| cached.matches(&shm, fd_id))
        {
            return Ok(None);
        }
        let backing = match &display.0.globals.canvases {
            Canvases::Compositor(_) => {
                let backing = create_compositor_shm_backing(&display, &shm)?;
                display.flush();
                backing
            }
            #[cfg(feature = "own-drawing")]
            Canvases::Own(_) => ShmSlotBacking::Own { fd: shm.fd },
        };
        let evicted = self.0.borrow_mut().insert_pushed_shm_slot(
            slot_key,
            CachedShmSlot {
                width: shm.width,
                height: shm.height,
                stride: shm.stride,
                fd_id,
                backing,
                last_used: 0,
                in_flight: None,
            },
        );
        Ok(evicted)
    }

    pub(super) fn deliver_present_shm_slot(&self, slot_key: u64, released: ReleaseCallback) {
        if self.0.borrow().display.is_none() {
            let size = self
                .0
                .borrow()
                .headless_pushed_shm_slots
                .get(&slot_key)
                .copied();
            if let Some(size) = size {
                self.0.borrow_mut().size = Some(size);
            }
            released();
            return;
        }
        let Some(mut cached) = self.0.borrow_mut().pushed_shm_slots.remove(&slot_key) else {
            released();
            return;
        };
        let (width, height) = (cached.width, cached.height);
        let in_flight = match &cached.backing {
            ShmSlotBacking::Compositor {
                buffer, release, ..
            } => self.present_compositor_shm_slot(buffer, release, (width, height), released),
            #[cfg(feature = "own-drawing")]
            ShmSlotBacking::Own { fd } => {
                self.present_own_shm_slot(fd, (width, height), cached.stride);
                released();
                None
            }
        };
        let mut live = self.0.borrow_mut();
        live.prune_retired_slots();
        live.pushed_slot_use = live.pushed_slot_use.wrapping_add(1);
        cached.last_used = live.pushed_slot_use;
        cached.in_flight = in_flight;
        live.active_pushed_slot = None;
        live.active_pushed_shm_slot = Some(slot_key);
        live.pushed_shm_slots.insert(slot_key, cached);
    }

    fn present_compositor_shm_slot(
        &self,
        buffer: &WlBuffer,
        release: &Arc<Mutex<Option<ReleaseCallback>>>,
        size: (u32, u32),
        released: ReleaseCallback,
    ) -> Option<Arc<AtomicBool>> {
        let live = self.0.borrow_mut();
        let Some(display) = live.display.clone() else {
            drop(live);
            released();
            return None;
        };
        #[cfg_attr(
            not(feature = "own-drawing"),
            expect(
                irrefutable_let_patterns,
                reason = "only Compositor variant exists without own-drawing"
            )
        )]
        let Canvases::Compositor(manager) = display.0.globals.canvases.clone() else {
            drop(live);
            released();
            return None;
        };
        let (done, wrapped) = wrap_release(released);
        let stale = release
            .lock()
            .ok()
            .and_then(|mut guard| guard.replace(wrapped));
        if let Some(prev) = stale {
            drop(live);
            prev();
            return self.present_compositor_shm_slot_after_arm(
                buffer, release, &display, &manager, size, done,
            );
        }
        self.commit_compositor_shm_slot(live, buffer, release, &display, &manager, size, done)
    }

    fn present_compositor_shm_slot_after_arm(
        &self,
        buffer: &WlBuffer,
        release: &Arc<Mutex<Option<ReleaseCallback>>>,
        display: &Display,
        manager: &crate::protocol::meridian_canvas_manager_v1::MeridianCanvasManagerV1,
        size: (u32, u32),
        done: Arc<AtomicBool>,
    ) -> Option<Arc<AtomicBool>> {
        let live = self.0.borrow_mut();
        self.commit_compositor_shm_slot(live, buffer, release, display, manager, size, done)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "commits compositor shm buffer with armed release watch and manager version dispatch"
    )]
    fn commit_compositor_shm_slot(
        &self,
        live: std::cell::RefMut<'_, LiveFrame>,
        buffer: &WlBuffer,
        release: &Arc<Mutex<Option<ReleaseCallback>>>,
        display: &Display,
        manager: &crate::protocol::meridian_canvas_manager_v1::MeridianCanvasManagerV1,
        size: (u32, u32),
        done: Arc<AtomicBool>,
    ) -> Option<Arc<AtomicBool>> {
        match upload_or_commit_shm_buffer(&self.0, live, display, manager, buffer, size, &[]) {
            ShmUploadOutcome::Committed | ShmUploadOutcome::SentOnly => {
                (!done.load(Ordering::Acquire)).then_some(done)
            }
            ShmUploadOutcome::NotSent => {
                if let Some(cb) = release.lock().ok().and_then(|mut guard| guard.take()) {
                    cb();
                }
                None
            }
        }
    }

    #[cfg(feature = "own-drawing")]
    fn present_own_shm_slot(&self, fd: &OwnedFd, size: (u32, u32), stride: u32) {
        let mut live = self.0.borrow_mut();
        let Some(display) = live.display.clone() else {
            return;
        };
        let Canvases::Own(drawing) = &display.0.globals.canvases else {
            return;
        };
        let drawing = Rc::clone(drawing);
        let first_or_resized = live.own.is_none() || live.size != Some(size);
        let id = match populate_own_slot(&live, &display.0.pictures, &drawing, |id| {
            drawing.upload_slot_shm_fd(id.0, fd, size, stride)
        }) {
            Ok(id) => id,
            Err(Some(error)) => {
                tracing::warn!("cannot update live shm slot frame: {error}");
                return;
            }
            Err(None) => return,
        };
        live.own = Some((id, Rc::downgrade(&drawing)));
        live.size = Some(size);
        drawing.mark_due(live.surface.as_ref());
        if first_or_resized {
            display.0.heard.borrow_mut().changed = true;
        }
        drop(live);
        display.tell();
    }
}
