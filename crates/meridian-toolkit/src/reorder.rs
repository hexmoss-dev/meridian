//! Reorderable lists: drag a row by its grip handle to lift it off the block,
//! spring-shuffle neighbors around a clean recessed slot, auto-scroll at
//! scroll edges, and drop into a new position or container row.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::rc::Rc;

use meridian_motion::Spring;
use meridian_style::Scheme;

use crate::{
    Align, Cursor, Drag, DragPhase, Insets, IntoView, Paint, Placed, View, Widget, WidgetAccess,
    WidgetInput, WidgetLayout, WidgetLook, WidgetMotion,
    controls::{LIST_RADIUS, cast, count_badge},
    paint,
    rows::{ROW_SIDES, row_height},
    view::{column, empty, icon},
};

pub(crate) const LIFT_SCALE: f32 = 1.015;
/// Horizontal slack beyond a card's sides before a drag leaves the list.
const HORIZONTAL_SLACK: f32 = 48.0;
const SLOT_FILL: f32 = 0.04;
const HANDLE_ICON: f32 = 16.0;
const HANDLE_OPACITY: f32 = 0.45;
const HANDLE_SLOP: f32 = 8.0;

/// Standard leading grip handle for reorderable rows.
#[track_caller]
pub fn drag_handle<M>() -> View<M> {
    icon("list-drag-handle-symbolic", HANDLE_ICON)
        .opacity(HANDLE_OPACITY)
        .drag_handle()
        .cursor(Cursor::Grab)
        .hit_slop(Insets::all(HANDLE_SLOP))
        .into()
}

/// Events routed from reorderable rows and cards into [`Reorder::update`].
///
/// [`Reorder::card`] records row and group geometry automatically; construct
/// [`ReorderEvent::RowPlaced`] and [`ReorderEvent::GroupPlaced`] only when
/// driving [`Reorder`] from a custom manual layout.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum ReorderEvent<K> {
    /// Manual-layout hook reporting a row's bounding box; [`Reorder::card`] tracks this internally.
    RowPlaced(K, Placed),
    /// Manual-layout hook reporting a group card's bounding box; [`Reorder::card`] tracks this internally.
    GroupPlaced(usize, Placed),
    /// Handle drag movement or completion forwarded from a reorderable group.
    Dragged(Drag),
}

/// One item in a reorderable group, describing whether it can move and
/// whether another item can be dropped onto its body.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReorderItem<K> {
    pub id: K,
    pub movable: bool,
    pub accepts_into: bool,
}

impl<K> ReorderItem<K> {
    /// A movable row that reorders before or after its neighbors.
    pub fn movable(id: K) -> Self {
        Self {
            id,
            movable: true,
            accepts_into: false,
        }
    }

    /// A non-movable row (such as a locked header or pinned prefix item).
    pub fn pinned(id: K) -> Self {
        Self {
            id,
            movable: false,
            accepts_into: false,
        }
    }

    /// A movable container row that also accepts drops onto its middle band
    /// when `accepts_into` is true for the active drag.
    pub fn container(id: K, accepts_into: bool) -> Self {
        Self {
            id,
            movable: true,
            accepts_into,
        }
    }
}

/// Where a dragged row is aimed or landed.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReorderTarget<K> {
    /// Inserted at `index` among the non-dragged items of `group`.
    Slot { group: usize, index: usize },
    /// Dropped onto the body of container item `K`.
    Into(K),
}

/// Completed reorder returned by [`Reorder::update`] or
/// [`Reorder::update_with_selection`] when the drag ends on a valid target.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReorderDrop<K> {
    /// The item whose handle was grabbed to start the drag.
    pub item: K,
    /// All dragged items in their visual order when the drag began (a single
    /// item equal to `item` for single-item drags).
    pub items: Vec<K>,
    pub from_group: usize,
    pub target: ReorderTarget<K>,
}

#[derive(Debug, Clone)]
struct ActiveDrag<K> {
    item: K,
    items: Vec<K>,
    item_set: HashSet<K>,
    from_group: usize,
    initial_slot: usize,
    noop_slot: Option<(usize, usize)>,
    grab_offset_y: f32,
    pointer: (f32, f32),
    x: f32,
    width: f32,
    height: f32,
    target: Option<ReorderTarget<K>>,
}

