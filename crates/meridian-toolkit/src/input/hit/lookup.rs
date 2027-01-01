use meridian_canvas::NodeId;

use super::super::Frame;
use super::takes_text_pointer;
use crate::{
    surface::Bounds,
    tree::{Node, Place, Scrolled, Shown},
    view::Axis,
};

const MAX_INDEXED_DEPTH: usize = 64;

enum PathLookup {
    Unindexed,
    Absent,
    Steps(usize),
}

enum IndexedMatch<T> {
    Stale,
    Found(Option<T>),
}

fn lookup_path<M>(node: &Node<M>, id: NodeId, buf: &mut [usize; MAX_INDEXED_DEPTH]) -> PathLookup {
    let Some(index) = node.sent.index.as_deref().filter(|index| index.valid) else {
        return PathLookup::Unindexed;
    };
    let Some(steps) = index.path(id) else {
        return PathLookup::Absent;
    };
    if steps.len() > MAX_INDEXED_DEPTH {
        return PathLookup::Unindexed;
    }
    buf[..steps.len()].copy_from_slice(steps);
    PathLookup::Steps(steps.len())
}

fn verify_path<M>(root: &Node<M>, steps: &[usize], id: NodeId) -> bool {
    let mut node = root;
    for &idx in steps {
        let Some(child) = node.children.get(idx) else {
            return false;
        };
        node = child;
    }
    id_of(node) == Some(id)
}

fn follow_path<'a, M>(
    root: &'a Node<M>,
    steps: &[usize],
    id: NodeId,
    parent: Frame,
) -> Option<(&'a Node<M>, Frame)> {
    let mut node = root;
    let mut frame = parent.of(node);
    for &idx in steps {
        let child = node.children.get(idx)?;
        frame = frame.within_child(node, idx).of(child);
        node = child;
    }
    (id_of(node) == Some(id)).then_some((node, frame))
}

fn follow_path_mut<'a, M>(
    root: &'a mut Node<M>,
    steps: &[usize],
    parent: Frame,
) -> (&'a mut Node<M>, Frame) {
    let mut node = root;
    let mut frame = parent.of(node);
    for &idx in steps {
        frame = frame.within_child(node, idx);
        node = &mut node.children[idx];
        frame = frame.of(node);
    }
    (node, frame)
}

fn follow_node_mut<'a, M>(root: &'a mut Node<M>, steps: &[usize]) -> &'a mut Node<M> {
    let mut node = root;
    for &idx in steps {
        node = &mut node.children[idx];
    }
    node
}

pub(crate) fn drawn_at<M>(node: &Node<M>) -> Place {
    let (x, y) = node
        .look
        .drawn_at
        .map_or((node.place.x, node.place.y), |at| (at.x, at.y));
    Place {
        x: x + node.look.offset.x,
        y: y + node.look.offset.y,
        ..node.place
    }
}

pub(in crate::input) fn drawn_over<M>(node: &Node<M>, frame: Frame) -> [f32; 4] {
    [
        frame.x,
        frame.y,
        node.place.width * frame.scale,
        node.place.height * frame.scale,
    ]
}

pub(crate) fn unlaid<M>(node: &Node<M>) -> (f32, f32) {
    let Shown::Scroll(scrolled) = &node.shown else {
        return (0.0, 0.0);
    };
    // Layout moves it by whole pixels too.
    let moved = scrolled.offset.round() - scrolled.laid;
    match scrolled.axis {
        Axis::Across => (moved, 0.0),
        Axis::Down => (0.0, moved),
    }
}

