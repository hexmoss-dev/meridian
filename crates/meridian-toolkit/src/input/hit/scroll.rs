use meridian_canvas::NodeId;

use super::super::{Frame, Held, along, band::edge_depth_in};
use super::{deepest, find, find_mut, id_of, topmost_first_indexed};
use crate::{
    tree::{Node, NodeIndex, Shown},
    view::Axis,
};

pub(in crate::input) fn take_thumb<M>(
    root: &mut Node<M>,
    at: (f32, f32),
    told: &mut Vec<M>,
) -> Option<(NodeId, Held)> {
    let (scroll, _) = bar_at_axis(root, at, true)?;
    let (node, frame) = find_mut(root, scroll, Frame::SURFACE)?;
    let place = node.place;
    match &mut node.shown {
        Shown::Scroll(scrolled) => {
            scrolled.bar.held = true;
            let held = Held::Thumb {
                scroll,
                axis: scrolled.axis,
                took: along(scrolled.axis, at),
                offset: scrolled.offset,
            };
            Some((scroll, held))
        }
        Shown::CodeEditor(editor) => {
            let local = frame.local(at)?;
            let track = editor.scrollbar_at(place, local)?;
            editor.set_bar_held(track.axis, true);
            node.sent.subtree_clean = false;
            let local_along = along(track.axis, local);
            let offset = if track.on_thumb(local_along) {
                editor.scroll_along(track.axis)
            } else {
                let target = track.offset_for_track_click(local_along);
                editor.set_scroll_along(track.axis, target, place, told);
                target
            };
            let held = Held::Thumb {
                scroll,
                axis: track.axis,
                took: along(track.axis, at),
                offset,
            };
            Some((scroll, held))
        }
        _ => None,
    }
}

pub(crate) fn code_editor_bar_at<M>(root: &Node<M>, at: (f32, f32)) -> bool {
    bar_at_axis(root, at, false).is_some_and(|(id, _)| {
        find(root, id, Frame::SURFACE)
            .is_some_and(|(node, _)| matches!(node.shown, Shown::CodeEditor(_)))
    })
}

#[cfg(test)]
pub(in crate::input) fn bar_at<M>(root: &Node<M>, at: (f32, f32), thumb: bool) -> Option<NodeId> {
    bar_at_axis(root, at, thumb).map(|(id, _)| id)
}

enum BarHit {
    Found(NodeId, Axis),
    Blocked,
    Missed,
}

pub(in crate::input) fn bar_at_axis<M>(
    root: &Node<M>,
    at: (f32, f32),
    thumb: bool,
) -> Option<(NodeId, Axis)> {
    fn search<M>(
        node: &Node<M>,
        parent: Frame,
        at: (f32, f32),
        thumb: bool,
        scroll_behind: bool,
    ) -> BarHit {
        if !node.holds.scroll && !node.holds.entry && !scroll_behind {
            return BarHit::Missed;
        }
        let frame = parent.of(node);
        if !frame.may_hold(node, at) || node.handlers.insensitive() || node.handlers.inert() {
            return BarHit::Missed;
        }
        let covers = frame.covers(node, at);
        // The bar is drawn over what the view scrolls.
        if covers && let Some(local) = frame.local(at) {
            match &node.shown {
                Shown::Scroll(scrolled)
                    if scrolled.on_bar((node.place.width, node.place.height), local, thumb) =>
                {
                    if let Some(id) = id_of(node) {
                        return BarHit::Found(id, scrolled.axis);
                    }
                }
                Shown::CodeEditor(editor) => {
                    if let Some(track) = editor.scrollbar_at(node.place, local)
                        && let Some(id) = id_of(node)
                    {
                        return BarHit::Found(id, track.axis);
                    }
                }
                _ => {}
            }
        }
        let first_scroll = node
            .children
            .iter()
            .position(|child| node.shown.shows(child) && (child.holds.scroll || child.holds.entry));
        let inner_behind =
            scroll_behind && !matches!(node.shown, Shown::Scroll(_) | Shown::CodeEditor(_));
        let under = node
            .children
            .iter()
            .enumerate()
            .filter(|(_, child)| node.shown.shows(child))
            .rev()
            .map(|(idx, child)| {
                let behind = inner_behind || first_scroll.is_some_and(|first| first < idx);
                search(child, frame.within_child(node, idx), at, thumb, behind)
            })
            .find(|hit| !matches!(hit, BarHit::Missed))
            .unwrap_or(BarHit::Missed);
        match under {
            BarHit::Missed if covers && (node.handlers.gestures() || node.handlers.solid()) => {
                BarHit::Blocked
            }
            under => under,
        }
    }
    if !root.holds.scroll && !root.holds.entry {
        return None;
    }
    if !root.holds.entry
        && let Some(index) = root.sent.index.as_deref().filter(|index| index.valid)
        && any_scroll_bar_under(root, index, at, thumb) == Some(false)
    {
        return None;
    }
    let BarHit::Found(id, axis) = search(root, Frame::SURFACE, at, thumb, false) else {
        return None;
    };
    find(root, id, Frame::SURFACE)
        .is_some_and(|(node, _)| matches!(node.shown, Shown::Scroll(_) | Shown::CodeEditor(_)))
        .then_some((id, axis))
}