impl<K: Eq + Hash> ActiveDrag<K> {
    fn contains(&self, id: &K) -> bool {
        self.item_set.contains(id)
    }
}

#[derive(Debug, Clone)]
struct ReorderLayout<K> {
    rows: HashMap<K, Placed>,
    groups: Vec<Option<Placed>>,
    root_origin: (f32, f32),
}

impl<K> Default for ReorderLayout<K> {
    fn default() -> Self {
        Self {
            rows: HashMap::new(),
            groups: Vec::new(),
            root_origin: (0.0, 0.0),
        }
    }
}

/// Controller for handle-dragged row reordering with live spring shuffle,
/// across one or more grouped cards.
#[derive(Debug, Clone)]
pub struct Reorder<K> {
    layout: Rc<RefCell<ReorderLayout<K>>>,
    overlay_origin: Rc<Cell<Option<(f32, f32)>>>,
    dragging: Option<ActiveDrag<K>>,
}

impl<K> Default for Reorder<K> {
    fn default() -> Self {
        Self {
            layout: Rc::new(RefCell::new(ReorderLayout::default())),
            overlay_origin: Rc::new(Cell::new(None)),
            dragging: None,
        }
    }
}

impl<K: Clone + Eq + Hash> Reorder<K> {
    /// Creates an idle reorder controller with no active drag.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The item whose handle started the active drag, if any.
    #[must_use]
    pub fn dragging(&self) -> Option<&K> {
        self.dragging.as_ref().map(|drag| &drag.item)
    }

    /// All items currently lifted in the active drag, in their visual order
    /// when the drag began; empty when no drag is active.
    #[must_use]
    pub fn dragging_items(&self) -> &[K] {
        self.dragging
            .as_ref()
            .map_or(&[], |drag| drag.items.as_slice())
    }

    /// Reports whether `id` is currently lifted in the active drag.
    #[must_use]
    pub fn is_dragging(&self, id: &K) -> bool {
        self.dragging.as_ref().is_some_and(|drag| drag.contains(id))
    }

    /// Current live target while dragging, if over a valid slot or container.
    #[must_use]
    pub fn target(&self) -> Option<&ReorderTarget<K>> {
        self.dragging.as_ref().and_then(|drag| drag.target.as_ref())
    }

    /// Cancels an active drag without emitting a drop.
    pub fn cancel(&mut self) {
        self.dragging = None;
        self.overlay_origin.set(None);
    }

    /// Processes a [`ReorderEvent`] against a single flat list of movable item
    /// keys, delegating to [`Self::update`].
    pub fn update_list(&mut self, event: &ReorderEvent<K>, items: &[K]) -> Option<ReorderDrop<K>> {
        self.update_list_with_selection(event, items, &[])
    }

    /// Processes a [`ReorderEvent`] against a single flat list of movable item
    /// keys with a multi-selected set. Dragging any item in `selected` lifts
    /// all selected movable items in visual order; dragging an unselected item
    /// lifts only that item.
    pub fn update_list_with_selection(
        &mut self,
        event: &ReorderEvent<K>,
        items: &[K],
        selected: &[K],
    ) -> Option<ReorderDrop<K>> {
        self.apply_event(event, &ReorderSource::List(items), selected)
    }

    /// Processes a [`ReorderEvent`] against the current `groups` layout.
    /// Returns [`Some`] with a [`ReorderDrop`] when a drag ends on a valid target.
    pub fn update(
        &mut self,
        event: &ReorderEvent<K>,
        groups: &[Vec<ReorderItem<K>>],
    ) -> Option<ReorderDrop<K>> {
        self.update_with_selection(event, groups, &[])
    }

    /// Processes a [`ReorderEvent`] against the current `groups` layout with a
    /// multi-selected set. Dragging any movable item in `selected` lifts all
    /// movable selected items in visual order as one block; dragging an
    /// unselected item lifts only that item.
    pub fn update_with_selection(
        &mut self,
        event: &ReorderEvent<K>,
        groups: &[Vec<ReorderItem<K>>],
        selected: &[K],
    ) -> Option<ReorderDrop<K>> {
        self.apply_event(event, &ReorderSource::Groups(groups), selected)
    }

