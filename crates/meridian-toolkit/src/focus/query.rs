use meridian_canvas::NodeId;
use meridian_text::Typesetter;

use crate::{
    entry::Field,
    input::{Frame, deepest, find, find_mut, id_of},
    tree::{Node, Place, Shown},
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Framed {
    pub(crate) frame: Frame,
    pub(crate) width: f32,
    pub(crate) height: f32,
}

impl Framed {
    pub(crate) fn across(self, x: f32) -> f32 {
        (x - self.frame.x) / self.frame.scale.max(f32::MIN_POSITIVE)
    }

    pub(crate) fn down(self, y: f32) -> f32 {
        (y - self.frame.y) / self.frame.scale.max(f32::MIN_POSITIVE)
    }
}

pub(super) fn reveal<M>(node: &mut Node<M>, id: NodeId, on: bool) -> bool {
    let found = if id_of(node) == Some(id) {
        node.reveal = on;
        true
    } else {
        node.children.iter_mut().any(|child| reveal(child, id, on))
    };
    if found {
        node.sum();
    }
    found
}

pub(super) fn take_asked<M>(node: &mut Node<M>, asked: &mut Option<(NodeId, bool)>) {
    if node.handlers.insensitive() || !node.holds.asks {
        return;
    }
    if node.focus_asked
        && let Some(id) = id_of(node)
    {
        node.focus_asked = false;
        let mut within = Vec::new();
        if !node.focusable() {
            focusable(node, &mut within);
        }
        asked.get_or_insert((
            within.first().copied().unwrap_or(id),
            std::mem::take(&mut node.focus_typing),
        ));
    }
    let Node {
        shown, children, ..
    } = node;
    for child in children.iter_mut() {
        if shown.shows(child) {
            take_asked(child, asked);
        }
    }
    node.sum();
}

pub(super) fn modal<M>(node: &Node<M>) -> Option<&Node<M>> {
    if !node.holds.modal || node.leaving.is_some() {
        return None;
    }
    node.children
        .iter()
        .filter(|child| node.shown.shows(child))
        .filter_map(modal)
        .next_back()
        .or_else(|| node.handlers.modal().then_some(node))
}

pub(super) fn collect_modals<M>(node: &Node<M>, live: &mut Vec<NodeId>) {
    if !node.holds.modal || node.leaving.is_some() {
        return;
    }
    if node.handlers.modal()
        && let Some(id) = id_of(node)
    {
        live.push(id);
    }
    for child in node.children.iter().filter(|child| node.shown.shows(child)) {
        collect_modals(child, live);
    }
}

pub(super) fn scope<M>(root: &Node<M>) -> &Node<M> {
    modal(root).unwrap_or(root)
}

pub(super) fn holding<'a, M>(node: &'a Node<M>, id: NodeId, path: &mut Vec<&'a Node<M>>) -> bool {
    if let Some(found) = crate::input::holding_indexed(node, id, path) {
        return found;
    }
    holding_dfs(node, id, path)
}

fn holding_dfs<'a, M>(node: &'a Node<M>, id: NodeId, path: &mut Vec<&'a Node<M>>) -> bool {
    path.push(node);
    if id_of(node) == Some(id) {
        return true;
    }
    for child in node.children.iter().filter(|child| node.shown.shows(child)) {
        if holding_dfs(child, id, path) {
            return true;
        }
    }
    path.pop();
    false
}

pub(super) fn focusable<M>(node: &Node<M>, order: &mut Vec<NodeId>) {
    if node.handlers.insensitive() {
        return;
    }
    if node.tab_focusable()
        && let Some(id) = id_of(node)
    {
        order.push(id);
    }
    if node.handlers.get().is_some_and(|h| h.step.is_some()) {
        return;
    }
    for child in node.children.iter().filter(|child| node.shown.shows(child)) {
        focusable(child, order);
    }
}

pub(super) fn named_focusable<M>(node: &Node<M>, items: &mut Vec<(NodeId, String)>) {
    if node.handlers.insensitive() {
        return;
    }
    if node.focusable()
        && let Some(id) = id_of(node)
    {
        let name = node
            .handlers
            .get()
            .and_then(|h| h.access.as_ref())
            .and_then(|access| access.name.clone());
        items.push((id, name.unwrap_or_default()));
    }
    for child in node.children.iter().filter(|child| node.shown.shows(child)) {
        named_focusable(child, items);
    }
}

pub(super) fn preceding<M>(node: &Node<M>, id: NodeId, before: &mut usize) -> bool {
    if id_of(node) == Some(id) {
        return true;
    }
    if node.handlers.insensitive() {
        return false;
    }
    if node.focusable() && id_of(node).is_some() {
        *before += 1;
    }
    node.children
        .iter()
        .filter(|child| node.shown.shows(child))
        .any(|child| preceding(child, id, before))
}

/// Whether a view the focus may go to on `root` came since it was drawn:
/// drawn as no node yet, keys cannot reach it.
pub(crate) fn awaits_drawing<M>(root: &Node<M>) -> bool {
    let scoped = scope(root);
    #[cfg(test)]
    debug_assert_eq!(
        scoped.sent.subtree_undrawn_focusable,
        undrawn_focusable(scoped),
        "subtree_undrawn_focusable drifted from recursive traversal"
    );
    scoped.sent.subtree_undrawn_focusable
}

