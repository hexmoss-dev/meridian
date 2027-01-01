//! Pointer hover transitions, tooltip rest timers, and touched-state marking.

use std::{
    cell::Cell,
    rc::{Rc, Weak},
    time::Instant,
};

use meridian_canvas::NodeId;

use super::{
    Frame, Held, Press, TOOLTIP_WAIT,
    hit::{self, id_of},
};
use crate::tree::{Node, Rest, Shown};

pub(super) fn pointed<M>(
    node: &mut Node<M>,
    parent: Frame,
    pointer: Option<(f32, f32)>,
    popup_anchor: Option<NodeId>,
    told: &mut Vec<M>,
) {
    let mut path = None;
    pointed_with(node, parent, pointer, popup_anchor, &mut path, told);
}

pub(super) fn pointed_with<M>(
    node: &mut Node<M>,
    parent: Frame,
    pointer: Option<(f32, f32)>,
    popup_anchor: Option<NodeId>,
    path: &mut Option<Vec<usize>>,
    told: &mut Vec<M>,
) {
    if !node.holds.pointer_hover {
        return;
    }
    let resolved = pointer.map(|at| {
        path.get_or_insert_with(|| hit::pointer_taker_path(node, at))
            .as_slice()
    });
    let popup_path = popup_anchor.and_then(|anchor| hit::path_of(node, anchor));
    pointed_in(node, parent, pointer, resolved, popup_path.as_deref(), told);
}

fn notify_pointed_node<M>(
    node: &mut Node<M>,
    frame: Frame,
    pointer: Option<(f32, f32)>,
    pointer_over: bool,
    over: bool,
    told: &mut Vec<M>,
) {
    if let Some(handlers) = node.handlers.get() {
        if let Some(follows) = &handlers.pointer {
            match pointer.filter(|_| pointer_over) {
                Some(at) => {
                    node.pointer_told = true;
                    told.push(follows(Some(at)));
                }
                None if node.pointer_told => {
                    node.pointer_told = false;
                    told.push(follows(None));
                }
                None => {}
            }
        }
        if let Some(hover) = &handlers.hover
            && over != node.hover_told
        {
            node.hover_told = over;
            told.push(hover(over));
        }
    }
    if let crate::tree::Shown::RichText(rich) = &mut node.shown {
        let local = pointer
            .filter(|_| pointer_over)
            .and_then(|at| frame.local(at));
        let (visual_changed, hovered_msg) = rich.update_hover(local, node.place, node.layout.align);
        if visual_changed {
            node.sent.subtree_clean = false;
        }
        if let Some(msg) = hovered_msg {
            told.push(msg);
        }
    }
}

fn pointed_in<M>(
    node: &mut Node<M>,
    parent: Frame,
    pointer: Option<(f32, f32)>,
    path: Option<&[usize]>,
    popup_path: Option<&[usize]>,
    told: &mut Vec<M>,
) {
    if !node.holds.pointer_hover {
        return;
    }
    let frame = parent.of(node);
    let active = !node.handlers.insensitive() && !node.handlers.inert();
    let pointer = pointer.filter(|_| active);
    let popup_path = popup_path.filter(|_| active);
    let pointer_over = pointer.is_some_and(|at| frame.covers(node, at));
    let over = pointer_over || popup_path.is_some();
    notify_pointed_node(node, frame, pointer, pointer_over, over, told);
    let pointer_inside = pointer.filter(|&at| frame.may_hold(node, at));
    let taken = pointer_inside.and_then(|_| path.and_then(|p| p.first().copied()));
    let rest = path.and_then(|p| p.get(1..));
    let popup_next = popup_path.and_then(|p| p.split_first());
    for at in 0..node.children.len() {
        if !node.shown.shows(&node.children[at]) {
            continue;
        }
        let child_frame = frame.within_child(node, at);
        let child_pointer =
            pointer_inside.filter(|_| taken.is_none_or(|over| !hit::drawn_under(node, at, over)));
        let child_path = if taken == Some(at) { rest } else { None };
        let child_popup = popup_next
            .filter(|&(&idx, _)| idx == at)
            .map(|(_, tail)| tail);
        pointed_in(
            &mut node.children[at],
            child_frame,
            child_pointer,
            child_path,
            child_popup,
            told,
        );
    }
}

