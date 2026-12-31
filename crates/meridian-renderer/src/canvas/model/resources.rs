use std::{rc::Rc, sync::Arc};

use foldhash::{HashMap, HashSet};
use meridian_canvas::{FontId, ImageId};
use meridian_vulkan::Texture;

use crate::{
    face::Face,
    geometry::{Buffer, Rectangle, Size},
    scene,
};

#[derive(Debug)]
enum Given {
    Reading,
    Read(Arc<Face>),
    Unreadable,
}

/// The fonts and images canvases draw, by the handles their client gave
/// them.
#[derive(Debug, Default)]
pub struct Resources {
    fonts: HashMap<u32, Given>,
    images: HashMap<u32, Image>,
    slots: HashMap<u32, Rc<scene::History>>,
    slot_generations: HashMap<u32, u64>,
    capturing: HashSet<u32>,
    changes: u64,
}

impl Resources {
    pub fn font(&self, id: FontId) -> Option<&Arc<Face>> {
        match self.fonts.get(&id.0)? {
            Given::Read(face) => Some(face),
            Given::Reading | Given::Unreadable => None,
        }
    }

    pub fn has_font(&self, handle: u32) -> bool {
        self.fonts.contains_key(&handle)
    }

    /// Whether font `handle` is still being read: text in it shows once it
    /// is.
    pub fn reading_font(&self, handle: u32) -> bool {
        matches!(self.fonts.get(&handle), Some(Given::Reading))
    }

    pub fn set_font(&mut self, handle: u32, face: Arc<Face>) {
        self.fonts.insert(handle, Given::Read(face));
        self.changes += 1;
    }

    /// Font `handle`, without a face until it is read.
    pub fn read_font(&mut self, handle: u32) {
        self.fonts.insert(handle, Given::Reading);
        self.changes += 1;
    }

    /// Font `handle`, which cannot be read: text in it shows nothing.
    pub fn unreadable_font(&mut self, handle: u32) {
        self.fonts.insert(handle, Given::Unreadable);
        self.changes += 1;
    }

    pub fn remove_font(&mut self, handle: u32) {
        self.fonts.remove(&handle);
        self.changes += 1;
    }

    pub fn image(&self, id: ImageId) -> Option<&Image> {
        self.images.get(&id.0)
    }

    pub fn set_image(&mut self, handle: u32, image: Image) {
        self.images.insert(handle, image);
        self.changes += 1;
    }

    /// Allocates a live image slot under `handle` for in-place frame swaps.
    pub fn create_image_slot(&mut self, handle: u32) {
        self.slots
            .entry(handle)
            .or_insert_with(|| Rc::new(scene::History::default()));
        self.slot_generations.entry(handle).or_insert(0);
        self.changes += 1;
    }

    /// Whether `handle` is an allocated live image slot.
    pub fn has_slot(&self, handle: u32) -> bool {
        self.slots.contains_key(&handle)
    }

    /// Whether `id` names an allocated live image slot.
    pub fn is_slot(&self, id: ImageId) -> bool {
        self.slots.contains_key(&id.0)
    }

    /// Whether this table holds any allocated live image slots.
    pub(in crate::canvas) fn has_slots(&self) -> bool {
        !self.slots.is_empty()
    }

    /// Per-slot update generation for live slot `id`, or `None` for non-slots.
    pub fn slot_generation(&self, id: ImageId) -> Option<u64> {
        self.slot_generations.get(&id.0).copied()
    }

    /// Swaps `slot` to display pre-imported `source` with optional partial `damage`.
    pub fn present_slot(
        &mut self,
        slot: u32,
        source: u32,
        held: Option<scene::Held>,
        damage: Vec<Rectangle<i32, Buffer>>,
    ) -> bool {
        let Some((texture, source_held)) = self
            .images
            .get(&source)
            .map(|img| (img.texture.clone(), img.held.clone()))
        else {
            return false;
        };
        self.update_slot_texture(slot, texture, held.or(source_held), damage);
        true
    }

    /// Updates `slot` directly with `texture`, `held`, and partial `damage`.
    pub fn update_slot_texture(
        &mut self,
        slot: u32,
        texture: Texture,
        held: Option<scene::Held>,
        damage: Vec<Rectangle<i32, Buffer>>,
    ) {
        let history = Rc::clone(
            self.slots
                .entry(slot)
                .or_insert_with(|| Rc::new(scene::History::default())),
        );
        let same_shape = self.images.get(&slot).is_some_and(|previous| {
            previous.texture.size() == texture.size()
                && previous.texture.format().alpha == texture.format().alpha
        });
        let damage = if damage.is_empty() {
            let (w, h) = texture.size();
            vec![Rectangle::from_size(Size::from((
                w.cast_signed(),
                h.cast_signed(),
            )))]
        } else {
            damage
        };
        history.changed(damage);
        self.images.insert(
            slot,
            Image {
                texture,
                held,
                content: Some(scene::Content::of_surface(&history)),
            },
        );
        let generation = self.slot_generations.entry(slot).or_insert(0);
        *generation = generation.wrapping_add(1);
        if !same_shape {
            self.changes += 1;
        }
    }

    /// Lets go of image `handle`, and of making it.
    pub fn remove_image(&mut self, handle: u32) {
        self.images.remove(&handle);
        self.slots.remove(&handle);
        self.slot_generations.remove(&handle);
        self.capturing.remove(&handle);
        self.changes += 1;
    }

    /// Image `handle` is an output's picture on its way.
    pub fn capture(&mut self, handle: u32) {
        self.capturing.insert(handle);
    }

    /// Whether image `handle` was still on its way, which it no longer is.
    pub fn captured(&mut self, handle: u32) -> bool {
        self.capturing.remove(&handle)
    }

    /// Whether `handle` names an image, or one on its way.
    pub fn image_handle_used(&self, handle: u32) -> bool {
        self.images.contains_key(&handle)
            || self.slots.contains_key(&handle)
            || self.capturing.contains(&handle)
    }

    /// Drops all GPU textures kept in this resource table, as when the logical
    /// device is recreated after a reset.
    pub fn drop_gpu_images(&mut self) {
        if !self.images.is_empty() {
            self.images.clear();
            self.changes += 1;
        }
    }

    pub fn changes(&self) -> u64 {
        self.changes
    }
}

/// A picture on the GPU, and what its buffer is kept for while it is read.
#[derive(Debug, Clone)]
pub struct Image {
    pub texture: Texture,
    pub held: Option<scene::Held>,
    pub content: Option<scene::Content>,
}
