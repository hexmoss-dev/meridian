//! A canvas' tree drawn as elements: each node placed by the groups above
//! it, at the output's own scale, with its animations where they are.

mod builder;
mod corners;
mod layer;
pub mod model;
mod node;
mod path;
mod reach;
mod shapes;
mod spinner;
mod surface;
#[cfg(test)]
mod tests;
mod transform;

use std::{cell::RefCell, time::Instant};

use meridian_canvas::NodeId;
use meridian_vulkan::Renderer;

use self::{
    builder::{EmittedImage, built},
    corners::{cut_to, round_stretched},
    model::{CachedElements, CachedImage, ElementsKey, Model, Resources, Sight},
    reach::slot_stamp_for_root,
    surface::{faded, marker, stretched, whole},
    transform::Placing,
};
pub use self::{
    corners::{CornerSplice, PendingCorners, shape_corners},
    layer::{Layer, Layers},
    shapes::Shapes,
};
use super::{
    OutputElement,
    glass::{Contrast, Placed},
    icon::Icons,
    raster::Rasterizer,
    rounded::Radii,
    target::Target,
    text::Glyphs,
};
use crate::{
    geometry::{Logical, Physical, Point, Rectangle, Scale},
    scene::Id,
};

// Deviations past which a blur leaves less than a byte of alpha, as
// `box_shadow.frag` has it.
const REACH: f64 = 4.0;

/// What a frame draws with: when it is drawn, in what colors, and what of
/// the output it draws, in its pixels; none when that is all of what is
/// drawn.
#[derive(Debug, Clone, Copy)]
pub struct Painting<'a> {
    pub now: Instant,
    pub target: &'a Target,
    pub area: Option<Rectangle<i32, Physical>>,
    pub glyphs: &'a Glyphs,
    pub icons: &'a Icons,
    /// What glyphs and shapes are rasterized with.
    pub raster: &'a RefCell<Rasterizer>,
    /// The rounded shape of the window it is drawn in, which it is cut to.
    pub shape: Option<(Rectangle<f64, Physical>, Radii)>,
    /// How much larger than at its own scale it is drawn, as a window is in
    /// the overview.
    pub stretch: Scale<f64>,
    /// Resolution scale in `(0.0, 1.0]` used when baking stretched backing
    /// textures relative to the canvas' own scale.
    pub stretch_resolution: f64,
    /// Whether it goes into a display's frame.
    pub display: bool,
    /// Defer rounded corner clipping for corners overlapped by glass or
    /// multiple runs until the caller resolves glass and invokes
    /// [`shape_corners`].
    pub defer_glass_corners: bool,
}

/// A pane of glass of a canvas, as it was last drawn: its element, which
/// draws nothing, marks where among an output's elements the blur of what
/// is under it goes.
#[derive(Debug, Clone, Copy)]
pub struct GlassPane {
    pub id: Id,
    pub placed: Placed,
    /// The same in the surface's coordinates, for a picture of it.
    pub shape: super::glass::Shape,
    pub contrast: Contrast,
    pub frost: u32,
    pub behind_window: bool,
    /// Enclosing rounded window clip in output pixels when the canvas was cut
    /// to a window shape.
    pub clip: Option<(Rectangle<f64, Physical>, [f64; 4])>,
    /// Number of immediately underlying elements in the same group (outer
    /// shadows and outer hairlines) that belong to this glass surface and must
    /// be excluded from its backdrop blur.
    pub skip_below: usize,
    /// Union of resting and animated output extents while an ancestor group
    /// scales or translates, so desktop glass backdrops allocate and blur once.
    pub room: Option<Rectangle<i32, Physical>>,
}

/// Where the canvas goes on the output: its origin in the output's pixels,
/// and the output's scale.
#[derive(Debug, Clone, Copy)]
pub struct Spot {
    pub origin: Point<f64, Physical>,
    pub scale: Scale<f64>,
    pub alpha: f32,
}

impl Spot {
    fn logical(&self, rect: Rectangle<f64, Logical>) -> Rectangle<f64, Logical> {
        let origin = Point::<f64, Logical>::from((
            self.origin.x / self.scale.x,
            self.origin.y / self.scale.y,
        ));
        Rectangle::new(rect.loc + origin, rect.size)
    }

    fn exact(&self, rect: Rectangle<f64, Logical>) -> Rectangle<f64, Physical> {
        Rectangle::new(
            (
                self.origin.x + rect.loc.x * self.scale.x,
                self.origin.y + rect.loc.y * self.scale.y,
            )
                .into(),
            (rect.size.w * self.scale.x, rect.size.h * self.scale.y).into(),
        )
    }

