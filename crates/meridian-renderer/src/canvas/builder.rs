//! Canvas tree traversal, group culling, sticky positioning, and offscreen
//! group compositing.

mod cache;
mod composite;
mod groups;

use std::cell::RefCell;

use foldhash::{HashSet, HashSetExt};
use meridian_canvas::{Group, Icon, Image, NodeData, NodeId, Paint, Path, Text, limits};
use meridian_vulkan::Renderer;

pub(super) use self::cache::{EmittedImage, GroupCache};
use self::{
    composite::GroupComposite,
    groups::{faded_extent, faded_sides},
};
use super::{
    GlassPane, Painting, Spot,
    layer::{self, Layers, Look},
    model::{Model, PICTURES_KEPT_FOR, Resources},
    node::{cast, look, pane, picture, rectangle, rim},
    path::{masked_by, outlined},
    premultiplied,
    reach::Reach,
    shapes::{Shape, Shapes},
    spinner,
    surface::marker,
    transform::{Placing, Resize, Turn},
};
use crate::{
    OutputElement,
    geometry::{Physical, Point, Rectangle},
    ink_shadow::{self, GlassCoverage, InkShadow},
    raster::Rule,
    scene::{Draw, Element, Id, Sampled},
    text::{Run, piece},
};

pub(super) struct BuiltOutput {
    pub elements: Vec<OutputElement>,
    pub emitted_images: Vec<EmittedImage>,
    pub baked_live_slot: bool,
}

pub(super) fn built(
    canvas: &mut Model,
    resources: &Resources,
    renderer: &mut Renderer,
    root: NodeId,
    spot: Spot,
    painting: Painting<'_>,
    (bounds, surface): (Rectangle<i32, Physical>, Rectangle<i32, Physical>),
) -> BuiltOutput {
    let mut layers = std::mem::take(&mut canvas.pictures.layers);
    layers.begin_frame();
    let mut shapes = std::mem::take(&mut canvas.pictures.shapes);
    let mut group_cache = std::mem::take(&mut canvas.pictures.group_cache);
    group_cache.begin_frame();
    let reach_scratch = std::mem::take(&mut canvas.reach_scratch);
    let mut building = Building {
        canvas,
        resources,
        layers: &mut layers,
        shapes: &mut shapes,
        group_cache: &mut group_cache,
        emitted_images: Vec::new(),
        baked_live_slot: false,
        glass: Vec::new(),
        glass_ids: HashSet::new(),
        renderer,
        spot,
        painting,
        bounds,
        surface,
        spinning: false,
        cuts: Vec::new(),
        clips: Vec::new(),
        stuck: Vec::new(),
        reach: Reach::with_scratch(canvas, painting.now, reach_scratch),
        in_tiles: false,
        in_flight: false,
        glass_coverage: GlassCoverage::default(),
        group_opacity: 1.0,
        own_underlay: 0,
    };
    let whole = Placing {
        offset: (0.0, 0.0),
        scale: (1.0, 1.0),
    };
    let mut drawn = Vec::new();
    building.node(root, whole, 1, &mut drawn);
    building.rasterize();
    let glass = std::mem::take(&mut building.glass);
    let emitted_images = std::mem::take(&mut building.emitted_images);
    let baked_live_slot = building.baked_live_slot;
    let spinning = building.spinning;
    let reach_scratch = building.reach.into_scratch();
    layers.evict_inactive(
        painting.now,
        PICTURES_KEPT_FOR,
        layer::MAX_INACTIVE_LAYER_BYTES,
    );
    canvas.pictures.layers = layers;
    shapes.keep_drawn();
    canvas.pictures.shapes = shapes;
    group_cache.evict_unused();
    canvas.pictures.group_cache = group_cache;
    canvas.reach_scratch = reach_scratch;
    if let Some(gauge) = canvas.gauge.as_mut() {
        gauge.placed = Some(spot.exact(gauge.rect));
    }
    if let Some(tint) = canvas.tint.as_mut() {
        tint.placed = Some(spot.exact(tint.rect));
    }
    if !glass.is_empty() || canvas.gauge.is_some() || canvas.tint.is_some() {
        // What is behind the canvas starts under its floor. Its panes stay
        // where they are among what it draws: glass blurs what is under it.
        drawn.insert(0, marker(canvas.floor, surface.loc));
    }
    canvas.glass = glass;
    canvas.spinning = spinning;
    BuiltOutput {
        elements: drawn,
        emitted_images,
        baked_live_slot,
    }
}

