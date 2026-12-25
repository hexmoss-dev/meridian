//! Input gesture handling for interactive optical drag lenses: continuous
//! segmented-control scrubbing (`toggle_group`) and in-bar tab drag-and-drop
//! with perpendicular tear-off promotion (`tab_bar`).

use std::{cell::Cell, rc::Rc, time::Instant};

use meridian_canvas::NodeId;

use super::{
    Away, Frame, Held, Lift, Press,
    gestures::dragged,
    hit::{self, drawn_over, find, id_of, node_of},
};
use crate::{
    lens::{in_bar_tab_x, scrub_segment_at, scrub_thumb_x},
    tree::{InBarDragSnapshot, Node, Shown},
    view::{
        Axis, DragData, DragPhase, DragPreview, DropAction, DropEvent, DropPhase, Finger, Key,
        Placed,
    },
};

const SCRUB_THRESHOLD: f32 = 4.0;
const TAB_MIME: &str = "meridian-toolkit-tab";

/// Starts a press on a segmented-scrub control (`toggle_group`) if `at` hits one.
pub(super) fn scrub_down<M>(root: &Node<M>, at: (f32, f32), touch: bool) -> Option<(NodeId, Held)> {
    let group_id = hit::deepest_for(
        root,
        Frame::SURFACE,
        at,
        &|node| node.handlers.get().is_some_and(|h| h.segmented_scrub),
        touch,
    )?;
    let (group, frame) = find(root, group_id, Frame::SURFACE)?;
    let track = group.children.first()?;
    let track_frame = frame.within_child(group, 0).of(track);
    let local_x = track_frame.local(at)?.0;
    let thumb_key = Key::of("thumb");
    let chosen = track
        .children
        .iter()
        .position(|child| child.key == Some(thumb_key));
    let thumb_width = chosen
        .map(|idx| track.children[idx].place.width)
        .or_else(|| track.children.first().map(|child| child.place.width))
        .unwrap_or(0.0);
    let grab_offset = match chosen {
        Some(idx) => {
            let thumb = &track.children[idx];
            if local_x >= thumb.place.x && local_x <= thumb.place.x + thumb.place.width {
                local_x - thumb.place.x
            } else {
                thumb_width / 2.0
            }
        }
        None => thumb_width / 2.0,
    };
    Some((
        group_id,
        Held::Scrub {
            group: group_id,
            dragging: false,
            grab_offset,
            committed: chosen,
            drag_x: None,
        },
    ))
}

/// Updates an active segmented-scrub drag across segments, moving the pill
/// continuously and emitting selection messages as segments are crossed.
pub(super) fn scrub_moved<M: Clone>(root: &Node<M>, press: &mut Press, told: &mut Vec<M>) {
    let Held::Scrub {
        group,
        dragging,
        grab_offset,
        committed,
        drag_x,
    } = &mut press.held
    else {
        return;
    };
    if !*dragging && (press.at.0 - press.from.0).abs() > SCRUB_THRESHOLD {
        *dragging = true;
    }
    if !*dragging {
        return;
    }
    let Some((group_node, frame)) = find(root, *group, Frame::SURFACE) else {
        return;
    };
    let (Some(track), Some(buttons)) = (group_node.children.first(), group_node.children.get(1))
    else {
        return;
    };
    let track_frame = frame.within_child(group_node, 0).of(track);
    let local_x = track_frame.local(press.at).map_or(0.0, |(lx, _)| lx);
    let thumb_width = track
        .children
        .first()
        .map_or(0.0, |child| child.place.width);
    let clamped_x = scrub_thumb_x(local_x, *grab_offset, track.place.width, thumb_width);
    *drag_x = Some(clamped_x);
    let spans: Vec<(f32, f32)> = buttons
        .children
        .iter()
        .map(|child| (child.place.x, child.place.width))
        .collect();
    if let Some(target) = scrub_segment_at(clamped_x + thumb_width / 2.0, &spans)
        && *committed != Some(target)
        && let Some(message) = buttons
            .children
            .get(target)
            .and_then(|btn| btn.handlers.get()?.press.clone())
    {
        told.push(message);
        *committed = Some(target);
    }
}

