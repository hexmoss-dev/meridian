//! In-memory byte-buffer picture caching, digesting, and async decode pipeline.

use std::{collections::HashSet, path::PathBuf, sync::Arc};

use super::{
    BytesKey, DecodedPicture, Pictures,
    batch::{Pixels, decode_bytes},
    cache::{CacheEntry, DecodeState},
    drawn_side, warn_decode_error,
};
use crate::display::{Canvases, Display};

/// Maximum number of in-memory picture decoders running concurrently.
pub(super) const MAX_IN_FLIGHT_BYTES_PICTURES: usize = 4;
/// Maximum number of unshown decoded in-memory pictures kept warm in LRU cache.
pub(super) const MAX_CACHED_BYTES_PICTURES: usize = 64;
/// Maximum decoded pixel bytes kept warm across unshown in-memory pictures.
pub(super) const MAX_CACHED_BYTES_MEMORY: usize = 64 * 1024 * 1024;
/// Maximum cached `Arc` pointer-to-digest entries before pruning dead weak refs.
const MAX_PTR_DIGEST_CACHE: usize = 256;

pub(super) type BytesJob = (Arc<[u8]>, Option<u32>);

impl Pictures {
    pub(super) fn bytes_key(&mut self, bytes: &Arc<[u8]>) -> BytesKey {
        let ptr = Arc::as_ptr(bytes).cast::<()>() as usize;
        if let Some((weak, key)) = self.bytes_ptr_ids.get(&ptr)
            && weak.upgrade().is_some_and(|live| Arc::ptr_eq(&live, bytes))
        {
            return *key;
        }
        if self.bytes_ptr_ids.len() >= MAX_PTR_DIGEST_CACHE {
            self.bytes_ptr_ids
                .retain(|_, (weak, _)| weak.strong_count() > 0);
        }
        let key = (bytes_digest(bytes), bytes.len());
        self.bytes_ptr_ids.insert(ptr, (Arc::downgrade(bytes), key));
        key
    }

    pub(super) fn shown_bytes(&mut self, before: &HashSet<BytesKey>, now: &HashSet<BytesKey>) {
        for &key in now {
            if !before.contains(&key)
                && let Some(kept) = self.bytes.entries.get_mut(&key)
            {
                let was_unshown = kept.shown == 0;
                kept.shown += 1;
                if was_unshown {
                    self.bytes.claim_from_lru(&key);
                }
            }
        }
        for &key in before {
            if !now.contains(&key) {
                self.let_go_bytes(key);
            }
        }
    }

    pub(super) fn let_go_bytes(&mut self, key: BytesKey) {
        let outcome = self.bytes.let_go(key);
        for (_, entry) in outcome.removed {
            entry.state.destroy();
        }
        if outcome.needs_pump {
            self.pump_bytes_queue();
        }
    }

    fn enqueue_bytes(&mut self, key: BytesKey, bytes: Arc<[u8]>, side: Option<u32>, again: bool) {
        self.bytes.enqueue(key, (bytes, side), again);
        self.pump_bytes_queue();
    }

    pub(super) fn pump_bytes_queue(&mut self) {
        while let Some((key, (bytes, side), again)) = self.bytes.next_to_start() {
            let task = self.read_bytes(key, bytes, side, again);
            self.bytes.mark_started(&key, task, again);
        }
    }

    fn read_bytes(
        &self,
        key: BytesKey,
        bytes: Arc<[u8]>,
        side: Option<u32>,
        again: bool,
    ) -> meridian_loop::Task {
        let (shared, largest) = (self.shared.clone(), self.largest);
        meridian_loop::Task::start(async move {
            let decoded = decode_bytes(bytes, largest, side).await;
            let Some(shared) = shared.upgrade() else {
                return;
            };
            {
                let mut pictures = shared.pictures.borrow_mut();
                pictures.bytes.in_flight = pictures.bytes.in_flight.saturating_sub(1);
                pictures.finish_bytes_decode(key, decoded, again);
                pictures.pump_bytes_queue();
            }
            shared.heard.borrow_mut().changed = true;
            let display = Display(shared);
            display.flush();
            display.tell();
        })
    }

    pub(super) fn finish_bytes_decode(
        &mut self,
        key: BytesKey,
        decoded: Result<Pixels, meridian_picture::LoadError>,
        again: bool,
    ) {
        if !self.bytes.entries.contains_key(&key) {
            return;
        }
        let drawing = decoded.as_ref().is_ok_and(|pixels| pixels.drawing);
        let label = PathBuf::from(format!("memory:{:016x}", key.0));
        let next = match decoded {
            Ok(pixels) => match self.hand_over(&label, &pixels) {
                Ok(state) => state,
                Err(error) => {
                    tracing::warn!("cannot hand memory image {:016x} over: {error}", key.0);
                    DecodeState::Unreadable
                }
            },
            Err(error) => {
                warn_decode_error(&format!("memory image {:016x}", key.0), &error, false);
                DecodeState::Unreadable
            }
        };
        let Some(kept) = self.bytes.entries.get_mut(&key) else {
            next.destroy();
            return;
        };
        if again {
            kept.again = None;
            if !matches!(next, DecodeState::Read { .. }) {
                return;
            }
        }
        let next_memory = match next {
            DecodeState::Read { memory, .. } => {
                kept.drawing = drawing;
                Some(memory)
            }
            _ => None,
        };
        let old = std::mem::replace(&mut kept.state, next);
        if let DecodeState::Read {
            memory: old_memory,
            object,
            ..
        } = old
        {
            object.destroy();
            if self.bytes.adjust_lru_memory(&key, old_memory, next_memory) {
                for (_, entry) in self.bytes.evict() {
                    entry.state.destroy();
                }
            }
        }
    }

    pub(super) fn request_bytes(
        &mut self,
        bytes: &Arc<[u8]>,
        room: (f32, f32),
        covering: bool,
    ) -> (BytesKey, Option<DecodedPicture>) {
        let key = self.bytes_key(bytes);
        if !self.bytes.entries.contains_key(&key) {
            if self.shm.is_none() && matches!(self.canvases, Canvases::Compositor(_)) {
                return (key, None);
            }
            let side = drawn_side(None, room, covering);
            self.bytes.entries.insert(
                key,
                CacheEntry {
                    shown: 0,
                    drawing: false,
                    side,
                    again: None,
                    state: DecodeState::Queued,
                    extra: (),
                },
            );
            self.enqueue_bytes(key, Arc::clone(bytes), side, false);
        }
        let Some(kept) = self.bytes.entries.get_mut(&key) else {
            return (key, None);
        };
        let (id, size) = match kept.state {
            DecodeState::Read { id, size, .. } => (id, size),
            DecodeState::Queued | DecodeState::Reading(_) | DecodeState::Unreadable => {
                return (key, None);
            }
        };
        let asked = kept.side.unwrap_or(size.0.max(size.1));
        if kept.drawing
            && kept.again.is_none()
            && let Some(wanted) =
                drawn_side(Some(size), room, covering).filter(|&wanted| wanted > asked)
        {
            kept.side = Some(wanted);
            self.enqueue_bytes(key, Arc::clone(bytes), Some(wanted), true);
        }
        (key, Some((id, size)))
    }
}

fn bytes_digest(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}
