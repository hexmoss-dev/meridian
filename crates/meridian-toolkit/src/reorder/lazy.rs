use std::cell::RefCell;
use std::collections::HashSet;
use std::hash::Hash;
use std::rc::Rc;

use meridian_motion::Spring;

use super::preview::{recessed_slot, separator_view};
use super::target::{ActiveDrag, CardChild, ReorderLayout};
use crate::{
    Insets, IntoView, View, Widget, WidgetLook, WidgetMotion, controls::LIST_RADIUS, paint,
    view::column,
};

pub(super) enum LazyEntry<K> {
    Row {
        source_index: usize,
        id: K,
        has_top_separator: bool,
        highlighted: bool,
        round_top: bool,
        round_bottom: bool,
    },
    Slot {
        item: K,
        height: f32,
        visible: bool,
        round_top: bool,
        round_bottom: bool,
    },
}

pub(super) struct LazyPlan<K> {
    pub(super) entries: Vec<LazyEntry<K>>,
    pub(super) children: Vec<CardChild<K>>,
    pub(super) live_ids: HashSet<K>,
}

pub(super) fn build_lazy_plan<K: Clone + Eq + Hash>(
    count: usize,
    id_at: impl Fn(usize) -> K,
    dragged: Option<&ActiveDrag<K>>,
    active_slot: Option<usize>,
    slot_visible: bool,
    into_target: Option<&K>,
) -> LazyPlan<K> {
    let est = count + usize::from(active_slot.is_some());
    let mut entries = Vec::with_capacity(est);
    let mut children = Vec::with_capacity(est.saturating_mul(2));
    let mut live_ids = HashSet::with_capacity(count);
    let mut at = 0_usize;
    let mut slot_emitted = false;
    let mut prev_was_slot = false;

    for source_index in 0..count {
        let id = id_at(source_index);
        live_ids.insert(id.clone());
        if dragged.is_some_and(|d| d.contains(&id)) {
            continue;
        }
        if let (Some(d), Some(target_at)) = (dragged, active_slot)
            && !slot_emitted
            && at == target_at
        {
            push_slot(&mut entries, &mut children, d, slot_visible);
            slot_emitted = true;
            prev_was_slot = true;
            at += 1;
        }
        let has_top_separator = at > 0 && !prev_was_slot;
        if has_top_separator {
            children.push(CardChild::Separator);
        }
        let highlighted = into_target.is_some_and(|target| *target == id);
        children.push(CardChild::Row(id.clone()));
        entries.push(LazyEntry::Row {
            source_index,
            id,
            has_top_separator,
            highlighted,
            round_top: false,
            round_bottom: false,
        });
        prev_was_slot = false;
        at += 1;
    }
    if let (Some(d), Some(_)) = (dragged, active_slot)
        && !slot_emitted
    {
        push_slot(&mut entries, &mut children, d, slot_visible);
    }

    mark_end_radii(&mut entries);
    LazyPlan {
        entries,
        children,
        live_ids,
    }
}

fn push_slot<K: Clone>(
    entries: &mut Vec<LazyEntry<K>>,
    children: &mut Vec<CardChild<K>>,
    drag: &ActiveDrag<K>,
    visible: bool,
) {
    entries.push(LazyEntry::Slot {
        item: drag.item.clone(),
        height: drag.height,
        visible,
        round_top: false,
        round_bottom: false,
    });
    children.push(CardChild::Slot(drag.height));
}

#[track_caller]
pub(super) fn build_lazy_entry_view<K: Clone + Eq + Hash + 'static, M: 'static, W: IntoView<M>>(
    entry: &LazyEntry<K>,
    group: usize,
    layout: &Rc<RefCell<ReorderLayout<K>>>,
    build_row: &dyn Fn(usize, &K) -> W,
) -> View<M> {
    match entry {
        LazyEntry::Slot {
            item,
            height,
            visible,
            round_top,
            round_bottom,
        } => {
            let mut view = recessed_slot(item.clone(), *height, *visible);
            apply_end_radii(&mut view, *round_top, *round_bottom);
            view
        }
        LazyEntry::Row {
            source_index,
            id,
            has_top_separator,
            highlighted,
            round_top,
            round_bottom,
        } => {
            let mut row = build_row(*source_index, id).into();
            if row.layout.margin != Insets::default() {
                row.handlers_mut().spills = true;
            }
            let layout_ref = Rc::clone(layout);
            let row_id = id.clone();
            let mut slot: View<M> =
                View::from(crate::overlay![row]).key(("reorder-row", id.clone()));
            slot.run_mut().sized = Some(Rc::new(move |width, height| {
                layout_ref
                    .borrow_mut()
                    .ensure_group(group)
                    .row_sizes
                    .insert(row_id.clone(), (width, height));
            }));
            if *highlighted {
                slot = slot.background(paint::ACCENT_SOFT);
            }
            apply_end_radii(&mut slot, *round_top, *round_bottom);
            let mut parts: Vec<View<M>> = Vec::with_capacity(2);
            if *has_top_separator {
                parts.push(separator_view(0));
            }
            parts.push(slot);
            let mut container = View::from(column(parts))
                .animate(Spring::SWIFT)
                .key(("reorder-lazy-row", id.clone()));
            apply_end_radii(&mut container, *round_top, *round_bottom);
            container
        }
    }
}

fn mark_end_radii<K>(entries: &mut [LazyEntry<K>]) {
    if let Some(first) = entries.first_mut() {
        match first {
            LazyEntry::Row { round_top, .. } | LazyEntry::Slot { round_top, .. } => {
                *round_top = true;
            }
        }
    }
    if let Some(last) = entries.last_mut() {
        match last {
            LazyEntry::Row { round_bottom, .. } | LazyEntry::Slot { round_bottom, .. } => {
                *round_bottom = true;
            }
        }
    }
}

fn apply_end_radii<M>(view: &mut View<M>, round_top: bool, round_bottom: bool) {
    let radii = &mut view.look_mut().radii;
    if round_top {
        radii[0] = LIST_RADIUS;
        radii[1] = LIST_RADIUS;
    }
    if round_bottom {
        radii[2] = LIST_RADIUS;
        radii[3] = LIST_RADIUS;
    }
}
