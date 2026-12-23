//! Canvas tree traversal, group culling, sticky positioning, and offscreen
//! group compositing.

use std::cell::RefCell;

use meridian_canvas::{
    Channel, Group, Icon, NodeData, NodeId, Paint, Path, Rect, Sticky, Text, limits,
};
use meridian_vulkan::Renderer;

use super::{
    GlassPane, Painting, Spot,
    layer::{self, Layers, Look},
    model::{Model, PICTURES_KEPT_FOR, Resources},
    node::{cast, look, pane, picture, rectangle},
    path::{masked_by, outlined},
    premultiplied,
    reach::Reach,
    shapes::{Shape, Shapes},
    spinner,
    surface::{marker, runs},
    transform::{Placing, Resize, Turn},
};
use crate::{
    OutputElement,
    geometry::{Physical, Point, Rectangle},
    gpu::programs::palette,
    raster::Rule,
    scene::{Draw, Element, Id, Input, Sampled},
    text::{Run, drawn as glyphs_drawn, piece},
};

pub(super) fn built(
    canvas: &mut Model,
    resources: &Resources,
    renderer: &mut Renderer,
    root: NodeId,
    spot: Spot,
    painting: Painting<'_>,
    (bounds, surface): (Rectangle<i32, Physical>, Rectangle<i32, Physical>),
) -> Vec<OutputElement> {
    let mut layers = std::mem::take(&mut canvas.pictures.layers);
    layers.begin_frame();
    let mut shapes = std::mem::take(&mut canvas.pictures.shapes);
    let mut building = Building {
        canvas,
        resources,
        layers: &mut layers,
        shapes: &mut shapes,
        glass: Vec::new(),
        renderer,
        spot,
        painting,
        bounds,
        surface,
        spinning: false,
        cuts: Vec::new(),
        clips: Vec::new(),
        stuck: Vec::new(),
        reach: Reach::new(canvas, painting.now),
        in_tiles: false,
    };
    let whole = Placing {
        offset: (0.0, 0.0),
        scale: (1.0, 1.0),
    };
    let mut drawn = Vec::new();
    building.node(root, whole, 1, &mut drawn);
    building.rasterize();
    let glass = std::mem::take(&mut building.glass);
    let spinning = building.spinning;
    layers.evict_inactive(
        painting.now,
        PICTURES_KEPT_FOR,
        layer::MAX_INACTIVE_LAYER_BYTES,
    );
    canvas.pictures.layers = layers;
    shapes.keep_drawn();
    canvas.pictures.shapes = shapes;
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
    drawn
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

struct GroupComposite {
    id: NodeId,
    bounds: Rectangle<i32, Physical>,
    tiled: Option<(Point<i32, Physical>, Option<layer::Source>)>,
    moved: (Option<Resize>, Option<Turn>),
    opacity: f32,
    has_glass: bool,
}

type Clipped = (f64, Rectangle<i32, Physical>);

pub(super) struct Building<'a, 'b> {
    pub(super) canvas: &'a Model,
    pub(super) resources: &'a Resources,
    pub(super) layers: &'a mut Layers,
    pub(super) shapes: &'a mut Shapes,
    pub(super) glass: Vec<GlassPane>,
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
            NodeData::Rectangle(filled) => rectangle(drawn, ids, filled, placing, spot, painting),
            NodeData::Image(image) => {
                drawn.extend(picture(self.resources, ids[0], image, placing, spot));
            }
            NodeData::Shadow(shadow) => {
                drawn.extend(cast(ids[0], shadow, placing, spot, painting));
            }
            NodeData::Glass(glass) => {
                if let Some(pane) = pane(ids[0], glass, placing, spot) {
                    drawn.push(marker(pane.id, pane.placed.rect.loc.to_i32_round()));
                    self.glass.push(pane);
                }
            }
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
    }

    // Where what is in a group goes at the scale it is seen at rest, and
    // from there to where it shows, while its scale is on its way: where it
    // comes to rest, or where it started when it fades away as it goes, so
    // that it is rasterized at a stable resting size instead of a transient
    // intermediate scale, and a picture drawn as it came is taken up again
    // as it goes.
    pub(super) fn resize(
        &self,
        id: NodeId,
        group: &Group,
        placing: Placing,
    ) -> Option<(Placing, Resize)> {
        let [from_x, from_y, ..] = self.canvas.started_from(id, Channel::Scale)?;
        let NodeData::Group(rest) = &self.canvas.tree.get(id).ok()?.data else {
            return None;
        };
        if rest.scale == group.scale {
            return None;
        }
        let mut seen = rest.clone();
        if rest.opacity <= 0.0 {
            (seen.scale.x, seen.scale.y) = (from_x, from_y);
            if let Some([x, y, ..]) = self.canvas.started_from(id, Channel::Translation) {
                (seen.translation.x, seen.translation.y) = (x, y);
            }
        }
        if seen.scale.x <= 0.0 || seen.scale.y <= 0.0 {
            return None;
        }
        let seen = placing.within(&seen);
        let resize = Resize::between(seen, placing.within(group), self.spot)?;
        Some((seen, resize))
    }

    fn placed(
        &self,
        id: NodeId,
        group: &Group,
        placing: Placing,
        resize: Option<(Placing, Resize)>,
        turned: bool,
    ) -> (Placing, Rectangle<i32, Physical>) {
        let whole = || {
            if self.bounds.is_empty() {
                self.surface
            } else {
                self.bounds.merge(self.surface)
            }
        };
        if let Some((rest, _)) = resize {
            (rest, whole())
        } else if turned {
            (self.spot.snapped(placing.within(group)), whole())
        } else {
            let within = self.kept_in_sight(placing.within(group), group.sticky, placing);
            // Direct GPU primitives translating in flight stay unsnapped so
            // left-edge rounding error is not injected into animated widths.
            if !self.in_tiles
                && self
                    .canvas
                    .channel_moving(id, Channel::Translation, self.painting.now)
                && !self.needs_resize_picture(id, group)
            {
                (within, self.bounds)
            } else {
                (self.spot.snapped(within), self.bounds)
            }
        }
    }

    fn turn(&self, group: &Group, placing: Placing) -> Option<Turn> {
        if group.turn == 0.0 {
            return None;
        }
        let (x, y) = placing.within(group).at(group.pivot.x, group.pivot.y);
        Some(Turn {
            degrees: f64::from(group.turn),
            pivot: (
                self.spot.origin.x + x * self.spot.scale.x,
                self.spot.origin.y + y * self.spot.scale.y,
            ),
        })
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
        let draw = if found.symbolic {
            let [foreground, success, warning, error] =
                icon.palette.map(|color| premultiplied(color, painting));
            let params = palette::Params {
                foreground,
                success,
                warning,
                error,
            };
            Draw::effect(&palette::SHADER, &params, Input::Texture(sampled))
        } else {
            Draw::Texture(sampled)
        };
        Some(Element::new(id, geometry, draw))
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
        let mut runs = runs.borrow_mut();
        let mut count = glyphs_drawn(&placed, color, &mut runs, drawn);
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

    fn rasterize(&mut self) {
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
        self.clips.truncate(clips);
        let still = !self.spinning;
        self.spinning |= spinning;
        still
    }

    fn tiles_changed(&self, node: &meridian_canvas::Node<super::model::Drawn>) -> u64 {
        let &[child_id] = node.children() else {
            return mix_u64(0, node.changed());
        };
        let Ok(child) = self.canvas.tree.get(child_id) else {
            return mix_u64(0, node.changed());
        };
        let NodeData::Group(group) = &child.data else {
            return mix_u64(0, node.changed());
        };
        if !is_plain_translation_group(group) {
            return mix_u64(0, node.changed());
        }
        let mut hash = mix_u64(1, u64::from(child_id.0.get()));
        hash = mix_u64(hash, child.children().len() as u64);
        for &grand in child.children() {
            hash = mix_u64(hash, u64::from(grand.0.get()));
            let changed = self
                .canvas
                .tree
                .get(grand)
                .map_or(0, meridian_canvas::Node::changed);
            hash = mix_u64(hash, changed);
        }
        hash
    }

    fn over(
        &mut self,
        id: NodeId,
        group: &Group,
        placed: Placing,
        cut: Option<Rectangle<i32, Physical>>,
        (bounds, unscaled): (Rectangle<i32, Physical>, bool),
    ) -> Over {
        let canvas = self.canvas;
        let Ok(node) = canvas.tree.get(id) else {
            return Over::default();
        };
        // Pictured in tiles, what is in it may show anywhere the tiles that
        // show reach, and is drawn that far: else what is at the edge of
        // what shows would change as it moves, and every tile it is in.
        let widest = group.clip.map_or([0.0; 4], |clip| {
            [clip.fade.x, clip.fade.x, clip.fade.y, clip.fade.y]
        });
        let widest = look(group, placed, self.spot, self.painting, widest);
        let tiles = (unscaled && widest.cut_only())
            .then(|| self.tiles_origin(node.children(), placed))
            .zip(cut)
            .map(|(origin, cut)| (origin.unwrap_or(cut.loc), cut));
        let has_glass = tiles.is_some() && self.reach.has_glass(id);
        // Its tiles drawn from what it still is, what is in it is drawn only
        // where tiles come into sight, and fades as it did.
        let tiles_still = self.reach.tiles_still(id, node.children());
        let source = tiles
            .filter(|_| tiles_still)
            .map(|_| self.source(self.tiles_changed(node), placed, None));
        // Groups containing glass always walk `tiles_cover` so live glass panes
        // emit every frame while each pane-bounded run still reuses cached tiles.
        let kept = (!has_glass)
            .then(|| {
                source.zip(tiles).and_then(|(source, (origin, cut))| {
                    let layer = self.layers.get(id, 0)?;
                    Some((
                        layer.kept_from(&source)?,
                        layer.missing(origin, cut, bounds),
                    ))
                })
            })
            .flatten();
        // What its blur and shadows spread into sight is drawn too.
        let within = match &kept {
            Some((_, missing)) => missing.iter().copied().reduce(Rectangle::merge),
            None if bounds.is_empty() => None,
            None => Some(
                tiles
                    .and_then(|(origin, cut)| layer::tiles_cover(origin, cut, bounds))
                    .unwrap_or_else(|| crate::glass::grown(bounds, widest.spill())),
            ),
        };
        Over {
            tiles,
            source,
            kept: kept.map(|(fade, _)| fade),
            within,
            has_glass,
        }
    }

    fn source(&self, changed: u64, placed: Placing, run_tag: Option<u64>) -> layer::Source {
        let painting = self.painting;
        layer::Source {
            changed,
            resources: self.resources.changes(),
            icons: painting.icons.changes(),
            hinting: painting.glyphs.hinting(),
            scale: (
                placed.scale.0 * self.spot.scale.x,
                placed.scale.1 * self.spot.scale.y,
            ),
            within_pixel: (self.spot.origin.x.fract(), self.spot.origin.y.fract()),
            target: *painting.target,
            display: painting.display,
            simple_corners: self.renderer.simple_corners,
            run_tag,
        }
    }

    fn within_bounds(&self, id: NodeId, placing: Placing) -> bool {
        if self.bounds.is_empty() {
            return false;
        }
        if placing.scale.0 <= 0.0 || placing.scale.1 <= 0.0 {
            return true;
        }
        self.reach.of(id).is_some_and(|reach| {
            let shown = self.spot.exact(placing.rect(reach));
            shown.overlaps(crate::glass::grown(self.bounds, 1).to_f64())
        })
    }

    fn tiles_origin(&self, children: &[NodeId], placing: Placing) -> Option<Point<i32, Physical>> {
        let &[id] = children else {
            return None;
        };
        let node = self.canvas.tree.get(id).ok()?;
        let shown = self.canvas.shown(id, &node.data, self.painting.now);
        let NodeData::Group(group) = &*shown else {
            return None;
        };
        let placed = self.spot.snapped(placing.within(group));
        Some(self.spot.physical(placed.rect(Rect::default())).loc)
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
        // While it is scaled on its way, subtrees with text, paths, or layer
        // effects are drawn once at their target scale and scaled as a picture;
        // pure GPU primitives (icons, images, rounded rects) scale directly
        // without allocating offscreen layers.
        let resize = self
            .resize(id, group, placing)
            .filter(|_| self.needs_resize_picture(id, group));
        let turn = self.turn(group, placing);
        let (placed, bounds) = self.placed(id, group, placing, resize, turn.is_some());
        // Drawn into one picture whole, to be scaled or turned.
        let whole = resize.is_some() || turn.is_some();
        let cut = group
            .clip
            .map(|clip| (clip, self.spot.physical(placed.rect(clip.rect))));
        let Over {
            tiles,
            source,
            kept,
            within,
            has_glass,
        } = self.over(
            id,
            group,
            placed,
            cut.map(|(_, cut)| cut),
            (bounds, resize.is_none()),
        );
        let panes_before = self.glass.len();
        // What is in it goes straight into `drawn`, so that an element is
        // not copied again at every group above it.
        let (first, cuts) = (drawn.len(), self.cuts.len());
        let (stuck_before, clips) = (self.stuck.len(), self.clips.len());
        let clip = cut.map(|(clip, _)| (placed.rect(clip.rect).loc.y, bounds));
        let was_in_tiles = self.in_tiles;
        self.in_tiles = tiles.is_some() && source.is_some();
        let still = self.children(node.children(), placed, (depth, within, clip), drawn);
        self.in_tiles = was_in_tiles;
        let cut_to = cut.map(|(_, cut)| cut);
        let stuck = self.take_stuck(drawn, (first, stuck_before, clips), cut_to, group.opacity);
        if let Some((_, resize)) = resize {
            for pane in &mut self.glass[panes_before..] {
                resize.pane(pane);
            }
        }
        let kept = self.live_kept_fade(
            (id, node.children()),
            placed,
            kept,
            tiles.map(|(origin, _)| origin),
            cut,
        );
        let (look, pictured) = self.group_look_and_cut(
            (group, placed),
            cut,
            GroupCutScope {
                kept,
                whole,
                within,
                bounds,
            },
            (first, cuts, panes_before),
            drawn,
        );
        let direct = !whole
            && look.plain()
            && self.fades_directly(
                group.opacity,
                node.children(),
                &drawn[first..],
                self.glass.len() > panes_before,
            );
        if direct {
            self.layers.remove_node(id);
            if group.opacity < 1.0 {
                for element in &mut drawn[first..] {
                    element.alpha *= group.opacity;
                    element.opaque.clear();
                }
            }
            drawn.extend(stuck);
            return;
        }
        let composite = GroupComposite {
            id,
            bounds,
            tiled: tiles
                .filter(|_| pictured)
                .map(|(origin, _)| (origin, source.filter(|_| still))),
            moved: (resize.map(|(_, resize)| resize), turn),
            opacity: group.opacity,
            has_glass: has_glass || self.glass.len() > panes_before,
        };
        let group_drawn = drawn.drain(first..).collect();
        self.composite_group(&composite, &look, group_drawn, stuck, drawn);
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
            for element in &mut drawn[first..] {
                if !pictured || self.glass.iter().any(|pane| pane.id == element.id) {
                    element.clip_to(cut);
                }
            }
        }
        self.cuts.truncate(cuts);
        self.cuts.extend(cut.map(|(_, cut)| cut));
        (look, pictured)
    }

    fn touches_rounded_corners(
        &self,
        elements: &[OutputElement],
        panes_before: usize,
        cut: Rectangle<i32, Physical>,
        clip_rect: Rectangle<f64, Physical>,
        clip_radii: crate::rounded::Radii,
    ) -> bool {
        let simple = self.renderer.simple_corners;
        if self.glass[panes_before..].iter().any(|pane| {
            pane.placed
                .rect
                .to_i32_up()
                .intersection(cut)
                .is_some_and(|rect| {
                    if pane.placed.radii.iter().any(|&radius| radius < 0.0) {
                        return !crate::rounded::rect_uncut_by_rounded(
                            rect, clip_rect, clip_radii, simple,
                        );
                    }
                    let pane_radii = crate::rounded::Radii {
                        top_left: pane.placed.radii[0],
                        top_right: pane.placed.radii[1],
                        bottom_right: pane.placed.radii[2],
                        bottom_left: pane.placed.radii[3],
                    };
                    !crate::rounded::rounded_shape_uncut_by_rounded(
                        rect,
                        (pane.placed.rect, pane_radii, pane.placed.opacity),
                        (clip_rect, clip_radii),
                        simple,
                    )
                })
        }) {
            return true;
        }
        elements.iter().any(|element| {
            !crate::rounded::element_uncut_by_rounded(element, cut, clip_rect, clip_radii, simple)
        })
    }

    fn composite_group(
        &mut self,
        composite: &GroupComposite,
        look: &Look,
        group_drawn: Vec<OutputElement>,
        stuck: Vec<OutputElement>,
        drawn: &mut Vec<OutputElement>,
    ) {
        // Glass blurs what is under it, which a picture of the group that
        // held what is over it too would hide: what is in it is pictured in
        // runs, each pane between what is under it and what is over it,
        // faded and cut square with the group. Its shadows are cast from
        // the lowest run that draws anything.
        let runs = runs(group_drawn, |element| {
            self.glass.iter().any(|pane| pane.id == element.id)
        });
        let casting = runs.iter().position(|(inner, _)| !inner.is_empty());
        let keyed_runs = composite.has_glass
            || runs.len() > 1
            || runs.first().is_some_and(|(_, pane)| pane.is_some());
        self.rasterize();
        let mut prev_pane = None;
        for (run, (mut inner, pane)) in runs.into_iter().enumerate() {
            let next_pane = pane.as_ref().map(|el| el.id);
            let run_key = if keyed_runs {
                glass_run_key(prev_pane, next_pane)
            } else {
                0
            };
            prev_pane = next_pane;
            inner.reverse();
            let run_look = if Some(run) == casting {
                look.clone()
            } else {
                Look {
                    shadows: Vec::new(),
                    ..look.clone()
                }
            };
            let run_tiled = composite.tiled.map(|(origin, source)| {
                let tagged = source.map(|src| layer::Source {
                    run_tag: keyed_runs.then_some(run_key),
                    ..src
                });
                (origin, tagged)
            });
            drawn.extend(self.picture(
                (composite.id, run_key),
                inner,
                &run_look,
                run_tiled.as_ref(),
                composite.bounds,
                composite.moved,
            ));
            if let Some(mut pane) = pane {
                pane.alpha *= composite.opacity;
                if let Some(resize) = composite.moved.0 {
                    pane.geometry = resize.physical(pane.geometry);
                }
                drawn.push(pane);
            }
        }
        drawn.extend(stuck);
    }

    fn needs_resize_picture(&self, id: NodeId, group: &Group) -> bool {
        if group_needs_layer(group) || (group.opacity < 1.0 && self.visible_leaves(id, 0, 2) > 1) {
            return true;
        }
        let Ok(node) = self.canvas.tree.get(id) else {
            return false;
        };
        node.children()
            .iter()
            .any(|&child| self.subtree_needs_resize_picture(child, 1))
    }

    fn subtree_needs_resize_picture(&self, id: NodeId, depth: usize) -> bool {
        if depth > limits::DEPTH {
            return true;
        }
        let Ok(node) = self.canvas.tree.get(id) else {
            return false;
        };
        let data = self.canvas.shown(id, &node.data, self.painting.now);
        match &*data {
            NodeData::Text(_) | NodeData::Path(_) => true,
            NodeData::Group(group) => {
                if group.opacity <= 0.0 {
                    return false;
                }
                if group_needs_layer(group)
                    || (group.opacity < 1.0 && self.visible_leaves(id, depth, 2) > 1)
                {
                    return true;
                }
                node.children()
                    .iter()
                    .any(|&child| self.subtree_needs_resize_picture(child, depth + 1))
            }
            NodeData::Rectangle(_)
            | NodeData::Image(_)
            | NodeData::Shadow(_)
            | NodeData::Glass(_)
            | NodeData::Icon(_)
            | NodeData::Spinner(_) => false,
        }
    }

    fn visible_leaves(&self, id: NodeId, depth: usize, limit: usize) -> usize {
        if depth > limits::DEPTH {
            return limit;
        }
        let Ok(node) = self.canvas.tree.get(id) else {
            return 0;
        };
        let data = self.canvas.shown(id, &node.data, self.painting.now);
        match &*data {
            NodeData::Group(group) => {
                if group.opacity <= 0.0 {
                    return 0;
                }
                let mut total = 0;
                for &child in node.children() {
                    total += self.visible_leaves(child, depth + 1, limit - total);
                    if total >= limit {
                        return limit;
                    }
                }
                total
            }
            NodeData::Rectangle(filled) => {
                let fill =
                    filled.color[3] > 0.0 || filled.bottom.is_some_and(|bottom| bottom[3] > 0.0);
                let border = filled
                    .border
                    .is_some_and(|border| border.width > 0.0 && border.color[3] > 0.0);
                (usize::from(fill) + usize::from(border)).min(limit)
            }
            NodeData::Glass(_) | NodeData::Text(_) | NodeData::Path(_) => limit,
            NodeData::Icon(_) | NodeData::Image(_) | NodeData::Shadow(_) | NodeData::Spinner(_) => {
                1.min(limit)
            }
        }
    }

    fn fades_directly(
        &self,
        opacity: f32,
        children: &[NodeId],
        drawn: &[OutputElement],
        has_glass: bool,
    ) -> bool {
        if opacity >= 1.0 {
            return true;
        }
        if has_glass {
            return false;
        }
        if children.len() == 1
            && matches!(
                self.canvas.tree.get(children[0]).map(|child| &child.data),
                Ok(NodeData::Text(_))
            )
        {
            return true;
        }
        !elements_overlap(drawn)
    }

    fn take_stuck(
        &mut self,
        drawn: &mut Vec<OutputElement>,
        (first, stuck_before, at): (usize, usize, usize),
        cut: Option<Rectangle<i32, Physical>>,
        opacity: f32,
    ) -> Vec<OutputElement> {
        let Some(cut) = cut.filter(|_| self.stuck.len() > stuck_before) else {
            return Vec::new();
        };
        let ids: Vec<Id> = self.stuck[stuck_before..]
            .iter()
            .map(|&(id, _)| id)
            .collect();
        self.stuck.retain(|&(_, sticks_in)| sticks_in < at);
        let (mut stuck, kept): (Vec<_>, Vec<_>) = drawn
            .drain(first..)
            .partition(|element| ids.contains(&element.id));
        drawn.extend(kept);
        for element in &mut stuck {
            element.clip_to(cut);
            element.alpha *= opacity;
            element.opaque.clear();
        }
        stuck
    }

    fn sticks_in(&self) -> Option<usize> {
        (0..self.clips.len())
            .rev()
            .max_by(|&a, &b| self.clips[a].0.total_cmp(&self.clips[b].0))
    }

    fn kept_in_sight(&self, within: Placing, sticky: Option<Sticky>, placing: Placing) -> Placing {
        let (Some(sticky), Some(at)) = (sticky, self.sticks_in()) else {
            return within;
        };
        let top = self.clips[at].0;
        let highest = top + f64::from(sticky.top) * placing.scale.1;
        let until = placing.offset.1 + f64::from(sticky.until) * placing.scale.1;
        let y = within.offset.1;
        if y >= highest {
            return within;
        }
        Placing {
            offset: (within.offset.0, highest.min(until).max(y)),
            ..within
        }
    }

    fn picture(
        &mut self,
        (id, run): (NodeId, u64),
        inner: Vec<OutputElement>,
        look: &Look,
        tiled: Option<&(Point<i32, Physical>, Option<layer::Source>)>,
        bounds: Rectangle<i32, Physical>,
        (resize, turn): (Option<Resize>, Option<Turn>),
    ) -> Vec<OutputElement> {
        let layer = self.layers.of(id, run, self.painting.now);
        let elements = match tiled {
            Some(&(origin, source)) => {
                layer.tiled(self.renderer, &inner, look, (origin, bounds), source)
            }
            None => layer.elements(
                self.renderer,
                inner,
                look,
                (bounds, resize.is_some() || turn.is_some()),
                "group picture",
            ),
        };
        match elements {
            Ok(mut elements) => {
                elements.reverse();
                if let Some(resize) = resize {
                    for element in &mut elements {
                        element.geometry = resize.physical(element.geometry);
                        super::surface::clamp_stretched_src(element);
                    }
                }
                match turn {
                    Some(turn) => elements
                        .into_iter()
                        .map(|element| turn.of(element))
                        .collect(),
                    None => elements,
                }
            }
            Err(error) => {
                tracing::warn!("cannot draw a canvas group on its own: {error}");
                Vec::new()
            }
        }
    }
}