pub(super) fn left_tooltips<M>(
    node: &mut Node<M>,
    parent: Frame,
    pointer: Option<(f32, f32)>,
    path: Option<&[usize]>,
) -> (bool, bool) {
    if !node.holds.tooltip {
        return (false, false);
    }
    let owned;
    let resolved = if let Some(path) = path {
        Some(path)
    } else if let Some(at) = pointer {
        owned = hit::pointer_taker_path(node, at);
        Some(owned.as_slice())
    } else {
        None
    };
    left_tooltips_in(node, parent, pointer, resolved)
}

fn left_tooltips_in<M>(
    node: &mut Node<M>,
    parent: Frame,
    pointer: Option<(f32, f32)>,
    path: Option<&[usize]>,
) -> (bool, bool) {
    if !node.holds.tooltip {
        return (false, false);
    }
    let frame = parent.of(node);
    let pointer = pointer.filter(|_| !node.handlers.inert());
    let mut showed = false;
    if node.handlers.get().is_some_and(|h| h.tooltip.is_some())
        && !pointer.is_some_and(|at| frame.covers(node, at))
    {
        showed = node.tooltip.take().is_some();
        node.rest = None;
    }
    let pointer_inside = pointer.filter(|&at| frame.may_hold(node, at));
    let taken = pointer_inside.and_then(|_| path.and_then(|p| p.first().copied()));
    let rest = path.and_then(|p| p.get(1..));
    let mut rests = node.rest.is_some() || node.tooltip.is_some();
    for at in 0..node.children.len() {
        let shown = node.shown.shows(&node.children[at]);
        let child_frame = frame.within_child(node, at);
        let child_pointer = pointer_inside
            .filter(|_| shown && taken.is_none_or(|over| !hit::drawn_under(node, at, over)));
        let child_path = if shown && taken == Some(at) {
            rest
        } else {
            None
        };
        let (child_showed, child_rests) = left_tooltips_in(
            &mut node.children[at],
            child_frame,
            child_pointer,
            child_path,
        );
        showed |= child_showed;
        rests |= child_rests;
    }
    if showed {
        node.sum();
    }
    (showed, rests)
}

pub(super) fn resting_in<M>(node: &Node<M>) -> bool {
    node.rest.is_some() || node.tooltip.is_some() || node.children.iter().any(resting_in)
}

pub(super) struct Resting {
    pub(super) at: (f32, f32),
    pub(super) pressed: bool,
    pub(super) now: Instant,
    pub(super) since: Instant,
}

pub(super) fn rested<M>(
    node: &mut Node<M>,
    parent: Frame,
    resting: &Resting,
    path: Option<&[usize]>,
    rests: &mut bool,
) -> Option<Instant> {
    if !node.holds.tooltip {
        return None;
    }
    let owned;
    let resolved = if let Some(path) = path {
        path
    } else {
        owned = hit::pointer_taker_path(node, resting.at);
        &owned
    };
    rested_in(node, parent, resting, Some(resolved), rests)
}

fn rested_in<M>(
    node: &mut Node<M>,
    parent: Frame,
    resting: &Resting,
    path: Option<&[usize]>,
    rests: &mut bool,
) -> Option<Instant> {
    if !node.holds.tooltip || node.handlers.inert() {
        return None;
    }
    let frame = parent.of(node);
    if !frame.may_hold(node, resting.at) {
        return None;
    }
    let mut due = None;
    if node.handlers.get().is_some_and(|h| h.tooltip.is_some()) && frame.covers(node, resting.at) {
        if resting.pressed {
            node.rest = Some(Rest::Pressed);
        } else if node.rest.is_none() {
            node.rest = Some(Rest::Since(resting.since));
            due = Some((resting.since + TOOLTIP_WAIT).max(resting.now));
        }
        *rests = true;
    }
    let taken = path.and_then(|p| p.first().copied());
    let rest = path.and_then(|p| p.get(1..));
    let mut next = due;
    for at in 0..node.children.len() {
        if !node.shown.shows(&node.children[at])
            || taken.is_some_and(|over| hit::drawn_under(node, at, over))
        {
            continue;
        }
        let child_frame = frame.within_child(node, at);
        let child_path = if taken == Some(at) { rest } else { None };
        next = next
            .into_iter()
            .chain(rested_in(
                &mut node.children[at],
                child_frame,
                resting,
                child_path,
                rests,
            ))
            .min();
    }
    next
}

pub(super) fn rested_long<M>(node: &mut Node<M>, now: Instant) -> Option<Instant> {
    if !node.holds.tooltip {
        return None;
    }
    let mut due = None;
    if let Some(Rest::Since(since)) = node.rest {
        if since + TOOLTIP_WAIT <= now {
            node.rest = Some(Rest::Long);
        } else {
            due = Some(since + TOOLTIP_WAIT);
        }
    }
    node.children
        .iter_mut()
        .filter_map(|child| rested_long(child, now))
        .chain(due)
        .min()
}