/// Finishes a segmented-scrub press or drag, committing the clicked or final
/// dragged segment when not cancelled.
pub(super) fn scrub_ended<M: Clone>(
    root: &Node<M>,
    press: &Press,
    cancelled: bool,
    told: &mut Vec<M>,
) {
    if cancelled {
        return;
    }
    let Held::Scrub {
        group,
        dragging,
        grab_offset,
        committed,
        drag_x,
    } = press.held
    else {
        return;
    };
    let Some((group_node, frame)) = find(root, group, Frame::SURFACE) else {
        return;
    };
    let (Some(track), Some(buttons)) = (group_node.children.first(), group_node.children.get(1))
    else {
        return;
    };
    let buttons_frame = frame.within_child(group_node, 1).of(buttons);
    if !dragging {
        let touch = matches!(press.by, Finger::Touch(_));
        for child in &buttons.children {
            let child_frame = buttons_frame.of(child);
            if child_frame.covers_for(child, press.at, touch) {
                if let Some(message) = child.handlers.get().and_then(|h| h.press.clone()) {
                    told.push(message);
                }
                return;
            }
        }
        return;
    }
    let thumb_width = track
        .children
        .first()
        .map_or(0.0, |child| child.place.width);
    let pill_x = drag_x.unwrap_or_else(|| {
        let track_frame = frame.within_child(group_node, 0).of(track);
        let local_x = track_frame.local(press.at).map_or(0.0, |(lx, _)| lx);
        scrub_thumb_x(local_x, grab_offset, track.place.width, thumb_width)
    });
    let spans: Vec<(f32, f32)> = buttons
        .children
        .iter()
        .map(|child| (child.place.x, child.place.width))
        .collect();
    if let Some(target) = scrub_segment_at(pill_x + thumb_width / 2.0, &spans)
        && committed != Some(target)
        && let Some(message) = buttons
            .children
            .get(target)
            .and_then(|btn| btn.handlers.get()?.press.clone())
    {
        told.push(message);
    }
}

fn tab_bar_ancestors<M>(root: &Node<M>, target: NodeId) -> Option<(NodeId, NodeId, NodeId)> {
    let mut path = Vec::new();
    if !collect_path(root, target, &mut path) {
        return None;
    }
    let mut slot_pos = None;
    for (idx, node) in path.iter().enumerate().rev() {
        if node.handlers.get().is_some_and(|h| h.carried.is_some()) {
            slot_pos = Some(idx);
            break;
        }
    }
    let slot_idx = slot_pos?;
    if slot_idx == 0 {
        return None;
    }
    let row_idx = slot_idx - 1;
    if !matches!(
        path[row_idx].shown,
        Shown::Boxed {
            axis: Axis::Across,
            ..
        }
    ) {
        return None;
    }
    let scroll_node = path[..row_idx]
        .iter()
        .rev()
        .find(|node| matches!(node.shown, Shown::Scroll(_)))?;
    Some((
        id_of(path[slot_idx])?,
        id_of(path[row_idx])?,
        id_of(scroll_node)?,
    ))
}

fn collect_path<'a, M>(node: &'a Node<M>, target: NodeId, out: &mut Vec<&'a Node<M>>) -> bool {
    out.push(node);
    if id_of(node) == Some(target) {
        return true;
    }
    for child in &node.children {
        if collect_path(child, target, out) {
            return true;
        }
    }
    out.pop();
    false
}

/// Promotes a tab press into an in-bar horizontal drag without detaching into
/// a Wayland drag preview.
pub(super) fn begin_in_bar_drag<M: Clone + 'static>(
    root: &mut Node<M>,
    press: &mut Press,
    tear_off_y: f32,
    told: &mut Vec<M>,
) -> bool {
    let Some((tab_slot, tab_row, scroll)) = tab_bar_ancestors(root, press.target) else {
        return false;
    };
    let Some((scroll_node, scroll_frame)) = find(root, scroll, Frame::SURFACE) else {
        return false;
    };
    let bar_y = (
        scroll_frame.y,
        scroll_frame.y + scroll_node.place.height * scroll_frame.scale,
    );
    let Some((row_node, row_frame)) = find(root, tab_row, Frame::SURFACE) else {
        return false;
    };
    let Some((slot_node, _)) = find(root, tab_slot, Frame::SURFACE) else {
        return false;
    };
    let Some((from_x, _)) = row_frame.local(press.from) else {
        return false;
    };
    let Some((local_x, _)) = row_frame.local(press.at) else {
        return false;
    };
    let grab_offset = (from_x - slot_node.place.x).clamp(0.0, slot_node.place.width);
    let drag_x = in_bar_tab_x(
        local_x,
        grab_offset,
        row_node.place.width,
        slot_node.place.width,
    );

    let (snapshot, can_detach) = {
        let Some(face) = node_of(root, press.target) else {
            return false;
        };
        dragged(face, press, DragPhase::Began, (0.0, 0.0), told);
        let (mut ended, mut refused) = (Vec::new(), Vec::new());
        dragged(face, press, DragPhase::Ended, (0.0, 0.0), &mut ended);
        dragged(face, press, DragPhase::Refused, (0.0, 0.0), &mut refused);
        let detach = face
            .handlers
            .get()
            .and_then(|h| h.carries.as_ref())
            .and_then(|carries| carries.detach.clone());
        let has_detach = detach.is_some();
        face.tab_drag_snapshot = None;
        (
            InBarDragSnapshot {
                ended: ended.pop(),
                refused: refused.pop(),
                detach,
            },
            has_detach,
        )
    };

    press.drag_fallback = Some(Box::new(super::DragFallback::InBar(snapshot)));
    press.held = Held::InBarDrag {
        tab_slot,
        tab_row,
        scroll,
        grab_offset,
        bar_y,
        drag_x,
        tear_off_y,
        can_detach,
        last_over: None,
        edged: None,
    };
    let _ = move_in_bar_drag(root, press, told);
    true
}