#[derive(Default)]
struct Over {
    tiles: Option<(Point<i32, Physical>, Rectangle<i32, Physical>)>,
    source: Option<layer::Source>,
    kept: Option<(Point<i32, Physical>, [f32; 4])>,
    within: Option<Rectangle<i32, Physical>>,
    has_glass: bool,
}

#[derive(Clone, Copy)]
struct GroupCutScope {
    kept: Option<[f32; 4]>,
    whole: bool,
    within: Option<Rectangle<i32, Physical>>,
    bounds: Rectangle<i32, Physical>,
}

struct PreparedGroup {
    resize_info: Option<(Placing, Resize)>,
    resize: Option<(Placing, Resize)>,
    turn: Option<Turn>,
    placed: Placing,
    bounds: Rectangle<i32, Physical>,
    unsnapped: bool,
    cut: Option<(meridian_canvas::Clip, Rectangle<i32, Physical>)>,
    over: Over,
}

type Clipped = (f64, Rectangle<i32, Physical>);

pub(super) struct Building<'a, 'b> {
    pub(super) canvas: &'a Model,
    pub(super) resources: &'a Resources,
    pub(super) layers: &'a mut Layers,
    pub(super) shapes: &'a mut Shapes,
    pub(super) group_cache: &'a mut GroupCache,
    pub(super) emitted_images: Vec<EmittedImage>,
    pub(super) baked_live_slot: bool,
    pub(super) glass: Vec<GlassPane>,
    pub(super) glass_ids: HashSet<Id>,
    pub(super) renderer: &'a mut Renderer,
    pub(super) spot: Spot,
    pub(super) painting: Painting<'b>,
    pub(super) bounds: Rectangle<i32, Physical>,
    pub(super) surface: Rectangle<i32, Physical>,
    pub(super) spinning: bool,
    pub(super) cuts: Vec<Rectangle<i32, Physical>>,
    pub(super) clips: Vec<Clipped>,
    pub(super) stuck: Vec<(Id, usize)>,
    pub(super) reach: Reach<'a>,
    pub(super) in_tiles: bool,
    pub(super) in_flight: bool,
    pub(super) glass_coverage: GlassCoverage,
    pub(super) group_opacity: f32,
    pub(super) own_underlay: usize,
}

