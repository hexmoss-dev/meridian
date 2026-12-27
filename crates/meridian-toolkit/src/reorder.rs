//! Reorderable lists: drag a row by its grip handle to lift it off the block,
//! spring-shuffle neighbors around a clean recessed slot, auto-scroll at
//! scroll edges, and drop into a new position or container row.

mod lazy;
mod preview;
mod target;

use std::cell::RefCell;
use std::collections::HashSet;
use std::hash::Hash;
use std::rc::Rc;

use meridian_motion::Spring;

use self::lazy::{build_lazy_entry_view, build_lazy_plan};
use self::preview::{LiveLifted, floating_preview, recessed_slot, round_card_ends, separator_view};
pub(crate) use self::preview::{is_lifted_key, live_lifted_position};
use self::target::{
    ActiveDrag, CardChild, DraggedBlock, HANDLE_SLOP, ReorderLayout, ReorderSource,
    collapse_bias_group, collapse_bias_list, collect_dragged_block, collect_dragged_list_block,
    find_hit_group, find_hit_list, recompute_target, recompute_target_list, reconcile_groups,
    reconcile_list,
};
use crate::{
    Align, Cursor, Drag, DragPhase, Insets, IntoView, Length, Placed, View, Widget, WidgetInput,
    WidgetLayout, WidgetLook, WidgetMotion,
    controls::{LIST_RADIUS, cast, count_badge},
    paint,
    rows::{ROW_SIDES, row_height},
    view::{column, empty, icon, lazy_list},
};

const HANDLE_ICON: f32 = 16.0;
const HANDLE_OPACITY: f32 = 0.45;

/// Standard leading grip handle for reorderable rows.
#[track_caller]
pub fn drag_handle<M>() -> View<M> {
    View::from(
        icon("list-drag-handle-symbolic", HANDLE_ICON)
            .opacity(HANDLE_OPACITY)
            .drag_handle()
            .cursor(Cursor::Grab)
            .hit_slop(Insets::all(HANDLE_SLOP)),
    )
    .min_touch_target()
}

/// Events routed from reorderable rows and cards into [`Reorder::update`].
///
/// [`Reorder::card`] and [`Reorder::lazy_card`] record row and group geometry
/// automatically; construct [`ReorderEvent::RowPlaced`] and
/// [`ReorderEvent::GroupPlaced`] only when driving [`Reorder`] from a custom
/// manual layout.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum ReorderEvent<K> {
    /// Manual-layout hook reporting a row's bounding box; [`Reorder::card`] and [`Reorder::lazy_card`] track this internally.
    RowPlaced(K, Placed),
    /// Manual-layout hook reporting a group card's bounding box; [`Reorder::card`] and [`Reorder::lazy_card`] track this internally.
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

/// Controller for handle-dragged row reordering with live spring shuffle,
/// across one or more grouped cards.
#[derive(Debug, Clone)]
pub struct Reorder<K> {
    layout: Rc<RefCell<ReorderLayout<K>>>,
    live: Rc<LiveLifted>,
    dragging: Option<ActiveDrag<K>>,
    needs_rebuild: bool,
}