/// Updates an active in-bar tab drag: translates the tab directly under the
/// pointer along the bar axis, dispatches live reorder slots, and promotes to
/// a solid tear-off preview only once the pointer crosses `tear_off_y`.
pub(super) fn move_in_bar_drag<M: Clone + 'static>(
    root: &mut Node<M>,
    press: &mut Press,
    told: &mut Vec<M>,
) -> Option<Away<M>> {
    let Held::InBarDrag {
        tab_slot,
        tab_row,
        scroll,
        grab_offset,
        bar_y,
        tear_off_y,
        can_detach,
        last_over,
        ..
    } = press.held
    else {
        return None;
    };
    let live_bar_y =
        find(root, scroll, Frame::SURFACE).map_or(bar_y, |(scroll_node, scroll_frame)| {
            (
                scroll_frame.y,
                scroll_frame.y + scroll_node.place.height * scroll_frame.scale,
            )
        });
    if let Held::InBarDrag { bar_y: stored, .. } = &mut press.held {
        *stored = live_bar_y;
    }
    if can_detach
        && crate::lens::crossed_tear_off(press.at.1, live_bar_y.0, live_bar_y.1, tear_off_y)
    {
        return promote_to_tear_off(root, press, tab_slot);
    }
    let (new_drag_x, next_over, drop_msg) = {
        let clamped_x = clamp_in_bar_pointer_x(root, scroll, press.at.0);
        let (row_node, row_frame) = find(root, tab_row, Frame::SURFACE)?;
        let (slot_node, _) = find(root, tab_slot, Frame::SURFACE)?;
        let local_x = row_frame
            .local((clamped_x, press.at.1))
            .map_or(0.0, |(lx, _)| lx);
        let new_drag_x = in_bar_tab_x(
            local_x,
            grab_offset,
            row_node.place.width,
            slot_node.place.width,
        );
        let center_x = local_x - grab_offset + slot_node.place.width / 2.0;
        let (before, msg) = resolve_in_bar_over(
            root,
            (row_node, row_frame),
            scroll,
            press.at,
            center_x,
            last_over,
        );
        (new_drag_x, before, msg)
    };
    if let Held::InBarDrag {
        drag_x,
        last_over: prev,
        ..
    } = &mut press.held
    {
        *drag_x = new_drag_x;
        *prev = next_over;
    }
    told.extend(drop_msg);
    None
}

fn clamp_in_bar_pointer_x<M>(root: &Node<M>, scroll: NodeId, pointer_x: f32) -> f32 {
    let Some((scroll_node, scroll_frame)) = find(root, scroll, Frame::SURFACE) else {
        return pointer_x;
    };
    let Shown::Scroll(scrolled) = &scroll_node.shown else {
        return pointer_x;
    };
    let mut x = pointer_x;
    if scrolled.offset > 0.0 {
        x = x.max(scroll_frame.x);
    }
    if scrolled.offset < scrolled.most {
        x = x.min(scroll_frame.x + scroll_node.place.width * scroll_frame.scale);
    }
    x
}

/// Auto-scrolls an overflowing tab bar horizontally while an in-bar tab drag
/// rests near or past its left or right viewport edge.
pub(super) fn in_bar_drag_at_edge<M: Clone + 'static>(
    root: &mut Node<M>,
    press: &mut Press,
    now: Instant,
    told: &mut Vec<M>,
) -> Option<Instant> {
    let at = press.at;
    let Held::InBarDrag {
        scroll,
        bar_y,
        tear_off_y,
        can_detach,
        edged,
        ..
    } = &mut press.held
    else {
        return None;
    };
    let scroll_id = *scroll;
    let (node, frame) = find(root, scroll_id, Frame::SURFACE)?;
    let live_bar_y = (frame.y, frame.y + node.place.height * frame.scale);
    *bar_y = live_bar_y;
    if *can_detach && crate::lens::crossed_tear_off(at.1, live_bar_y.0, live_bar_y.1, *tear_off_y) {
        *edged = None;
        return None;
    }
    let Some(depth) = hit::edge_in(node, frame, at) else {
        *edged = None;
        return None;
    };
    let since = edged.replace(now).unwrap_or(now);
    let moved = hit::scrolled(root, scroll_id).map_or(0.0, |scrolled| {
        super::band::scroll_on(scrolled, depth, since, now)
    });
    if moved != 0.0 {
        let _ = move_in_bar_drag(root, press, told);
    }
    Some(now + super::band::EDGE_TICK)
}