#[cfg(test)]
fn undrawn_focusable<M>(node: &Node<M>) -> bool {
    if node.handlers.insensitive() {
        return false;
    }
    let takes = node.focusable() || node.handlers.autofocus() || node.focus_asked;
    (takes && id_of(node).is_none() && !node.sent.budget_skipped)
        || node
            .children
            .iter()
            .filter(|child| node.shown.shows(child))
            .any(undrawn_focusable)
}

pub(super) fn autofocused<M>(node: &Node<M>) -> Option<NodeId> {
    if !node.holds.autofocus || node.handlers.insensitive() {
        return None;
    }
    if node.handlers.autofocus() {
        return id_of(node);
    }
    node.children
        .iter()
        .filter(|child| node.shown.shows(child))
        .find_map(autofocused)
}

pub(super) fn take_focused<M>(node: &Node<M>) -> Option<NodeId> {
    if !node.holds.take_focus || node.handlers.insensitive() {
        return None;
    }
    if node.handlers.take_focus()
        && let Some(id) = id_of(node)
    {
        if node.focusable() {
            return Some(id);
        }
        let mut within = Vec::new();
        focusable(node, &mut within);
        return Some(within.first().copied().unwrap_or(id));
    }
    node.children
        .iter()
        .filter(|child| node.shown.shows(child))
        .find_map(take_focused)
}

pub(super) fn mark<M>(
    node: &mut Node<M>,
    focused: Option<NodeId>,
    visible: bool,
    within: bool,
) -> (bool, bool) {
    if (focused.is_none() || (!visible && !node.holds.entry))
        && !node.touched.holds_focus
        && !node.touched.focused
        && !node.touched.typing
    {
        return (false, false);
    }
    let was = node.touched;
    let has = focused.is_some() && id_of(node) == focused;
    let editable = matches!(node.shown, Shown::Entry(_) | Shown::CodeEditor(_));
    let selectable = matches!(&node.shown, Shown::Label(text) if text.label.selectable)
        || matches!(&node.shown, Shown::RichText(rich) if rich.spec.selectable);
    let shows = has && (visible || editable);
    node.touched.typing = has && (editable || selectable);
    let ringed = within || node.look.focus_within;
    let mut inside = false;
    let mut dirty = false;
    for child in &mut node.children {
        let (child_inside, child_dirty) = mark(child, focused, visible, ringed);
        inside |= child_inside;
        dirty |= child_dirty;
    }
    node.touched.focused = if node.look.focus_within {
        shows || inside
    } else {
        shows && !within
    };
    node.touched.holds_focus = shows || inside;
    dirty |= node.touched != was;
    if dirty {
        node.sent.subtree_clean = false;
    }
    (shows || inside, dirty)
}

pub(crate) fn framed_field<M>(
    root: &Node<M>,
    at: (f32, f32),
    focusable: Option<NodeId>,
) -> Option<NodeId> {
    let frame = deepest(root, Frame::SURFACE, at, &|node| node.look.focus_within)?;
    let inside = focusable.is_none_or(|focusable| {
        find(root, focusable, Frame::SURFACE)
            .is_some_and(|(node, frame_of)| find(node, frame, frame_of).is_some())
    });
    let (node, _) = find(root, frame, Frame::SURFACE).filter(|_| inside)?;
    let mut fields = Vec::new();
    fields_in(node, &mut fields);
    match fields[..] {
        [field] => Some(field),
        _ => None,
    }
}

fn fields_in<M>(node: &Node<M>, fields: &mut Vec<NodeId>) {
    if matches!(node.shown, Shown::Entry(_) | Shown::CodeEditor(_)) {
        fields.extend(id_of(node));
    }
    for child in &node.children {
        fields_in(child, fields);
    }
}

pub(super) fn is_inline_field_control<M>(node: &Node<M>) -> bool {
    !matches!(node.shown, Shown::Entry(_) | Shown::CodeEditor(_))
        && node
            .handlers
            .get()
            .is_some_and(|h| h.toggle_reveal || h.read.is_some() || h.keeps_popover)
}

pub(super) fn pressable_control_at<M>(root: &Node<M>, at: (f32, f32), field: NodeId) -> bool {
    let Some(hit) = deepest(root, Frame::SURFACE, at, &|node| node.handlers.pressable()) else {
        return false;
    };
    if hit == field {
        return false;
    }
    find(root, hit, Frame::SURFACE).is_none_or(|(node, frame)| find(node, field, frame).is_none())
}

pub(crate) fn sibling_entry_of<M>(root: &Node<M>, target: NodeId) -> Option<NodeId> {
    let mut path = Vec::new();
    if !holding(root, target, &mut path) {
        return None;
    }
    let ancestors = path.get(..path.len().saturating_sub(1))?;
    for ancestor in ancestors.iter().rev() {
        if ancestor.look.focus_within {
            let mut fields = Vec::new();
            fields_in(ancestor, &mut fields);
            if let [field] = fields[..]
                && field != target
            {
                return Some(field);
            }
            return None;
        }
    }
    let is_reveal = path
        .last()
        .is_some_and(|node| node.handlers.get().is_some_and(|h| h.toggle_reveal));
    if is_reveal && let Some(parent) = ancestors.last() {
        let mut fields = Vec::new();
        fields_in(parent, &mut fields);
        if let [field] = fields[..]
            && field != target
        {
            return Some(field);
        }
    }
    None
}