    fn surface(&self, rect: Rectangle<f64, Physical>) -> Rectangle<f64, Logical> {
        Rectangle::new(
            (
                (rect.loc.x - self.origin.x) / self.scale.x,
                (rect.loc.y - self.origin.y) / self.scale.y,
            )
                .into(),
            (rect.size.w / self.scale.x, rect.size.h / self.scale.y).into(),
        )
    }

    fn snapped(&self, placing: Placing) -> Placing {
        let whole = |offset: f64, scale: f64| (offset * scale).round() / scale;
        Placing {
            offset: (
                whole(placing.offset.0, self.scale.x),
                whole(placing.offset.1, self.scale.y),
            ),
            scale: placing.scale,
        }
    }

    fn physical(&self, rect: Rectangle<f64, Logical>) -> Rectangle<i32, Physical> {
        let exact = self.exact(rect);
        // Nudge exact half-pixels past 1-ULP division drift from `Spot::snapped`
        // at non-dyadic scales like 1.75x so half-steps round consistently.
        let round = |value: f64| (value + value.signum() * 1e-9).round() as i32;
        let loc = Point::from((round(exact.loc.x), round(exact.loc.y)));
        let end = Point::from((
            round(exact.loc.x + exact.size.w),
            round(exact.loc.y + exact.size.h),
        ));
        Rectangle::new(loc, (end - loc).to_size())
    }
}

/// A canvas' elements, topmost first, none outside its surface: groups
/// that need a picture of their own drawn into one first.
pub fn elements(
    canvas: &mut Model,
    resources: &Resources,
    renderer: &mut Renderer,
    spot: Spot,
    painting: Painting<'_>,
) -> Vec<OutputElement> {
    let Some(root) = canvas.tree.root() else {
        canvas.pictures.elements = None;
        canvas.pictures.last_elements_key = None;
        canvas.content_stamp = None;
        canvas.pending_corners = None;
        canvas.stretched = false;
        return Vec::new();
    };
    let own_scale = canvas.draw_for(Sight {
        scale: Scale::from((
            spot.scale.x / painting.stretch.x,
            spot.scale.y / painting.stretch.y,
        )),
        target: *painting.target,
        display: painting.display,
    });
    canvas.pictures.drawn = Some(painting.now);
    canvas.drawn_at(painting.now);
    canvas.window = painting.shape.map(|(rect, _)| rect);
    let surface = spot.physical(whole(canvas));
    let Some(shown) = painting
        .area
        .map_or(Some(surface), |area| area.intersection(surface))
    else {
        return Vec::new();
    };
    // A surface no larger than the output is drawn whole, off it too: one
    // moving across its edge, as a window sliding to another workspace
    // does, then translates its cached group pictures without re-rasterizing,
    // at another size, every frame.
    let fits = painting
        .area
        .is_none_or(|area| surface.size.w <= area.size.w && surface.size.h <= area.size.h);
    let bounds = if fits { surface } else { shown };
    let stretching = painting.stretch != Scale::from(1.0);
    canvas.stretched = stretching;
    canvas.surface_alpha = spot.alpha;
    let live_slot_stamp = slot_stamp_for_root(canvas, resources, root);
    let stamp_key =
        (!canvas.animating() && !canvas.spinning && canvas.spinner_count == 0).then(|| {
            elements_key(
                canvas,
                resources,
                renderer,
                (root, spot, painting),
                (bounds, surface),
            )
        });
    let key = (!stretching).then_some(stamp_key).flatten();
    if let Some(key) = key
        && let Some(cached) = cached_elements_hit(
            canvas,
            resources,
            &key,
            live_slot_stamp,
            (spot, surface.loc),
            own_scale,
            painting.now,
        )
    {
        return cached;
    }
    let promote = key.is_some() && canvas.pictures.last_elements_key == key;
    if !stretching {
        canvas.pictures.elements = None;
        canvas.pictures.last_elements_key = None;
    }
    let stretched_key = stretching
        .then(|| {
            (!canvas.animating()
                && !canvas.spinning
                && canvas.spinner_count == 0
                && !renderer.device_lost())
            .then(|| {
                stretched_stamp(
                    canvas,
                    resources,
                    renderer,
                    (root, own_scale, painting),
                    live_slot_stamp,
                )
            })
        })
        .flatten();
    let (drawn, emitted_images, baked_live_slot) = render_elements(
        canvas,
        resources,
        renderer,
        (root, spot, own_scale, painting),
        (bounds, surface, stretching, stretched_key),
    );
    update_elements_cache(
        canvas,
        resources,
        renderer,
        (&drawn, &emitted_images, baked_live_slot),
        (stamp_key, live_slot_stamp, promote, stretching),
        (spot, surface.loc, own_scale, painting),
    );
    drawn
}

