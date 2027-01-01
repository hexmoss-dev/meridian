//! What lies under a point of a surface, and what in it takes a press, a drag or a scroll.

mod lookup;
mod scroll;

use std::{rc::Rc, time::Instant};

use meridian_canvas::NodeId;

#[cfg(test)]
pub(crate) use self::lookup::keyed_center;
pub(super) use self::lookup::{
    ancestor_matching, carries_target, drawn_over, holder, node_of, path_of,
    scrollable_vertical_ancestor, scrolled, scroller, scroller_matching,
};
pub(crate) use self::lookup::{drawn_at, find, find_mut, holding_indexed, id_of, solid, unlaid};
#[cfg(test)]
pub(super) use self::scroll::bar_at;
pub(crate) use self::scroll::code_editor_bar_at;
pub(super) use self::scroll::{
    bar_at_axis, edge_in, scroll_at_edge, scrollable, scrollable_on, take_thumb,
};
use super::{Frame, Held, Hit, LONG_PRESS};
use crate::{
    tree::{Node, Shown},
    view::{Axis, Cursor, Finger},
};

pub(super) fn drag_matches<M>(
    handlers: &crate::view::Handlers<M>,
    frame: Frame,
    by: Finger,
    from: (f32, f32),
    to: (f32, f32),
) -> bool {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    if let Some(edge) = handlers.drag_edge
        && (by == Finger::Pointer
            || dx <= 0.0
            || !frame.local(from).is_some_and(|(x, _)| x <= edge))
    {
        return false;
    }
    handlers.drag_along.is_none_or(|axis| match axis {
        Axis::Across => dx.abs() >= dy.abs(),
        Axis::Down => dy.abs() > dx.abs(),
    })
}

#[derive(Clone, Copy)]
struct DragQuery {
    id: NodeId,
    handle: Option<NodeId>,
    by: Finger,
    from: (f32, f32),
    to: (f32, f32),
    allow_window_move: bool,
}

pub(super) fn dragger<M>(
    node: &Node<M>,
    id: NodeId,
    handle: Option<NodeId>,
    by: Finger,
    (from, to): ((f32, f32), (f32, f32)),
    allow_window_move: bool,
) -> Option<NodeId> {
    fn walk<M>(node: &Node<M>, parent: Frame, query: DragQuery) -> (bool, bool, Option<NodeId>) {
        let frame = parent.of(node);
        let mut holds_id = id_of(node) == Some(query.id);
        let mut holds_handle = query.handle.is_some() && id_of(node) == query.handle;
        for (idx, child) in node.children.iter().enumerate() {
            let (child_id, child_handle, found) = walk(child, frame.within_child(node, idx), query);
            if found.is_some() {
                return (true, true, found);
            }
            holds_id |= child_id;
            holds_handle |= child_handle;
            if holds_id && (query.handle.is_none() || holds_handle) {
                break;
            }
        }
        if !holds_id {
            return (false, holds_handle, None);
        }
        let own = id_of(node).filter(|_| {
            node.handlers.get().is_some_and(|h| {
                ((h.drag.is_some() || h.run.as_deref().is_some_and(|r| r.drag.is_some()))
                    && (!h.dragged_by_handle || holds_handle)
                    && drag_matches(h, frame, query.by, query.from, query.to))
                    || h.carries.is_some()
                    || (query.allow_window_move && h.moves_window)
            })
        });
        (true, holds_handle, own)
    }
    let query = DragQuery {
        id,
        handle,
        by,
        from,
        to,
        allow_window_move,
    };
    walk(node, Frame::SURFACE, query).2
}

fn edge_dragger<M>(root: &Node<M>, at: (f32, f32)) -> Option<NodeId> {
    let id = deepest(root, Frame::SURFACE, at, &|node| {
        node.handlers.get().is_some_and(|h| {
            h.drag_edge.is_some()
                && (h.drag.is_some() || h.run.as_deref().is_some_and(|r| r.drag.is_some()))
        })
    })?;
    let (node, frame) = find(root, id, Frame::SURFACE)?;
    let edge = node.handlers.get()?.drag_edge?;
    frame
        .local(at)
        .is_some_and(|(x, _)| x <= edge)
        .then_some(id)
}

pub(super) fn handle_under<M>(root: &Node<M>, at: (f32, f32), touch: bool) -> Option<NodeId> {
    deepest_for(
        root,
        Frame::SURFACE,
        at,
        &|node| node.handlers.get().is_some_and(|h| h.drag_handle),
        touch,
    )
}