    fn apply_event(
        &mut self,
        event: &ReorderEvent<K>,
        source: &ReorderSource<'_, K>,
        selected: &[K],
    ) -> Option<ReorderDrop<K>> {
        match event {
            ReorderEvent::RowPlaced(id, place) => {
                let changed =
                    self.layout.borrow_mut().rows.insert(id.clone(), *place) != Some(*place);
                if let Some(active) = &mut self.dragging {
                    if active.item == *id {
                        active.width = place.width;
                        active.height = place.height;
                    } else if !active.contains(id) && changed {
                        self.recompute_source(source);
                    }
                }
                None
            }
            ReorderEvent::GroupPlaced(group, place) => {
                self.record_group_place(*group, *place);
                if self.dragging.is_some() {
                    self.recompute_source(source);
                }
                None
            }
            ReorderEvent::Dragged(drag) => match drag.phase {
                DragPhase::Began => {
                    match source {
                        ReorderSource::List(items) => self.begin_list(drag, items, selected),
                        ReorderSource::Groups(groups) => self.begin(drag, groups, selected),
                    }
                    None
                }
                DragPhase::Moved => {
                    if let Some(active) = &mut self.dragging {
                        active.pointer = (drag.x, drag.y);
                        self.recompute_source(source);
                    }
                    None
                }
                DragPhase::Ended => {
                    self.recompute_source(source);
                    self.finish_active()
                }
                DragPhase::Refused => {
                    self.cancel();
                    None
                }
            },
        }
    }

    fn recompute_source(&mut self, source: &ReorderSource<'_, K>) {
        match source {
            ReorderSource::List(items) => self.recompute_target_list(items),
            ReorderSource::Groups(groups) => self.recompute_target(groups),
        }
    }

    fn record_group_place(&self, group: usize, place: Placed) {
        let mut layout = self.layout.borrow_mut();
        if layout.groups.len() <= group {
            layout.groups.resize(group + 1, None);
        }
        layout.groups[group] = Some(place);
    }

    fn begin_list(&mut self, drag: &Drag, items: &[K], selected: &[K]) {
        let (start_x, start_y) = (drag.x - drag.dx, drag.y - drag.dy);
        let found = {
            let layout = self.layout.borrow();
            items.iter().enumerate().find_map(|(item_idx, id)| {
                let place = *layout.rows.get(id)?;
                let hit = (place.x..=place.x + place.width).contains(&start_x)
                    && (place.y..=place.y + place.height).contains(&start_y);
                hit.then_some((item_idx, id.clone(), place))
            })
        };
        let Some((from_index, item, place)) = found else {
            return;
        };
        let block = collect_dragged_list_block(items, from_index, &item, selected);
        self.start_drag(drag, start_y, 0, item, place, block);
        self.recompute_target_list(items);
    }

    fn begin(&mut self, drag: &Drag, groups: &[Vec<ReorderItem<K>>], selected: &[K]) {
        let (start_x, start_y) = (drag.x - drag.dx, drag.y - drag.dy);
        let found = {
            let layout = self.layout.borrow();
            groups.iter().enumerate().find_map(|(group_idx, items)| {
                items.iter().enumerate().find_map(|(item_idx, item)| {
                    if !item.movable {
                        return None;
                    }
                    let place = *layout.rows.get(&item.id)?;
                    let hit = (place.x..=place.x + place.width).contains(&start_x)
                        && (place.y..=place.y + place.height).contains(&start_y);
                    hit.then_some((group_idx, item_idx, item.id.clone(), place))
                })
            })
        };
        let Some((from_group, from_index, item, place)) = found else {
            return;
        };
        let block = collect_dragged_block(groups, from_group, from_index, &item, selected);
        self.start_drag(drag, start_y, from_group, item, place, block);
        self.recompute_target(groups);
    }

    fn start_drag(
        &mut self,
        drag: &Drag,
        start_y: f32,
        from_group: usize,
        item: K,
        place: Placed,
        block: DraggedBlock<K>,
    ) {
        let grab_offset_y = (start_y - place.y).clamp(0.0, place.height);
        self.dragging = Some(ActiveDrag {
            item,
            items: block.items,
            item_set: block.item_set,
            from_group,
            initial_slot: block.initial_slot,
            noop_slot: block.noop_slot,
            grab_offset_y,
            pointer: (drag.x, drag.y),
            x: place.x,
            width: place.width,
            height: place.height,
            target: Some(ReorderTarget::Slot {
                group: from_group,
                index: block.initial_slot,
            }),
        });
    }

