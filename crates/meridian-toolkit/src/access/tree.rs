use accesskit::{
    Action, Node as Described, NodeId as AccessId, Rect, TextPosition, TextSelection, Toggled,
    TreeId, TreeInfo, TreeUpdate,
};
use meridian_canvas::NodeId;
use std::rc::Rc;

use super::{Access, AccessibleTerminal, Role};
use crate::{
    input::{Frame, id_of},
    tree::{Node, Shown},
};

const ROOT: AccessId = AccessId(0);

/// The node a view is in the tree as: what it is drawn as, or for one
/// only holding others, the first drawn in it marked with how far down
/// that is, so that it is another node than any it holds; on a popup,
/// whose canvas numbers its nodes afresh, marked with the popup's `space`.
pub(super) fn access_id<M>(node: &Node<M>, space: u32) -> Option<AccessId> {
    let (levels, id) = drawn_within(node)?;
    Some(AccessId(
        id_in(space, id).0 | u64::from(levels & 0xff) << 32,
    ))
}

pub(crate) fn popup_space(space: u32, anchor: Option<NodeId>) -> u32 {
    let anchor = anchor.map_or(0, |anchor| anchor.0.get());
    // 23-bit space keeps bit 63 clear in `id_in`, reserving it for synthetic run ids.
    (space.wrapping_mul(0x9e37_79b9) ^ anchor) % 0x7f_ffff + 1
}

fn drawn_within<M>(node: &Node<M>) -> Option<(u32, NodeId)> {
    if let Some(id) = id_of(node).or_else(|| node.sent.content.first().map(|(id, _)| *id)) {
        return Some((0, id));
    }
    node.children
        .iter()
        .filter(|child| node.shown.shows(child))
        .find_map(drawn_within)
        .map(|(levels, id)| (levels + 1, id))
}

fn role_of<M>(node: &Node<M>) -> Option<accesskit::Role> {
    if let Some(access) = node.handlers.get().and_then(|h| h.access.as_ref()) {
        if let Some(role) = access.role {
            return Some(role.kind());
        }
        if access.terminal.is_some() {
            return Some(accesskit::Role::Terminal);
        }
    }
    match &node.shown {
        Shown::Label(_) | Shown::RichText(_) => return Some(accesskit::Role::Label),
        Shown::Entry(field) if field.secret => return Some(accesskit::Role::PasswordInput),
        Shown::Entry(_) => return Some(accesskit::Role::TextInput),
        Shown::CodeEditor(_) => return Some(accesskit::Role::MultilineTextInput),
        _ => {}
    }
    // Pressed around others, as a card closing when pressed beside what is
    // on it, expose it as a container instead of a button.
    if node.handlers.pressable() {
        return Some(if node.children.iter().any(|child| child.holds.pressable) {
            accesskit::Role::Group
        } else {
            accesskit::Role::Button
        });
    }
    match node.shown {
        Shown::Icon(_) | Shown::Picture(_) if name_of(node).is_some() => {
            Some(accesskit::Role::Image)
        }
        Shown::Spinner => Some(accesskit::Role::ProgressIndicator),
        Shown::Levels(_) if name_of(node).is_some() => Some(accesskit::Role::Meter),
        _ => None,
    }
}

fn name_of<M>(node: &Node<M>) -> Option<&str> {
    let handlers = node.handlers.get()?;
    handlers
        .access
        .as_ref()
        .and_then(|access| access.name.as_deref())
        .or(handlers.tooltip.as_deref())
        .or_else(|| {
            handlers
                .toggle_reveal
                .then(|| reveal_active_child(node).and_then(name_of))
                .flatten()
        })
}

fn reveal_active_child<M>(node: &Node<M>) -> Option<&Node<M>> {
    if let Shown::Stack {
        owned: true, shown, ..
    } = &node.shown
    {
        return node.children.iter().find(|child| child.key == Some(*shown));
    }
    node.children.iter().find_map(reveal_active_child)
}

fn reveal_toggled<M>(node: &Node<M>) -> Option<Toggled> {
    if let Shown::Stack {
        owned: true, shown, ..
    } = &node.shown
    {
        return Some(if *shown == crate::view::Key::of(true) {
            Toggled::True
        } else {
            Toggled::False
        });
    }
    node.children.iter().find_map(reveal_toggled)
}