pub(super) fn handled<M>(node: &Node<M>, handle: Option<NodeId>) -> bool {
    !node.handlers.get().is_some_and(|h| h.dragged_by_handle)
        || handle.is_some_and(|handle| {
            id_of(node) == Some(handle)
                || node
                    .children
                    .iter()
                    .any(|child| find(child, handle, Frame::SURFACE).is_some())
        })
}

pub(super) fn reading_fingers<M>(root: &Node<M>, at: (f32, f32), touch: bool) -> Option<NodeId> {
    let touched = touchable(root, Frame::SURFACE, at, touch)?;
    let topmost = deepest_for(
        root,
        Frame::SURFACE,
        at,
        &|node| {
            node.handlers
                .get()
                .is_some_and(|h| h.gestures() || h.touch.is_some())
        },
        touch,
    )?;
    find(root, touched, Frame::SURFACE)
        .is_some_and(|(node, frame)| find(node, topmost, frame).is_some())
        .then_some(touched)
}

fn touchable<M>(node: &Node<M>, parent: Frame, at: (f32, f32), touch: bool) -> Option<NodeId> {
    let frame = parent.of(node);
    if !frame.may_hold_for(node, at, touch) || node.handlers.insensitive() {
        return None;
    }
    if node.handlers.get().is_some_and(|h| h.touch.is_some()) && frame.covers_for(node, at, touch) {
        return id_of(node);
    }
    topmost_first_indexed(node)
        .find_map(|(idx, child)| touchable(child, frame.within_child(node, idx), at, touch))
}

pub(super) fn pointer_taker_path<M>(root: &Node<M>, at: (f32, f32)) -> Vec<usize> {
    fn walk<M>(node: &Node<M>, parent: Frame, at: (f32, f32), path: &mut Vec<usize>) -> Hit {
        let frame = parent.of(node);
        if !frame.may_hold(node, at) || node.handlers.insensitive() || node.handlers.inert() {
            return Hit::Missed;
        }
        let covers = frame.covers(node, at);
        let mut under = Hit::Missed;
        for (idx, child) in topmost_first_indexed(node) {
            let h = walk(child, frame.within_child(node, idx), at, path);
            if !matches!(h, Hit::Missed) {
                path.push(idx);
                under = h;
                break;
            }
        }
        match (
            under,
            id_of(node).filter(|_| covers && node.handlers.gestures()),
        ) {
            (Hit::Found(id), _) | (_, Some(id)) => Hit::Found(id),
            (Hit::Blocked, None) => Hit::Blocked,
            (Hit::Missed, None) if node.handlers.solid() && covers => Hit::Blocked,
            (Hit::Missed, None) => Hit::Missed,
        }
    }
    let mut path = Vec::new();
    walk(root, Frame::SURFACE, at, &mut path);
    path.reverse();
    path
}

pub(super) fn drawn_under<M>(node: &Node<M>, index: usize, over: usize) -> bool {
    if index == over {
        return false;
    }
    let a = &node.children[index];
    let b = &node.children[over];
    if !node.shown.shows(a) || !node.shown.shows(b) {
        return !node.shown.shows(a) && node.shown.shows(b);
    }
    match (a.stuck.is_some(), b.stuck.is_some()) {
        (true, true) => index > over,
        (false, true) => true,
        (true, false) => false,
        (false, false) => index < over,
    }
}

fn topmost_first_indexed<M>(node: &Node<M>) -> impl Iterator<Item = (usize, &Node<M>)> {
    let shown = || {
        node.children
            .iter()
            .enumerate()
            .filter(|(_, child)| node.shown.shows(child))
    };
    let sticky = shown().filter(|(_, child)| child.stuck.is_some());
    sticky.chain(shown().rev().filter(|(_, child)| child.stuck.is_none()))
}

pub(crate) fn pressed_within<M>(node: &Node<M>, parent: Frame, at: (f32, f32), told: &mut Vec<M>) {
    let frame = parent.of(node);
    if !frame.may_hold(node, at) || node.handlers.insensitive() {
        return;
    }
    if let Some(pressed) = node
        .handlers
        .get()
        .and_then(|h| h.press_within.as_ref())
        .filter(|_| frame.covers(node, at))
    {
        told.push(pressed(at.0, at.1));
    }
    for (idx, child) in node
        .children
        .iter()
        .enumerate()
        .filter(|(_, child)| node.shown.shows(child))
    {
        pressed_within(child, frame.within_child(node, idx), at, told);
    }
}