fn resolve_in_bar_over<M>(
    root: &Node<M>,
    (row_node, row_frame): (&Node<M>, Frame),
    scroll: NodeId,
    pointer: (f32, f32),
    center_x: f32,
    last_over: Option<usize>,
) -> (Option<usize>, Option<M>) {
    let count = row_node.children.len();
    if count == 0 {
        return (last_over, None);
    }
    let first = &row_node.children[0];
    let last = &row_node.children[count - 1];
    let (before, target_node, target_frame, synth_x) = if center_x < first.place.x {
        let f = row_frame.of(first);
        (0, first, f, f.x)
    } else if center_x >= last.place.x + last.place.width {
        let Some((scroll_node, scroll_frame)) = find(root, scroll, Frame::SURFACE) else {
            return (last_over, None);
        };
        (count, scroll_node, scroll_frame, pointer.0)
    } else {
        let idx = row_node
            .children
            .iter()
            .position(|child| center_x < child.place.x + child.place.width)
            .unwrap_or(count - 1);
        let child = &row_node.children[idx];
        let after = center_x > child.place.x + child.place.width / 2.0;
        let f = row_frame.of(child);
        let [x, _, width, _] = drawn_over(child, f);
        let synth_x = if after { x + width } else { x };
        (idx + usize::from(after), child, f, synth_x)
    };
    if last_over == Some(before) {
        return (last_over, None);
    }
    let [x, y, width, height] = drawn_over(target_node, target_frame);
    let msg = target_node
        .handlers
        .get()
        .and_then(|h| h.carried.as_ref())
        .and_then(|carried| {
            carried(DropEvent {
                carried: DragData::Internal(TAB_MIME.to_owned()),
                phase: DropPhase::Over,
                action: DropAction::Move,
                x: synth_x,
                y: pointer.1,
                place: Placed {
                    x,
                    y,
                    width,
                    height,
                },
            })
        });
    if msg.is_some() {
        (Some(before), msg)
    } else {
        (last_over, None)
    }
}

fn take_in_bar_snapshot<M: 'static>(
    root: &mut Node<M>,
    press: &mut Press,
) -> Option<InBarDragSnapshot<M>> {
    if let Some(fallback) = press
        .drag_fallback
        .take()
        .and_then(|boxed| boxed.downcast::<super::DragFallback<M>>().ok())
        && let super::DragFallback::InBar(snapshot) = *fallback
    {
        if let Some(face) = node_of(root, press.target) {
            face.tab_drag_snapshot = None;
        }
        return Some(snapshot);
    }
    node_of(root, press.target)?
        .tab_drag_snapshot
        .take()
        .map(|snap| *snap)
}

fn promote_to_tear_off<M: Clone + 'static>(
    root: &mut Node<M>,
    press: &mut Press,
    tab_slot: NodeId,
) -> Option<Away<M>> {
    let snapshot = take_in_bar_snapshot(root, press);
    let (face, frame) = find(root, press.target, Frame::SURFACE)?;
    let carries = face.handlers.get()?.carries.as_ref()?;
    let turned_down = Rc::new(Cell::new(false));
    let (ended, refused, fallback_detach) = match snapshot {
        Some(snap) => (snap.ended, snap.refused, snap.detach),
        None => (None, None, None),
    };
    let detach = carries.detach.clone().or(fallback_detach);
    let lift = Lift {
        by: press.by,
        carried: carries.carried.resolve(),
        thrown_away: carries.thrown_away,
        icon: Rc::clone(&carries.icon),
        lifting: DragPreview {
            taken: false,
            action: None,
            settled: false,
            from: frame.local(press.from).unwrap_or_default(),
            size: (face.place.width, face.place.height),
            cell: None,
            fellows: Vec::new(),
            by_touch: press.by != Finger::Pointer,
        },
        ended,
        refused,
        detach,
        turned_down: Rc::clone(&turned_down),
    };
    press.held = Held::Lifted(turned_down, Some(tab_slot));
    Some(Away::Lift(lift))
}

/// Finishes or cancels an in-bar tab drag, emitting the original drag-start
/// tab index's `Ended` or `Refused` message even if the tab unmounted mid-drag.
pub(super) fn end_in_bar_drag<M: 'static>(
    root: &mut Node<M>,
    press: &mut Press,
    cancelled: bool,
    told: &mut Vec<M>,
) {
    let mounted = find(root, press.target, Frame::SURFACE).is_some();
    let Some(snapshot) = take_in_bar_snapshot(root, press) else {
        return;
    };
    let message = if cancelled || !mounted {
        snapshot.refused
    } else {
        snapshot.ended
    };
    told.extend(message);
}

#[cfg(test)]
mod tests;