#[derive(Clone, Copy)]
struct LensCarry {
    held: bool,
    in_scroll: bool,
    stretch: u16,
    scrub_drag_x: Option<f32>,
}

#[expect(
    clippy::too_many_arguments,
    reason = "surface mark carries pointer, popup anchor, presses, torn-off slots, held flag, and drop target"
)]
pub(super) fn mark<M>(
    node: &mut Node<M>,
    parent: Frame,
    pointer: Option<(f32, f32)>,
    popup_anchor: Option<NodeId>,
    presses: &[Press],
    torn_off: &[(NodeId, Weak<Cell<bool>>)],
    held: bool,
    taking: Option<(NodeId, (f32, f32))>,
) -> bool {
    let path = pointer.map(|at| hit::pointer_taker_path(node, at));
    let popup_path = popup_anchor.and_then(|anchor| hit::path_of(node, anchor));
    mark_in(
        node,
        parent,
        pointer,
        path.as_deref(),
        popup_path.as_deref(),
        presses,
        torn_off,
        LensCarry {
            held,
            in_scroll: false,
            stretch: 0,
            scrub_drag_x: None,
        },
        taking,
    )
    .0
}

#[expect(
    clippy::too_many_arguments,
    reason = "recursive tree mark carries pointer path, popup hover path, presses, torn-off slots, lens state, and drop target"
)]
fn mark_in<M>(
    node: &mut Node<M>,
    parent: Frame,
    pointer: Option<(f32, f32)>,
    path: Option<&[usize]>,
    popup_path: Option<&[usize]>,
    presses: &[Press],
    torn_off: &[(NodeId, Weak<Cell<bool>>)],
    carry: LensCarry,
    taking: Option<(NodeId, (f32, f32))>,
) -> (bool, bool) {
    let frame = parent.of(node);
    let was = node.touched;
    let own_id = id_of(node);
    let is_scroll = matches!(node.shown, Shown::Scroll(_));
    let popup_path = popup_path.filter(|_| !node.handlers.insensitive() && !node.handlers.inert());
    node.touched.hovered = pointer.is_some_and(|at| frame.covers(node, at)) || popup_path.is_some();
    node.touched.taking = taking.is_some_and(|(id, _)| own_id == Some(id));
    node.touched.pressed = own_id.is_some_and(|id| {
        presses.iter().any(|press| {
            press.target == id
                && matches!(
                    press.held,
                    Held::Gesture {
                        dragging: false,
                        ..
                    }
                )
                && frame.covers_for(
                    node,
                    press.at,
                    matches!(press.by, crate::view::Finger::Touch(_)),
                )
        })
    });
    let (active_stretch, child_scrub_x) =
        apply_lens_touch(node, own_id, is_scroll, presses, torn_off, carry);
    let has_active_lens_press = presses.iter().any(|press| {
        matches!(
            press.held,
            Held::Scrub { .. } | Held::InBarDrag { .. } | Held::Lifted(_, Some(_))
        )
    }) || torn_off.iter().any(|(_, carry)| carry.upgrade().is_some());
    let reached = pointer.is_some_and(|at| frame.may_hold(node, at))
        || presses.iter().any(|press| {
            frame.may_hold_for(
                node,
                press.at,
                matches!(press.by, crate::view::Finger::Touch(_)),
            )
        })
        || taking.is_some_and(|(_, at)| frame.may_hold(node, at));
    let mut within = false;
    let mut dirty = node.touched != was;
    if reached
        || node.touched_within
        || popup_path.is_some()
        || has_active_lens_press
        || (node.touched.held && node.holds.held_scaled)
    {
        // A view taking the pointer hides it from those drawn under it, as
        // a dialog's shade does from the window.
        let taken = pointer.and_then(|_| path.and_then(|p| p.first().copied()));
        let rest = path.and_then(|p| p.get(1..));
        let popup_next = popup_path.and_then(|p| p.split_first());
        let child_carry = LensCarry {
            held: !is_scroll && node.touched.held,
            in_scroll: carry.in_scroll || is_scroll,
            stretch: active_stretch,
            scrub_drag_x: child_scrub_x,
        };
        for at in 0..node.children.len() {
            let child_frame = frame.within_child(node, at);
            let child_pointer =
                pointer.filter(|_| taken.is_none_or(|over| !hit::drawn_under(node, at, over)));
            let child_path = if taken == Some(at) { rest } else { None };
            let child_popup = popup_next
                .filter(|&(&idx, _)| idx == at)
                .map(|(_, tail)| tail);
            let (child_within, child_dirty) = mark_in(
                &mut node.children[at],
                child_frame,
                child_pointer,
                child_path,
                child_popup,
                presses,
                torn_off,
                child_carry,
                taking,
            );
            within |= child_within;
            dirty |= child_dirty;
        }
    }
    if dirty {
        node.sent.subtree_clean = false;
    }
    node.touched_within = within;
    (
        node.touched.hovered
            || node.touched.pressed
            || node.touched.held
            || node.touched.taking
            || node.touched.torn_off
            || node.touched.lens_drag_x.is_some()
            || within,
        dirty,
    )
}