fn linked<M>(root: &Node<M>, at: (f32, f32)) -> Option<NodeId> {
    let id = deepest(root, Frame::SURFACE, at, &|node| {
        node.handlers.get().is_some_and(|h| {
            h.gestures() || h.link.is_some() || h.run.as_deref().is_some_and(|r| r.link.is_some())
        }) || matches!(&node.shown, Shown::RichText(rich) if rich.has_link_handler())
    })?;
    let (node, frame) = find(root, id, Frame::SURFACE)?;
    (link_under(node, frame, at).is_some() || rich_link_under(node, frame, at).is_some())
        .then_some(id)
}

pub(super) fn rich_link_under<M>(node: &Node<M>, frame: Frame, at: (f32, f32)) -> Option<&str> {
    let (Shown::RichText(rich), Some((x, y))) = (&node.shown, frame.local(at)) else {
        return None;
    };
    rich.spec.on_link.as_ref()?;
    let (left, top) = rich.origin(node.place.width, node.place.height, node.layout.align)?;
    rich.link_href_at((x - left, y - top))
}

fn rich_hovered_link<M>(node: &Node<M>, frame: Frame, at: (f32, f32)) -> bool {
    let (Shown::RichText(rich), Some((x, y))) = (&node.shown, frame.local(at)) else {
        return false;
    };
    let Some((left, top)) = rich.origin(node.place.width, node.place.height, node.layout.align)
    else {
        return false;
    };
    rich.link_at((x - left, y - top)).is_some()
}

pub(super) fn link_under<M>(node: &Node<M>, frame: Frame, at: (f32, f32)) -> Option<usize> {
    let (Shown::Label(text), Some((x, y))) = (&node.shown, frame.local(at)) else {
        return None;
    };
    let handlers = node.handlers.get()?;
    if handlers.link.is_none() && handlers.run.as_deref().is_none_or(|r| r.link.is_none()) {
        return None;
    }
    let (left, top) = text.origin(node.place.width, node.place.height, node.layout.align[0])?;
    text.link_at((x - left, y - top))
}

pub(super) fn unoccluded_deepest<M>(
    root: &Node<M>,
    at: (f32, f32),
    wanted: &dyn Fn(&Node<M>) -> bool,
    occludes: &dyn Fn(&Node<M>) -> bool,
) -> Option<NodeId> {
    let target = deepest(root, Frame::SURFACE, at, wanted)?;
    let topmost = deepest(root, Frame::SURFACE, at, &|node| {
        wanted(node) || occludes(node)
    })?;
    (target == topmost
        || find(root, target, Frame::SURFACE)
            .is_some_and(|(node, frame)| find(node, topmost, frame).is_some()))
    .then_some(target)
}

fn takes_interactive_input<M>(node: &Node<M>) -> bool {
    takes_text_pointer(node)
        || node.handlers.get().is_some_and(|h| {
            h.gestures()
                || h.touch.is_some()
                || h.secondary.is_some()
                || h.context_menu.is_some()
                || h.link.is_some()
                || h.run.as_deref().is_some_and(|r| r.link.is_some())
        })
        || matches!(&node.shown, Shown::RichText(rich) if rich.has_link_handler())
}

pub(super) fn occludes_pointer<M>(node: &Node<M>) -> bool {
    takes_interactive_input(node)
        || node
            .handlers
            .get()
            .is_some_and(|h| h.middle.is_some() || h.pointer.is_some() || h.hover.is_some())
}

pub(super) fn occludes_touch<M>(node: &Node<M>) -> bool {
    takes_interactive_input(node)
        || node
            .handlers
            .get()
            .is_some_and(|h| h.finger_menu.is_some() || h.segmented_scrub)
}