    fn finish_active(&mut self) -> Option<ReorderDrop<K>> {
        self.overlay_origin.set(None);
        let active = self.dragging.take()?;
        let target = active.target?;
        if matches!(
            &target,
            ReorderTarget::Slot { group, index }
                if active.noop_slot == Some((*group, *index))
        ) {
            return None;
        }
        Some(ReorderDrop {
            item: active.item,
            items: active.items,
            from_group: active.from_group,
            target,
        })
    }

    fn nearest_group(
        &self,
        groups: &[Vec<ReorderItem<K>>],
        active: &ActiveDrag<K>,
        lifted_mid_y: f32,
        default_h: f32,
    ) -> Option<(usize, f32)> {
        let layout = self.layout.borrow();
        let pointer_x = active.pointer.0;
        if groups.len() == 1 {
            let gp = layout.groups.first().and_then(Option::as_ref)?;
            let within = pointer_x >= gp.x - HORIZONTAL_SLACK
                && pointer_x <= gp.x + gp.width + HORIZONTAL_SLACK;
            return within.then_some((0, gp.y));
        }

        let mut rest_heights: Vec<f32> = Vec::with_capacity(groups.len());
        let mut holder: Option<(usize, Placed, f32)> = None;
        for (group_idx, items) in groups.iter().enumerate() {
            let mut h = 0.0_f32;
            let mut count = 0_usize;
            for item in items {
                if active.contains(&item.id) {
                    continue;
                }
                if count > 0 {
                    h += 1.0;
                }
                h += layout.rows.get(&item.id).map_or(default_h, |p| p.height);
                count += 1;
            }
            rest_heights.push(h);
            if let Some(Some(gp)) = layout.groups.get(group_idx) {
                let diff = gp.height - h;
                if diff >= active.height * 0.5 && holder.is_none_or(|(_, _, best)| diff > best) {
                    holder = Some((group_idx, *gp, diff));
                }
            }
        }

        let mut best: Option<(usize, f32, f32)> = None;
        for (group_idx, _) in groups.iter().enumerate() {
            let Some(Some(gp)) = layout.groups.get(group_idx) else {
                continue;
            };
            if pointer_x < gp.x - HORIZONTAL_SLACK || pointer_x > gp.x + gp.width + HORIZONTAL_SLACK
            {
                continue;
            }
            let top = if let Some((holder_idx, hp, extra)) = holder
                && group_idx != holder_idx
                && gp.y > hp.y
                && gp.x < hp.x + hp.width
                && hp.x < gp.x + gp.width
            {
                gp.y - extra
            } else {
                gp.y
            };
            let bottom = top + rest_heights[group_idx];
            let dist = (top - lifted_mid_y).max(lifted_mid_y - bottom).max(0.0);
            if best.is_none_or(|(_, best_dist, _)| dist < best_dist) {
                best = Some((group_idx, dist, top));
            }
        }
        best.map(|(idx, _, top)| (idx, top))
    }

    fn recompute_target_list(&mut self, items: &[K]) {
        let Some(active) = &self.dragging else {
            return;
        };
        let lifted_mid_y = active.pointer.1 - active.grab_offset_y + active.height / 2.0;
        let default_h = row_height();
        let next_target = {
            let layout = self.layout.borrow();
            layout
                .groups
                .first()
                .and_then(Option::as_ref)
                .and_then(|gp| {
                    let pointer_x = active.pointer.0;
                    if pointer_x < gp.x - HORIZONTAL_SLACK
                        || pointer_x > gp.x + gp.width + HORIZONTAL_SLACK
                    {
                        return None;
                    }
                    let mut cursor_y = gp.y;
                    let mut slot_index = 0_usize;
                    let dragged_h = active.height;
                    for id in items {
                        if active.contains(id) {
                            continue;
                        }
                        let h = layout.rows.get(id).map_or(default_h, |p| p.height);
                        if lifted_mid_y < cursor_y + f32::midpoint(dragged_h, h) {
                            break;
                        }
                        cursor_y += h + 1.0;
                        slot_index += 1;
                    }
                    Some(ReorderTarget::Slot {
                        group: 0,
                        index: slot_index,
                    })
                })
        };
        if let Some(active) = &mut self.dragging {
            active.target = next_target;
        }
    }