impl<K> Default for Reorder<K> {
    fn default() -> Self {
        Self {
            layout: Rc::new(RefCell::new(ReorderLayout::default())),
            live: Rc::new(LiveLifted::default()),
            dragging: None,
            needs_rebuild: false,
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

    /// Reports whether the most recent [`Reorder::update`] or [`Reorder::update_list`]
    /// call changed structural drag state (drag start/end, active target, selection
    /// membership, or lifted width) and requires a view rebuild.
    #[must_use]
    pub fn needs_rebuild(&self) -> bool {
        self.needs_rebuild
    }

    /// Cancels an active drag without emitting a drop.
    pub fn cancel(&mut self) {
        self.needs_rebuild = self.dragging.take().is_some();
        self.live.clear();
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
        let was_dragging = self.dragging.is_some();
        let prev_target = self.dragging.as_ref().and_then(|d| d.target.clone());
        let prev_count = self.dragging.as_ref().map_or(0, |d| d.items.len());
        let prev_width = self
            .dragging
            .as_ref()
            .map(|d| d.live_x_width(&self.layout.borrow()).1.to_bits());

        let drop = match event {
            ReorderEvent::RowPlaced(id, place) => {
                self.on_row_placed(id, *place, source);
                None
            }
            ReorderEvent::GroupPlaced(group, place) => {
                self.layout.borrow_mut().set_group_place(*group, *place);
                if self.dragging.is_some() {
                    self.recompute_source(source);
                }
                None
            }
            ReorderEvent::Dragged(drag) => self.on_dragged(drag, source, selected),
        };

        self.sync_live_and_rebuild(was_dragging, prev_target.as_ref(), prev_count, prev_width);
        drop
    }

    fn on_row_placed(&mut self, id: &K, place: Placed, source: &ReorderSource<'_, K>) {
        let changed = self
            .layout
            .borrow_mut()
            .manual_rows
            .insert(id.clone(), place)
            != Some(place);
        if let Some(active) = &mut self.dragging {
            if active.item == *id {
                let layout = self.layout.borrow();
                active.x = place.x;
                active.width = place.width;
                active.height = place.height;
                if let Some(gp) = layout.group_place(active.from_group) {
                    active.x_inset = place.x - gp.x;
                    active.width_inset = gp.width - place.width;
                }
            } else if !active.contains(id) && changed {
                self.recompute_source(source);
            }
        }
    }

    fn on_dragged(
        &mut self,
        drag: &Drag,
        source: &ReorderSource<'_, K>,
        selected: &[K],
    ) -> Option<ReorderDrop<K>> {
        match drag.phase {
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
        }
    }

    fn sync_live_and_rebuild(
        &mut self,
        was_dragging: bool,
        prev_target: Option<&ReorderTarget<K>>,
        prev_count: usize,
        prev_width: Option<u32>,
    ) {
        let layout = self.layout.borrow();
        let is_dragging = self.dragging.is_some();
        let next_width = self
            .dragging
            .as_ref()
            .map(|d| d.live_x_width(&layout).1.to_bits());
        if let Some(active) = &self.dragging {
            let surface_pos = active.surface_pos(&layout);
            if was_dragging {
                self.live.set_surface_pos(surface_pos);
            } else {
                LiveLifted::activate(&self.live, surface_pos);
            }
        } else if was_dragging {
            self.live.clear();
        }
        let next_target = self.dragging.as_ref().and_then(|d| d.target.as_ref());
        let next_count = self.dragging.as_ref().map_or(0, |d| d.items.len());
        self.needs_rebuild = is_dragging != was_dragging
            || next_target != prev_target
            || next_count != prev_count
            || next_width != prev_width;
    }

    fn recompute_source(&mut self, source: &ReorderSource<'_, K>) {
        let valid = {
            let Some(active) = &mut self.dragging else {
                return;
            };
            let layout = self.layout.borrow();
            match source {
                ReorderSource::List(items) => {
                    if reconcile_list(active, &layout, items) {
                        recompute_target_list(active, &layout, items);
                        true
                    } else {
                        false
                    }
                }
                ReorderSource::Groups(groups) => {
                    if reconcile_groups(active, &layout, groups) {
                        recompute_target(active, &layout, groups);
                        true
                    } else {
                        false
                    }
                }
            }
        };
        if !valid {
            self.cancel();
        }
    }

    fn begin_list(&mut self, drag: &Drag, items: &[K], selected: &[K]) {
        let start = (drag.x - drag.dx, drag.y - drag.dy);
        let found = find_hit_list(&self.layout.borrow(), items, start);
        let Some((from_index, item, place)) = found else {
            return;
        };
        let block = collect_dragged_list_block(items, from_index, &item, selected);
        let collapse_bias =
            collapse_bias_list(&self.layout.borrow(), items, from_index, &block.item_set);
        self.start_drag(drag, start.1, 0, item, place, block, collapse_bias);
        self.recompute_source(&ReorderSource::List(items));
    }

    fn begin(&mut self, drag: &Drag, groups: &[Vec<ReorderItem<K>>], selected: &[K]) {
        let start = (drag.x - drag.dx, drag.y - drag.dy);
        let found = find_hit_group(&self.layout.borrow(), groups, start);
        let Some((from_group, from_index, item, place)) = found else {
            return;
        };
        let block = collect_dragged_block(groups, from_group, from_index, &item, selected);
        let collapse_bias = collapse_bias_group(
            &self.layout.borrow(),
            &groups[from_group],
            from_group,
            from_index,
            &block.item_set,
        );
        self.start_drag(drag, start.1, from_group, item, place, block, collapse_bias);
        self.recompute_source(&ReorderSource::Groups(groups));
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "internal drag initialization from verified hit geometry and selection block"
    )]
    fn start_drag(
        &mut self,
        drag: &Drag,
        start_y: f32,
        from_group: usize,
        item: K,
        place: Placed,
        block: DraggedBlock<K>,
        collapse_bias: f32,
    ) {
        let (x_inset, width_inset) = self
            .layout
            .borrow()
            .group_place(from_group)
            .map_or((0.0, 0.0), |gp| (place.x - gp.x, gp.width - place.width));
        let grab_offset_y = (start_y - place.y).clamp(0.0, place.height);
        self.dragging = Some(ActiveDrag {
            item,
            items: block.items,
            item_set: block.item_set,
            from_group,
            initial_slot: block.initial_slot,
            noop_slot: block.noop_slot,
            last_slot: (from_group, block.initial_slot),
            collapse_bias,
            grab_offset_y,
            pointer: (drag.x, drag.y),
            x: place.x,
            width: place.width,
            x_inset,
            width_inset,
            height: place.height,
            target: Some(ReorderTarget::Slot {
                group: from_group,
                index: block.initial_slot,
            }),
        });
    }

    fn finish_active(&mut self) -> Option<ReorderDrop<K>> {
        self.live.clear();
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
        let (active_slot, slot_visible, into_target) = self.slot_state_for_group(group);
        let dragged = self.dragging.as_ref();
        let iter = items.into_iter();
        let est = iter.size_hint().0 + usize::from(active_slot.is_some());
        let mut lined: Vec<View<M>> = Vec::with_capacity(est.saturating_mul(2));
        let mut card_children: Vec<CardChild<K>> = Vec::with_capacity(est.saturating_mul(2));
        let mut live_ids: HashSet<K> = HashSet::with_capacity(est);
        let mut at = 0_usize;
        let mut slot_emitted = false;
        let mut prev_was_slot = false;

        for (id, row) in iter {
            live_ids.insert(id.clone());
            if dragged.is_some_and(|d| d.contains(&id)) {
                continue;
            }
            if let (Some(d), Some(target_at)) = (dragged, active_slot)
                && !slot_emitted
                && at == target_at
            {
                lined.push(recessed_slot(d.item.clone(), d.height, slot_visible));
                card_children.push(CardChild::Slot(d.height));
                slot_emitted = true;
                prev_was_slot = true;
                at += 1;
            }
            if at > 0 && !prev_was_slot {
                lined.push(separator_view(at));
                card_children.push(CardChild::Separator);
            }
            let highlighted = into_target.is_some_and(|target| *target == id);
            card_children.push(CardChild::Row(id.clone()));
            lined.push(self.wrap_card_row(group, id, row.into(), highlighted));
            prev_was_slot = false;
            at += 1;
        }
        if let (Some(d), Some(_)) = (dragged, active_slot)
            && !slot_emitted
        {
            lined.push(recessed_slot(d.item.clone(), d.height, slot_visible));
            card_children.push(CardChild::Slot(d.height));
            at += 1;
        }

        self.record_card_structure(group, card_children, &live_ids, None);
        let has_rows = at > 0;
        if lined.is_empty() {
            lined.push(empty().margin(Insets::x(ROW_SIDES)));
        } else {
            round_card_ends(&mut lined);
        }

        self.finish_card_view(group, View::from(column(lined)), has_rows, on_event)
    }

    /// Renders a virtualized reorderable group card backed by [`lazy_list`].
    ///
    /// Only rows intersecting the enclosing [`scroll`](crate::scroll) viewport
    /// call `build_row`, while drop slots, row heights, separators, end radii,
    /// container highlights, multi-select drags, keyboard focus, and spring
    /// shuffling match [`Reorder::card`].
    ///
    /// Pass `estimated_height` matching the typical row height (excluding the
    /// 1 px separator) so unmeasured off-screen spans align with the virtual
    /// scroll offsets. Wrap the card inside a vertical [`scroll`](crate::scroll)
    /// (or [`Page::scrolled`](crate::Page::scrolled) / [`sections`](crate::sections))
    /// so it receives viewport bounds.
    #[track_caller]
    pub fn lazy_card<M: 'static, W: IntoView<M>>(
        &self,
        group: usize,
        count: usize,
        estimated_height: impl Into<Length>,
        id_at: impl Fn(usize) -> K,
        build_row: impl Fn(usize, &K) -> W + 'static,
        on_event: impl Fn(ReorderEvent<K>) -> M + 'static,
    ) -> View<M>
    where
        K: 'static,
    {
        let estimated = estimated_height.into().0;
        let est_row = if estimated.is_finite() {
            estimated.max(1.0)
        } else {
            row_height()
        };
        let (active_slot, slot_visible, into_target) = self.slot_state_for_group(group);
        let plan = build_lazy_plan(
            count,
            id_at,
            self.dragging.as_ref(),
            active_slot,
            slot_visible,
            into_target,
        );
        self.record_card_structure(group, plan.children, &plan.live_ids, Some(est_row));

        let has_rows = !plan.entries.is_empty();
        let content: View<M> = if has_rows {
            let entries = Rc::new(plan.entries);
            let layout = Rc::clone(&self.layout);
            let build_row = Rc::new(build_row);
            let entry_count = entries.len();
            // Non-first rows include a 1 px top separator inside each lazy slot.
            let slot_estimate = est_row + 1.0;
            View::from(lazy_list(entry_count, slot_estimate, move |visual_at| {
                build_lazy_entry_view(&entries[visual_at], group, &layout, build_row.as_ref())
            }))
        } else {
            View::from(column([empty().margin(Insets::x(ROW_SIDES))]))
        };
        self.finish_card_view(group, content, has_rows, on_event)
    }