pub(crate) fn focus_of(
    focused: Option<NodeId>,
    popups: impl IntoIterator<Item = (NodeId, Option<NodeId>)>,
) -> Option<AccessId> {
    let mut space = 0;
    let mut focus = focused.map(|id| id_in(space, id));
    for (anchor, focused) in popups {
        space = popup_space(space, Some(anchor));
        if let Some(id) = focused {
            focus = Some(id_in(space, id));
        }
    }
    focus
}

fn id_in(space: u32, id: NodeId) -> AccessId {
    AccessId(u64::from(space) << 40 | u64::from(id.0.get()))
}

pub(super) fn skipped<M>(node: &Node<M>) -> bool {
    node.leaving.is_some()
        || node
            .handlers
            .get()
            .and_then(|h| h.access.as_deref())
            .is_some_and(|access| access.hidden)
}

fn collect_modal_scopes<'a, M>(
    node: &'a Node<M>,
    parent: Frame,
    insensitive: bool,
    out: &mut Vec<(&'a Node<M>, Frame, bool)>,
) -> bool {
    if !node.holds.modal || skipped(node) {
        return false;
    }
    let frame = parent.of(node);
    let inner_insensitive = insensitive || node.handlers.insensitive();
    for (idx, child) in node.children.iter().enumerate().rev() {
        if !node.shown.shows(child) {
            continue;
        }
        if collect_modal_scopes(child, frame.within_child(node, idx), inner_insensitive, out) {
            // Expose non-modal layers painted above the topmost modal (such as an above-modal toast).
            for (after_idx, sibling) in node.children.iter().enumerate().skip(idx + 1) {
                if node.shown.shows(sibling) && !skipped(sibling) {
                    out.push((
                        sibling,
                        frame.within_child(node, after_idx),
                        inner_insensitive,
                    ));
                }
            }
            return true;
        }
    }
    if node.handlers.modal() {
        out.push((node, parent, insensitive));
        return true;
    }
    false
}

pub(super) fn active_scopes<M>(root: &Node<M>) -> Vec<(&Node<M>, Frame, bool)> {
    let mut scopes = Vec::new();
    if !collect_modal_scopes(root, Frame::SURFACE, false, &mut scopes) {
        scopes.push((root, Frame::SURFACE, false));
    }
    scopes
}

pub(crate) fn tree<M>(
    root: &Node<M>,
    (role, name): (Role, &str),
    focus: Option<AccessId>,
    origins: &[(u32, (f32, f32))],
) -> TreeUpdate {
    let mut nodes = Vec::new();
    let mut children = Vec::new();
    for (scope, frame, insensitive) in active_scopes(root) {
        let surface = Within {
            frame,
            insensitive,
            origins,
            ..Within::SURFACE
        };
        walk(scope, surface, &mut None, &mut nodes, &mut children);
    }
    let mut own = Described::new(role.kind());
    if !name.is_empty() {
        own.set_label(name);
    }
    own.set_children(children);
    let focus = focus
        .filter(|id| nodes.iter().any(|(listed, _)| listed == id))
        .unwrap_or(ROOT);
    nodes.push((ROOT, own));
    TreeUpdate {
        nodes,
        tree: Some(TreeInfo {
            root: ROOT,
            toolkit_name: Some("Meridian".to_owned()),
            toolkit_version: Some(env!("CARGO_PKG_VERSION").to_owned()),
        }),
        tree_id: TreeId::ROOT,
        focus,
    }
}

#[derive(Clone, Copy)]
pub(super) struct Within<'a> {
    pub(super) frame: Frame,
    pub(super) space: u32,
    pub(super) insensitive: bool,
    pub(super) row: Option<&'a str>,
    pub(super) origins: &'a [(u32, (f32, f32))],
}