impl Building<'_, '_> {
    fn node(&mut self, id: NodeId, placing: Placing, depth: usize, drawn: &mut Vec<OutputElement>) {
        let canvas = self.canvas;
        let Ok(node) = canvas.tree.get(id) else {
            return;
        };
        let ids = node.attached.ids;
        let (spot, painting) = (self.spot, self.painting);
        let data = canvas.shown(id, &node.data, painting.now);
        let before = drawn.len();
        let mut underlay = false;
        match &*data {
            NodeData::Group(group) if group.sticky.is_some() => {
                let shown_bounds = self.bounds;
                let sticks_in = self.sticks_in();
                if let Some(at) = sticks_in {
                    self.bounds = self.clips[at].1;
                }
                let first = drawn.len();
                self.group(id, group, placing, depth, drawn);
                if let Some(at) = sticks_in {
                    self.stuck
                        .extend(drawn[first..].iter().map(|element| (element.id, at)));
                }
                self.bounds = shown_bounds;
            }
            NodeData::Group(group) => self.group(id, group, placing, depth, drawn),
            NodeData::Rectangle(filled) => {
                rectangle(drawn, ids, filled, placing, spot, painting);
                if self.glass_coverage.has_glass() {
                    let min_alpha = filled
                        .bottom
                        .map_or(filled.color[3], |bottom| filled.color[3].min(bottom[3]));
                    if min_alpha * self.group_opacity >= ink_shadow::MIN_OPAQUE_COVER_ALPHA {
                        let cover = spot.physical(placing.rect(filled.rect));
                        if let Some(clipped) = cover.intersection(self.bounds) {
                            self.glass_coverage.push_opaque_cover(clipped);
                        }
                    }
                }
            }
            NodeData::Image(image) => {
                if let Some((element, size, alpha)) = self.image(ids[0], image, placing) {
                    self.emitted_images.push(EmittedImage {
                        element_id: ids[0],
                        image_id: image.image,
                        size,
                        alpha,
                    });
                    drawn.push(element);
                }
            }
            NodeData::Shadow(shadow) => {
                drawn.extend(cast(ids[0], shadow, placing, spot, painting));
                underlay = !shadow.inset;
            }
            NodeData::Rim(spec) => {
                drawn.extend(rim(ids[0], spec, placing, spot, painting));
                underlay = spec.outer;
            }
            NodeData::Glass(glass) => self.glass_node(id, ids[0], glass, placing, drawn),
            NodeData::Text(text) => self.text(id, &node.attached.runs, text, placing, drawn),
            NodeData::Path(path) => self.path(id, ids[0], path, placing, drawn),
            NodeData::Icon(icon) => drawn.extend(self.icon(ids[0], icon, placing)),
            NodeData::Spinner(spinning) => {
                let clock = canvas
                    .spinners
                    .get(&id)
                    .copied()
                    .unwrap_or_else(|| spinner::SpinnerClock::start(painting.now));
                let element = spinner::element(
                    ids[0],
                    spinning,
                    clock,
                    canvas.pace,
                    placing,
                    spot,
                    painting,
                );
                self.spinning |= element.is_some();
                drawn.extend(element);
            }
        }
        if underlay {
            self.own_underlay += drawn.len() - before;
        } else {
            self.own_underlay = 0;
        }
    }

    fn glass_node(
        &mut self,
        node_id: NodeId,
        id: Id,
        glass: &meridian_canvas::Glass,
        placing: Placing,
        drawn: &mut Vec<OutputElement>,
    ) {
        let skip_below = std::mem::take(&mut self.own_underlay);
        let snap = !self.in_flight
            && !self.canvas.channel_moving(
                node_id,
                meridian_canvas::Channel::Bounds,
                self.painting.now,
            );
        let Some(mut pane) = pane(id, glass, placing, self.spot, snap) else {
            return;
        };
        pane.skip_below = skip_below;
        if pane.contrast.is_adaptive()
            && pane.frost > 0
            && pane.placed.opacity * self.group_opacity > 0.0
            && let Some(clipped) = pane.placed.rect.to_i32_up().intersection(self.bounds)
        {
            self.glass_coverage.push_adaptive_glass(clipped);
        }
        drawn.push(marker(pane.id, pane.placed.rect.loc.to_i32_round()));
        self.glass_ids.insert(pane.id);
        self.glass.push(pane);
    }