pub(super) fn cursor<M>(root: &Node<M>, at: (f32, f32)) -> Cursor {
    let Some(id) = unoccluded_deepest(
        root,
        at,
        &|node| {
            node.handlers
                .get()
                .is_some_and(|h| h.cursor.is_some() || h.dynamic_cursor.is_some())
                || matches!(node.shown, Shown::Entry(_) | Shown::CodeEditor(_))
                || matches!(&node.shown, Shown::RichText(rich) if rich.spec.selectable || rich.has_links())
        },
        &occludes_pointer,
    ) else {
        return Cursor::Default;
    };
    find(root, id, Frame::SURFACE)
        .and_then(|(node, frame)| {
            if link_under(node, frame, at).is_some() || rich_hovered_link(node, frame, at) {
                return Some(Cursor::Pointer);
            }
            if let Shown::CodeEditor(editor) = &node.shown {
                return Some(frame.local(at).map_or(Cursor::Text, |local| {
                    if editor.over_gutter_or_scrollbar(node.place, local) {
                        Cursor::Default
                    } else {
                        Cursor::Text
                    }
                }));
            }
            if let Shown::RichText(rich) = &node.shown {
                return Some(if rich.spec.selectable {
                    Cursor::Text
                } else {
                    Cursor::Default
                });
            }
            let handlers = node.handlers.get()?;
            handlers
                .dynamic_cursor
                .as_ref()
                .map(crate::view::CursorHandle::get)
                .or_else(|| handlers.cursor.clone())
        })
        .unwrap_or(Cursor::Text)
}

pub(super) fn takes_text_pointer<M>(node: &Node<M>) -> bool {
    matches!(node.shown, Shown::Entry(_) | Shown::CodeEditor(_))
        || matches!(&node.shown, Shown::Label(text) if text.label.selectable)
        || matches!(&node.shown, Shown::RichText(rich) if rich.spec.selectable)
}

pub(super) fn pressable<M>(root: &Node<M>, at: (f32, f32)) -> Option<NodeId> {
    pressable_for(root, at, false)
}

fn pressable_for<M>(root: &Node<M>, at: (f32, f32), touch: bool) -> Option<NodeId> {
    deepest_for(
        root,
        Frame::SURFACE,
        at,
        &|node| node.handlers.gestures() || takes_text_pointer(node),
        touch,
    )
}

pub(crate) enum Secondary<M> {
    Tell(M),
    Menu(NodeId, (f32, f32)),
    TextMenu(NodeId, (f32, f32)),
}

pub(crate) fn secondary<M>(root: &Node<M>, x: f32, y: f32) -> Option<Secondary<M>> {
    if let Some(id) = unoccluded_deepest(
        root,
        (x, y),
        &|node| {
            node.handlers
                .get()
                .is_some_and(|h| h.secondary.is_some() || h.context_menu.is_some())
        },
        &occludes_pointer,
    ) && let Some((node, frame)) = find(root, id, Frame::SURFACE)
        && let Some(handlers) = node.handlers.get()
    {
        if let Some(pressed) = &handlers.secondary {
            return Some(Secondary::Tell(pressed(x, y)));
        }
        if handlers.context_menu.is_some() {
            let local = frame.local((x, y)).unwrap_or((0.0, 0.0));
            return Some(Secondary::Menu(id, local));
        }
    }
    let text_id = unoccluded_deepest(root, (x, y), &takes_text_pointer, &occludes_pointer)
        .or_else(|| {
            let field_id = crate::focus::framed_field(root, (x, y), None)?;
            let occluded = deepest(root, Frame::SURFACE, (x, y), &occludes_pointer)
                .filter(|&top_id| top_id != field_id)
                .and_then(|top_id| find(root, top_id, Frame::SURFACE))
                .is_some_and(|(top, frame)| find(top, field_id, frame).is_none());
            (!occluded).then_some(field_id)
        })?;
    let (_, frame) = find(root, text_id, Frame::SURFACE)?;
    let local = frame.local((x, y)).unwrap_or((0.0, 0.0));
    Some(Secondary::TextMenu(text_id, local))
}

fn finger_menu_holder<M>(root: &Node<M>, at: (f32, f32)) -> Option<NodeId> {
    deepest_for(
        root,
        Frame::SURFACE,
        at,
        &|node| {
            node.handlers.get().is_some_and(|h| {
                h.finger_menu.is_some() || h.secondary.is_some() || h.context_menu.is_some()
            })
        },
        true,
    )
}

pub(crate) fn has_custom_touch_long_press<M>(root: &Node<M>, at: (f32, f32)) -> bool {
    if finger_menu_holder(root, at).is_some() {
        return true;
    }
    deepest_for(
        root,
        Frame::SURFACE,
        at,
        &|node| node.handlers.get().is_some_and(|h| h.long_press.is_some()),
        true,
    )
    .is_some()
}

