//! Bounded LRU decode cache shared by file pictures, thumbnails, and in-memory images.

use std::collections::{HashMap, VecDeque};

use meridian_canvas::ImageId;

use crate::image::Handed;

pub(super) struct PictureCache<K, Q, E> {
    pub(super) entries: HashMap<K, CacheEntry<E>>,
    pub(super) queue: VecDeque<(K, Q, bool)>,
    pub(super) in_flight: usize,
    pub(super) lru: VecDeque<K>,
    pub(super) lru_memory: usize,
    max_in_flight: usize,
    max_entries: usize,
    max_memory: Option<usize>,
}

pub(super) struct CacheEntry<E> {
    pub(super) shown: usize,
    pub(super) drawing: bool,
    pub(super) side: Option<u32>,
    pub(super) again: Option<meridian_loop::Task>,
    pub(super) state: DecodeState,
    pub(super) extra: E,
}

pub(super) struct LetGo<K, E> {
    pub(super) removed: Vec<(K, CacheEntry<E>)>,
    pub(super) needs_pump: bool,
}

pub(super) enum DecodeState {
    Queued,
    Reading(#[expect(dead_code, reason = "held for cancellation on drop")] meridian_loop::Task),
    Read {
        id: ImageId,
        size: (u32, u32),
        memory: usize,
        object: Handed,
    },
    Unreadable,
}

impl DecodeState {
    pub(super) fn destroy(self) {
        if let Self::Read { object, .. } = self {
            object.destroy();
        }
    }
}

impl<K: Eq + std::hash::Hash + Copy, Q, E> PictureCache<K, Q, E> {
    pub(super) fn new(max_in_flight: usize, max_entries: usize, max_memory: Option<usize>) -> Self {
        Self {
            entries: HashMap::new(),
            queue: VecDeque::new(),
            in_flight: 0,
            lru: VecDeque::new(),
            lru_memory: 0,
            max_in_flight,
            max_entries,
            max_memory,
        }
    }

    pub(super) fn claim_from_lru(&mut self, key: &K) {
        let Some(entry) = self.entries.get(key) else {
            return;
        };
        let prev_len = self.lru.len();
        self.lru.retain(|cached| cached != key);
        if self.lru.len() < prev_len
            && let DecodeState::Read { memory, .. } = entry.state
        {
            self.lru_memory = self.lru_memory.saturating_sub(memory);
        }
    }

    pub(super) fn enqueue(&mut self, key: K, job: Q, again: bool) {
        self.queue
            .retain(|(queued, _, queued_again)| !(*queued == key && *queued_again == again));
        self.queue.push_back((key, job, again));
    }

    pub(super) fn next_to_start(&mut self) -> Option<(K, Q, bool)> {
        while self.in_flight < self.max_in_flight {
            let (key, job, again) = self.queue.pop_front()?;
            let should_start = self.entries.get(&key).is_some_and(|entry| {
                if again {
                    matches!(entry.state, DecodeState::Read { .. })
                } else {
                    matches!(entry.state, DecodeState::Queued)
                }
            });
            if should_start {
                return Some((key, job, again));
            }
        }
        None
    }

    pub(super) fn mark_started(&mut self, key: &K, task: meridian_loop::Task, again: bool) {
        self.in_flight += 1;
        let Some(entry) = self.entries.get_mut(key) else {
            self.in_flight = self.in_flight.saturating_sub(1);
            return;
        };
        if again {
            if entry.again.replace(task).is_some() {
                self.in_flight = self.in_flight.saturating_sub(1);
            }
        } else {
            entry.state = DecodeState::Reading(task);
        }
    }

    pub(super) fn let_go(&mut self, key: K) -> LetGo<K, E> {
        let Some(entry) = self.entries.get_mut(&key) else {
            return LetGo {
                removed: Vec::new(),
                needs_pump: false,
            };
        };
        entry.shown = entry.shown.saturating_sub(1);
        if entry.shown > 0 {
            return LetGo {
                removed: Vec::new(),
                needs_pump: false,
            };
        }
        let canceled_again = entry.again.take().is_some();
        let prev_queue_len = self.queue.len();
        self.queue.retain(|(queued, ..)| *queued != key);
        let pruned_again = self.queue.len() < prev_queue_len;
        let mut removed = Vec::new();
        let mut needs_pump = false;
        match entry.state {
            DecodeState::Read { memory, .. } => {
                if canceled_again || pruned_again {
                    entry.side = None;
                }
                if canceled_again {
                    self.in_flight = self.in_flight.saturating_sub(1);
                    needs_pump = true;
                }
                let prev_len = self.lru.len();
                self.lru.retain(|cached| *cached != key);
                if self.lru.len() == prev_len {
                    self.lru_memory = self.lru_memory.saturating_add(memory);
                }
                self.lru.push_back(key);
                self.evict_into(&mut removed);
            }
            DecodeState::Queued | DecodeState::Unreadable => {
                if let Some(entry) = self.entries.remove(&key) {
                    removed.push((key, entry));
                }
            }
            DecodeState::Reading(_) => {
                if let Some(entry) = self.entries.remove(&key) {
                    removed.push((key, entry));
                }
                self.in_flight = self
                    .in_flight
                    .saturating_sub(1 + usize::from(canceled_again));
                needs_pump = true;
            }
        }
        LetGo {
            removed,
            needs_pump,
        }
    }

    pub(super) fn evict(&mut self) -> Vec<(K, CacheEntry<E>)> {
        let mut removed = Vec::new();
        self.evict_into(&mut removed);
        removed
    }

    fn evict_into(&mut self, removed: &mut Vec<(K, CacheEntry<E>)>) {
        while self.lru.len() > self.max_entries
            || self.max_memory.is_some_and(|cap| self.lru_memory > cap)
        {
            let Some(oldest) = self.lru.pop_front() else {
                self.lru_memory = 0;
                break;
            };
            if self
                .entries
                .get(&oldest)
                .is_some_and(|entry| entry.shown == 0)
                && let Some(entry) = self.entries.remove(&oldest)
            {
                if let DecodeState::Read { memory, .. } = entry.state {
                    self.lru_memory = self.lru_memory.saturating_sub(memory);
                }
                removed.push((oldest, entry));
            }
        }
    }

    pub(super) fn is_pending(&self, key: &K) -> bool {
        matches!(
            self.entries.get(key).map(|entry| &entry.state),
            Some(DecodeState::Queued | DecodeState::Reading(_))
        )
    }

    pub(super) fn adjust_lru_memory(
        &mut self,
        key: &K,
        old_memory: usize,
        next_memory: Option<usize>,
    ) -> bool {
        let in_lru =
            self.entries.get(key).is_some_and(|entry| entry.shown == 0) && self.lru.contains(key);
        if in_lru {
            self.lru_memory = self.lru_memory.saturating_sub(old_memory);
            if let Some(added) = next_memory {
                self.lru_memory = self.lru_memory.saturating_add(added);
            }
        }
        in_lru
    }
}
