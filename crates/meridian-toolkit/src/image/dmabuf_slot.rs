use std::{
    collections::HashMap,
    os::fd::OwnedFd,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use meridian_canvas::Transform;

use super::{
    ReleaseCallback,
    dmabuf::{ColorEncoding, Dmabuf, OwnedDmabuf, dmabuf_plane_ids},
    pusher::{PendingDmabuf, PendingSlotPresent, PusherState, valid_dmabuf, wrap_release},
    sink::{FrameError, FrameSink, FrameSlot, LiveFrame},
};

pub(super) const MAX_PUSHED_DMABUF_SLOTS: usize = 16;

pub(super) trait PushedSlot {
    fn is_in_flight(&self) -> bool;
    fn last_used(&self) -> u64;
}

pub(super) fn insert_bounded_slot<V: PushedSlot>(
    slots: &mut HashMap<u64, V>,
    active: Option<u64>,
    capacity: usize,
    (slot_key, entry): (u64, V),
    mut retire: impl FnMut(V),
) -> Option<u64> {
    let evicted = if let Some(old) = slots.remove(&slot_key) {
        retire(old);
        None
    } else if slots.len() >= capacity {
        let victim = slots
            .iter()
            .filter(|(key, cached)| Some(**key) != active && !cached.is_in_flight())
            .min_by_key(|(_, cached)| cached.last_used())
            .or_else(|| {
                slots
                    .iter()
                    .filter(|(key, _)| Some(**key) != active)
                    .min_by_key(|(_, cached)| cached.last_used())
            })
            .map(|(key, _)| *key);
        victim.and_then(|key| {
            let evicted = slots.remove(&key)?;
            retire(evicted);
            Some(key)
        })
    } else {
        None
    };
    slots.insert(slot_key, entry);
    evicted
}

pub(super) struct CachedPushedSlot {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) fourcc: u32,
    pub(super) modifier: u64,
    pub(super) encoding: ColorEncoding,
    pub(super) plane_ids: Vec<(u64, u64)>,
    pub(super) slot: FrameSlot,
    pub(super) last_used: u64,
    pub(super) in_flight: Option<Arc<AtomicBool>>,
}

impl PushedSlot for CachedPushedSlot {
    fn is_in_flight(&self) -> bool {
        self.in_flight
            .as_ref()
            .is_some_and(|done| !done.load(Ordering::Acquire))
    }

    fn last_used(&self) -> u64 {
        self.last_used
    }
}

impl LiveFrame {
    pub(super) fn prune_retired_slots(&mut self) {
        self.retired_slots
            .retain(|(done, _)| !done.load(Ordering::Acquire));
        self.prune_retired_shm_slots();
    }

    pub(super) fn retire_slot(&mut self, done: Arc<AtomicBool>, slot: FrameSlot) {
        self.prune_retired_slots();
        if !done.load(Ordering::Acquire) {
            self.retired_slots.push((done, slot));
        }
    }

    fn retire_cached_slot(&mut self, cached: CachedPushedSlot) {
        if let Some(done) = cached.in_flight
            && !done.load(Ordering::Acquire)
        {
            self.retired_slots.push((done, cached.slot));
        }
    }

    pub(super) fn retire_all_pushed_slots(&mut self) {
        self.active_pushed_slot = None;
        self.headless_pushed_slots.clear();
        let slots = std::mem::take(&mut self.pushed_slots);
        for (_, cached) in slots {
            self.retire_cached_slot(cached);
        }
        self.retire_all_pushed_shm_slots();
    }

    pub(super) fn insert_pushed_slot(
        &mut self,
        slot_key: u64,
        cached: CachedPushedSlot,
    ) -> Option<u64> {
        self.prune_retired_slots();
        let retired = &mut self.retired_slots;
        insert_bounded_slot(
            &mut self.pushed_slots,
            self.active_pushed_slot,
            MAX_PUSHED_DMABUF_SLOTS,
            (slot_key, cached),
            |old| {
                if let Some(done) = old.in_flight
                    && !done.load(Ordering::Acquire)
                {
                    retired.push((done, old.slot));
                }
            },
        )
    }
}