pub(super) fn finger_menu<M>(root: &Node<M>, x: f32, y: f32) -> Option<Secondary<M>> {
    let id = finger_menu_holder(root, (x, y))?;
    let (node, frame) = find(root, id, Frame::SURFACE)?;
    let handlers = node.handlers.get()?;
    if let Some(opened) = handlers
        .finger_menu
        .as_ref()
        .or(handlers.secondary.as_ref())
    {
        return Some(Secondary::Tell(opened(x, y)));
    }
    if handlers.context_menu.is_some() {
        let local = frame.local((x, y)).unwrap_or((0.0, 0.0));
        return Some(Secondary::Menu(id, local));
    }
    None
}

pub(crate) fn other_menu<M: Clone>(
    root: &Node<M>,
    at: (f32, f32),
    open: &[NodeId],
    trigger: crate::view::MenuTrigger,
) -> Option<(Option<NodeId>, M)> {
    let id = deepest(root, Frame::SURFACE, at, &|node| {
        node.handlers.gestures()
            || takes_text_pointer(node)
            || node.handlers.get().is_some_and(|h| h.menu_open.is_some())
    })?;
    let (node, _) = find(root, id, Frame::SURFACE)?;
    let drawn_as = node.sent.group.as_ref().map(|(group, _)| *group);
    let handlers = node.handlers.get()?;
    if !handlers.opens_menu.matches(trigger) || drawn_as.is_some_and(|group| open.contains(&group))
    {
        return None;
    }
    let next = handlers
        .menu_open
        .clone()
        .or_else(|| handlers.press.clone())?;
    Some((drawn_as, next))
}

pub(crate) fn drawn_as<M>(root: &Node<M>, at: (f32, f32)) -> Option<NodeId> {
    let id = pressable(root, at)?;
    let (node, _) = find(root, id, Frame::SURFACE)?;
    node.sent.group.as_ref().map(|(group, _)| *group)
}

pub(crate) fn submenu_anchor<M>(root: &Node<M>, at: (f32, f32)) -> Option<NodeId> {
    let id = pressable(root, at)?;
    let (node, _) = find(root, id, Frame::SURFACE)?;
    if !node.has_submenu_popover() || node.handlers.insensitive() {
        return None;
    }
    node.sent.group.as_ref().map(|(group, _)| *group)
}

pub(crate) fn middle<M: Clone>(root: &Node<M>, at: (f32, f32)) -> Option<M> {
    let id = deepest(root, Frame::SURFACE, at, &|node| {
        node.handlers.get().is_some_and(|h| h.middle.is_some())
    })?;
    let (node, _) = find(root, id, Frame::SURFACE)?;
    node.handlers.get()?.middle.clone()
}

pub(super) fn turned<M>(root: &Node<M>, at: (f32, f32)) -> Option<Rc<dyn Fn(f32, f32) -> M>> {
    let id = deepest(root, Frame::SURFACE, at, &|node| {
        node.handlers.get().is_some_and(|h| h.wheel.is_some())
            || matches!(node.shown, Shown::Scroll(_))
    })?;
    let (node, _) = find(root, id, Frame::SURFACE)?;
    node.handlers.get()?.wheel.clone()
}

pub(super) fn scroll_taker<M>(
    root: &Node<M>,
    at: (f32, f32),
) -> Option<Rc<dyn Fn(crate::view::ScrollDelta) -> M>> {
    let id = deepest(root, Frame::SURFACE, at, &|node| {
        node.handlers
            .get()
            .is_some_and(|h| h.scroll.is_some() || h.wheel.is_some())
            || matches!(node.shown, Shown::Scroll(_))
    })?;
    let (node, _) = find(root, id, Frame::SURFACE)?;
    node.handlers.get()?.scroll.clone()
}

pub(super) fn scroll_end_taker<M: Clone>(root: &Node<M>, at: (f32, f32)) -> Option<M> {
    let id = deepest(root, Frame::SURFACE, at, &|node| {
        node.handlers
            .get()
            .is_some_and(|h| h.scroll_end.is_some() || h.wheel.is_some())
            || matches!(node.shown, Shown::Scroll(_))
    })?;
    let (node, _) = find(root, id, Frame::SURFACE)?;
    node.handlers.get()?.scroll_end.clone()
}