    #[track_caller]
    fn finish_card_view<M: 'static>(
        &self,
        group: usize,
        content: View<M>,
        has_rows: bool,
        on_event: impl Fn(ReorderEvent<K>) -> M + 'static,
    ) -> View<M>
    where
        K: 'static,
    {
        let layout = Rc::clone(&self.layout);
        let live = Rc::clone(&self.live);
        content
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
                let root_origin = crate::tree::layout_root_origin();
                let mut layout = layout.borrow_mut();
                layout.set_group_place(group, place);
                layout.root_origin = root_origin;
                live.set_root_origin(root_origin);
            })
            .on_drag_by_handle(move |drag| on_event(ReorderEvent::Dragged(drag)))
    }

    fn slot_state_for_group(&self, group: usize) -> (Option<usize>, bool, Option<&K>) {
        let Some(drag) = self.dragging.as_ref() else {
            return (None, false, None);
        };
        let (slot, visible) = match &drag.target {
            Some(ReorderTarget::Slot { group: g, index }) if *g == group => (Some(*index), true),
            Some(ReorderTarget::Into(_)) if drag.last_slot.0 == group => {
                (Some(drag.last_slot.1), false)
            }
            None if drag.from_group == group => (Some(drag.initial_slot), true),
            _ => (None, false),
        };
        let into = match &drag.target {
            Some(ReorderTarget::Into(id)) => Some(id),
            _ => None,
        };
        (slot, visible, into)
    }

    fn record_card_structure(
        &self,
        group: usize,
        children: Vec<CardChild<K>>,
        live_ids: &HashSet<K>,
        default_row_height: Option<f32>,
    ) {
        let mut layout = self.layout.borrow_mut();
        let entry = layout.ensure_group(group);
        entry.children = children;
        entry.default_row_height = default_row_height;
        entry
            .row_sizes
            .retain(|id, _| live_ids.contains(id) || self.is_dragging(id));
    }

    #[track_caller]
    fn wrap_card_row<M: 'static>(
        &self,
        group: usize,
        id: K,
        mut row: View<M>,
        highlighted: bool,
    ) -> View<M>
    where
        K: 'static,
    {
        if row.layout.margin != Insets::default() {
            row.handlers_mut().spills = true;
        }
        let layout = Rc::clone(&self.layout);
        let row_id = id.clone();
        // Wrap caller rows in a zero-margin slot container so row sizes match
        // the full column slot without firing per-row placement callbacks on scroll.
        let mut wrapped: View<M> = View::from(crate::overlay![row])
            .animate(Spring::SWIFT)
            .key(("reorder-row", id));
        wrapped.run_mut().sized = Some(Rc::new(move |width, height| {
            layout
                .borrow_mut()
                .ensure_group(group)
                .row_sizes
                .insert(row_id.clone(), (width, height));
        }));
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
        let layout = self.layout.borrow();
        let (x, width) = active.live_x_width(&layout);
        let surface_pos = (x, active.pointer.1 - active.grab_offset_y);
        Some(floating_preview(
            surface_pos,
            width,
            active.height,
            content,
            count > 1,
            &self.live,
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
        let layout = self.layout.borrow();
        let (x, width) = active.live_x_width(&layout);
        let surface_pos = (x, active.pointer.1 - active.grab_offset_y);
        Some(floating_preview(
            surface_pos,
            width,
            active.height,
            preview,
            active.items.len() > 1,
            &self.live,
        ))
    }
}

#[cfg(test)]
mod tests;