impl FrameSink {
    fn import_and_cache_slot(
        &self,
        slot_key: u64,
        dmabuf: &OwnedDmabuf,
        plane_ids: Option<Vec<(u64, u64)>>,
        epoch: u64,
        state: &Mutex<PusherState>,
    ) -> Result<(), FrameError> {
        let borrowed = dmabuf.borrowed_planes();
        let desc = Dmabuf {
            width: dmabuf.width,
            height: dmabuf.height,
            fourcc: dmabuf.fourcc,
            modifier: dmabuf.modifier,
            planes: &borrowed,
            encoding: dmabuf.encoding,
        };
        let imported = self.import_dmabuf(desc)?;
        let evicted = self.0.borrow_mut().insert_pushed_slot(
            slot_key,
            CachedPushedSlot {
                width: dmabuf.width,
                height: dmabuf.height,
                fourcc: dmabuf.fourcc,
                modifier: dmabuf.modifier,
                encoding: dmabuf.encoding,
                plane_ids: plane_ids.unwrap_or_default(),
                slot: imported,
                last_used: 0,
                in_flight: None,
            },
        );
        if let Some(evicted_key) = evicted
            && let Ok(mut guard) = state.lock()
            && guard.slot_epoch == epoch
        {
            guard.registered_slots.remove(&evicted_key);
        }
        Ok(())
    }

    pub(super) fn deliver_registered_dmabuf_slot(
        &self,
        slot_key: u64,
        dmabuf: &OwnedDmabuf,
        epoch: u64,
        state: &Mutex<PusherState>,
    ) {
        if !valid_dmabuf(dmabuf) {
            if let Ok(mut guard) = state.lock()
                && guard.slot_epoch == epoch
            {
                guard.registered_slots.remove(&slot_key);
            }
            return;
        }
        if self.0.borrow().display.is_none() {
            self.0
                .borrow_mut()
                .headless_pushed_slots
                .insert(slot_key, (dmabuf.width, dmabuf.height));
            return;
        }
        let plane_ids = dmabuf_plane_ids(dmabuf);
        if let Err(error) = self.import_and_cache_slot(slot_key, dmabuf, plane_ids, epoch, state) {
            tracing::warn!("cannot import registered dmabuf slot {slot_key}: {error}");
            if let Ok(mut guard) = state.lock()
                && guard.slot_epoch == epoch
            {
                guard.registered_slots.remove(&slot_key);
                #[cfg(feature = "video")]
                {
                    guard.dmabuf_import_failed_epoch = Some(epoch);
                }
            }
        }
    }

    pub(super) fn deliver_present_dmabuf_slot(&self, mut pending: PendingSlotPresent) {
        let Some(released) = pending.released.take() else {
            return;
        };
        let slot_key = pending.slot_key;
        let transform = pending.transform;
        if self.0.borrow().display.is_none() {
            let size = self
                .0
                .borrow()
                .headless_pushed_slots
                .get(&slot_key)
                .copied();
            if let Some(size) = size {
                let mut live = self.0.borrow_mut();
                live.size = Some(size);
                live.transform = transform;
            }
            released();
            return;
        }
        let acquire = pending.acquire_sync_file.take();
        self.present_cached_slot(slot_key, transform, acquire, released);
    }

    pub(super) fn deliver_pushed_dmabuf(
        &self,
        mut pending: PendingDmabuf,
        epoch: u64,
        state: &Mutex<PusherState>,
    ) {
        let Some(released) = pending.released.take() else {
            return;
        };
        let dmabuf = &pending.dmabuf;
        let transform = pending.transform;
        if !valid_dmabuf(dmabuf) {
            released();
            return;
        }
        if self.0.borrow().display.is_none() {
            let mut live = self.0.borrow_mut();
            if let Some(slot_key) = pending.slot_key {
                live.headless_pushed_slots
                    .insert(slot_key, (dmabuf.width, dmabuf.height));
            }
            live.size = Some((dmabuf.width, dmabuf.height));
            live.transform = transform;
            drop(live);
            released();
            return;
        }
        let acquire = pending.acquire_sync_file.take();
        if let Some(slot_key) = pending.slot_key {
            self.deliver_pushed_dmabuf_slot(
                slot_key, dmabuf, transform, acquire, released, epoch, state,
            );
            return;
        }
        self.deliver_ephemeral_dmabuf(dmabuf, transform, acquire, released);
    }

