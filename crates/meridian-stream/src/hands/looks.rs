use std::collections::{HashMap, VecDeque};

/// Caps cached remote cursor surfaces so animated or long-session cursors
/// cannot leak unbounded shared-memory pools and file descriptors.
pub(super) const MAX_LOOKS: usize = 64;

pub(super) struct LookCache<T> {
    pub(super) entries: HashMap<u64, T>,
    pub(super) order: VecDeque<u64>,
    showing: Option<u64>,
}

impl<T> Default for LookCache<T> {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
            order: VecDeque::new(),
            showing: None,
        }
    }
}

impl<T> LookCache<T> {
    pub(super) fn get_showing(&self) -> Option<&T> {
        self.showing.and_then(|id| self.entries.get(&id))
    }

    pub(super) fn showing(&self) -> Option<u64> {
        self.showing
    }

    pub(super) fn show(&mut self, id: u64) {
        self.showing = Some(id);
        if self.entries.contains_key(&id) {
            self.touch(id);
        }
    }

    pub(super) fn hide(&mut self) {
        self.showing = None;
    }

    pub(super) fn insert(&mut self, id: u64, value: T) -> Option<T> {
        if let Some(old) = self.entries.insert(id, value) {
            self.touch(id);
            return Some(old);
        }
        let evicted = if self.entries.len() > MAX_LOOKS {
            self.evict_oldest_unshown(id)
        } else {
            None
        };
        self.order.push_back(id);
        evicted
    }

    fn touch(&mut self, id: u64) {
        if let Some(pos) = self.order.iter().position(|&key| key == id) {
            self.order.remove(pos);
        }
        self.order.push_back(id);
    }

    fn evict_oldest_unshown(&mut self, keep: u64) -> Option<T> {
        let pos = self
            .order
            .iter()
            .position(|&key| self.showing != Some(key) && key != keep)?;
        let victim = self.order.remove(pos)?;
        self.entries.remove(&victim)
    }
}