fn update_elements_cache(
    canvas: &mut Model,
    resources: &Resources,
    renderer: &Renderer,
    (drawn, emitted_images, baked_live_slot): (&[OutputElement], &[EmittedImage], bool),
    (stamp_key, live_slot_stamp, promote, stretching): (Option<ElementsKey>, u64, bool, bool),
    (spot, surface_loc, own_scale, painting): (
        Spot,
        Point<i32, Physical>,
        Scale<f64>,
        Painting<'_>,
    ),
) {
    let live_images = collect_live_images(drawn, emitted_images);
    let unindexed_held = drawn.iter().enumerate().any(|(index, element)| {
        element.held.is_some() && !live_images.iter().any(|image| image.index == index)
    });
    let missing_live_slot = emitted_images.iter().any(|emitted| {
        resources.is_slot(emitted.image_id)
            && !live_images
                .iter()
                .any(|image| image.image_id == emitted.image_id)
    });
    let stable_stamp = stamp_key.filter(|key| {
        !canvas.animating()
            && !canvas.spinning
            && canvas.spinner_count == 0
            && !renderer.device_lost()
            && painting.glyphs.changes() == key.glyphs
            && painting.icons.changes() == key.icons
            && !unindexed_held
    });
    canvas.content_stamp = stable_stamp.map(|key| content_stamp(&key, own_scale, live_slot_stamp));
    if let Some(key) = stable_stamp.filter(|_| !stretching) {
        canvas.pictures.last_elements_key = Some(key);
        if promote {
            let cached_elements = drawn
                .iter()
                .map(|element| {
                    let mut stored = element.clone();
                    stored.held = None;
                    stored
                })
                .collect();
            canvas.pictures.elements = Some(CachedElements {
                key,
                origin: spot.origin,
                surface_loc,
                elements: cached_elements,
                live_images,
                slot_stamp: (baked_live_slot || missing_live_slot).then_some(live_slot_stamp),
                glass: canvas.glass.clone(),
                pending_corners: canvas.pending_corners,
                active_layers: canvas.pictures.layers.active_keys(),
            });
        }
    }
}

fn collect_live_images(
    drawn: &[OutputElement],
    emitted_images: &[EmittedImage],
) -> Vec<CachedImage> {
    if emitted_images.is_empty() {
        return Vec::new();
    }
    drawn
        .iter()
        .enumerate()
        .filter_map(|(index, element)| {
            let info = emitted_images
                .iter()
                .find(|emitted| emitted.element_id == element.id)?;
            element.draw.sampled()?;
            Some(CachedImage {
                index,
                image_id: info.image_id,
                size: info.size,
                alpha: info.alpha,
            })
        })
        .collect()
}

fn cached_elements_hit(
    canvas: &mut Model,
    resources: &Resources,
    key: &ElementsKey,
    live_slot_stamp: u64,
    (spot, surface_loc): (Spot, Point<i32, Physical>),
    own_scale: Scale<f64>,
    now: Instant,
) -> Option<Vec<OutputElement>> {
    let layers = &canvas.pictures.layers;
    let cached = canvas.pictures.elements.as_mut().filter(|cached| {
        if &cached.key != key || !layers.has_all(&cached.active_layers) {
            return false;
        }
        if cached
            .slot_stamp
            .is_some_and(|stamp| stamp != live_slot_stamp)
        {
            return false;
        }
        let delta = surface_loc - cached.surface_loc;
        ((spot.origin.x - cached.origin.x) - f64::from(delta.x)).abs() < 1e-4
            && ((spot.origin.y - cached.origin.y) - f64::from(delta.y)).abs() < 1e-4
    })?;
    for image in &cached.live_images {
        let picture = resources.image(image.image_id)?;
        if picture.texture.size() != image.size || picture.texture.format().alpha != image.alpha {
            return None;
        }
    }
    for image in &cached.live_images {
        let picture = resources.image(image.image_id)?;
        let sampled = cached.elements[image.index].draw.sampled_mut()?;
        sampled.image = picture.texture.clone();
        sampled.content.clone_from(&picture.content);
    }
    let delta = surface_loc - cached.surface_loc;
    let mut cached_elements = cached.elements.clone();
    for image in &cached.live_images {
        let picture = resources.image(image.image_id)?;
        cached_elements[image.index].held.clone_from(&picture.held);
    }
    let mut cached_glass = cached.glass.clone();
    let mut cached_pending_corners = cached.pending_corners;
    let active_layers = cached.active_layers.clone();
    if delta != Point::default() {
        for element in &mut cached_elements {
            *element = element.clone().moved(delta);
        }
        let shift = delta.to_f64();
        for pane in &mut cached_glass {
            pane.placed.rect.loc += shift;
            if let Some((clip_rect, _)) = &mut pane.clip {
                clip_rect.loc += shift;
            }
            if let Some(room) = &mut pane.room {
                room.loc += delta;
            }
        }
        if let Some(pending) = &mut cached_pending_corners {
            pending.whole.loc += delta;
            for corner in pending.corners.iter_mut().flatten() {
                corner.loc += delta;
            }
        }
    }
    canvas.glass = cached_glass;
    canvas.pending_corners = cached_pending_corners;
    canvas.content_stamp = Some(content_stamp(key, own_scale, live_slot_stamp));
    refresh_marks(canvas, spot);
    canvas.pictures.layers.touch_active(
        &active_layers,
        now,
        model::PICTURES_KEPT_FOR,
        layer::MAX_INACTIVE_LAYER_BYTES,
    );
    Some(cached_elements)
}