    fn image(
        &self,
        id: Id,
        image: &Image,
        placing: Placing,
    ) -> Option<(OutputElement, (u32, u32), bool)> {
        let Some(tint) = image.tint else {
            let held = self.resources.image(image.image)?;
            let size = held.texture.size();
            let alpha = held.texture.format().alpha;
            return picture(self.resources, id, image, placing, self.spot)
                .map(|element| (element, size, alpha));
        };
        let held = self.resources.image(image.image).cloned()?;
        let area = placing.rect(image.rect);
        let geometry = self.spot.physical(area);
        if geometry.is_empty() {
            return None;
        }
        let (width, height) = held.texture.size();
        let alpha = held.texture.format().alpha;
        let full_src = Rectangle::from_size((f64::from(width), f64::from(height)).into());
        let src = image.source.map_or(full_src, |source| {
            Rectangle::new(
                (f64::from(source.x), f64::from(source.y)).into(),
                (f64::from(source.width), f64::from(source.height)).into(),
            )
        });
        let sampled = Sampled {
            image: held.texture,
            src,
            transform: crate::geometry::Transform::of_wire(u32::from(image.transform.wire())),
            content: held.content,
        };
        let painting = self.painting;
        let color = premultiplied(tint, painting);
        let full_texture = src == full_src && image.transform == meridian_canvas::Transform::Normal;
        let scale = (placing.scale.0 * self.spot.scale.x).min(placing.scale.1 * self.spot.scale.y);
        let shadow = (full_texture && self.glass_coverage.over_glass(geometry))
            .then(|| InkShadow::for_ink(tint, scale, painting.target))
            .flatten();
        let mut element = ink_shadow::symbolic_icon(id, geometry, sampled, color, shadow);
        element.held = held.held;
        Some((element, (width, height), alpha))
    }

    fn icon(&self, id: Id, icon: &Icon, placing: Placing) -> Option<OutputElement> {
        let rect = placing.rect(icon.rect);
        let geometry = self.spot.physical(rect);
        if geometry.is_empty() {
            return None;
        }
        let painting = self.painting;
        let drawing = crate::icon::scaled_icon_pixels(
            crate::geometry::Size::from((f64::from(icon.rect.width), f64::from(icon.rect.height))),
            placing.scale,
            self.spot.scale,
        );
        let found = painting.icons.icon(&icon.names, drawing)?;
        let (width, height) = found.texture.size();
        let sampled = Sampled {
            image: found.texture,
            src: Rectangle::from_size((f64::from(width), f64::from(height)).into()),
            transform: crate::geometry::Transform::Normal,
            content: None,
        };
        if found.symbolic {
            let colors = icon.palette.map(|color| premultiplied(color, painting));
            let scale =
                (placing.scale.0 * self.spot.scale.x).min(placing.scale.1 * self.spot.scale.y);
            let shadow = self
                .glass_coverage
                .over_glass(geometry)
                .then(|| InkShadow::for_ink(icon.palette[0], scale, painting.target))
                .flatten();
            return Some(ink_shadow::palette_icon(
                id, geometry, sampled, colors, shadow,
            ));
        }
        Some(Element::new(id, geometry, Draw::Texture(sampled)))
    }

    fn path(
        &mut self,
        id: NodeId,
        element: Id,
        path: &Path,
        placing: Placing,
        drawn: &mut Vec<OutputElement>,
    ) {
        let color = match &path.paint {
            Paint::Fill { color, .. } => *color,
            Paint::Stroke(stroke) => stroke.color,
        };
        if color[3] <= 0.0 {
            return;
        }
        let (spot, painting) = (self.spot, self.painting);
        let at = (
            spot.origin.x + placing.offset.0 * spot.scale.x,
            spot.origin.y + placing.offset.1 * spot.scale.y,
        );
        let base = Point::<i32, Physical>::from((at.0.floor() as i32, at.1.floor() as i32));
        let placed = [
            placing.scale.0 * spot.scale.x,
            placing.scale.1 * spot.scale.y,
            at.0 - at.0.floor(),
            at.1 - at.1.floor(),
        ];
        let shape = Shape::Path {
            elements: &path.elements,
            paint: &path.paint,
            placed,
        };
        let coverage = self.shapes.coverage(
            self.renderer,
            &mut painting.raster.borrow_mut(),
            ((id, 0), shape),
            from_base(self.bounds, base),
            || outlined(path, placed),
        );
        match coverage {
            Ok(Some((texture, shown))) => drawn.push(masked_by(
                element,
                texture,
                to_base(shown, base),
                premultiplied(color, painting),
            )),
            Ok(None) => {}
            Err(error) => tracing::warn!("cannot rasterize a canvas path: {error}"),
        }
    }