pub(super) fn pinch_taker<M>(
    root: &Node<M>,
    at: (f32, f32),
) -> Option<Rc<dyn Fn(crate::view::Pinch) -> M>> {
    let id = deepest(root, Frame::SURFACE, at, &|node| {
        node.handlers.get().is_some_and(|h| h.pinch.is_some())
    })?;
    let (node, _) = find(root, id, Frame::SURFACE)?;
    node.handlers.get()?.pinch.clone()
}

pub(super) fn zoomed<M>(root: &Node<M>, at: (f32, f32)) -> Option<Rc<dyn Fn(f32) -> M>> {
    let id = deepest(root, Frame::SURFACE, at, &|node| {
        node.handlers.get().is_some_and(|h| h.zoom.is_some())
    })?;
    let (node, _) = find(root, id, Frame::SURFACE)?;
    node.handlers.get()?.zoom.clone()
}

fn press_target<M>(root: &Node<M>, at: (f32, f32), touch: bool) -> Option<NodeId> {
    let scrolled = scrollable(root, at);
    let Some(pressed) = pressable_for(root, at, touch) else {
        return scrolled;
    };
    let inside = scrolled.filter(|&scrolled| {
        find(root, pressed, Frame::SURFACE)
            .is_some_and(|(node, frame)| find(node, scrolled, frame).is_some())
    });
    Some(inside.unwrap_or(pressed))
}

fn backdrop<M>(root: &Node<M>, at: (f32, f32)) -> Option<NodeId> {
    let text = deepest(root, Frame::SURFACE, at, &|node| {
        node.handlers.get().is_some_and(|h| h.cursor.is_some())
            || node.look.focus_within
            || takes_text_pointer(node)
    });
    id_of(root).filter(|_| root.handlers.backdrop() && text.is_none())
}

pub(super) fn gesture<M>(
    root: &Node<M>,
    by: Finger,
    at: (f32, f32),
    (happened, now): (Instant, Instant),
) -> Option<(NodeId, Held)> {
    let touch = matches!(by, Finger::Touch(_));
    let target = linked(root, at)
        .or_else(|| press_target(root, at, touch))
        .or_else(|| {
            (by != Finger::Pointer)
                .then(|| finger_menu_holder(root, at))
                .flatten()
        })
        .or_else(|| {
            (by != Finger::Pointer)
                .then(|| edge_dragger(root, at))
                .flatten()
        })
        .or_else(|| backdrop(root, at))?;
    let _ = find(root, target, Frame::SURFACE)?;
    let opens_menu = by != Finger::Pointer && finger_menu_holder(root, at).is_some();
    let long = (carries_target(root, target) || holder(root, target).is_some() || opens_menu)
        .then_some(now + LONG_PRESS);
    let held = Held::Gesture {
        dragging: false,
        done: false,
        deferred_menu: false,
        long,
        held_long: false,
        edged: None,
        recent: vec![(happened, at)],
    };
    Some((target, held))
}

pub(super) fn band_under<M>(root: &Node<M>, at: (f32, f32)) -> Option<(NodeId, Held)> {
    let Hit::Found(grid) = banding(root, Frame::SURFACE, at, false) else {
        return None;
    };
    let (_, frame) = find(root, grid, Frame::SURFACE)?;
    let pressed_elsewhere = pressable(root, at).is_some_and(|pressed| {
        find(root, pressed, Frame::SURFACE)
            .is_none_or(|(holder, frame)| find(holder, grid, frame).is_none())
    });
    if pressed_elsewhere {
        return None;
    }
    let held = Held::Band {
        grid,
        from: frame.local(at)?,
        drawn: false,
        cells: Vec::new(),
        scroll: scroller(root, grid),
        edged: None,
    };
    Some((grid, held))
}

fn banding<M>(node: &Node<M>, parent: Frame, at: (f32, f32), scrolled: bool) -> Hit {
    let frame = parent.of(node);
    let covers = frame.covers(node, at);
    let scrolled = match node.shown {
        Shown::Scroll(_) => covers,
        _ => scrolled,
    };
    if (!scrolled && !frame.may_hold(node, at))
        || node.handlers.insensitive()
        || node.handlers.inert()
    {
        return Hit::Missed;
    }
    let under = node
        .children
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, child)| node.shown.shows(child))
        .map(|(idx, child)| banding(child, frame.within_child(node, idx), at, scrolled))
        .find(|hit| !matches!(hit, Hit::Missed))
        .unwrap_or(Hit::Missed);
    let grid = id_of(node)
        .filter(|_| node.handlers.get().is_some_and(|h| h.band.is_some()) && (covers || scrolled));
    match (under, grid) {
        (Hit::Found(id), _) | (_, Some(id)) => Hit::Found(id),
        (Hit::Blocked, None) => Hit::Blocked,
        (Hit::Missed, None) if node.handlers.solid() && covers => Hit::Blocked,
        (Hit::Missed, None) => Hit::Missed,
    }
}