fn render_elements(
    canvas: &mut Model,
    resources: &Resources,
    renderer: &mut Renderer,
    (root, spot, own_scale, painting): (NodeId, Spot, Scale<f64>, Painting<'_>),
    (bounds, surface, stretching, stretched_key): (
        Rectangle<i32, Physical>,
        Rectangle<i32, Physical>,
        bool,
        Option<u64>,
    ),
) -> (Vec<OutputElement>, Vec<EmittedImage>, bool) {
    let (mut drawn, mut emitted_images, mut baked_live_slot) = if stretching {
        (
            stretched(
                canvas,
                resources,
                renderer,
                (root, spot, own_scale, painting),
                stretched_key,
            ),
            Vec::new(),
            false,
        )
    } else {
        let out = built(
            canvas,
            resources,
            renderer,
            root,
            spot,
            painting,
            (bounds, surface),
        );
        (out.elements, out.emitted_images, out.baked_live_slot)
    };
    if let Some(shape) = painting.shape {
        if stretching {
            drawn = round_stretched(canvas, renderer, drawn, (shape, spot));
        } else {
            let live_slot_ids: Vec<Id> = emitted_images
                .iter()
                .filter(|emitted| resources.is_slot(emitted.image_id))
                .map(|emitted| emitted.element_id)
                .collect();
            let (cut, corner_baked_slot) = cut_to(
                canvas,
                renderer,
                drawn,
                (shape, spot),
                bounds,
                painting.defer_glass_corners,
                &live_slot_ids,
            );
            drawn = cut;
            baked_live_slot |= corner_baked_slot;
        }
    } else {
        canvas.pictures.shaped.clear();
        canvas.pending_corners = None;
    }
    if spot.alpha < 1.0 && !stretching {
        if emitted_images
            .iter()
            .any(|emitted| resources.is_slot(emitted.image_id))
        {
            baked_live_slot = true;
        }
        emitted_images.clear();
        drawn = faded(canvas, renderer, drawn, spot.alpha, bounds, painting.now);
    }
    if canvas.pending_corners.is_some() {
        drawn.push(marker(canvas.ceiling, surface.loc));
    }
    drawn.reverse();
    for element in &mut drawn {
        element.clip_to(surface);
    }
    (drawn, emitted_images, baked_live_slot)
}

pub(super) fn refresh_marks(canvas: &mut Model, spot: Spot) {
    if let Some(gauge) = canvas.gauge.as_mut() {
        gauge.placed = Some(spot.exact(gauge.rect));
    }
    if let Some(tint) = canvas.tint.as_mut() {
        tint.placed = Some(spot.exact(tint.rect));
    }
}

fn rect_bits<Kind>(rect: Rectangle<f64, Kind>) -> [u64; 4] {
    [
        rect.loc.x.to_bits(),
        rect.loc.y.to_bits(),
        rect.size.w.to_bits(),
        rect.size.h.to_bits(),
    ]
}

fn shape_rel_bits(
    shape: Option<(Rectangle<f64, Physical>, Radii)>,
    surface_loc: Point<i32, Physical>,
) -> Option<([i32; 4], [u64; 2], [u64; 4])> {
    shape.map(|(rect, radii)| {
        let loc = rect.loc.to_i32_round();
        let end = (rect.loc + rect.size.to_point()).to_i32_round();
        (
            [
                loc.x - surface_loc.x,
                loc.y - surface_loc.y,
                end.x - loc.x,
                end.y - loc.y,
            ],
            [rect.size.w.to_bits(), rect.size.h.to_bits()],
            [
                radii.top_left.to_bits(),
                radii.top_right.to_bits(),
                radii.bottom_right.to_bits(),
                radii.bottom_left.to_bits(),
            ],
        )
    })
}

fn fract_bits(value: f64) -> u64 {
    let f = value - value.floor();
    // Normalize -0.0 and tiny roundoff near 1.0 to +0.0.
    let normalized = if f.abs() < 1e-6 || (1.0 - f).abs() < 1e-6 {
        0.0
    } else {
        f
    };
    normalized.to_bits()
}

fn elements_key(
    canvas: &Model,
    resources: &Resources,
    renderer: &Renderer,
    (root, spot, painting): (NodeId, Spot, Painting<'_>),
    (bounds, surface): (Rectangle<i32, Physical>, Rectangle<i32, Physical>),
) -> ElementsKey {
    let root_changed = canvas
        .tree
        .get(root)
        .map_or(0, meridian_canvas::Node::changed);
    let bounds_rel = Rectangle::new(bounds.loc - surface.loc, bounds.size);
    ElementsKey {
        root,
        root_changed,
        resources: resources.changes(),
        icons: painting.icons.changes(),
        glyphs: painting.glyphs.changes(),
        hinting: painting.glyphs.hinting(),
        origin_fract: (fract_bits(spot.origin.x), fract_bits(spot.origin.y)),
        scale: (spot.scale.x.to_bits(), spot.scale.y.to_bits()),
        alpha: spot.alpha.to_bits(),
        bounds_rel,
        surface_size: surface.size,
        target: *painting.target,
        display: painting.display,
        defer_glass_corners: painting.defer_glass_corners,
        shape_rel: shape_rel_bits(painting.shape, surface.loc),
        simple_corners: renderer.simple_corners,
        floor: canvas.floor,
        ceiling: canvas.ceiling,
        gauge: canvas.gauge.map(|marked| rect_bits(marked.rect)),
        tint: canvas.tint.map(|marked| rect_bits(marked.rect)),
    }
}

fn stretched_stamp(
    canvas: &Model,
    resources: &Resources,
    renderer: &Renderer,
    (root, own_scale, painting): (NodeId, Scale<f64>, Painting<'_>),
    live_slot_stamp: u64,
) -> u64 {
    let root_changed = canvas
        .tree
        .get(root)
        .map_or(0, meridian_canvas::Node::changed);
    let (width, height) = canvas.tree.size();
    let mix = |acc: u64, value: u64| (acc ^ value).wrapping_mul(0x0000_0100_0000_01B3);
    let mut hash = 0xCBF2_9CE4_8422_2325_u64;
    hash = mix(hash, u64::from(root.0.get()));
    hash = mix(hash, root_changed);
    hash = mix(hash, u64::from(width));
    hash = mix(hash, u64::from(height));
    hash = mix(hash, resources.changes());
    hash = mix(hash, live_slot_stamp);
    hash = mix(hash, painting.icons.changes());
    hash = mix(hash, painting.glyphs.changes());
    hash = mix(hash, painting.glyphs.hinting() as u64);
    hash = mix(hash, own_scale.x.to_bits());
    hash = mix(hash, own_scale.y.to_bits());
    hash = mix(
        hash,
        layer::sanitize_bake_scale(painting.stretch_resolution).to_bits(),
    );
    hash = mix(hash, u64::from(painting.display));
    hash = mix(hash, u64::from(renderer.simple_corners));
    hash = mix(hash, painting.target.white().to_bits().into());
    hash
}

fn content_stamp(key: &ElementsKey, own_scale: Scale<f64>, live_slot_stamp: u64) -> u64 {
    let mix = |acc: u64, value: u64| (acc ^ value).wrapping_mul(0x0000_0100_0000_01B3);
    let mut hash = 0xCBF2_9CE4_8422_2325_u64;
    hash = mix(hash, u64::from(key.root.0.get()));
    hash = mix(hash, key.root_changed);
    hash = mix(hash, key.resources);
    hash = mix(hash, live_slot_stamp);
    hash = mix(hash, key.icons);
    hash = mix(hash, key.glyphs);
    hash = mix(hash, key.hinting as u64);
    hash = mix(hash, own_scale.x.to_bits());
    hash = mix(hash, own_scale.y.to_bits());
    hash = mix(hash, u64::from(key.display));
    hash = mix(hash, u64::from(key.simple_corners));
    hash = mix(hash, key.target.white().to_bits().into());
    hash
}

fn premultiplied(color: [f32; 4], painting: Painting<'_>) -> [f32; 4] {
    painting.target.color(crate::svg::premultiplied(color))
}
