//! How far what each node of a canvas draws may reach, kept until the node
//! or what is in it changes, for a group to pass over what lies outside
//! what shows without building it.

use std::{cell::RefCell, rc::Rc, time::Instant};

use foldhash::{HashMap, HashSet};
use meridian_canvas::{Group, ImageId, NodeData, NodeId, PathElement, Rect, Text, limits};

use super::{
    REACH,
    model::{Model, Resources},
};

/// Reusable per-frame traversal buffers kept on [`Model`] to avoid
/// reallocating hash tables on every frame.
#[derive(Debug, Default)]
pub struct ReachScratch {
    moving: HashSet<NodeId>,
    moving_reach: HashMap<NodeId, Option<Rect>>,
}

/// What the nodes of a canvas reach at one frame.
pub struct Reach<'a> {
    canvas: &'a Model,
    now: Instant,
    moving: HashSet<NodeId>,
    moving_reach: RefCell<HashMap<NodeId, Option<Rect>>>,
}

/// Hash of live image slot generations referenced inside `root`, or `0` when
/// `root` references no live slots.
pub(super) fn slot_stamp_for_root(canvas: &Model, resources: &Resources, root: NodeId) -> u64 {
    if !resources.has_slots() {
        return 0;
    }
    let Some(images) = images_in_tree(canvas, root, 1) else {
        return 0;
    };
    let mut hash = 0_u64;
    for &image_id in images.iter() {
        if let Some(generation) = resources.slot_generation(image_id) {
            if hash == 0 {
                hash = 0xCBF2_9CE4_8422_2325_u64;
            }
            hash = (hash ^ u64::from(image_id.0)).wrapping_mul(0x0000_0100_0000_01B3);
            hash = (hash ^ generation).wrapping_mul(0x0000_0100_0000_01B3);
        }
    }
    hash
}

fn images_in_tree(canvas: &Model, id: NodeId, depth: usize) -> Option<Rc<[ImageId]>> {
    let node = canvas.tree.get(id).ok()?;
    if matches!(node.data, NodeData::Group(_)) && depth > limits::DEPTH {
        return None;
    }
    if let Some((changed, kept)) = node.attached.images.borrow().as_ref()
        && *changed == node.changed()
    {
        return kept.clone();
    }
    let found = match &node.data {
        NodeData::Image(image) => Some(Rc::from([image.image])),
        NodeData::Group(_) => {
            let mut collected = Vec::new();
            for &child in node.children() {
                if let Some(child_images) = images_in_tree(canvas, child, depth + 1) {
                    collected.extend_from_slice(&child_images);
                }
            }
            if collected.is_empty() {
                None
            } else {
                collected.sort_unstable_by_key(|image| image.0);
                collected.dedup();
                Some(Rc::from(collected))
            }
        }
        _ => None,
    };
    *node.attached.images.borrow_mut() = Some((node.changed(), found.clone()));
    found
}

impl<'a> Reach<'a> {
    #[cfg(test)]
    pub fn new(canvas: &'a Model, now: Instant) -> Self {
        Self::with_scratch(canvas, now, ReachScratch::default())
    }

    pub fn with_scratch(canvas: &'a Model, now: Instant, mut scratch: ReachScratch) -> Self {
        scratch.moving.clear();
        scratch.moving_reach.clear();
        if canvas.has_moving() {
            for id in canvas.moving() {
                let mut at = Some(id);
                while let Some(id) = at {
                    if !scratch.moving.insert(id) {
                        break;
                    }
                    at = canvas
                        .tree
                        .get(id)
                        .ok()
                        .and_then(meridian_canvas::Node::parent);
                }
            }
        }
        Self {
            canvas,
            now,
            moving: scratch.moving,
            moving_reach: RefCell::new(scratch.moving_reach),
        }
    }

    pub fn into_scratch(self) -> ReachScratch {
        let mut moving = self.moving;
        let mut moving_reach = self.moving_reach.into_inner();
        moving.clear();
        moving_reach.clear();
        ReachScratch {
            moving,
            moving_reach,
        }
    }