pub(crate) fn solid<M>(node: &Node<M>, parent: Frame, found: &mut Vec<Bounds>) {
    if !node.holds.solid {
        return;
    }
    let frame = parent.of(node);
    if node.handlers.solid() {
        let (left, top) = (frame.x.floor(), frame.y.floor());
        let (right, bottom) = (
            (frame.x + node.place.width * frame.scale).ceil(),
            (frame.y + node.place.height * frame.scale).ceil(),
        );
        found.push((
            left as i32,
            top as i32,
            (right - left) as i32,
            (bottom - top) as i32,
        ));
        return;
    }
    for (idx, child) in node
        .children
        .iter()
        .enumerate()
        .filter(|(_, child)| node.shown.shows(child))
    {
        solid(child, frame.within_child(node, idx), found);
    }
}

pub(crate) fn id_of<M>(node: &Node<M>) -> Option<NodeId> {
    node.sent.group.as_ref().map(|(id, _)| *id)
}

pub(in crate::input) fn path_of<M>(root: &Node<M>, id: NodeId) -> Option<Vec<usize>> {
    if let Some(index) = root.sent.index.as_deref().filter(|index| index.valid) {
        let steps = index.path(id)?;
        let mut node = root;
        for &idx in steps {
            let child = node.children.get(idx)?;
            if !node.shown.shows(child) {
                return None;
            }
            node = child;
        }
        if id_of(node) == Some(id) {
            return Some(steps.to_vec());
        }
    }
    let mut steps = Vec::new();
    path_of_dfs(root, id, &mut steps).then_some(steps)
}

fn path_of_dfs<M>(node: &Node<M>, id: NodeId, steps: &mut Vec<usize>) -> bool {
    if id_of(node) == Some(id) {
        return true;
    }
    for (idx, child) in node.children.iter().enumerate() {
        if !node.shown.shows(child) {
            continue;
        }
        steps.push(idx);
        if path_of_dfs(child, id, steps) {
            return true;
        }
        steps.pop();
    }
    false
}

#[cfg(test)]
fn keyed_frame<M>(
    node: &Node<M>,
    parent: Frame,
    target: crate::view::Key,
) -> Option<(&Node<M>, Frame)> {
    let frame = parent.of(node);
    if node.key == Some(target) {
        return Some((node, frame));
    }
    node.children
        .iter()
        .enumerate()
        .filter(|(_, child)| node.shown.shows(child))
        .find_map(|(idx, child)| keyed_frame(child, frame.within_child(node, idx), target))
}

#[cfg(test)]
pub(crate) fn keyed_center<M>(
    node: &Node<M>,
    parent: Frame,
    target: crate::view::Key,
) -> Option<(f32, f32)> {
    let (node, frame) = keyed_frame(node, parent, target)?;
    Some((
        frame.x + node.place.width * frame.scale / 2.0,
        frame.y + node.place.height * frame.scale / 2.0,
    ))
}

pub(crate) fn find<M>(node: &Node<M>, id: NodeId, parent: Frame) -> Option<(&Node<M>, Frame)> {
    if let Some(index) = node.sent.index.as_deref().filter(|index| index.valid) {
        let steps = index.path(id)?;
        if let Some(found) = follow_path(node, steps, id, parent) {
            return Some(found);
        }
    }
    find_dfs(node, id, parent)
}

fn find_dfs<M>(node: &Node<M>, id: NodeId, parent: Frame) -> Option<(&Node<M>, Frame)> {
    let frame = parent.of(node);
    if id_of(node) == Some(id) {
        return Some((node, frame));
    }
    node.children
        .iter()
        .enumerate()
        .find_map(|(idx, child)| find_dfs(child, id, frame.within_child(node, idx)))
}

pub(crate) fn find_mut<M>(
    node: &mut Node<M>,
    id: NodeId,
    parent: Frame,
) -> Option<(&mut Node<M>, Frame)> {
    let mut buf = [0_usize; MAX_INDEXED_DEPTH];
    match lookup_path(node, id, &mut buf) {
        PathLookup::Absent => return None,
        PathLookup::Steps(len) if verify_path(node, &buf[..len], id) => {
            return Some(follow_path_mut(node, &buf[..len], parent));
        }
        PathLookup::Unindexed | PathLookup::Steps(_) => {}
    }
    find_mut_dfs(node, id, parent)
}

