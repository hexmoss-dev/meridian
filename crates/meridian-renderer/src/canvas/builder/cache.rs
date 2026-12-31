//! Per-group element caching for unchanged static subtrees so localized
//! animations (such as a blinking caret or spinner) avoid rebuilding adjacent
//! text and layout subtrees.

use foldhash::HashMap;
use meridian_canvas::{ImageId, NodeId};

use super::{
    super::{Painting, Spot, transform::Placing},
    Building,
};
use crate::{
    OutputElement,
    geometry::{Physical, Rectangle},
    scene::Id,
    target::Target,
    text::Hinting,
};

/// Image element emitted directly during canvas traversal, before corner
/// clipping and fade passes.
#[derive(Debug, Clone, Copy)]
pub(in crate::canvas) struct EmittedImage {
    pub element_id: Id,
    pub image_id: ImageId,
    pub size: (u32, u32),
    pub alpha: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct GroupCacheKey {
    changed: u64,
    placing_offset: (u64, u64),
    placing_scale: (u64, u64),
    spot_origin: (u64, u64),
    spot_scale: (u64, u64),
    bounds: Rectangle<i32, Physical>,
    resources: u64,
    slot_stamp: u64,
    glyphs: u64,
    icons: u64,
    hinting: Hinting,
    target: Target,
    display: bool,
    simple_corners: bool,
}

impl GroupCacheKey {
    #[expect(
        clippy::too_many_arguments,
        reason = "captures every rendering input affecting a static group subtree"
    )]
    pub(super) fn new(
        changed: u64,
        placing: Placing,
        spot: Spot,
        bounds: Rectangle<i32, Physical>,
        resources: u64,
        slot_stamp: u64,
        painting: Painting<'_>,
        simple_corners: bool,
    ) -> Self {
        Self {
            changed,
            placing_offset: (placing.offset.0.to_bits(), placing.offset.1.to_bits()),
            placing_scale: (placing.scale.0.to_bits(), placing.scale.1.to_bits()),
            spot_origin: (spot.origin.x.to_bits(), spot.origin.y.to_bits()),
            spot_scale: (spot.scale.x.to_bits(), spot.scale.y.to_bits()),
            bounds,
            resources,
            slot_stamp,
            glyphs: painting.glyphs.changes(),
            icons: painting.icons.changes(),
            hinting: painting.glyphs.hinting(),
            target: *painting.target,
            display: painting.display,
            simple_corners,
        }
    }
}

#[derive(Debug)]
pub(super) struct CachedGroup {
    pub key: GroupCacheKey,
    pub elements: Vec<OutputElement>,
    pub pushed_cut: Option<Rectangle<i32, Physical>>,
    pub active_layers: Vec<(NodeId, u64)>,
    pub active_shapes: Vec<(NodeId, u32)>,
    pub emitted_images: Vec<EmittedImage>,
    frame: u64,
}

#[derive(Debug, Default)]
pub(in crate::canvas) struct GroupCache {
    by_node: HashMap<NodeId, CachedGroup>,
    frame: u64,
}

impl GroupCache {
    pub(super) fn begin_frame(&mut self) {
        self.frame = self.frame.wrapping_add(1);
    }

    pub(super) fn get(&mut self, id: NodeId, key: &GroupCacheKey) -> Option<&CachedGroup> {
        let frame = self.frame;
        let entry = self.by_node.get_mut(&id)?;
        if &entry.key != key {
            return None;
        }
        entry.frame = frame;
        Some(entry)
    }

    pub(super) fn insert(&mut self, id: NodeId, mut entry: CachedGroup) {
        entry.frame = self.frame;
        self.by_node.insert(id, entry);
    }

    pub(super) fn remove_entry(&mut self, id: NodeId) {
        self.by_node.remove(&id);
    }

    pub(in crate::canvas) fn remove_node(&mut self, id: NodeId) {
        self.by_node.remove(&id);
        self.by_node
            .retain(|_, entry| !entry.active_layers.iter().any(|&(layer, _)| layer == id));
    }

    pub(super) fn evict_unused(&mut self) {
        let frame = self.frame;
        self.by_node.retain(|_, entry| entry.frame == frame);
    }

    pub(in crate::canvas) fn clear(&mut self) {
        self.by_node.clear();
    }
}

impl Building<'_, '_> {
    pub(super) fn static_group_cache_key(
        &self,
        id: NodeId,
        changed: u64,
        placing: Placing,
    ) -> Option<GroupCacheKey> {
        if self.in_tiles
            || self.glass_coverage.has_glass()
            || self.reach.moves(id)
            || self.reach.has_spinner(id)
            || self.reach.has_glass(id)
            || self.reach.sticks(id)
        {
            return None;
        }
        let slot_stamp = self.reach.slot_stamp(id, self.resources);
        Some(GroupCacheKey::new(
            changed,
            placing,
            self.spot,
            self.bounds,
            self.resources.changes(),
            slot_stamp,
            self.painting,
            self.renderer.simple_corners,
        ))
    }

    pub(super) fn apply_cached_group(
        &mut self,
        id: NodeId,
        key: &GroupCacheKey,
        drawn: &mut Vec<OutputElement>,
    ) -> bool {
        let valid = {
            let Some(cached) = self.group_cache.get(id, key) else {
                return false;
            };
            if self.layers.has_all(&cached.active_layers) {
                drawn.extend(cached.elements.iter().cloned());
                self.cuts.extend(cached.pushed_cut);
                self.layers
                    .touch_entries(&cached.active_layers, self.painting.now);
                self.shapes.touch(&cached.active_shapes);
                self.emitted_images
                    .extend(cached.emitted_images.iter().copied());
                true
            } else {
                false
            }
        };
        if !valid {
            self.group_cache.remove_entry(id);
        }
        valid
    }

    pub(super) fn store_cached_group(
        &mut self,
        id: NodeId,
        key: &GroupCacheKey,
        slice: &[OutputElement],
        pushed_cut: Option<Rectangle<i32, Physical>>,
        (images_before, layers_before, shapes_before): (usize, usize, usize),
    ) {
        if slice.is_empty()
            || self.renderer.device_lost()
            || self.painting.glyphs.changes() != key.glyphs
            || self.painting.icons.changes() != key.icons
            || slice.iter().any(|element| element.held.is_some())
        {
            return;
        }
        self.group_cache.insert(
            id,
            CachedGroup {
                key: *key,
                elements: slice.to_vec(),
                pushed_cut,
                active_layers: self.layers.touched_since(layers_before),
                active_shapes: self.shapes.drawn_since(shapes_before),
                emitted_images: self.emitted_images[images_before..].to_vec(),
                frame: 0,
            },
        );
    }
}
