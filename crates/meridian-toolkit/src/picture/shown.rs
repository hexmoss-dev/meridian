//! Per-surface tracking of shown pictures, thumbnails, and in-memory images.

use std::{
    collections::{HashMap, HashSet},
    path::Path,
    rc::{Rc, Weak},
    sync::Arc,
};

use meridian_canvas::ImageId;

use super::{BytesKey, PathId, Pictures};
use crate::{
    display::{Display, Shared},
    draw,
};

#[derive(Default)]
pub(crate) struct Shown {
    pub(super) paths: HashMap<PathId, u64>,
    pub(super) thumbnails: HashSet<(PathId, u32)>,
    bytes: HashSet<BytesKey>,
    pub(super) asked_paths: HashMap<PathId, u64>,
    asked_thumbnails: HashSet<(PathId, u32)>,
    asked_bytes: HashSet<BytesKey>,
    pub(super) paths_changed: bool,
    pub(super) thumbnails_changed: bool,
    bytes_changed: bool,
    shared: Weak<Shared>,
}

pub(crate) struct Asking<'a> {
    pictures: &'a mut Pictures,
    pub(super) shown: &'a mut Shown,
}

impl draw::Pictures for Asking<'_> {
    fn picture(
        &mut self,
        path: &Path,
        room: (f32, f32),
        covering: bool,
    ) -> Option<(ImageId, (u32, u32))> {
        let (id, generation, picture) = self.pictures.request_picture(path, room, covering);
        if let std::collections::hash_map::Entry::Vacant(entry) = self.shown.asked_paths.entry(id) {
            entry.insert(generation);
            if self.shown.paths.get(&id) != Some(&generation) {
                self.shown.paths_changed = true;
            }
        }
        picture
    }

    fn thumbnail(&mut self, path: &Path, max_side: u32) -> Option<(ImageId, (u32, u32))> {
        let (key, picture) = self.pictures.request_thumbnail_key(path, max_side)?;
        if self.shown.asked_thumbnails.insert(key) && !self.shown.thumbnails.contains(&key) {
            self.shown.thumbnails_changed = true;
        }
        picture
    }

    fn picture_bytes(
        &mut self,
        bytes: &Arc<[u8]>,
        room: (f32, f32),
        covering: bool,
    ) -> Option<(ImageId, (u32, u32))> {
        let (key, picture) = self.pictures.request_bytes(bytes, room, covering);
        if self.shown.asked_bytes.insert(key) && !self.shown.bytes.contains(&key) {
            self.shown.bytes_changed = true;
        }
        picture
    }
}

impl Asking<'_> {
    pub(crate) fn finish(mut self, display: &Display) {
        let non_empty = self.commit();
        if non_empty && self.shown.shared.strong_count() == 0 {
            self.shown.shared = Rc::downgrade(&display.0);
        }
    }

    pub(super) fn commit(&mut self) -> bool {
        if self.shown.paths_changed || self.shown.asked_paths.len() != self.shown.paths.len() {
            self.pictures
                .shown(&self.shown.paths, &self.shown.asked_paths);
            std::mem::swap(&mut self.shown.paths, &mut self.shown.asked_paths);
        }
        if self.shown.thumbnails_changed
            || self.shown.asked_thumbnails.len() != self.shown.thumbnails.len()
        {
            self.pictures
                .shown_thumbnails(&self.shown.thumbnails, &self.shown.asked_thumbnails);
            std::mem::swap(&mut self.shown.thumbnails, &mut self.shown.asked_thumbnails);
        }
        if self.shown.bytes_changed || self.shown.asked_bytes.len() != self.shown.bytes.len() {
            self.pictures
                .shown_bytes(&self.shown.bytes, &self.shown.asked_bytes);
            std::mem::swap(&mut self.shown.bytes, &mut self.shown.asked_bytes);
        }
        !self.shown.paths.is_empty()
            || !self.shown.thumbnails.is_empty()
            || !self.shown.bytes.is_empty()
    }
}

impl Shown {
    pub(crate) fn reset_asked(&mut self) {
        self.asked_paths.clear();
        self.asked_thumbnails.clear();
        self.asked_bytes.clear();
        self.paths_changed = false;
        self.thumbnails_changed = false;
        self.bytes_changed = false;
    }

    pub(crate) fn ask_more<'a>(&'a mut self, pictures: &'a mut Pictures) -> Asking<'a> {
        Asking {
            pictures,
            shown: self,
        }
    }

    #[cfg(test)]
    pub(crate) fn begin<'a>(&'a mut self, pictures: &'a mut Pictures) -> Asking<'a> {
        self.reset_asked();
        self.ask_more(pictures)
    }

    pub(crate) fn preload_picture(
        &mut self,
        pictures: &mut Pictures,
        display: &Display,
        path: &Path,
        room: (f32, f32),
        covering: bool,
    ) -> Option<(ImageId, (u32, u32))> {
        let (id, generation, picture) = pictures.request_picture(path, room, covering);
        if self.paths.get(&id) != Some(&generation) {
            let previous = self.paths.insert(id, generation);
            if let Some(prev_gen) = previous {
                pictures.undrawn(id, prev_gen);
                if let Some(kept) = pictures.pictures.entries.get_mut(&id)
                    && kept.extra.generation == generation
                {
                    kept.extra.drawn += 1;
                }
            } else if let Some(kept) = pictures.pictures.entries.get_mut(&id) {
                let was_unshown = kept.shown == 0;
                kept.shown += 1;
                if kept.extra.generation == generation {
                    kept.extra.drawn += 1;
                }
                if was_unshown {
                    pictures.pictures.claim_from_lru(&id);
                }
            }
            if self.shared.strong_count() == 0 {
                self.shared = Rc::downgrade(&display.0);
            }
        }
        picture
    }

    pub(crate) fn read(&self, display: &Display) -> bool {
        let pictures = display.shared().pictures.borrow();
        let full = self
            .paths
            .keys()
            .all(|id| !pictures.pictures.is_pending(id));
        let thumbs = self
            .thumbnails
            .iter()
            .all(|key| !pictures.thumbnails.is_pending(key));
        let bytes = self.bytes.iter().all(|key| !pictures.bytes.is_pending(key));
        full && thumbs && bytes
    }
}

impl Drop for Shown {
    fn drop(&mut self) {
        if self.paths.is_empty() && self.thumbnails.is_empty() && self.bytes.is_empty() {
            return;
        }
        if let Some(shared) = self.shared.upgrade() {
            let mut pictures = shared.pictures.borrow_mut();
            pictures.shown(&self.paths, &HashMap::new());
            pictures.shown_thumbnails(&self.thumbnails, &HashSet::new());
            pictures.shown_bytes(&self.bytes, &HashSet::new());
        }
    }
}