    /// Whether `id`, or anything in it, is on its way somewhere.
    pub fn moves(&self, id: NodeId) -> bool {
        !self.moving.is_empty() && self.moving.contains(&id)
    }

    /// Whether tiled content cached for `id` remains valid: either nothing
    /// inside moves, only `id` itself morphs `Channel::Radii` (applied per
    /// tile at display time), or only its single direct child group translates
    /// (already tracked by `tiles_origin`) while no descendant inside animates.
    pub fn tiles_still(&self, id: NodeId, children: &[NodeId]) -> bool {
        if !self.moves(id) {
            return true;
        }
        if self.canvas.node_moving(id) && !self.canvas.moving_only_radii(id) {
            return false;
        }
        if children.iter().all(|&child| !self.moves(child)) {
            return true;
        }
        let &[child] = children else {
            return false;
        };
        if !self.canvas.moving_only_translation(child) {
            return false;
        }
        let Ok(node) = self.canvas.tree.get(child) else {
            return false;
        };
        matches!(node.data, NodeData::Group(_))
            && node.children().iter().all(|&grand| !self.moves(grand))
    }

    /// Whether `id` is a sticky group or holds one: drawn wherever the
    /// clip it keeps in sight in shows, whatever of it shows where it lies.
    pub fn sticks(&self, id: NodeId) -> bool {
        self.sticks_at(id, 1)
    }

    fn sticks_at(&self, id: NodeId, depth: usize) -> bool {
        if depth > limits::DEPTH {
            return false;
        }
        let Ok(node) = self.canvas.tree.get(id) else {
            return false;
        };
        if let Some((changed, kept)) = node.attached.sticks.get()
            && changed == node.changed()
        {
            return kept;
        }
        let sticks = match &node.data {
            NodeData::Group(group) => {
                group.sticky.is_some()
                    || node
                        .children()
                        .iter()
                        .any(|&child| self.sticks_at(child, depth + 1))
            }
            _ => false,
        };
        node.attached.sticks.set(Some((node.changed(), sticks)));
        sticks
    }

    /// Whether `id` is a glass node or holds one.
    pub fn has_glass(&self, id: NodeId) -> bool {
        self.has_glass_at(id, 1)
    }

    fn has_glass_at(&self, id: NodeId, depth: usize) -> bool {
        let Ok(node) = self.canvas.tree.get(id) else {
            return false;
        };
        if matches!(node.data, NodeData::Group(_)) && depth > limits::DEPTH {
            return false;
        }
        if let Some((changed, kept)) = node.attached.has_glass.get()
            && changed == node.changed()
        {
            return kept;
        }
        let has_glass = match &node.data {
            NodeData::Glass(_) => true,
            NodeData::Group(_) => node
                .children()
                .iter()
                .any(|&child| self.has_glass_at(child, depth + 1)),
            _ => false,
        };
        node.attached
            .has_glass
            .set(Some((node.changed(), has_glass)));
        has_glass
    }

    /// Whether `id` is a spinner node or holds one.
    pub fn has_spinner(&self, id: NodeId) -> bool {
        self.has_spinner_at(id, 1)
    }

    fn has_spinner_at(&self, id: NodeId, depth: usize) -> bool {
        let Ok(node) = self.canvas.tree.get(id) else {
            return false;
        };
        if matches!(node.data, NodeData::Group(_)) && depth > limits::DEPTH {
            return false;
        }
        if let Some((changed, kept)) = node.attached.has_spinner.get()
            && changed == node.changed()
        {
            return kept;
        }
        let has_spinner = match &node.data {
            NodeData::Spinner(_) => true,
            NodeData::Group(_) => node
                .children()
                .iter()
                .any(|&child| self.has_spinner_at(child, depth + 1)),
            _ => false,
        };
        node.attached
            .has_spinner
            .set(Some((node.changed(), has_spinner)));
        has_spinner
    }