    fn recompute_target(&mut self, groups: &[Vec<ReorderItem<K>>]) {
        let Some(active) = &self.dragging else {
            return;
        };
        let lifted_mid_y = active.pointer.1 - active.grab_offset_y + active.height / 2.0;
        let default_h = row_height();

        let Some((group_idx, group_top)) =
            self.nearest_group(groups, active, lifted_mid_y, default_h)
        else {
            if let Some(active) = &mut self.dragging {
                active.target = None;
            }
            return;
        };

        let next_target = {
            let layout = self.layout.borrow();
            let dragged_h = active.height;
            // Walk unshifted rest spans from the group's normalized top edge so
            // sibling shuffle animations never cause target oscillation.
            let mut cursor_y = group_top;
            let mut pinned_prefix = 0_usize;
            let mut seen_movable = false;
            let mut remaining_idx = 0_usize;
            let mut slot_index: Option<usize> = None;
            let mut into_target: Option<K> = None;

            for item in &groups[group_idx] {
                if active.contains(&item.id) {
                    continue;
                }
                if !seen_movable && !item.movable {
                    pinned_prefix += 1;
                } else {
                    seen_movable = true;
                }
                let drawn = layout.rows.get(&item.id);
                if into_target.is_none()
                    && item.accepts_into
                    && let Some(drawn) = drawn
                {
                    let band_top = drawn.y + drawn.height * 0.25;
                    let band_bottom = drawn.y + drawn.height * 0.75;
                    if lifted_mid_y >= band_top && lifted_mid_y <= band_bottom {
                        into_target = Some(item.id.clone());
                        break;
                    }
                }
                let h = drawn.map_or(default_h, |p| p.height);
                // Threshold for crossing remaining row `k` of height `h` with a
                // dragged row of height `dragged_h` is the midpoint of their
                // combined span `cursor_y + midpoint(dragged_h, h)`.
                if slot_index.is_none()
                    && remaining_idx >= pinned_prefix
                    && lifted_mid_y < cursor_y + f32::midpoint(dragged_h, h)
                {
                    slot_index = Some(remaining_idx);
                }
                cursor_y += h + 1.0;
                remaining_idx += 1;
            }

            if let Some(container) = into_target {
                Some(ReorderTarget::Into(container))
            } else {
                Some(ReorderTarget::Slot {
                    group: group_idx,
                    index: slot_index.unwrap_or(remaining_idx).max(pinned_prefix),
                })
            }
        };

        if let Some(active) = &mut self.dragging {
            active.target = next_target;
        }
    }