    fn text(
        &mut self,
        id: NodeId,
        runs: &RefCell<Vec<Id>>,
        text: &Text,
        placing: Placing,
        drawn: &mut Vec<OutputElement>,
    ) {
        let Some(face) = self.resources.font(text.font).cloned() else {
            return;
        };
        if text.color[3] <= 0.0 {
            return;
        }
        let (spot, painting) = (self.spot, self.painting);
        let across = placing.scale.0 * spot.scale.x;
        let down = placing.scale.1 * spot.scale.y;
        let run = Run {
            foreground: text.color,
            face: &face,
            ppem: f64::from(text.size) * down,
            stretch: across / down,
            skew: text.skew,
            embolden: text.embolden,
        };
        let pens = text.glyphs.iter().map(|glyph| {
            let at = placing.at(
                text.origin.x + glyph.offset.x,
                text.origin.y + glyph.offset.y,
            );
            let pen = Point::from((
                spot.origin.x + at.0 * spot.scale.x,
                spot.origin.y + at.1 * spot.scale.y,
            ));
            (glyph.id, pen)
        });
        let glyphs = painting.glyphs;
        let (placed, large) = match glyphs.place(self.renderer, run, pens, self.bounds) {
            Ok(placed) => placed,
            Err(error) => {
                tracing::warn!("cannot rasterize a canvas text: {error}");
                return;
            }
        };
        let color = premultiplied(text.color, painting);
        let text_bounds = placed
            .iter()
            .filter(|glyph| !glyph.color)
            .map(|glyph| glyph.place)
            .reduce(Rectangle::merge);
        let shadow = text_bounds
            .filter(|&rect| self.glass_coverage.over_glass(rect))
            .and_then(|_| InkShadow::for_ink(text.color, across.min(down), painting.target));
        let mut runs = runs.borrow_mut();
        let mut count = ink_shadow::drawn_text(&placed, color, shadow, &mut runs, drawn);
        for (at, glyph) in (0..).zip(&large) {
            let base = glyph.place.loc;
            let coverage = self.shapes.coverage(
                self.renderer,
                &mut painting.raster.borrow_mut(),
                ((id, at), Shape::Glyph(glyph.key)),
                from_base(self.bounds, base),
                || {
                    let lines = glyphs.outline(&face, glyph);
                    Some((Rectangle::from_size(glyph.place.size), lines, Rule::NonZero))
                },
            );
            match coverage {
                Ok(Some((texture, shown))) => {
                    let element = piece(&mut runs, count);
                    count += 1;
                    drawn.push(masked_by(element, texture, to_base(shown, base), color));
                }
                Ok(None) => {}
                Err(error) => tracing::warn!("cannot rasterize a large glyph: {error}"),
            }
        }
    }

    pub(super) fn rasterize(&mut self) {
        let painting = self.painting;
        if let Err(error) = painting
            .glyphs
            .flush(self.renderer, &mut painting.raster.borrow_mut())
        {
            tracing::warn!("cannot rasterize a canvas text's glyphs: {error}");
        }
    }

    fn children(
        &mut self,
        children: &[NodeId],
        placed: Placing,
        (depth, within, clip): (usize, Option<Rectangle<i32, Physical>>, Option<Clipped>),
        drawn: &mut Vec<OutputElement>,
    ) -> bool {
        let clips = self.clips.len();
        self.clips.extend(clip);
        let spinning = std::mem::take(&mut self.spinning);
        let saved_underlay = std::mem::replace(&mut self.own_underlay, 0);
        let shown_bounds = self.bounds;
        // With nothing of it to draw, the sticky groups in it are drawn all
        // the same: they show in the bounds of the clip they keep in sight
        // in, over its tiles, wherever they lie.
        self.bounds = within.unwrap_or_default();
        for &child in children {
            if self.within_bounds(child, placed) || self.reach.sticks(child) {
                self.node(child, placed, depth + 1, drawn);
            }
        }
        self.bounds = shown_bounds;
        self.own_underlay = saved_underlay;
        self.clips.truncate(clips);
        let still = !self.spinning;
        self.spinning |= spinning;
        still
    }