    /// Hash of live image slot generations referenced inside `id`, or `0` when
    /// `id` references no live slots.
    pub fn slot_stamp(&self, id: NodeId, resources: &Resources) -> u64 {
        slot_stamp_for_root(self.canvas, resources, id)
    }

    /// What `id` may draw over, in the coordinates of the group it is in;
    /// none when it draws nothing.
    pub fn of(&self, id: NodeId) -> Option<Rect> {
        self.of_at(id, 1)
    }

    fn of_at(&self, id: NodeId, depth: usize) -> Option<Rect> {
        let node = self.canvas.tree.get(id).ok()?;
        if matches!(node.data, NodeData::Group(_)) && depth > limits::DEPTH {
            return None;
        }
        let moving = self.moves(id);
        if moving {
            if let Some(&kept) = self.moving_reach.borrow().get(&id) {
                return kept;
            }
        } else if let Some((changed, kept)) = node.attached.reach.get()
            && changed == node.changed()
        {
            return kept;
        }
        let shown = self.canvas.shown(id, &node.data, self.now);
        let reach = match &*shown {
            NodeData::Group(group) => self.group(group, node.children(), depth),
            NodeData::Rectangle(filled) => sized(filled.rect),
            NodeData::Rim(rim) => {
                sized(rim.rect).map(|rect| if rim.outer { grown(rect, 2.0) } else { rect })
            }
            NodeData::Shadow(shadow) if shadow.inset => sized(shadow.rect),
            NodeData::Shadow(shadow) => {
                let cast = moved(
                    grown(shadow.rect, shadow.spread),
                    shadow.offset.x,
                    shadow.offset.y,
                );
                sized(grown(cast, blurred(shadow.blur / 2.0)))
            }
            NodeData::Glass(glass) => sized(glass.rect),
            NodeData::Icon(icon) => sized(icon.rect),
            NodeData::Image(image) => sized(image.rect),
            NodeData::Spinner(spinner) => sized(spinner.rect),
            NodeData::Text(text) => glyphs(text),
            NodeData::Path(path) => {
                let stroke = match &path.paint {
                    meridian_canvas::Paint::Fill { .. } => 0.0,
                    meridian_canvas::Paint::Stroke(stroke) => {
                        stroke.width * stroke.miter_limit.max(1.0)
                    }
                };
                points(&path.elements).map(|rect| grown(rect, stroke + 1.0))
            }
        };
        if moving {
            self.moving_reach.borrow_mut().insert(id, reach);
        } else {
            node.attached.reach.set(Some((node.changed(), reach)));
        }
        reach
    }

    fn group(&self, group: &Group, children: &[NodeId], depth: usize) -> Option<Rect> {
        if group.opacity <= 0.0 {
            return None;
        }
        let inner = match group.clip {
            Some(clip) => sized(clip.rect)?,
            None => children
                .iter()
                .filter_map(|&child| self.of_at(child, depth + 1))
                .reduce(merged)?,
        };
        let blur = group.filter.map_or(0.0, |filter| filter.blur);
        let mut reach = grown(inner, blurred(blur));
        for shadow in group.shadows.iter().filter(|shadow| shadow.color[3] > 0.0) {
            let deviation = (shadow.blur / 2.0).hypot(blur);
            let cast = moved(inner, shadow.offset.x, shadow.offset.y);
            reach = merged(reach, grown(cast, blurred(deviation)));
        }
        let (x, width) = scaled(reach.x, reach.width, group.translation.x, group.scale.x);
        let (y, height) = scaled(reach.y, reach.height, group.translation.y, group.scale.y);
        let rect = Rect {
            x,
            y,
            width,
            height,
        };
        let rect = if group.turn == 0.0 {
            rect
        } else {
            let pivot = (
                group.translation.x + group.pivot.x * group.scale.x,
                group.translation.y + group.pivot.y * group.scale.y,
            );
            turned(rect, group.turn, pivot)
        };
        sized(rect)
    }
}