fn node_holds_lens_press<M>(node: &Node<M>) -> bool {
    node.look.held_lens.is_some()
        || node.look.held_scale.is_some()
        || node.handlers.get().is_some_and(|h| {
            h.touch.is_some() || h.press.is_some() || h.segmented_scrub || h.carries.is_some()
        })
}

fn press_holds_lens(press: &Press, in_scroll: bool) -> bool {
    let touch = matches!(press.by, crate::view::Finger::Touch(_));
    match press.held {
        Held::InBarDrag { .. } => true,
        Held::Scrub { dragging, .. } => dragging || !touch,
        Held::Touch { started, dragging } => started && (dragging || !touch || !in_scroll),
        Held::Gesture { dragging, .. } => dragging || !touch || !in_scroll,
        Held::Scroll { .. }
        | Held::CodeScroll { .. }
        | Held::Lifted(_, _)
        | Held::Band { .. }
        | Held::Thumb { .. } => false,
    }
}

fn apply_lens_touch<M>(
    node: &mut Node<M>,
    own_id: Option<NodeId>,
    is_scroll: bool,
    presses: &[Press],
    torn_off: &[(NodeId, Weak<Cell<bool>>)],
    carry: LensCarry,
) -> (u16, Option<f32>) {
    let own_held_press = (!is_scroll).then_some(own_id).flatten().and_then(|id| {
        presses.iter().find(|press| {
            matches!(press.held, Held::InBarDrag { tab_slot, .. } if tab_slot == id)
                || (press.target == id
                    && node_holds_lens_press(node)
                    && press_holds_lens(press, carry.in_scroll))
        })
    });
    let active_press = own_held_press.or_else(|| {
        if is_scroll {
            return None;
        }
        node.look.held_lens?;
        presses.iter().find(|press| {
            press_holds_lens(press, carry.in_scroll)
                && matches!(press.held, Held::Touch { .. } | Held::Gesture { .. })
                && node
                    .children
                    .iter()
                    .any(|child| id_of(child) == Some(press.target))
        })
    });
    node.touched.held = !is_scroll && (carry.held || active_press.is_some());
    let active_stretch = active_press.map_or(carry.stretch, |press| press.motion.quantized());
    node.touched.lens_stretch = if node.look.held_lens.is_some() && node.touched.held {
        active_stretch
    } else {
        0
    };
    let in_bar_x = own_id.and_then(|id| {
        presses.iter().find_map(|press| match press.held {
            Held::InBarDrag {
                tab_slot, drag_x, ..
            } if tab_slot == id => Some(drag_x),
            _ => None,
        })
    });
    let thumb_scrub_x = carry
        .scrub_drag_x
        .filter(|_| node.key == Some(crate::view::Key::of("thumb")));
    node.touched.lens_drag_x = in_bar_x.or(thumb_scrub_x).map(f32::to_bits);
    node.touched.torn_off = own_id.is_some_and(|id| {
        presses.iter().any(|press| {
            matches!(
                &press.held,
                Held::Lifted(turned_down, Some(slot))
                    if *slot == id && Rc::strong_count(turned_down) > 1
            )
        }) || torn_off
            .iter()
            .any(|(slot, carry)| *slot == id && carry.upgrade().is_some())
    });
    let child_scrub_x = own_id
        .and_then(|id| {
            presses.iter().find_map(|press| match press.held {
                Held::Scrub { group, drag_x, .. } if group == id => drag_x,
                _ => None,
            })
        })
        .or(carry.scrub_drag_x);
    (active_stretch, child_scrub_x)
}

#[cfg(test)]
mod tests;
