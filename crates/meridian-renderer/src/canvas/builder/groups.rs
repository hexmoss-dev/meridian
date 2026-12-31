use meridian_canvas::{Channel, Group, NodeData, NodeId, Rect, Sticky, limits};

use crate::{
    OutputElement,
    geometry::{Physical, Point, Rectangle},
    scene::Id,
};

use super::{
    super::{
        layer,
        model::Drawn,
        node::look,
        transform::{Placing, Resize, Turn},
    },
    Building, Over,
};

impl Building<'_, '_> {
    // Where what is in a group goes at the scale it is seen at rest, and
    // from there to where it shows, while its scale is on its way: where it
    // comes to rest, or where it started when it fades away as it goes, so
    // that it is rasterized at a stable resting size instead of a transient
    // intermediate scale, and a picture drawn as it came is taken up again
    // as it goes.
    pub(in crate::canvas) fn resize(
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
            let [rest_x, rest_y, ..] = self
                .canvas
                .rest_from(id, Channel::Scale)
                .unwrap_or([from_x, from_y, 0.0, 0.0]);
            (seen.scale.x, seen.scale.y) = if rest_x > 0.0 && rest_y > 0.0 {
                (rest_x, rest_y)
            } else {
                (from_x, from_y)
            };
            if let Some([x, y, ..]) = self
                .canvas
                .rest_from(id, Channel::Translation)
                .or_else(|| self.canvas.started_from(id, Channel::Translation))
            {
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

    pub(super) fn apply_group_glass_room(
        &mut self,
        id: NodeId,
        group: &Group,
        placing: Placing,
        resize_info: Option<(Placing, Resize)>,
        pictured_resize: bool,
        panes_before: usize,
    ) {
        if self.glass.len() <= panes_before {
            return;
        }
        if pictured_resize && let Some((_, resize)) = resize_info {
            for pane in &mut self.glass[panes_before..] {
                let resting = pane.placed.extent().to_i32_up();
                resize.pane(pane);
                merge_glass_room(pane, resting);
            }
            return;
        }
        if let Some((seen, _)) = resize_info
            && let Some(to_rest) = Resize::between(placing.within(group), seen, self.spot)
        {
            for pane in &mut self.glass[panes_before..] {
                let mut rest_pane = *pane;
                to_rest.pane(&mut rest_pane);
                merge_glass_room(pane, rest_pane.placed.extent().to_i32_up());
            }
            return;
        }
        self.mark_translating_glass_room(id, group, placing, panes_before);
    }

    fn mark_translating_glass_room(
        &mut self,
        id: NodeId,
        group: &Group,
        placing: Placing,
        panes_before: usize,
    ) {
        if !self
            .canvas
            .channel_moving(id, Channel::Translation, self.painting.now)
        {
            return;
        }
        let Ok(node) = self.canvas.tree.get(id) else {
            return;
        };
        let NodeData::Group(rest) = &node.data else {
            return;
        };
        let (rest_x, rest_y) = if rest.opacity <= 0.0 {
            let Some([x, y, ..]) = self
                .canvas
                .rest_from(id, Channel::Translation)
                .or_else(|| self.canvas.started_from(id, Channel::Translation))
            else {
                return;
            };
            (x, y)
        } else {
            (rest.translation.x, rest.translation.y)
        };
        let dx = (f64::from(rest_x - group.translation.x) * placing.scale.0 * self.spot.scale.x)
            .round() as i32;
        let dy = (f64::from(rest_y - group.translation.y) * placing.scale.1 * self.spot.scale.y)
            .round() as i32;
        if dx == 0 && dy == 0 {
            return;
        }
        let shift = Point::from((dx, dy));
        for pane in &mut self.glass[panes_before..] {
            let current = pane.placed.extent().to_i32_up();
            merge_glass_room(pane, Rectangle::new(current.loc + shift, current.size));
        }
    }

    pub(super) fn placed(
        &self,
        id: NodeId,
        group: &Group,
        placing: Placing,
        resize: Option<(Placing, Resize)>,
        turned: bool,
    ) -> (Placing, Rectangle<i32, Physical>, bool) {
        let whole = || {
            if self.bounds.is_empty() {
                self.surface
            } else {
                self.bounds.merge(self.surface)
            }
        };
        if let Some((rest, _)) = resize {
            (rest, whole(), false)
        } else if turned {
            (self.spot.snapped(placing.within(group)), whole(), false)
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
                (within, self.bounds, true)
            } else {
                (self.spot.snapped(within), self.bounds, false)
            }
        }
    }

    pub(super) fn turn(&self, group: &Group, placing: Placing) -> Option<Turn> {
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

    fn tiles_changed(&self, node: &meridian_canvas::Node<Drawn>) -> u64 {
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

    pub(super) fn over(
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
            .map(|_| self.source(id, self.tiles_changed(node), placed, None));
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

    fn source(
        &self,
        id: NodeId,
        changed: u64,
        placed: Placing,
        run_tag: Option<u64>,
    ) -> layer::Source {
        let painting = self.painting;
        layer::Source {
            changed,
            resources: self.resources.changes(),
            slot_stamp: self.reach.slot_stamp(id, self.resources),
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

    pub(super) fn within_bounds(&self, id: NodeId, placing: Placing) -> bool {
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

    pub(super) fn touches_rounded_corners(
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

    pub(super) fn needs_resize_picture(&self, id: NodeId, group: &Group) -> bool {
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
            | NodeData::Rim(_)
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
            NodeData::Rim(rim) => {
                let visible =
                    rim.color[3] > 0.0 || rim.bottom.is_some_and(|bottom| bottom[3] > 0.0);
                usize::from(visible).min(limit)
            }
            NodeData::Glass(_) | NodeData::Text(_) | NodeData::Path(_) => limit,
            NodeData::Icon(_) | NodeData::Image(_) | NodeData::Shadow(_) | NodeData::Spinner(_) => {
                1.min(limit)
            }
        }
    }

    pub(super) fn fades_directly(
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

    pub(super) fn take_stuck(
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

    pub(super) fn sticks_in(&self) -> Option<usize> {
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
}

fn merge_glass_room(pane: &mut crate::canvas::GlassPane, resting: Rectangle<i32, Physical>) {
    let current = pane.placed.extent().to_i32_up();
    pane.room = Some(
        pane.room
            .map_or(resting, |room| room.merge(resting))
            .merge(current),
    );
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

pub(super) fn glass_run_key(prev: Option<Id>, next: Option<Id>) -> u64 {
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

pub(super) fn faded_extent(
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

pub(super) fn faded_sides(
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