impl Within<'_> {
    pub(super) const SURFACE: Self = Self {
        frame: Frame::SURFACE,
        space: 0,
        insensitive: false,
        row: None,
        origins: &[],
    };

    pub(super) fn popup(self, anchor: Option<NodeId>) -> Self {
        let space = popup_space(self.space, anchor);
        let (x, y) = self
            .origins
            .iter()
            .find(|(listed, _)| *listed == space)
            .map_or((0.0, 0.0), |(_, origin)| *origin);
        Self {
            frame: Frame {
                x,
                y,
                scale: 1.0,
                top: None,
            },
            space,
            origins: self.origins,
            ..Self::SURFACE
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Toggle {
    role: Role,
    state: Toggled,
}

impl Toggle {
    fn drawn<M>(node: &Node<M>) -> Option<Self> {
        let handlers = node.handlers.get()?;
        let access = handlers.access.as_deref()?;
        let role = access.role?;
        let drawn = matches!(role, Role::Switch | Role::CheckBox | Role::RadioButton)
            && handlers.press.is_none()
            && handlers.run.as_deref().is_none_or(|r| r.press.is_none());
        drawn.then_some(Self {
            role,
            state: access.toggled?,
        })
    }
}

pub(super) fn walk<M>(
    node: &Node<M>,
    within: Within<'_>,
    toggle: &mut Option<Toggle>,
    nodes: &mut Vec<(AccessId, Described)>,
    listed: &mut Vec<AccessId>,
) {
    if node.leaving.is_some() {
        return;
    }
    let handlers = node.handlers.get();
    let access = handlers.and_then(|h| h.access.as_deref());
    if access.is_some_and(|access| access.hidden) {
        return;
    }
    if let Some(drawn) = Toggle::drawn(node) {
        *toggle = Some(drawn);
        return;
    }
    let frame = within.frame.of(node);
    let insensitive = within.insensitive || node.handlers.insensitive();
    let group = access
        .filter(|access| access.role == Some(Role::Group))
        .and_then(|access| access.name.as_deref());
    let mut children = Vec::new();
    let mut inner_toggle = None;
    for (idx, child) in node
        .children
        .iter()
        .enumerate()
        .filter(|(_, child)| node.shown.shows(child))
    {
        let inner = Within {
            frame: frame.within_child(node, idx),
            insensitive,
            row: group.or(within.row),
            ..within
        };
        walk(child, inner, &mut inner_toggle, nodes, &mut children);
    }
    if let Some(popover) = &node.popover {
        let popup = within.popup(id_of(node));
        walk(&popover.root, popup, &mut None, nodes, &mut children);
    }
    let said = access.is_some_and(|access| access.role.is_some());
    let flipped = inner_toggle.filter(|_| node.handlers.pressable() && !said);
    let role = flipped
        .map(|toggle| toggle.role.kind())
        .or_else(|| role_of(node));
    let (Some(role), Some(id)) = (role, access_id(node, within.space)) else {
        *toggle = toggle.or(inner_toggle);
        listed.append(&mut children);
        return;
    };
    let mut described = Described::new(role);
    describe(node, &mut described, insensitive);
    apply_fallback_labels(node, role, access, within.row, flipped, &mut described);
    let scale = f64::from(frame.scale);
    described.set_bounds(Rect {
        x0: f64::from(frame.x),
        y0: f64::from(frame.y),
        x1: f64::from(frame.x) + f64::from(node.place.width) * scale,
        y1: f64::from(frame.y) + f64::from(node.place.height) * scale,
    });
    if let Some((_, build)) = access.and_then(|access| access.terminal.as_ref()) {
        append_terminal_runs(build(), id, frame, &mut described, nodes, &mut children);
    }
    described.set_children(children);
    nodes.push((id, described));
    listed.push(id);
}

fn apply_fallback_labels<M>(
    node: &Node<M>,
    role: accesskit::Role,
    access: Option<&Access<M>>,
    row_name: Option<&str>,
    flipped: Option<Toggle>,
    described: &mut Described,
) {
    // Named by its own words, not those of the popover it opens.
    if role == accesskit::Role::Button && described.label().is_none() {
        let mut words = String::new();
        text_in(node, &mut words);
        if !words.is_empty() {
            described.set_label(words);
        }
    }
    // A slider or a field in a row is called by the row's title.
    let set = access.is_some_and(|access| access.value.is_some())
        || matches!(node.shown, Shown::Entry(_) | Shown::CodeEditor(_));
    if let Some(row) = row_name.filter(|_| set && described.label().is_none()) {
        described.set_label(row);
    }
    // A field called nothing else is called what it asks for.
    if let Shown::Entry(field) = &node.shown
        && described.label().is_none()
        && !field.placeholder.is_empty()
    {
        described.set_label(field.placeholder.as_str());
    }
    if let Some(flipped) = flipped {
        described.set_toggled(flipped.state);
        if described.label().is_none_or(str::is_empty) {
            let mut words = String::new();
            text_in(node, &mut words);
            described.set_label(words);
        }
    }
}

fn terminal_run_id(terminal_id: AccessId, index: usize) -> AccessId {
    // Mix all 64 bits of terminal_id so popup space bits are never discarded,
    // set bit 63 to stay disjoint from widget ids, and keep index in the low 16 bits.
    let mut mixed = terminal_id.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
    mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    mixed ^= mixed >> 31;
    AccessId((1_u64 << 63) | ((mixed & 0x7fff_ffff_ffff) << 16) | (index as u64 & 0xffff))
}

fn append_terminal_runs(
    terminal: AccessibleTerminal,
    id: AccessId,
    frame: Frame,
    described: &mut Described,
    nodes: &mut Vec<(AccessId, Described)>,
    children: &mut Vec<AccessId>,
) {
    if let Some(name) = terminal.name {
        described.set_label(name);
    }
    let scale = f64::from(frame.scale);
    let run_count = terminal.runs.len().min(0x1_0000);
    let scale_f32 = scale as f32;
    let mut char_counts = Vec::with_capacity(run_count);
    for (index, run) in terminal.runs.into_iter().take(run_count).enumerate() {
        let child_id = terminal_run_id(id, index);
        char_counts.push(run.character_lengths.len());
        let mut run_node = Described::new(accesskit::Role::TextRun);
        run_node.set_value(run.text);
        let [rx, ry, rw, rh] = run.bounds;
        run_node.set_bounds(Rect {
            x0: f64::from(frame.x) + f64::from(rx) * scale,
            y0: f64::from(frame.y) + f64::from(ry) * scale,
            x1: f64::from(frame.x) + f64::from(rx + rw) * scale,
            y1: f64::from(frame.y) + f64::from(ry + rh) * scale,
        });
        run_node.set_character_lengths(run.character_lengths);
        run_node.set_character_positions(
            run.character_positions
                .into_iter()
                .map(|p| p * scale_f32)
                .collect::<Vec<_>>(),
        );
        run_node.set_character_widths(
            run.character_widths
                .into_iter()
                .map(|w| w * scale_f32)
                .collect::<Vec<_>>(),
        );
        nodes.push((child_id, run_node));
        children.push(child_id);
    }
    if let Some((anchor, focus)) = terminal.selection
        && let (Some(&anchor_len), Some(&focus_len)) = (
            char_counts.get(anchor.run_index),
            char_counts.get(focus.run_index),
        )
        && anchor.character_index <= anchor_len
        && focus.character_index <= focus_len
    {
        described.set_text_selection(TextSelection {
            anchor: TextPosition {
                node: terminal_run_id(id, anchor.run_index),
                character_index: anchor.character_index,
            },
            focus: TextPosition {
                node: terminal_run_id(id, focus.run_index),
                character_index: focus.character_index,
            },
        });
    }
}

pub(crate) fn bind_handles<M>(node: &Node<M>, on_access: &Rc<dyn Fn()>, on_widget: &Rc<dyn Fn()>) {
    if !node.holds.handles {
        return;
    }
    if let Some(handlers) = node.handlers.get() {
        if let Some((handle, _)) = handlers.access.as_deref().and_then(|a| a.terminal.as_ref()) {
            handle.bind(Rc::clone(on_access));
        }
        if let Some(cursor) = &handlers.dynamic_cursor {
            cursor.bind(Rc::clone(on_widget));
        }
        if let Some(ime) = handlers.direct.as_deref().and_then(|d| d.ime.as_ref()) {
            ime.handle.bind(Rc::clone(on_widget));
        }
    }
    if let Shown::Levels(spec) = &node.shown {
        spec.handle.bind(Rc::clone(on_widget));
    }
    if let Shown::CodeEditor(editor) = &node.shown {
        editor.spec.handle.bind(Rc::clone(on_widget));
    }
    for child in &node.children {
        bind_handles(child, on_access, on_widget);
    }
    if let Some(popover) = &node.popover {
        bind_handles(&popover.root, on_access, on_widget);
    }
}

pub(super) fn expanded_state<M>(node: &Node<M>) -> Option<bool> {
    if node.handlers.opens_popover() {
        Some(node.popover_open_within())
    } else if node.handlers.get().is_some_and(|h| h.toggle_expand) {
        node.expander_open()
    } else {
        node.handlers
            .get()
            .and_then(|h| h.access.as_deref())
            .and_then(|access| access.expanded)
    }
}

fn describe<M>(node: &Node<M>, described: &mut Described, insensitive: bool) {
    if let Some(name) = name_of(node) {
        described.set_label(name);
    }
    match &node.shown {
        Shown::Label(text) => described.set_value(text.label.text.as_str()),
        Shown::RichText(rich) => described.set_value(rich.plain_text()),
        Shown::Entry(field) => {
            // A password is never read out.
            if !field.secret {
                described.set_value(field.text.as_str());
            }
            if !field.placeholder.is_empty() {
                described.set_placeholder(field.placeholder.as_str());
            }
            if !field.read_only
                && node.handlers.get().is_some_and(|h| h.input.is_some())
                && !insensitive
            {
                described.add_action(Action::SetValue);
            }
        }
        Shown::CodeEditor(editor) => {
            described.set_value(editor.accessible_value());
            if !editor.spec.read_only && !insensitive {
                described.add_action(Action::SetValue);
            }
        }
        _ => {}
    }
    let access = node.handlers.get().and_then(|h| h.access.as_deref());
    if let Some(description) = access.and_then(|access| access.description.as_deref()) {
        described.set_description(description);
    }
    if let Some(shows) = access.and_then(|access| access.shows.as_deref()) {
        described.set_value(shows);
    }
    if let Some(state) = access.and_then(|access| access.toggled).or_else(|| {
        node.handlers
            .get()
            .filter(|h| h.toggle_reveal)
            .and_then(|_| reveal_toggled(node))
    }) {
        described.set_toggled(state);
    }
    if let Some(selected) = access.and_then(|access| access.selected) {
        described.set_selected(selected);
    }
    if node.handlers.modal() {
        described.set_modal();
    }
    if insensitive {
        described.set_disabled();
        return;
    }
    if node.handlers.pressable() || access.is_some_and(|access| access.activate.is_some()) {
        described.add_action(Action::Click);
    }
    if let Some(expanded) = expanded_state(node) {
        described.set_expanded(expanded);
        described.add_action(if expanded {
            Action::Collapse
        } else {
            Action::Expand
        });
    }
    if let Some((now, lower, upper)) = access.and_then(|access| access.measured) {
        described.set_numeric_value(now);
        described.set_min_numeric_value(lower);
        described.set_max_numeric_value(upper);
    }
    if let Some(value) = access.and_then(|access| access.value.as_ref()) {
        described.set_numeric_value(value.now);
        described.set_min_numeric_value(value.lower);
        described.set_max_numeric_value(value.upper);
        described.set_numeric_value_step(value.step);
        for action in [Action::SetValue, Action::Increment, Action::Decrement] {
            described.add_action(action);
        }
    }
    if node.focusable() {
        described.add_action(Action::Focus);
    }
}

fn text_in<M>(node: &Node<M>, words: &mut String) {
    let text = match &node.shown {
        Shown::Label(text) => Some(text.label.text.as_str()),
        Shown::RichText(rich) => Some(rich.plain_text()),
        _ => None,
    };
    if let Some(text) = text {
        if !words.is_empty() {
            words.push(' ');
        }
        words.push_str(text);
    }
    for child in node.children.iter().filter(|child| node.shown.shows(child)) {
        text_in(child, words);
    }
}