fn is_plain_translation_group(group: &Group) -> bool {
    group.scale == meridian_canvas::Point { x: 1.0, y: 1.0 }
        && group.turn == 0.0
        && group.opacity >= 1.0
        && group.clip.is_none()
        && group.filter.is_none()
        && group.shadows.is_empty()
        && group.sticky.is_none()
}

fn mix_u64(acc: u64, value: u64) -> u64 {
    (acc ^ value).wrapping_mul(0x0000_0100_0000_01B3)
}

fn glass_run_key(prev: Option<Id>, next: Option<Id>) -> u64 {
    let mut hash = 0xCBF2_9CE4_8422_2325_u64;
    hash = mix_u64(hash, prev.map_or(0, Id::raw));
    hash = mix_u64(hash, next.map_or(0, Id::raw));
    hash | 1
}

fn group_needs_layer(group: &Group) -> bool {
    group.turn != 0.0
        || group.filter.is_some_and(|filter| {
            filter.blur > 0.0
                || (filter.brightness - 1.0).abs() > f32::EPSILON
                || (filter.saturation - 1.0).abs() > f32::EPSILON
        })
        || group.shadows.iter().any(|shadow| shadow.color[3] > 0.0)
        || group.clip.is_some_and(|clip| {
            clip.radii.iter().any(|&radius| radius > 0.0) || clip.fade.x > 0.0 || clip.fade.y > 0.0
        })
}