pub(crate) fn deepest<M>(
    node: &Node<M>,
    parent: Frame,
    at: (f32, f32),
    wanted: &dyn Fn(&Node<M>) -> bool,
) -> Option<NodeId> {
    deepest_for(node, parent, at, wanted, false)
}

pub(super) fn deepest_for<M>(
    node: &Node<M>,
    parent: Frame,
    at: (f32, f32),
    wanted: &dyn Fn(&Node<M>) -> bool,
    touch: bool,
) -> Option<NodeId> {
    match hit(node, parent, at, wanted, false, touch) {
        Hit::Found(id) => Some(id),
        Hit::Blocked | Hit::Missed => None,
    }
}

fn box_dist_sq<M>(frame: Frame, node: &Node<M>, at: (f32, f32)) -> f32 {
    let Some((x, y)) = frame.local(at) else {
        return f32::INFINITY;
    };
    let dx = if x < 0.0 {
        -x
    } else if x > node.place.width {
        x - node.place.width
    } else {
        0.0
    };
    let dy = if y < 0.0 {
        -y
    } else if y > node.place.height {
        y - node.place.height
    } else {
        0.0
    };
    dx * dx + dy * dy
}

fn hit_children<M>(
    node: &Node<M>,
    frame: Frame,
    at: (f32, f32),
    wanted: &dyn Fn(&Node<M>) -> bool,
    child_hover: bool,
    touch: bool,
) -> Hit {
    let clamp_siblings = touch
        && matches!(
            node.shown,
            Shown::Boxed { .. }
                | Shown::Centred(_)
                | Shown::Grid { .. }
                | Shown::Columns { .. }
                | Shown::Wrap { .. }
                | Shown::LazyGrid(_)
                | Shown::LazyList(_)
        );
    if !clamp_siblings {
        return topmost_first_indexed(node)
            .map(|(idx, child)| {
                hit(
                    child,
                    frame.within_child(node, idx),
                    at,
                    wanted,
                    child_hover,
                    touch,
                )
            })
            .find(|hit| !matches!(hit, Hit::Missed))
            .unwrap_or(Hit::Missed);
    }
    let mut best: Option<(f32, Hit)> = None;
    for (idx, child) in topmost_first_indexed(node) {
        let child_parent = frame.within_child(node, idx);
        let found = hit(child, child_parent, at, wanted, child_hover, touch);
        if matches!(found, Hit::Missed) {
            continue;
        }
        let dist = box_dist_sq(child_parent.of(child), child, at);
        if dist == 0.0 {
            return found;
        }
        if best.as_ref().is_none_or(|&(best_dist, _)| dist < best_dist) {
            best = Some((dist, found));
        }
    }
    best.map_or(Hit::Missed, |(_, found)| found)
}

fn hit<M>(
    node: &Node<M>,
    parent: Frame,
    at: (f32, f32),
    wanted: &dyn Fn(&Node<M>) -> bool,
    hover_revealed: bool,
    touch: bool,
) -> Hit {
    let frame = parent.of(node);
    if !frame.may_hold_for(node, at, touch)
        || node.handlers.insensitive()
        || node.handlers.inert()
        || (node.look.reveal_on_hover
            && !(touch
                || hover_revealed
                || node.touched.hovered
                || node.touched.pressed
                || node.touched.focused))
    {
        return Hit::Missed;
    }
    let covers = frame.covers_for(node, at, touch);
    let child_hover = if node.look.hover_scope {
        node.touched.hovered
    } else {
        hover_revealed
    };
    let under = hit_children(node, frame, at, wanted, child_hover, touch);
    match (under, id_of(node).filter(|_| covers && wanted(node))) {
        (Hit::Found(id), _) | (_, Some(id)) => Hit::Found(id),
        (Hit::Blocked, None) => Hit::Blocked,
        (Hit::Missed, None) if node.handlers.solid() && covers => Hit::Blocked,
        (Hit::Missed, None) => Hit::Missed,
    }
}

#[cfg(test)]
mod tests;