    fn visit_group_children(
        &mut self,
        children: &[NodeId],
        placed: Placing,
        scope: (usize, Option<Rectangle<i32, Physical>>, Option<Clipped>),
        (in_tiles, unsnapped, opacity): (bool, bool, f32),
        drawn: &mut Vec<OutputElement>,
    ) -> bool {
        let was_in_tiles = self.in_tiles;
        let was_in_flight = self.in_flight;
        let saved_opacity = self.group_opacity;
        self.in_tiles = in_tiles;
        self.in_flight |= unsnapped;
        self.group_opacity *= opacity;
        let still = self.children(children, placed, scope, drawn);
        self.in_tiles = was_in_tiles;
        self.in_flight = was_in_flight;
        self.group_opacity = saved_opacity;
        still
    }

    fn group(
        &mut self,
        id: NodeId,
        group: &Group,
        placing: Placing,
        depth: usize,
        drawn: &mut Vec<OutputElement>,
    ) {
        if depth > limits::DEPTH || group.opacity <= 0.0 {
            return;
        }
        let Ok(node) = self.canvas.tree.get(id) else {
            return;
        };
        let cache_key = self.static_group_cache_key(id, node.changed(), placing);
        if let Some(key) = cache_key.as_ref()
            && self.apply_cached_group(id, key, drawn)
        {
            return;
        }
        self.build_group(
            id,
            node.children(),
            group,
            placing,
            depth,
            cache_key.as_ref(),
            drawn,
        );
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "group traversal passes node context, placement, cache key, and output list"
    )]
    fn build_group(
        &mut self,
        id: NodeId,
        children: &[NodeId],
        group: &Group,
        placing: Placing,
        depth: usize,
        cache_key: Option<&cache::GroupCacheKey>,
        drawn: &mut Vec<OutputElement>,
    ) {
        let mark = (
            self.emitted_images.len(),
            self.layers.touched_len(),
            self.shapes.drawn_len(),
        );
        let setup = self.prepare_group(id, group, placing);
        let panes_before = self.glass.len();
        // What is in it goes straight into `drawn`, so that an element is
        // not copied again at every group above it.
        let (first, cuts) = (drawn.len(), self.cuts.len());
        let (stuck_before, clips) = (self.stuck.len(), self.clips.len());
        let clip = setup
            .cut
            .map(|(clip, _)| (setup.placed.rect(clip.rect).loc.y, setup.bounds));
        let still = self.visit_group_children(
            children,
            setup.placed,
            (depth, setup.over.within, clip),
            (
                setup.over.tiles.is_some() && setup.over.source.is_some(),
                setup.unsnapped,
                group.opacity,
            ),
            drawn,
        );
        let cut_to = setup.cut.map(|(_, cut)| cut);
        let stuck = self.take_stuck(drawn, (first, stuck_before, clips), cut_to, group.opacity);
        self.apply_group_glass_room(
            id,
            group,
            placing,
            setup.resize_info,
            setup.resize.is_some(),
            panes_before,
        );
        self.finish_group(
            (id, children, group),
            &setup,
            (still, cache_key, mark),
            (first, cuts, panes_before),
            stuck,
            drawn,
        );
    }

    fn prepare_group(&mut self, id: NodeId, group: &Group, placing: Placing) -> PreparedGroup {
        // While it is scaled on its way, subtrees with text, paths, or layer
        // effects are drawn once at their target scale and scaled as a picture;
        // pure GPU primitives (icons, images, rounded rects) scale directly
        // without allocating offscreen layers.
        let resize_info = self.resize(id, group, placing);
        let resize = resize_info.filter(|_| self.needs_resize_picture(id, group));
        let turn = self.turn(group, placing);
        let (placed, bounds, unsnapped) = self.placed(id, group, placing, resize, turn.is_some());
        let cut = group
            .clip
            .map(|clip| (clip, self.spot.physical(placed.rect(clip.rect))));
        let over = self.over(
            id,
            group,
            placed,
            cut.map(|(_, cut)| cut),
            (bounds, resize.is_none()),
        );
        PreparedGroup {
            resize_info,
            resize,
            turn,
            placed,
            bounds,
            unsnapped,
            cut,
            over,
        }
    }

    fn finish_group(
        &mut self,
        (id, children, group): (NodeId, &[NodeId], &Group),
        setup: &PreparedGroup,
        (still, cache_key, mark): (bool, Option<&cache::GroupCacheKey>, (usize, usize, usize)),
        (first, cuts, panes_before): (usize, usize, usize),
        stuck: Vec<OutputElement>,
        drawn: &mut Vec<OutputElement>,
    ) {
        let whole = setup.resize.is_some() || setup.turn.is_some();
        let kept = self.live_kept_fade(
            (id, children),
            setup.placed,
            setup.over.kept,
            setup.over.tiles.map(|(origin, _)| origin),
            setup.cut,
        );
        let (look, pictured) = self.group_look_and_cut(
            (group, setup.placed),
            setup.cut,
            GroupCutScope {
                kept,
                whole,
                within: setup.over.within,
                bounds: setup.bounds,
            },
            (first, cuts, panes_before),
            drawn,
        );
        let direct = !whole
            && look.plain()
            && self.fades_directly(
                group.opacity,
                children,
                &drawn[first..],
                self.glass.len() > panes_before,
            );
        if direct {
            self.finish_direct_group(id, group.opacity, first, stuck, drawn);
            if still && let Some(key) = cache_key {
                self.store_cached_group(id, key, &drawn[first..], setup.cut.map(|(_, c)| c), mark);
            }
            return;
        }
        let composite = GroupComposite {
            id,
            bounds: setup.bounds,
            tiled: setup
                .over
                .tiles
                .filter(|_| pictured)
                .map(|(origin, _)| (origin, setup.over.source.filter(|_| still))),
            moved: (setup.resize.map(|(_, resize)| resize), setup.turn),
            opacity: group.opacity,
            has_glass: setup.over.has_glass || self.glass.len() > panes_before,
        };
        self.finish_composited_group(&composite, &look, (first, mark.0), stuck, drawn);
    }

    fn finish_composited_group(
        &mut self,
        composite: &GroupComposite,
        look: &Look,
        (first, images_before): (usize, usize),
        stuck: Vec<OutputElement>,
        drawn: &mut Vec<OutputElement>,
    ) {
        if self.emitted_images[images_before..]
            .iter()
            .any(|emitted| self.resources.is_slot(emitted.image_id))
        {
            self.baked_live_slot = true;
        }
        self.emitted_images.truncate(images_before);
        let group_drawn = drawn.drain(first..).collect();
        self.composite_group(composite, look, group_drawn, stuck, drawn);
    }

    fn finish_direct_group(
        &mut self,
        id: NodeId,
        opacity: f32,
        first: usize,
        stuck: Vec<OutputElement>,
        drawn: &mut Vec<OutputElement>,
    ) {
        self.layers.remove_node(id);
        if opacity < 1.0 {
            for element in &mut drawn[first..] {
                element.alpha *= opacity;
                element.opaque.clear();
            }
        }
        drawn.extend(stuck);
    }

    fn live_kept_fade(
        &self,
        (id, children): (NodeId, &[NodeId]),
        placed: Placing,
        kept: Option<(Point<i32, Physical>, [f32; 4])>,
        origin: Option<Point<i32, Physical>>,
        cut: Option<(meridian_canvas::Clip, Rectangle<i32, Physical>)>,
    ) -> Option<[f32; 4]> {
        let (kept_origin, kept_fade) = kept?;
        let Some((clip_spec, cut_rect)) = cut else {
            return Some(kept_fade);
        };
        // Recompute edge fade whenever a tiled scroll child translates away
        // from the origin at which `kept_fade` was sampled (both during the
        // glide and once settled on the same cached tile source).
        let shifted = origin.is_some_and(|origin| origin != kept_origin);
        if (!shifted && !self.reach.moves(id))
            || (clip_spec.fade.x <= 0.0 && clip_spec.fade.y <= 0.0)
        {
            return Some(kept_fade);
        }
        let widths = (
            f64::from(clip_spec.fade.x) * placed.scale.0 * self.spot.scale.x,
            f64::from(clip_spec.fade.y) * placed.scale.1 * self.spot.scale.y,
        );
        let live = children
            .first()
            .and_then(|&child| self.reach.of(child))
            .map_or(kept_fade, |reach| {
                let extent = self.spot.physical(placed.rect(reach));
                faded_extent(extent, cut_rect, widths)
            });
        Some(live)
    }

    fn group_look_and_cut(
        &mut self,
        (group, placed): (&Group, Placing),
        cut: Option<(meridian_canvas::Clip, Rectangle<i32, Physical>)>,
        scope: GroupCutScope,
        (first, cuts, panes_before): (usize, usize, usize),
        drawn: &mut [OutputElement],
    ) -> (Look, bool) {
        let GroupCutScope {
            kept,
            whole,
            within,
            bounds,
        } = scope;
        let fade = kept.unwrap_or_else(|| match cut {
            Some((clip, cut)) => {
                let widths = (
                    f64::from(clip.fade.x) * placed.scale.0 * self.spot.scale.x,
                    f64::from(clip.fade.y) * placed.scale.1 * self.spot.scale.y,
                );
                faded_sides(&drawn[first..], &self.cuts[cuts..], cut, widths)
            }
            None => [0.0; 4],
        });
        let mut look = look(group, placed, self.spot, self.painting, fade);
        if kept.is_none()
            && !whole
            && look.cut_only()
            && fade.iter().all(|&width| width <= 0.0)
            && let Some((clip_rect, clip_radii)) = look.clip
            && let Some((_, cut_rect)) = cut
            && let Some(within) = within
            && cut_rect.intersection(bounds).is_none_or(|seen| {
                within.contains_rect(seen)
                    && !self.touches_rounded_corners(
                        &drawn[first..],
                        panes_before,
                        seen,
                        clip_rect,
                        clip_radii,
                    )
            })
        {
            look.clip = None;
        }
        let pictured = !whole && look.cut_only();
        if let Some((_, cut)) = cut {
            // Tiles are cut as they are shown, and hold what is in them
            // whole; glass under them is cut square with them.
            let has_glass = !self.glass_ids.is_empty();
            for element in &mut drawn[first..] {
                if !pictured || (has_glass && self.glass_ids.contains(&element.id)) {
                    element.clip_to(cut);
                }
            }
        }
        self.cuts.truncate(cuts);
        self.cuts.extend(cut.map(|(_, cut)| cut));
        (look, pictured)
    }
}

fn from_base(
    rect: Rectangle<i32, Physical>,
    base: Point<i32, Physical>,
) -> Rectangle<i32, Physical> {
    Rectangle::new((rect.loc.x - base.x, rect.loc.y - base.y).into(), rect.size)
}

fn to_base(rect: Rectangle<i32, Physical>, base: Point<i32, Physical>) -> Rectangle<i32, Physical> {
    Rectangle::new((rect.loc.x + base.x, rect.loc.y + base.y).into(), rect.size)
}