fn elements_overlap(elements: &[OutputElement]) -> bool {
    const LIMIT: usize = 32;
    if elements.len() <= 1 {
        return false;
    }
    if elements.len() > LIMIT {
        return true;
    }
    for (at, first) in elements.iter().enumerate() {
        let Some(area) = first.area() else {
            continue;
        };
        for second in &elements[at + 1..] {
            if second.area().is_some_and(|other| area.overlaps(other)) {
                return true;
            }
        }
    }
    false
}

fn faded_extent(
    extent: Rectangle<i32, Physical>,
    cut: Rectangle<i32, Physical>,
    (across, down): (f64, f64),
) -> [f32; 4] {
    // A pixel over is rounding, not something running on past the side.
    let past = |beyond: i32, width: f64| (f64::from(beyond - 1)).clamp(0.0, width) as f32;
    [
        past(cut.loc.x - extent.loc.x, across),
        past(
            extent.loc.x + extent.size.w - cut.loc.x - cut.size.w,
            across,
        ),
        past(cut.loc.y - extent.loc.y, down),
        past(extent.loc.y + extent.size.h - cut.loc.y - cut.size.h, down),
    ]
}

fn faded_sides(
    inner: &[OutputElement],
    cuts: &[Rectangle<i32, Physical>],
    cut: Rectangle<i32, Physical>,
    (across, down): (f64, f64),
) -> [f32; 4] {
    let Some(extent) = inner
        .iter()
        .filter_map(OutputElement::area)
        .chain(cuts.iter().copied())
        .reduce(Rectangle::merge)
        .filter(|_| across > 0.0 || down > 0.0)
    else {
        return [0.0; 4];
    };
    faded_extent(extent, cut, (across, down))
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