    /// Renders one reorderable group card. Rows omit the actively dragged item,
    /// spring-shuffle around a recessed drop slot, highlight container targets,
    /// and report live placement and handle drags through `on_event`.
    #[track_caller]
    pub fn card<M: 'static>(
        &self,
        group: usize,
        items: impl IntoIterator<Item = (K, impl IntoView<M>)>,
        on_event: impl Fn(ReorderEvent<K>) -> M + 'static,
    ) -> View<M>
    where
        K: 'static,
    {
        let dragged = self.dragging.as_ref();
        let active_slot = dragged.and_then(|d| match &d.target {
            Some(ReorderTarget::Slot { group: g, index }) if *g == group => Some(*index),
            None if d.from_group == group => Some(d.initial_slot),
            _ => None,
        });
        let into_target = dragged.and_then(|d| match &d.target {
            Some(ReorderTarget::Into(id)) => Some(id),
            _ => None,
        });

        let iter = items.into_iter();
        let est = iter.size_hint().0 + usize::from(active_slot.is_some());
        let mut lined: Vec<View<M>> = Vec::with_capacity(est.saturating_mul(2));
        let mut at = 0_usize;
        let mut slot_emitted = false;
        let mut prev_was_slot = false;

        for (id, row) in iter {
            if dragged.is_some_and(|d| d.contains(&id)) {
                continue;
            }
            if let (Some(d), Some(target_at)) = (dragged, active_slot)
                && !slot_emitted
                && at == target_at
            {
                lined.push(recessed_slot(d));
                slot_emitted = true;
                prev_was_slot = true;
                at += 1;
            }
            if at > 0 && !prev_was_slot {
                lined.push(separator_view(at));
            }
            let highlighted = into_target.is_some_and(|target| *target == id);
            lined.push(self.wrap_card_row(id, row.into(), highlighted));
            prev_was_slot = false;
            at += 1;
        }
        if let (Some(d), Some(_)) = (dragged, active_slot)
            && !slot_emitted
        {
            lined.push(recessed_slot(d));
            at += 1;
        }

        let has_rows = at > 0;
        if lined.is_empty() {
            lined.push(empty().margin(Insets::x(ROW_SIDES)));
        } else {
            round_card_ends(&mut lined);
        }

        let layout = Rc::clone(&self.layout);
        let on_drag = on_event;
        View::from(column(lined))
            .radius(LIST_RADIUS)
            .clip()
            .styled(move |look, style| {
                if has_rows {
                    look.fill = Some(style.list.background.into());
                    look.border = Some((1.0, style.card.rim.into()));
                    if style.shadows_enabled {
                        look.box_shadow = Some(cast(style.list.shadow));
                    }
                }
            })
            .on_placed_run(move |place| {
                let mut layout = layout.borrow_mut();
                if layout.groups.len() <= group {
                    layout.groups.resize(group + 1, None);
                }
                layout.groups[group] = Some(place);
                layout.root_origin = crate::tree::layout_root_origin();
            })
            .on_drag_by_handle(move |drag| on_drag(ReorderEvent::Dragged(drag)))
    }

    #[track_caller]
    fn wrap_card_row<M: 'static>(&self, id: K, mut row: View<M>, highlighted: bool) -> View<M>
    where
        K: 'static,
    {
        if row.layout.margin != Insets::default() {
            row.handlers_mut().spills = true;
        }
        let layout = Rc::clone(&self.layout);
        let row_id = id.clone();
        // Wrap caller rows in a zero-margin slot container so Placed bounds
        // match the full column slot even when the row carries outer margins.
        let mut wrapped: View<M> = View::from(crate::overlay![row])
            .on_placed_run(move |place| {
                layout.borrow_mut().rows.insert(row_id.clone(), place);
            })
            .animate(Spring::SWIFT)
            .key(("reorder-row", id));
        if highlighted {
            wrapped = wrapped.background(paint::ACCENT_SOFT);
        }
        wrapped
    }

    /// The lifted row (or stacked multi-item preview with a count badge when
    /// multiple rows are dragged) floating over the window while a drag is
    /// active. Place this in the window's overlay layer
    /// ([`Body::over`](crate::Body::over) or equivalent).
    #[track_caller]
    pub fn lifted<M: 'static>(&self, build_row: impl FnOnce(&K) -> View<M>) -> Option<View<M>> {
        let active = self.dragging.as_ref()?;
        let row = build_row(&active.item).radius(LIST_RADIUS);
        let count = active.items.len();
        let content: View<M> = if count > 1 {
            let badge = count_badge(u32::try_from(count).unwrap_or(u32::MAX)).map(|badge| {
                badge.align(Align::End, Align::Center).margin(Insets {
                    right: ROW_SIDES,
                    ..Insets::default()
                })
            });
            crate::overlay![row, ..badge].into()
        } else {
            row
        };
        let root_origin = self.layout.borrow().root_origin;
        Some(floating_preview(
            active,
            content,
            count > 1,
            root_origin,
            &self.overlay_origin,
        ))
    }

    /// Like [`Self::lifted`], passing all lifted items in their visual order
    /// so callers can render a custom multi-item drag preview.
    #[track_caller]
    pub fn lifted_items<M: 'static>(
        &self,
        build_preview: impl FnOnce(&[K]) -> View<M>,
    ) -> Option<View<M>> {
        let active = self.dragging.as_ref()?;
        let preview = build_preview(&active.items).radius(LIST_RADIUS);
        let root_origin = self.layout.borrow().root_origin;
        Some(floating_preview(
            active,
            preview,
            active.items.len() > 1,
            root_origin,
            &self.overlay_origin,
        ))
    }
}

