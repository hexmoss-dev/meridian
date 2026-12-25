use std::collections::{HashMap, HashSet};
use std::hash::Hash;

use super::{ReorderItem, ReorderTarget};
use crate::{Placed, rows::row_height};

/// Horizontal slack beyond a card's sides before a drag leaves the list.
const HORIZONTAL_SLACK: f32 = 48.0;
pub(super) const HANDLE_SLOP: f32 = 8.0;

#[derive(Debug, Clone)]
pub(super) enum CardChild<K> {
    Row(K),
    Separator,
    Slot(f32),
}

#[derive(Debug, Clone)]
pub(super) struct GroupLayout<K> {
    pub(super) place: Option<Placed>,
    pub(super) children: Vec<CardChild<K>>,
    pub(super) row_sizes: HashMap<K, (f32, f32)>,
    pub(super) default_row_height: Option<f32>,
}

impl<K> Default for GroupLayout<K> {
    fn default() -> Self {
        Self {
            place: None,
            children: Vec::new(),
            row_sizes: HashMap::new(),
            default_row_height: None,
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct ReorderLayout<K> {
    pub(super) manual_rows: HashMap<K, Placed>,
    pub(super) groups: Vec<GroupLayout<K>>,
    pub(super) root_origin: (f32, f32),
}

impl<K> Default for ReorderLayout<K> {
    fn default() -> Self {
        Self {
            manual_rows: HashMap::new(),
            groups: Vec::new(),
            root_origin: (0.0, 0.0),
        }
    }
}

#[derive(Default)]
pub(super) struct CardCursor {
    index: usize,
    offset_y: f32,
}

impl<K: Eq + Hash> ReorderLayout<K> {
    pub(super) fn ensure_group(&mut self, group: usize) -> &mut GroupLayout<K> {
        if self.groups.len() <= group {
            self.groups.resize_with(group + 1, GroupLayout::default);
        }
        &mut self.groups[group]
    }

    pub(super) fn set_group_place(&mut self, group: usize, place: Placed) {
        let entry = self.ensure_group(group);
        if entry.default_row_height.is_some()
            && entry
                .place
                .is_some_and(|prev| prev.width.to_bits() != place.width.to_bits())
        {
            // LazyRows clears off-screen cached heights on width changes; drop
            // cached sizes so unmeasured spans stay aligned with lazy_list.
            entry.row_sizes.clear();
        }
        entry.place = Some(place);
    }

    pub(super) fn group_place(&self, group: usize) -> Option<Placed> {
        self.groups.get(group).and_then(|entry| entry.place)
    }

    pub(super) fn row_height(&self, group: usize, id: &K, default_h: f32) -> f32 {
        if let Some(place) = self.manual_rows.get(id) {
            return place.height;
        }
        if let Some(entry) = self.groups.get(group) {
            if let Some((_, height)) = entry.row_sizes.get(id) {
                return *height;
            }
            if let Some(estimated) = entry.default_row_height {
                return estimated;
            }
        }
        self.groups
            .iter()
            .find_map(|entry| entry.row_sizes.get(id).map(|(_, height)| *height))
            .unwrap_or(default_h)
    }

    #[cfg(test)]
    pub(super) fn row_placed(&self, id: &K) -> Option<Placed> {
        if let Some(&place) = self.manual_rows.get(id) {
            return Some(place);
        }
        let default_h = row_height();
        for (group_idx, entry) in self.groups.iter().enumerate() {
            if entry.row_sizes.contains_key(id)
                && let Some(place) = self.scan_card_row(group_idx, id, default_h)
            {
                return Some(place);
            }
        }
        None
    }

    pub(super) fn next_row_placed(
        &self,
        group: usize,
        id: &K,
        default_h: f32,
        cursor: &mut CardCursor,
    ) -> Option<Placed> {
        if let Some(&place) = self.manual_rows.get(id) {
            return Some(place);
        }
        let entry = self.groups.get(group)?;
        let gp = entry.place?;
        let fallback_h = entry.default_row_height.unwrap_or(default_h);
        let mut idx = cursor.index;
        let mut y = cursor.offset_y;
        while let Some(child) = entry.children.get(idx) {
            idx += 1;
            match child {
                CardChild::Separator => y += 1.0,
                CardChild::Slot(height) => y += *height,
                CardChild::Row(key) => {
                    let size = entry.row_sizes.get(key).copied();
                    let height = size.map_or(fallback_h, |(_, h)| h);
                    if key == id {
                        cursor.index = idx;
                        cursor.offset_y = y + height;
                        let (width, height) = size?;
                        return Some(Placed {
                            x: gp.x,
                            y: gp.y + y,
                            width,
                            height,
                        });
                    }
                    y += height;
                }
            }
        }
        self.scan_card_row(group, id, default_h)
    }

    fn scan_card_row(&self, group: usize, id: &K, default_h: f32) -> Option<Placed> {
        let entry = self.groups.get(group)?;
        let gp = entry.place?;
        let fallback_h = entry.default_row_height.unwrap_or(default_h);
        let mut y = 0.0_f32;
        for child in &entry.children {
            match child {
                CardChild::Separator => y += 1.0,
                CardChild::Slot(height) => y += *height,
                CardChild::Row(key) => {
                    let size = entry.row_sizes.get(key).copied();
                    let height = size.map_or(fallback_h, |(_, h)| h);
                    if key == id {
                        let (width, height) = size?;
                        return Some(Placed {
                            x: gp.x,
                            y: gp.y + y,
                            width,
                            height,
                        });
                    }
                    y += height;
                }
            }
        }
        None
    }
}

#[derive(Debug, Clone)]
pub(super) struct ActiveDrag<K> {
    pub(super) item: K,
    pub(super) items: Vec<K>,
    pub(super) item_set: HashSet<K>,
    pub(super) from_group: usize,
    pub(super) initial_slot: usize,
    pub(super) noop_slot: Option<(usize, usize)>,
    pub(super) last_slot: (usize, usize),
    pub(super) collapse_bias: f32,
    pub(super) grab_offset_y: f32,
    pub(super) pointer: (f32, f32),
    pub(super) x: f32,
    pub(super) width: f32,
    pub(super) x_inset: f32,
    pub(super) width_inset: f32,
    pub(super) height: f32,
    pub(super) target: Option<ReorderTarget<K>>,
}

impl<K: Eq + Hash> ActiveDrag<K> {
    pub(super) fn contains(&self, id: &K) -> bool {
        self.item_set.contains(id)
    }

    pub(super) fn live_x_width(&self, layout: &ReorderLayout<K>) -> (f32, f32) {
        if let Some(gp) = layout.group_place(self.from_group) {
            (gp.x + self.x_inset, (gp.width - self.width_inset).max(0.0))
        } else {
            (self.x, self.width)
        }
    }

    pub(super) fn surface_pos(&self, layout: &ReorderLayout<K>) -> (f32, f32) {
        let (x, _) = self.live_x_width(layout);
        (x, self.pointer.1 - self.grab_offset_y)
    }
}

pub(super) enum ReorderSource<'a, K> {
    List(&'a [K]),
    Groups(&'a [Vec<ReorderItem<K>>]),
}

pub(super) struct DraggedBlock<K> {
    pub(super) items: Vec<K>,
    pub(super) item_set: HashSet<K>,
    pub(super) initial_slot: usize,
    pub(super) noop_slot: Option<(usize, usize)>,
}

pub(super) fn collect_dragged_list_block<K: Clone + Eq + Hash>(
    items: &[K],
    from_index: usize,
    grabbed: &K,
    selected: &[K],
) -> DraggedBlock<K> {
    if selected.is_empty() || !selected.contains(grabbed) {
        let mut item_set = HashSet::with_capacity(1);
        item_set.insert(grabbed.clone());
        return DraggedBlock {
            items: vec![grabbed.clone()],
            item_set,
            initial_slot: from_index,
            noop_slot: Some((0, from_index)),
        };
    }
    let selected_set: HashSet<&K> = selected.iter().collect();
    let mut dragged = Vec::with_capacity(selected_set.len());
    let mut first_idx = None;
    let mut last_idx = 0_usize;
    let mut initial_slot = 0_usize;
    for (idx, id) in items.iter().enumerate() {
        if selected_set.contains(id) {
            if first_idx.is_none() {
                first_idx = Some(idx);
            }
            last_idx = idx;
            dragged.push(id.clone());
        } else if idx < from_index {
            initial_slot += 1;
        }
    }
    let item_set: HashSet<K> = dragged.iter().cloned().collect();
    let contiguous = first_idx.is_some_and(|first| last_idx - first + 1 == dragged.len());
    let noop_slot = contiguous
        .then(|| first_idx.map(|first| (0, first)))
        .flatten();
    DraggedBlock {
        items: dragged,
        item_set,
        initial_slot,
        noop_slot,
    }
}

pub(super) fn collect_dragged_block<K: Clone + Eq + Hash>(
    groups: &[Vec<ReorderItem<K>>],
    from_group: usize,
    from_index: usize,
    grabbed: &K,
    selected: &[K],
) -> DraggedBlock<K> {
    if selected.is_empty() || !selected.contains(grabbed) {
        let mut item_set = HashSet::with_capacity(1);
        item_set.insert(grabbed.clone());
        return DraggedBlock {
            items: vec![grabbed.clone()],
            item_set,
            initial_slot: from_index,
            noop_slot: Some((from_group, from_index)),
        };
    }
    let selected_set: HashSet<&K> = selected.iter().collect();
    let items: Vec<K> = groups
        .iter()
        .flat_map(|group| group.iter())
        .filter(|item| item.movable && selected_set.contains(&item.id))
        .map(|item| item.id.clone())
        .collect();
    let item_set: HashSet<K> = items.iter().cloned().collect();
    let (initial_slot, noop_slot) = group_block_slots(groups, from_group, from_index, &item_set);
    DraggedBlock {
        items,
        item_set,
        initial_slot,
        noop_slot,
    }
}

fn group_block_slots<K: Eq + Hash>(
    groups: &[Vec<ReorderItem<K>>],
    from_group: usize,
    from_index: usize,
    item_set: &HashSet<K>,
) -> (usize, Option<(usize, usize)>) {
    let initial_slot = groups[from_group][..from_index]
        .iter()
        .filter(|item| !item_set.contains(&item.id))
        .count();
    let mut first_idx = None;
    let mut last_idx = 0_usize;
    let mut in_group = 0_usize;
    for (idx, item) in groups[from_group].iter().enumerate() {
        if item_set.contains(&item.id) {
            if first_idx.is_none() {
                first_idx = Some(idx);
            }
            last_idx = idx;
            in_group += 1;
        }
    }
    let contiguous = in_group == item_set.len()
        && first_idx.is_some_and(|first| last_idx - first + 1 == in_group);
    let noop_slot = contiguous
        .then(|| first_idx.map(|first| (from_group, first)))
        .flatten();
    (initial_slot, noop_slot)
}

pub(super) fn collapse_bias_list<K: Eq + Hash>(
    layout: &ReorderLayout<K>,
    items: &[K],
    from_index: usize,
    item_set: &HashSet<K>,
) -> f32 {
    let default_h = row_height();
    items[..from_index]
        .iter()
        .filter(|id| item_set.contains(id))
        .map(|id| layout.row_height(0, id, default_h) + 1.0)
        .sum()
}

pub(super) fn collapse_bias_group<K: Eq + Hash>(
    layout: &ReorderLayout<K>,
    items: &[ReorderItem<K>],
    from_group: usize,
    from_index: usize,
    item_set: &HashSet<K>,
) -> f32 {
    let default_h = row_height();
    items[..from_index]
        .iter()
        .filter(|item| item_set.contains(&item.id))
        .map(|item| layout.row_height(from_group, &item.id, default_h) + 1.0)
        .sum()
}

pub(super) fn find_hit_list<K: Clone + Eq + Hash>(
    layout: &ReorderLayout<K>,
    items: &[K],
    start: (f32, f32),
) -> Option<(usize, K, Placed)> {
    let default_h = row_height();
    let mut cursor = CardCursor::default();
    let mut slop_best: Option<(f32, usize, K, Placed)> = None;
    for (item_idx, id) in items.iter().enumerate() {
        let Some(place) = layout.next_row_placed(0, id, default_h, &mut cursor) else {
            continue;
        };
        if rect_contains(place, start, 0.0) {
            return Some((item_idx, id.clone(), place));
        }
        if rect_contains(place, start, HANDLE_SLOP) {
            let dist = rect_distance_sq(place, start);
            if slop_best.as_ref().is_none_or(|best| dist < best.0) {
                slop_best = Some((dist, item_idx, id.clone(), place));
            }
        }
    }
    slop_best.map(|(_, idx, id, place)| (idx, id, place))
}

struct SlopHit<K> {
    dist: f32,
    movable: bool,
    group: usize,
    index: usize,
    id: K,
    place: Placed,
}

pub(super) fn find_hit_group<K: Clone + Eq + Hash>(
    layout: &ReorderLayout<K>,
    groups: &[Vec<ReorderItem<K>>],
    start: (f32, f32),
) -> Option<(usize, usize, K, Placed)> {
    let default_h = row_height();
    let mut slop_best: Option<SlopHit<K>> = None;
    for (group_idx, items) in groups.iter().enumerate() {
        let mut cursor = CardCursor::default();
        for (item_idx, item) in items.iter().enumerate() {
            let Some(place) = layout.next_row_placed(group_idx, &item.id, default_h, &mut cursor)
            else {
                continue;
            };
            if rect_contains(place, start, 0.0) {
                return item
                    .movable
                    .then(|| (group_idx, item_idx, item.id.clone(), place));
            }
            if rect_contains(place, start, HANDLE_SLOP) {
                let dist = rect_distance_sq(place, start);
                if slop_best.as_ref().is_none_or(|best| dist < best.dist) {
                    slop_best = Some(SlopHit {
                        dist,
                        movable: item.movable,
                        group: group_idx,
                        index: item_idx,
                        id: item.id.clone(),
                        place,
                    });
                }
            }
        }
    }
    slop_best.and_then(|hit| {
        hit.movable
            .then_some((hit.group, hit.index, hit.id, hit.place))
    })
}

fn rect_contains(place: Placed, point: (f32, f32), slop: f32) -> bool {
    point.0 >= place.x - slop
        && point.0 <= place.x + place.width + slop
        && point.1 >= place.y - slop
        && point.1 <= place.y + place.height + slop
}

fn rect_distance_sq(place: Placed, point: (f32, f32)) -> f32 {
    let dx = (place.x - point.0)
        .max(point.0 - (place.x + place.width))
        .max(0.0);
    let dy = (place.y - point.1)
        .max(point.1 - (place.y + place.height))
        .max(0.0);
    dx * dx + dy * dy
}

pub(super) fn reconcile_list<K: Clone + Eq + Hash>(
    active: &mut ActiveDrag<K>,
    layout: &ReorderLayout<K>,
    items: &[K],
) -> bool {
    let Some(from_index) = items.iter().position(|id| *id == active.item) else {
        return false;
    };
    if active.items.len() > 1 {
        let present: HashSet<&K> = items.iter().collect();
        let before = active.items.len();
        active.items.retain(|id| present.contains(id));
        if active.items.len() != before {
            active.item_set = active.items.iter().cloned().collect();
        }
    }
    let mut first_idx = None;
    let mut last_idx = 0_usize;
    let mut initial_slot = 0_usize;
    let mut remaining = 0_usize;
    for (idx, id) in items.iter().enumerate() {
        if active.contains(id) {
            if first_idx.is_none() {
                first_idx = Some(idx);
            }
            last_idx = idx;
        } else {
            if idx < from_index {
                initial_slot += 1;
            }
            remaining += 1;
        }
    }
    let contiguous = first_idx.is_some_and(|first| last_idx - first + 1 == active.items.len());
    active.from_group = 0;
    active.initial_slot = initial_slot;
    active.noop_slot = contiguous
        .then(|| first_idx.map(|first| (0, first)))
        .flatten();
    active.last_slot = (0, active.last_slot.1.min(remaining));
    let max_bias = collapse_bias_list(layout, items, from_index, &active.item_set);
    active.collapse_bias = active.collapse_bias.min(max_bias);
    true
}

pub(super) fn reconcile_groups<K: Clone + Eq + Hash>(
    active: &mut ActiveDrag<K>,
    layout: &ReorderLayout<K>,
    groups: &[Vec<ReorderItem<K>>],
) -> bool {
    let Some((from_group, from_index)) = groups.iter().enumerate().find_map(|(g_idx, items)| {
        items
            .iter()
            .position(|item| item.movable && item.id == active.item)
            .map(|idx| (g_idx, idx))
    }) else {
        return false;
    };
    if active.items.len() > 1 {
        let present: HashSet<&K> = groups
            .iter()
            .flat_map(|group| group.iter())
            .filter(|item| item.movable)
            .map(|item| &item.id)
            .collect();
        let before = active.items.len();
        active.items.retain(|id| present.contains(id));
        if active.items.len() != before {
            active.item_set = active.items.iter().cloned().collect();
        }
    }
    let (initial_slot, noop_slot) =
        group_block_slots(groups, from_group, from_index, &active.item_set);
    active.from_group = from_group;
    active.initial_slot = initial_slot;
    active.noop_slot = noop_slot;
    if active.last_slot.0 >= groups.len() {
        active.last_slot = (from_group, initial_slot);
    } else {
        let remaining = groups[active.last_slot.0]
            .iter()
            .filter(|item| !active.contains(&item.id))
            .count();
        active.last_slot.1 = active.last_slot.1.min(remaining);
    }
    let max_bias = collapse_bias_group(
        layout,
        &groups[from_group],
        from_group,
        from_index,
        &active.item_set,
    );
    active.collapse_bias = active.collapse_bias.min(max_bias);
    true
}

pub(super) fn recompute_target_list<K: Eq + Hash>(
    active: &mut ActiveDrag<K>,
    layout: &ReorderLayout<K>,
    items: &[K],
) {
    let Some(gp) = layout.group_place(0) else {
        active.target = None;
        return;
    };
    let pointer_x = active.pointer.0;
    if pointer_x < gp.x - HORIZONTAL_SLACK || pointer_x > gp.x + gp.width + HORIZONTAL_SLACK {
        active.target = None;
        return;
    }
    let lifted_mid_y = active.pointer.1 - active.grab_offset_y + active.height / 2.0;
    let effective_mid_y = clamp_collapse_bias(active, lifted_mid_y, gp.y);
    let default_h = row_height();
    let mut cursor_y = gp.y;
    let mut slot_index = 0_usize;
    let dragged_h = active.height;
    for id in items {
        if active.contains(id) {
            continue;
        }
        let h = layout.row_height(0, id, default_h);
        if effective_mid_y < cursor_y + f32::midpoint(dragged_h, h) {
            break;
        }
        cursor_y += h + 1.0;
        slot_index += 1;
    }
    active.last_slot = (0, slot_index);
    active.target = Some(ReorderTarget::Slot {
        group: 0,
        index: slot_index,
    });
}

pub(super) fn recompute_target<K: Clone + Eq + Hash>(
    active: &mut ActiveDrag<K>,
    layout: &ReorderLayout<K>,
    groups: &[Vec<ReorderItem<K>>],
) {
    let default_h = row_height();
    let lifted_mid_y = active.pointer.1 - active.grab_offset_y + active.height / 2.0;
    let candidates = normalized_groups(layout, groups, active, default_h);
    let Some(topmost_top) = candidates.iter().map(|(_, top, _)| *top).reduce(f32::min) else {
        active.target = None;
        return;
    };
    let effective_mid_y = clamp_collapse_bias(active, lifted_mid_y, topmost_top);
    let Some((group_idx, group_top)) = nearest_group(&candidates, active.height, effective_mid_y)
    else {
        active.target = None;
        return;
    };

    let target = resolve_group_target(
        layout,
        &groups[group_idx],
        (group_idx, group_top),
        active,
        effective_mid_y,
    );
    if let ReorderTarget::Slot { group, index } = &target {
        active.last_slot = (*group, *index);
    }
    active.target = Some(target);
}

fn clamp_collapse_bias<K>(active: &mut ActiveDrag<K>, lifted_mid_y: f32, topmost_top: f32) -> f32 {
    let min_mid = topmost_top + active.height / 2.0;
    if active.collapse_bias > 0.0 && lifted_mid_y - active.collapse_bias < min_mid {
        active.collapse_bias = (lifted_mid_y - min_mid).max(0.0);
    }
    lifted_mid_y - active.collapse_bias
}

fn normalized_groups<K: Eq + Hash>(
    layout: &ReorderLayout<K>,
    groups: &[Vec<ReorderItem<K>>],
    active: &ActiveDrag<K>,
    default_h: f32,
) -> Vec<(usize, f32, f32)> {
    let pointer_x = active.pointer.0;
    if groups.len() == 1 {
        let Some(gp) = layout.group_place(0) else {
            return Vec::new();
        };
        if pointer_x < gp.x - HORIZONTAL_SLACK || pointer_x > gp.x + gp.width + HORIZONTAL_SLACK {
            return Vec::new();
        }
        return vec![(0, gp.y, 0.0)];
    }

    let mut rest_heights = Vec::with_capacity(groups.len());
    let mut extras = Vec::with_capacity(groups.len());
    for (group_idx, items) in groups.iter().enumerate() {
        let mut h = 0.0_f32;
        let mut count = 0_usize;
        let mut has_dragged = active.last_slot.0 == group_idx;
        for item in items {
            if active.contains(&item.id) {
                has_dragged = true;
                continue;
            }
            if count > 0 {
                h += 1.0;
            }
            h += layout.row_height(group_idx, &item.id, default_h);
            count += 1;
        }
        rest_heights.push(h);
        let extra = if has_dragged && let Some(gp) = layout.group_place(group_idx) {
            (gp.height - h).max(0.0)
        } else {
            0.0
        };
        extras.push(extra);
    }

    let mut result = Vec::with_capacity(groups.len());
    for (group_idx, &rest_h) in rest_heights.iter().enumerate() {
        let Some(gp) = layout.group_place(group_idx) else {
            continue;
        };
        if pointer_x < gp.x - HORIZONTAL_SLACK || pointer_x > gp.x + gp.width + HORIZONTAL_SLACK {
            continue;
        }
        let shift: f32 = extras
            .iter()
            .enumerate()
            .filter(|&(other, &extra)| other != group_idx && extra > 0.0)
            .filter_map(|(other, &extra)| {
                let other_gp = layout.group_place(other)?;
                let above_and_overlapping = gp.y > other_gp.y
                    && gp.x < other_gp.x + other_gp.width
                    && other_gp.x < gp.x + gp.width;
                above_and_overlapping.then_some(extra)
            })
            .sum();
        result.push((group_idx, gp.y - shift, rest_h));
    }
    result
}

fn nearest_group(
    candidates: &[(usize, f32, f32)],
    dragged_h: f32,
    effective_mid_y: f32,
) -> Option<(usize, f32)> {
    if candidates.len() == 1 {
        let (idx, top, _) = candidates[0];
        return Some((idx, top));
    }
    let half = dragged_h / 2.0;
    let mut best: Option<(usize, f32, f32)> = None;
    for &(group_idx, top, rest_h) in candidates {
        let center_top = top + half;
        let center_bottom = top + rest_h + half;
        let dist = (center_top - effective_mid_y)
            .max(effective_mid_y - center_bottom)
            .max(0.0);
        if best.is_none_or(|(_, best_dist, _)| dist < best_dist) {
            best = Some((group_idx, dist, top));
        }
    }
    best.map(|(idx, _, top)| (idx, top))
}

fn resolve_group_target<K: Clone + Eq + Hash>(
    layout: &ReorderLayout<K>,
    items: &[ReorderItem<K>],
    (group_idx, group_top): (usize, f32),
    active: &ActiveDrag<K>,
    effective_mid_y: f32,
) -> ReorderTarget<K> {
    let default_h = row_height();
    let dragged_h = active.height;
    // Walk unshifted rest spans from the group's normalized top edge so
    // sibling shuffle animations never cause target oscillation.
    let mut cursor_y = group_top;
    let mut pinned_prefix = 0_usize;
    let mut seen_movable = false;
    let mut remaining_idx = 0_usize;
    let mut slot_index: Option<usize> = None;
    let mut card_cursor = CardCursor::default();

    for item in items {
        if active.contains(&item.id) {
            continue;
        }
        if !seen_movable && !item.movable {
            pinned_prefix += 1;
        } else {
            seen_movable = true;
        }
        if item.accepts_into
            && let Some(drawn) =
                layout.next_row_placed(group_idx, &item.id, default_h, &mut card_cursor)
        {
            let band_top = drawn.y + drawn.height * 0.25;
            let band_bottom = drawn.y + drawn.height * 0.75;
            if effective_mid_y >= band_top && effective_mid_y <= band_bottom {
                return ReorderTarget::Into(item.id.clone());
            }
            if slot_index.is_none() && remaining_idx >= pinned_prefix && effective_mid_y < band_top
            {
                slot_index = Some(remaining_idx);
            }
            cursor_y += drawn.height + 1.0;
            remaining_idx += 1;
            continue;
        }
        let h = layout.row_height(group_idx, &item.id, default_h);
        if slot_index.is_none()
            && remaining_idx >= pinned_prefix
            && effective_mid_y < cursor_y + f32::midpoint(dragged_h, h)
        {
            slot_index = Some(remaining_idx);
        }
        cursor_y += h + 1.0;
        remaining_idx += 1;
    }

    ReorderTarget::Slot {
        group: group_idx,
        index: slot_index.unwrap_or(remaining_idx).max(pinned_prefix),
    }
}