    fn deliver_ephemeral_dmabuf(
        &self,
        dmabuf: &OwnedDmabuf,
        transform: Transform,
        acquire: Option<OwnedFd>,
        released: ReleaseCallback,
    ) {
        let borrowed = dmabuf.borrowed_planes();
        let desc = Dmabuf {
            width: dmabuf.width,
            height: dmabuf.height,
            fourcc: dmabuf.fourcc,
            modifier: dmabuf.modifier,
            planes: &borrowed,
            encoding: dmabuf.encoding,
        };
        if acquire.is_some() {
            match self.import_dmabuf(desc) {
                Ok(slot) => {
                    let (done, wrapped) = wrap_release(released);
                    if let Err(error) =
                        self.present_with_transform(&slot, transform, &[], acquire, Some(wrapped))
                    {
                        tracing::warn!("cannot present pushed dmabuf: {error}");
                    } else {
                        let mut live = self.0.borrow_mut();
                        live.active_pushed_slot = None;
                        live.active_pushed_shm_slot = None;
                        live.retire_slot(done, slot);
                    }
                }
                Err(error) => {
                    tracing::warn!("cannot import pushed dmabuf: {error}");
                    released();
                }
            }
            return;
        }
        {
            let mut live = self.0.borrow_mut();
            live.active_pushed_slot = None;
            live.active_pushed_shm_slot = None;
            live.prune_retired_slots();
        }
        if !self.update_dmabuf_with_transform(desc, transform, released) {
            tracing::warn!("cannot update frame sink from pushed dmabuf");
        }
        self.0.borrow_mut().prune_retired_slots();
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "delivers cached or freshly imported dmabuf slot with transform and epoch"
    )]
    fn deliver_pushed_dmabuf_slot(
        &self,
        slot_key: u64,
        dmabuf: &OwnedDmabuf,
        transform: Transform,
        acquire: Option<OwnedFd>,
        released: ReleaseCallback,
        epoch: u64,
        state: &Mutex<PusherState>,
    ) {
        let plane_ids = dmabuf_plane_ids(dmabuf);
        let matches_cache = plane_ids.as_ref().is_some_and(|ids| {
            self.0
                .borrow()
                .pushed_slots
                .get(&slot_key)
                .is_some_and(|c| {
                    c.width == dmabuf.width
                        && c.height == dmabuf.height
                        && c.fourcc == dmabuf.fourcc
                        && c.modifier == dmabuf.modifier
                        && c.encoding == dmabuf.encoding
                        && c.plane_ids == *ids
                })
        });
        if !matches_cache
            && let Err(error) =
                self.import_and_cache_slot(slot_key, dmabuf, plane_ids, epoch, state)
        {
            tracing::warn!("cannot import pushed dmabuf slot {slot_key}: {error}");
            if let Ok(mut guard) = state.lock()
                && guard.slot_epoch == epoch
            {
                guard.registered_slots.remove(&slot_key);
                #[cfg(feature = "video")]
                {
                    guard.dmabuf_import_failed_epoch = Some(epoch);
                }
            }
            released();
            return;
        }
        self.present_cached_slot(slot_key, transform, acquire, released);
    }

    fn present_cached_slot(
        &self,
        slot_key: u64,
        transform: Transform,
        acquire: Option<OwnedFd>,
        released: ReleaseCallback,
    ) {
        // Temporarily extract the cached slot to avoid holding a `RefCell`
        // borrow across `FrameSink::present`.
        let cached = self.0.borrow_mut().pushed_slots.remove(&slot_key);
        if let Some(mut cached) = cached {
            let (done, wrapped) = wrap_release(released);
            let result =
                self.present_with_transform(&cached.slot, transform, &[], acquire, Some(wrapped));
            let mut live = self.0.borrow_mut();
            live.prune_retired_slots();
            live.pushed_slot_use = live.pushed_slot_use.wrapping_add(1);
            cached.last_used = live.pushed_slot_use;
            if result.is_ok() {
                cached.in_flight = (!done.load(Ordering::Acquire)).then_some(done);
                live.active_pushed_slot = Some(slot_key);
                live.active_pushed_shm_slot = None;
            }
            live.pushed_slots.insert(slot_key, cached);
            if let Err(error) = result {
                tracing::warn!("cannot present pushed dmabuf slot {slot_key}: {error}");
            }
        } else {
            released();
        }
    }
}