fn find_mut_dfs<M>(node: &mut Node<M>, id: NodeId, parent: Frame) -> Option<(&mut Node<M>, Frame)> {
    let frame = parent.of(node);
    if id_of(node) == Some(id) {
        return Some((node, frame));
    }
    let is_scroll = matches!(node.shown, Shown::Scroll(_));
    let scrolled = frame.within(node);
    node.children
        .iter_mut()
        .enumerate()
        .find_map(|(idx, child)| {
            let child_frame = if idx > 0 && is_scroll {
                frame
            } else {
                scrolled
            };
            find_mut_dfs(child, id, child_frame)
        })
}

pub(in crate::input) fn scrolled<M>(node: &mut Node<M>, id: NodeId) -> Option<&mut Scrolled> {
    match &mut node_of(node, id)?.shown {
        Shown::Scroll(scrolled) => Some(scrolled),
        _ => None,
    }
}

pub(in crate::input) fn node_of<M>(node: &mut Node<M>, id: NodeId) -> Option<&mut Node<M>> {
    let mut buf = [0_usize; MAX_INDEXED_DEPTH];
    match lookup_path(node, id, &mut buf) {
        PathLookup::Absent => return None,
        PathLookup::Steps(len) if verify_path(node, &buf[..len], id) => {
            return Some(follow_node_mut(node, &buf[..len]));
        }
        PathLookup::Unindexed | PathLookup::Steps(_) => {}
    }
    node_of_dfs(node, id)
}

fn node_of_dfs<M>(node: &mut Node<M>, id: NodeId) -> Option<&mut Node<M>> {
    if id_of(node) == Some(id) {
        return Some(node);
    }
    node.children
        .iter_mut()
        .find_map(|child| node_of_dfs(child, id))
}

pub(crate) fn holding_indexed<'a, M>(
    root: &'a Node<M>,
    id: NodeId,
    path: &mut Vec<&'a Node<M>>,
) -> Option<bool> {
    let index = root.sent.index.as_deref().filter(|index| index.valid)?;
    let Some(steps) = index.path(id) else {
        return Some(false);
    };
    let start = path.len();
    let mut node = root;
    let mut all_shown = true;
    path.push(node);
    for &idx in steps {
        let Some(child) = node.children.get(idx) else {
            path.truncate(start);
            return None;
        };
        if !node.shown.shows(child) {
            all_shown = false;
        }
        path.push(child);
        node = child;
    }
    if id_of(node) != Some(id) {
        path.truncate(start);
        return None;
    }
    if !all_shown {
        path.truncate(start);
    }
    Some(all_shown)
}

pub(in crate::input) fn scroller<M>(node: &Node<M>, id: NodeId) -> Option<(NodeId, Axis)> {
    scroller_matching(node, id, &|_, _| true)
}

pub(in crate::input) fn scroller_matching<M>(
    node: &Node<M>,
    id: NodeId,
    matches: &impl Fn(&Node<M>, &Scrolled) -> bool,
) -> Option<(NodeId, Axis)> {
    if let Some(index) = node.sent.index.as_deref().filter(|index| index.valid) {
        let steps = index.path(id)?;
        if let IndexedMatch::Found(found) = scroller_on_path(node, steps, id, matches) {
            return found;
        }
    }
    scroller_dfs(node, id, matches).1
}

pub(in crate::input) fn scrollable_vertical_ancestor<M>(root: &Node<M>, id: NodeId) -> bool {
    scroller_matching(root, id, &|_, scrolled| {
        scrolled.axis == Axis::Down && scrolled.most > 0.0
    })
    .is_some()
}

