//! Bounded thumbnail decode queue and LRU cache on [`Pictures`].

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

use super::{
    DecodedPicture, PathId, Pictures,
    batch::decode,
    cache::{CacheEntry, DecodeState},
    warn_decode_error,
};
use crate::display::{Canvases, Display};

/// Maximum concurrent thumbnail decodes across the warm batch worker pool.
pub(super) const MAX_IN_FLIGHT_THUMBNAILS: usize = 8;
pub(super) const MAX_CACHED_THUMBNAILS: usize = 128;

impl Pictures {
    pub(super) fn shown_thumbnails(
        &mut self,
        before: &HashSet<(PathId, u32)>,
        now: &HashSet<(PathId, u32)>,
    ) {
        for &key in now {
            if !before.contains(&key)
                && let Some(kept) = self.thumbnails.entries.get_mut(&key)
            {
                let was_unshown = kept.shown == 0;
                kept.shown += 1;
                if was_unshown {
                    self.thumbnails.claim_from_lru(&key);
                }
            }
        }
        for &key in before {
            if !now.contains(&key) {
                self.let_go_thumbnail(key);
            }
        }
    }

    fn let_go_thumbnail(&mut self, key: (PathId, u32)) {
        let outcome = self.thumbnails.let_go(key);
        for (removed_key, entry) in outcome.removed {
            entry.state.destroy();
            self.intern_release(removed_key.0);
        }
        if outcome.needs_pump {
            self.pump_thumbnails();
        }
    }

    fn pump_thumbnails(&mut self) {
        while let Some((key, (), again)) = self.thumbnails.next_to_start() {
            let Some(path) = self.path_of(key.0).map(Path::to_path_buf) else {
                continue;
            };
            let task = self.read_thumbnail(key.0, path, key.1);
            self.thumbnails.mark_started(&key, task, again);
        }
    }

    fn read_thumbnail(&self, id: PathId, path: PathBuf, max_side: u32) -> meridian_loop::Task {
        let shared = self.shared.clone();
        meridian_loop::Task::start(async move {
            let decoded = decode(&path, Some(max_side), Some(max_side)).await;
            let Some(shared) = shared.upgrade() else {
                return;
            };
            {
                let mut pictures = shared.pictures.borrow_mut();
                pictures.thumbnails.in_flight = pictures.thumbnails.in_flight.saturating_sub(1);
                let key = (id, max_side);
                if pictures.thumbnails.entries.contains_key(&key) {
                    let state = match decoded {
                        Ok(pixels) => match pictures.hand_over(&path, &pixels) {
                            Ok(state) => state,
                            Err(error) => {
                                tracing::debug!(
                                    "cannot hand thumbnail {} over: {error}",
                                    path.display()
                                );
                                DecodeState::Unreadable
                            }
                        },
                        Err(error) => {
                            warn_decode_error(
                                &format!("thumbnail {}", path.display()),
                                &error,
                                true,
                            );
                            DecodeState::Unreadable
                        }
                    };
                    if let Some(kept) = pictures.thumbnails.entries.get_mut(&key) {
                        kept.state = state;
                    }
                }
                pictures.pump_thumbnails();
            }
            shared.heard.borrow_mut().changed = true;
            let display = Display(shared);
            display.flush();
            display.tell();
        })
    }

    pub(super) fn request_thumbnail_key(
        &mut self,
        path: &Path,
        max_side: u32,
    ) -> Option<((PathId, u32), Option<DecodedPicture>)> {
        let side = max_side.max(1);
        let key = if let Some(&id) = self.path_to_id.get(path)
            && self.thumbnails.entries.contains_key(&(id, side))
        {
            (id, side)
        } else {
            if self.shm.is_none() && matches!(self.canvases, Canvases::Compositor(_)) {
                return None;
            }
            let id = self.intern_retain(path);
            let key = (id, side);
            self.thumbnails.entries.insert(
                key,
                CacheEntry {
                    shown: 0,
                    drawing: false,
                    side: None,
                    again: None,
                    state: DecodeState::Queued,
                    extra: (),
                },
            );
            self.thumbnails.enqueue(key, (), false);
            self.pump_thumbnails();
            key
        };
        let decoded = match self.thumbnails.entries.get(&key)?.state {
            DecodeState::Read { id, size, .. } => Some((id, size)),
            DecodeState::Queued | DecodeState::Reading(_) | DecodeState::Unreadable => None,
        };
        Some((key, decoded))
    }
}