fn any_scroll_bar_under<M>(
    root: &Node<M>,
    index: &NodeIndex,
    at: (f32, f32),
    thumb: bool,
) -> Option<bool> {
    for (scroll_id, steps) in index.scrolls() {
        let mut node = root;
        let mut frame = Frame::SURFACE.of(node);
        let mut reachable = true;
        for &idx in steps {
            if !frame.may_hold(node, at) || node.handlers.insensitive() || node.handlers.inert() {
                reachable = false;
            }
            let child = node.children.get(idx)?;
            if !node.shown.shows(child) {
                reachable = false;
            }
            frame = frame.within_child(node, idx).of(child);
            node = child;
        }
        let Shown::Scroll(scrolled) = &node.shown else {
            return None;
        };
        if id_of(node) != Some(scroll_id) {
            return None;
        }
        if reachable
            && frame.may_hold(node, at)
            && !node.handlers.insensitive()
            && !node.handlers.inert()
            && frame.covers(node, at)
            && let Some(local) = frame.local(at)
            && scrolled.on_bar((node.place.width, node.place.height), local, thumb)
        {
            return Some(true);
        }
    }
    Some(false)
}

pub(in crate::input) fn scrollable<M>(root: &Node<M>, at: (f32, f32)) -> Option<NodeId> {
    deepest(root, Frame::SURFACE, at, &|node| {
        matches!(node.shown, Shown::Scroll(_))
    })
}

pub(in crate::input) fn scrollable_on<M>(
    root: &Node<M>,
    at: (f32, f32),
    axis: Axis,
) -> Option<NodeId> {
    deepest(
        root,
        Frame::SURFACE,
        at,
        &|node| matches!(&node.shown, Shown::Scroll(scrolled) if scrolled.axis == axis),
    )
}

pub(in crate::input) fn scroll_at_edge<M>(
    node: &Node<M>,
    parent: Frame,
    at: (f32, f32),
) -> Option<(NodeId, f32)> {
    if !node.holds.scroll {
        return None;
    }
    let frame = parent.of(node);
    if !frame.may_hold(node, at) || node.handlers.insensitive() || node.handlers.inert() {
        return None;
    }
    if let Some(deeper) = topmost_first_indexed(node)
        .find_map(|(idx, child)| scroll_at_edge(child, frame.within_child(node, idx), at))
    {
        return Some(deeper);
    }
    let id = id_of(node).filter(|_| frame.covers(node, at))?;
    edge_in(node, frame, at).map(|depth| (id, depth))
}

/// Cross-axis pointer slack allowed outside a scroll viewport during edge auto-scrolling.
const HORIZONTAL_SLACK: f32 = 48.0;

pub(in crate::input) fn edge_in<M>(node: &Node<M>, frame: Frame, at: (f32, f32)) -> Option<f32> {
    let Shown::Scroll(scrolled) = &node.shown else {
        return None;
    };
    let (x, y) = frame.local(at)?;
    let (along, start, end, cross, cross_len) = match scrolled.axis {
        Axis::Across => (x, 0.0, node.place.width, y, node.place.height),
        Axis::Down => (
            y,
            scrolled.covered,
            (node.place.height - scrolled.covered_bottom).max(scrolled.covered),
            x,
            node.place.width,
        ),
    };
    if cross < -HORIZONTAL_SLACK || cross > cross_len + HORIZONTAL_SLACK {
        return None;
    }
    let depth = edge_depth_in(along, start, end);
    let room = if depth < 0.0 {
        scrolled.offset > 0.0
    } else {
        scrolled.offset < scrolled.most
    };
    (depth != 0.0 && room).then_some(depth)
}