fn scroller_on_path<M>(
    root: &Node<M>,
    steps: &[usize],
    id: NodeId,
    matches: &impl Fn(&Node<M>, &Scrolled) -> bool,
) -> IndexedMatch<(NodeId, Axis)> {
    let mut node = root;
    let mut found = match &node.shown {
        Shown::Scroll(scrolled) if matches(node, scrolled) => {
            id_of(node).map(|own| (own, scrolled.axis))
        }
        _ => None,
    };
    for &idx in steps {
        let Some(child) = node.children.get(idx) else {
            return IndexedMatch::Stale;
        };
        node = child;
        if let Shown::Scroll(scrolled) = &node.shown
            && matches(node, scrolled)
            && let Some(own) = id_of(node)
        {
            found = Some((own, scrolled.axis));
        }
    }
    if id_of(node) == Some(id) {
        IndexedMatch::Found(found)
    } else {
        IndexedMatch::Stale
    }
}

fn scroller_dfs<M>(
    node: &Node<M>,
    id: NodeId,
    matches: &impl Fn(&Node<M>, &Scrolled) -> bool,
) -> (bool, Option<(NodeId, Axis)>) {
    let mut holds = id_of(node) == Some(id);
    for child in &node.children {
        let (child_holds, found) = scroller_dfs(child, id, matches);
        if found.is_some() {
            return (true, found);
        }
        if child_holds {
            holds = true;
            break;
        }
    }
    if !holds {
        return (false, None);
    }
    let own = match &node.shown {
        Shown::Scroll(scrolled) if matches(node, scrolled) => {
            id_of(node).map(|own| (own, scrolled.axis))
        }
        _ => None,
    };
    (true, own)
}

pub(in crate::input) fn ancestor_matching<M>(
    node: &Node<M>,
    id: NodeId,
    matches: &impl Fn(&Node<M>) -> bool,
) -> Option<NodeId> {
    if let Some(index) = node.sent.index.as_deref().filter(|index| index.valid) {
        let steps = index.path(id)?;
        if let IndexedMatch::Found(found) = ancestor_on_path(node, steps, id, matches) {
            return found;
        }
    }
    ancestor_dfs(node, id, matches).1
}

fn ancestor_on_path<M>(
    root: &Node<M>,
    steps: &[usize],
    id: NodeId,
    matches: &impl Fn(&Node<M>) -> bool,
) -> IndexedMatch<NodeId> {
    let mut node = root;
    let mut found = id_of(node).filter(|_| matches(node));
    for &idx in steps {
        let Some(child) = node.children.get(idx) else {
            return IndexedMatch::Stale;
        };
        node = child;
        if matches(node)
            && let Some(own) = id_of(node)
        {
            found = Some(own);
        }
    }
    if id_of(node) == Some(id) {
        IndexedMatch::Found(found)
    } else {
        IndexedMatch::Stale
    }
}

fn ancestor_dfs<M>(
    node: &Node<M>,
    id: NodeId,
    matches: &impl Fn(&Node<M>) -> bool,
) -> (bool, Option<NodeId>) {
    let mut holds = id_of(node) == Some(id);
    for child in &node.children {
        let (child_holds, found) = ancestor_dfs(child, id, matches);
        if found.is_some() {
            return (true, found);
        }
        if child_holds {
            holds = true;
            break;
        }
    }
    if !holds {
        return (false, None);
    }
    let own = id_of(node).filter(|_| matches(node));
    (true, own)
}

pub(in crate::input) fn holder<M>(node: &Node<M>, id: NodeId) -> Option<NodeId> {
    ancestor_matching(node, id, &|n| {
        n.handlers.get().is_some_and(|h| h.long_press.is_some())
    })
}

pub(in crate::input) fn carries_target<M>(root: &Node<M>, id: NodeId) -> bool {
    let Some((node, _)) = find(root, id, Frame::SURFACE) else {
        return false;
    };
    if node.handlers.get().is_some_and(|h| h.carries.is_some()) {
        return true;
    }
    !takes_text_pointer(node)
        && ancestor_matching(root, id, &|n| {
            n.handlers.get().is_some_and(|h| h.carries.is_some())
        })
        .is_some()
}