#[track_caller]
fn recessed_slot<K: Clone + Eq + Hash + 'static, M: 'static>(drag: &ActiveDrag<K>) -> View<M> {
    crate::overlay![empty().margin(Insets::x(ROW_SIDES))]
        .min_size(0.0, drag.height)
        .background(Paint::Foreground(SLOT_FILL))
        .key(("reorder-slot", drag.item.clone()))
        .into()
}

#[track_caller]
fn separator_view<M>(at: usize) -> View<M> {
    empty()
        .min_size(0.0, 1.0)
        .background(paint::LIST_SEPARATOR)
        .hidden_from_access()
        .key(("reorder-sep", at))
}

fn round_card_ends<M>(lined: &mut [View<M>]) {
    if let Some(first) = lined.first_mut() {
        let radii = &mut first.look_mut().radii;
        radii[0] = LIST_RADIUS;
        radii[1] = LIST_RADIUS;
    }
    if let Some(last) = lined.last_mut() {
        let radii = &mut last.look_mut().radii;
        radii[2] = LIST_RADIUS;
        radii[3] = LIST_RADIUS;
    }
}

enum ReorderSource<'a, K> {
    List(&'a [K]),
    Groups(&'a [Vec<ReorderItem<K>>]),
}

struct DraggedBlock<K> {
    items: Vec<K>,
    item_set: HashSet<K>,
    initial_slot: usize,
    noop_slot: Option<(usize, usize)>,
}

fn collect_dragged_list_block<K: Clone + Eq + Hash>(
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

fn collect_dragged_block<K: Clone + Eq + Hash>(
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
    let contiguous =
        in_group == items.len() && first_idx.is_some_and(|first| last_idx - first + 1 == in_group);
    let noop_slot = contiguous
        .then(|| first_idx.map(|first| (from_group, first)))
        .flatten();
    DraggedBlock {
        items,
        item_set,
        initial_slot,
        noop_slot,
    }
}

#[track_caller]
fn floating_preview<K, M: 'static>(
    active: &ActiveDrag<K>,
    content: View<M>,
    stacked: bool,
    root_origin: (f32, f32),
    overlay_origin: &Rc<Cell<Option<(f32, f32)>>>,
) -> View<M> {
    let origin = overlay_origin.get().unwrap_or(root_origin);
    let x = active.x - origin.0;
    let y = active.pointer.1 - active.grab_offset_y - origin.1;
    let card: View<M> = View::from(crate::overlay![content])
        .min_size(active.width, active.height)
        .max_width(active.width)
        .radius(LIST_RADIUS)
        .clip()
        .styled(|look, style| {
            let fill = match style.scheme {
                Scheme::Light => style.list.background,
                Scheme::Dark => style.overlay.background,
            };
            look.fill = Some(fill.into());
            look.border = Some((1.0, style.card.rim.into()));
            if style.shadows_enabled {
                look.box_shadow = Some(cast(style.shadows.card));
            }
        })
        .scale(LIFT_SCALE)
        .animate(Spring::SWIFT);
    let stack: View<M> = if stacked {
        let peek_width = (active.width - 12.0).max(0.0);
        let peek: View<M> = empty()
            .min_size(peek_width, active.height)
            .max_width(peek_width)
            .radius(LIST_RADIUS)
            .styled(|look, style| {
                let fill = match style.scheme {
                    Scheme::Light => style.list.background,
                    Scheme::Dark => style.overlay.background,
                };
                look.fill = Some(fill.into());
                look.border = Some((1.0, style.card.rim.into()));
            })
            .opacity(0.7)
            .margin(Insets {
                top: 5.0,
                left: 6.0,
                ..Insets::default()
            })
            .align(Align::Start, Align::Start);
        crate::overlay![peek, card].into()
    } else {
        card
    };
    let lifted: View<M> = View::from(crate::overlay![stack])
        .inert()
        .align(Align::Start, Align::Start)
        .position(x, y)
        .key("reorder-lifted");
    let overlay_origin = Rc::clone(overlay_origin);
    View::from(crate::overlay![lifted])
        .inert()
        .expand()
        .on_placed_run(move |place| {
            overlay_origin.set(Some((place.x, place.y)));
        })
        .key("reorder-lifted-layer")
}

#[cfg(test)]
mod tests;