pub(crate) fn read_step_target<M>(root: &Node<M>, node: &Node<M>) -> Option<(NodeId, M)> {
    if matches!(node.shown, Shown::Entry(_)) {
        return None;
    }
    let read = node.handlers.get()?.read.as_ref()?;
    let target = id_of(node)?;
    let field_id = sibling_entry_of(root, target)?;
    let (field_node, _) = find(root, field_id, Frame::SURFACE)?;
    let Shown::Entry(field) = &field_node.shown else {
        return None;
    };
    Some((field_id, read(field.text.as_str())?))
}

fn mark_entry_awaits_in_popovers<M>(node: &mut Node<M>, field_id: NodeId) -> bool {
    if let Some(popover) = &mut node.popover {
        if let Some((field, _)) = entry(&mut popover.root, field_id) {
            field.awaits = true;
            return true;
        }
        if mark_entry_awaits_in_popovers(&mut popover.root, field_id) {
            return true;
        }
    }
    node.children
        .iter_mut()
        .any(|child| mark_entry_awaits_in_popovers(child, field_id))
}

pub(crate) fn mark_entry_awaits<M>(root: &mut Node<M>, field_id: NodeId) {
    if let Some((field, _)) = entry(root, field_id) {
        field.awaits = true;
        return;
    }
    mark_entry_awaits_in_popovers(root, field_id);
}

pub(crate) fn activate_step_read<M>(root: &mut Node<M>, target: NodeId) -> Option<M> {
    let (field_id, message) = {
        let (node, _) = find(root, target, Frame::SURFACE)?;
        read_step_target(root, node)?
    };
    mark_entry_awaits(root, field_id);
    Some(message)
}

pub(crate) fn code_editor<M>(
    root: &mut Node<M>,
    id: NodeId,
) -> Option<(&mut crate::code_editor::CodeEditorNode<M>, Framed)> {
    let (node, frame) = find_mut(root, id, Frame::SURFACE)?;
    let Place { width, height, .. } = node.place;
    let Shown::CodeEditor(editor) = &mut node.shown else {
        return None;
    };
    Some((
        editor,
        Framed {
            frame,
            width,
            height,
        },
    ))
}

pub(crate) fn entry<M>(root: &mut Node<M>, id: NodeId) -> Option<(&mut Field, Framed)> {
    let (node, frame) = find_mut(root, id, Frame::SURFACE)?;
    let Place { width, height, .. } = node.place;
    let Shown::Entry(field) = &mut node.shown else {
        return None;
    };
    Some((
        field,
        Framed {
            frame,
            width,
            height,
        },
    ))
}

pub(super) fn field_point(
    field: &mut Field,
    place: Framed,
    (x, y): (f32, f32),
    typesetter: &mut Typesetter,
) -> (f32, f32) {
    let gutter = field.gutter_width(typesetter);
    let across = if gutter > 0.0 {
        (place.across(x) - gutter).max(0.0)
    } else {
        place.across(x)
    };
    (across + field.scroll, place.down(y) + field.scroll_down)
}

pub(super) fn selectable_label<M>(
    root: &mut Node<M>,
    id: NodeId,
) -> Option<(&mut crate::tree::Text, Framed, crate::view::Align)> {
    let (node, frame) = find_mut(root, id, Frame::SURFACE)?;
    let Place { width, height, .. } = node.place;
    let aligned = node.layout.align[0];
    let Shown::Label(text) = &mut node.shown else {
        return None;
    };
    text.label.selectable.then_some((
        text,
        Framed {
            frame,
            width,
            height,
        },
        aligned,
    ))
}

pub(super) fn selectable_rich_text<M>(
    root: &mut Node<M>,
    id: NodeId,
) -> Option<(
    &mut crate::rich_text::RichTextNode<M>,
    Framed,
    [crate::view::Align; 2],
)> {
    let (node, frame) = find_mut(root, id, Frame::SURFACE)?;
    let Place { width, height, .. } = node.place;
    let aligned = node.layout.align;
    let Shown::RichText(rich) = &mut node.shown else {
        return None;
    };
    rich.spec.selectable.then_some((
        rich,
        Framed {
            frame,
            width,
            height,
        },
        aligned,
    ))
}

pub(crate) fn custom_ime_of<M>(
    root: &mut Node<M>,
    id: NodeId,
) -> Option<(crate::view::DirectIme, Framed)> {
    let (node, frame) = find_mut(root, id, Frame::SURFACE)?;
    let Place { width, height, .. } = node.place;
    let ime = node.handlers.get()?.direct.as_deref()?.ime.clone()?;
    Some((
        ime,
        Framed {
            frame,
            width,
            height,
        },
    ))
}