fn turned(rect: Rect, degrees: f32, (px, py): (f32, f32)) -> Rect {
    let (sin, cos) = f64::from(degrees).to_radians().sin_cos();
    let (px, py) = (f64::from(px), f64::from(py));
    let (left, top) = (f64::from(rect.x), f64::from(rect.y));
    let (right, bottom) = (left + f64::from(rect.width), top + f64::from(rect.height));
    let rotate = |x: f64, y: f64| {
        let (dx, dy) = (x - px, y - py);
        (px + dx * cos - dy * sin, py + dx * sin + dy * cos)
    };
    let corners = [
        rotate(left, top),
        rotate(right, top),
        rotate(right, bottom),
        rotate(left, bottom),
    ];
    let x0 = corners
        .iter()
        .map(|&(x, _)| x)
        .fold(f64::INFINITY, f64::min);
    let y0 = corners
        .iter()
        .map(|&(_, y)| y)
        .fold(f64::INFINITY, f64::min);
    let x1 = corners
        .iter()
        .map(|&(x, _)| x)
        .fold(f64::NEG_INFINITY, f64::max);
    let y1 = corners
        .iter()
        .map(|&(_, y)| y)
        .fold(f64::NEG_INFINITY, f64::max);
    Rect {
        x: x0 as f32,
        y: y0 as f32,
        width: (x1 - x0) as f32,
        height: (y1 - y0) as f32,
    }
}

fn blurred(deviation: f32) -> f32 {
    REACH as f32 * deviation + 1.0
}

fn scaled(start: f32, length: f32, by: f32, scale: f32) -> (f32, f32) {
    let (from, to) = (by + start * scale, by + (start + length) * scale);
    (from.min(to), (to - from).abs())
}

fn glyphs(text: &Text) -> Option<Rect> {
    if text.color[3] <= 0.0 {
        return None;
    }
    let pens = text.glyphs.iter().map(|glyph| glyph.offset);
    let (left, right, top, bottom) =
        pens.fold(None, |span: Option<(f32, f32, f32, f32)>, pen| {
            Some(span.map_or(
                (pen.x, pen.x, pen.y, pen.y),
                |(left, right, top, bottom)| {
                    (
                        left.min(pen.x),
                        right.max(pen.x),
                        top.min(pen.y),
                        bottom.max(pen.y),
                    )
                },
            ))
        })?;
    let size = text.size.abs();
    sized(Rect {
        x: text.origin.x + left - size,
        y: text.origin.y + top - 2.0 * size,
        width: right - left + 3.0 * size,
        height: bottom - top + 3.0 * size,
    })
}

fn points(elements: &[PathElement]) -> Option<Rect> {
    elements
        .iter()
        .flat_map(|element| match *element {
            PathElement::Move(at) | PathElement::Line(at) => vec![at],
            PathElement::Quadratic(bend, at) => vec![bend, at],
            PathElement::Cubic(first, second, at) => vec![first, second, at],
            PathElement::Close => Vec::new(),
        })
        .map(|at| Rect {
            x: at.x,
            y: at.y,
            width: 0.0,
            height: 0.0,
        })
        .reduce(merged)
}

fn sized(rect: Rect) -> Option<Rect> {
    (rect.width > 0.0 && rect.height > 0.0).then_some(rect)
}

fn grown(rect: Rect, by: f32) -> Rect {
    Rect {
        x: rect.x - by,
        y: rect.y - by,
        width: rect.width + 2.0 * by,
        height: rect.height + 2.0 * by,
    }
}

fn moved(rect: Rect, x: f32, y: f32) -> Rect {
    Rect {
        x: rect.x + x,
        y: rect.y + y,
        ..rect
    }
}

fn merged(a: Rect, b: Rect) -> Rect {
    let (left, top) = (a.x.min(b.x), a.y.min(b.y));
    let right = (a.x + a.width).max(b.x + b.width);
    let bottom = (a.y + a.height).max(b.y + b.height);
    Rect {
        x: left,
        y: top,
        width: right - left,
        height: bottom - top,
    }
}

#[cfg(test)]
mod tests;
