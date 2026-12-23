//! What the views are to screen readers and other assistive technologies:
//! each surface's views as an AccessKit tree, built from the retained
//! views while one listens, and what it asks for told to the component as
//! the views would tell it.

use std::{
    cell::{Cell, RefCell},
    fmt,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use accesskit::{
    Action, ActionData, ActionHandler, ActionRequest, ActivationHandler, DeactivationHandler,
    Node as Described, NodeId as AccessId, Rect, TextPosition, TextSelection, Toggled, TreeId,
    TreeInfo, TreeUpdate,
};
use meridian_canvas::NodeId;

use crate::{
    input::{Frame, id_of},
    tree::{Node, Shown},
    view::{Key, Keysym},
};

const ROOT: AccessId = AccessId(0);

/// What a view is to assistive technologies, where its kind does not say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Role {
    Button,
    Switch,
    CheckBox,
    RadioButton,
    /// Radio buttons together.
    RadioGroup,
    Slider,
    /// A row showing which of a few is chosen, a menu of them opening.
    ComboBox,
    TextInput,
    MultilineTextInput,
    SearchInput,
    List,
    ListItem,
    /// Views that go together under a name.
    Group,
    Heading,
    Label,
    Document,
    Image,
    Dialog,
    AlertDialog,
    Menu,
    MenuItem,
    /// One of a menu's items, marked while on.
    MenuItemCheckBox,
    /// One of a menu's items, the one chosen marked.
    MenuItemRadio,
    Window,
    /// A part of the desktop on a surface of its own, as a bar or a dock.
    Pane,
    Tooltip,
    ProgressIndicator,
    Tab,
    TabList,
    /// What scrolls.
    ScrollView,
    Terminal,
}

impl Role {
    pub(crate) fn kind(self) -> accesskit::Role {
        match self {
            Self::Button => accesskit::Role::Button,
            Self::Switch => accesskit::Role::Switch,
            Self::CheckBox => accesskit::Role::CheckBox,
            Self::RadioButton => accesskit::Role::RadioButton,
            Self::RadioGroup => accesskit::Role::RadioGroup,
            Self::Slider => accesskit::Role::Slider,
            Self::ComboBox => accesskit::Role::ComboBox,
            Self::TextInput => accesskit::Role::TextInput,
            Self::MultilineTextInput => accesskit::Role::MultilineTextInput,
            Self::SearchInput => accesskit::Role::SearchInput,
            Self::List => accesskit::Role::List,
            Self::ListItem => accesskit::Role::ListItem,
            Self::Group => accesskit::Role::Group,
            Self::Heading => accesskit::Role::Heading,
            Self::Label => accesskit::Role::Label,
            Self::Document => accesskit::Role::Document,
            Self::Image => accesskit::Role::Image,
            Self::Dialog => accesskit::Role::Dialog,
            Self::AlertDialog => accesskit::Role::AlertDialog,
            Self::Menu => accesskit::Role::Menu,
            Self::MenuItem => accesskit::Role::MenuItem,
            Self::MenuItemCheckBox => accesskit::Role::MenuItemCheckBox,
            Self::MenuItemRadio => accesskit::Role::MenuItemRadio,
            Self::Window => accesskit::Role::Window,
            Self::Pane => accesskit::Role::Pane,
            Self::Tooltip => accesskit::Role::Tooltip,
            Self::ProgressIndicator => accesskit::Role::ProgressIndicator,
            Self::Tab => accesskit::Role::Tab,
            Self::TabList => accesskit::Role::TabList,
            Self::ScrollView => accesskit::Role::ScrollView,
            Self::Terminal => accesskit::Role::Terminal,
        }
    }
}

/// A line or text run reported lazily by a terminal widget to assistive technologies.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct AccessibleTextRun {
    pub text: String,
    pub bounds: [f32; 4],
    pub character_lengths: Vec<u8>,
    pub character_positions: Vec<f32>,
    pub character_widths: Vec<f32>,
}

impl AccessibleTextRun {
    #[must_use]
    pub fn new(
        text: impl Into<String>,
        bounds: [f32; 4],
        character_lengths: Vec<u8>,
        character_positions: Vec<f32>,
        character_widths: Vec<f32>,
    ) -> Self {
        Self {
            text: text.into(),
            bounds,
            character_lengths,
            character_positions,
            character_widths,
        }
    }
}

/// A character offset within a specific [`AccessibleTextRun`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccessibleTextPosition {
    pub run_index: usize,
    pub character_index: usize,
}

/// Snapshot of a terminal widget's accessible text runs and selection, built lazily.
#[derive(Debug, Clone, PartialEq, Default)]
#[must_use]
#[non_exhaustive]
pub struct AccessibleTerminal {
    pub name: Option<String>,
    pub runs: Vec<AccessibleTextRun>,
    pub selection: Option<(AccessibleTextPosition, AccessibleTextPosition)>,
}

impl AccessibleTerminal {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: Some(name.into()),
            ..Self::default()
        }
    }

    pub fn runs(mut self, runs: impl IntoIterator<Item = AccessibleTextRun>) -> Self {
        self.runs = runs.into_iter().collect();
        self
    }

    pub fn selection(
        mut self,
        anchor: AccessibleTextPosition,
        focus: AccessibleTextPosition,
    ) -> Self {
        self.selection = Some((anchor, focus));
        self
    }
}

#[derive(Default)]
struct AccessHandleInner {
    version: Cell<u64>,
    on_notify: RefCell<Option<Rc<dyn Fn()>>>,
}

/// Handle allowing a custom widget to notify assistive technologies of content
/// changes without rebuilding the component's view tree.
#[derive(Clone, Default)]
pub struct AccessHandle(Rc<AccessHandleInner>);

impl fmt::Debug for AccessHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AccessHandle")
            .field("version", &self.0.version.get())
            .finish()
    }
}

impl AccessHandle {
    /// Creates an unbound [`AccessHandle`] for signaling out-of-band accessibility updates.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Notifies assistive technologies that the widget's accessible text or state changed.
    pub fn notify_changed(&self) {
        self.0.version.set(self.0.version.get().wrapping_add(1));
        if let Some(notify) = self.0.on_notify.borrow().as_ref() {
            notify();
        }
    }

    pub(crate) fn bind(&self, notify: Rc<dyn Fn()>) {
        *self.0.on_notify.borrow_mut() = Some(notify);
    }
}

pub(crate) struct Access<M> {
    pub(crate) role: Option<Role>,
    pub(crate) name: Option<String>,
    pub(crate) description: Option<String>,
    pub(crate) hidden: bool,
    pub(crate) shows: Option<String>,
    pub(crate) toggled: Option<Toggled>,
    pub(crate) expanded: Option<bool>,
    pub(crate) selected: Option<bool>,
    pub(crate) value: Option<Value<M>>,
    pub(crate) measured: Option<(f64, f64, f64)>,
    pub(crate) terminal: Option<(AccessHandle, Rc<dyn Fn() -> AccessibleTerminal>)>,
}

impl<M> Default for Access<M> {
    fn default() -> Self {
        Self {
            role: None,
            name: None,
            description: None,
            hidden: false,
            shows: None,
            toggled: None,
            expanded: None,
            selected: None,
            value: None,
            measured: None,
            terminal: None,
        }
    }
}

pub(crate) struct Value<M> {
    pub(crate) now: f64,
    pub(crate) lower: f64,
    pub(crate) upper: f64,
    pub(crate) step: f64,
    pub(crate) set: Rc<dyn Fn(f64) -> M>,
}

impl<M> Value<M> {
    pub(crate) fn set(&self, value: f64) -> M {
        (self.set)(value.clamp(self.lower.min(self.upper), self.upper.max(self.lower)))
    }

    pub(crate) fn stepped(&self, steps: f64) -> M {
        self.set(self.now + steps * self.step)
    }

    pub(crate) fn keyed(&self, key: Keysym) -> Option<M> {
        let page = ((self.upper - self.lower).abs() / 10.0).max(self.step);
        Some(match key {
            Keysym::Right | Keysym::Up | Keysym::KP_Right | Keysym::KP_Up => self.stepped(1.0),
            Keysym::Left | Keysym::Down | Keysym::KP_Left | Keysym::KP_Down => self.stepped(-1.0),
            Keysym::Page_Up | Keysym::KP_Page_Up => self.set(self.now + page),
            Keysym::Page_Down | Keysym::KP_Page_Down => self.set(self.now - page),
            Keysym::Home | Keysym::KP_Home => self.set(self.lower),
            Keysym::End | Keysym::KP_End => self.set(self.upper),
            _ => return None,
        })
    }
}

/// The node a view is in the tree as: what it is drawn as, or for one
/// only holding others, the first drawn in it marked with how far down
/// that is, so that it is another node than any it holds; on a popup,
/// whose canvas numbers its nodes afresh, marked with the popup's `space`.
fn access_id<M>(node: &Node<M>, space: u32) -> Option<AccessId> {
    let (levels, id) = drawn_within(node)?;
    Some(AccessId(
        id_in(space, id).0 | u64::from(levels & 0xff) << 32,
    ))
}

pub(crate) fn popup_space(space: u32, anchor: Option<NodeId>) -> u32 {
    let anchor = anchor.map_or(0, |anchor| anchor.0.get());
    (space.wrapping_mul(0x9e37_79b9) ^ anchor) % 0xff_ffff + 1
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

pub(crate) type Origins = Vec<(u32, (f32, f32))>;

fn skipped<M>(node: &Node<M>) -> bool {
    node.leaving.is_some()
        || node
            .handlers
            .get()
            .and_then(|h| h.access.as_deref())
            .is_some_and(|access| access.hidden)
}

fn modal_framed<M>(
    node: &Node<M>,
    parent: Frame,
    insensitive: bool,
) -> Option<(&Node<M>, Frame, bool)> {
    if !node.holds.modal || skipped(node) {
        return None;
    }
    let frame = parent.of(node);
    let inner_insensitive = insensitive || node.handlers.insensitive();
    node.children
        .iter()
        .enumerate()
        .filter(|(_, child)| node.shown.shows(child))
        .filter_map(|(idx, child)| {
            modal_framed(child, frame.within_child(node, idx), inner_insensitive)
        })
        .next_back()
        .or_else(|| node.handlers.modal().then_some((node, parent, insensitive)))
}

pub(crate) fn tree<M>(
    root: &Node<M>,
    (role, name): (Role, &str),
    focus: Option<AccessId>,
    origins: &[(u32, (f32, f32))],
) -> TreeUpdate {
    let mut nodes = Vec::new();
    let mut children = Vec::new();
    let (scope, frame, insensitive) =
        modal_framed(root, Frame::SURFACE, false).unwrap_or((root, Frame::SURFACE, false));
    let surface = Within {
        frame,
        insensitive,
        origins,
        ..Within::SURFACE
    };
    walk(scope, surface, &mut None, &mut nodes, &mut children);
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
struct Within<'a> {
    frame: Frame,
    space: u32,
    insensitive: bool,
    row: Option<&'a str>,
    origins: &'a [(u32, (f32, f32))],
}

impl Within<'_> {
    const SURFACE: Self = Self {
        frame: Frame::SURFACE,
        space: 0,
        insensitive: false,
        row: None,
        origins: &[],
    };

    fn popup(self, anchor: Option<NodeId>) -> Self {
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
struct Toggle {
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

fn walk<M>(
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
    let run_id = |index: usize| {
        AccessId((1_u64 << 63) | ((id.0 & 0x7fff_ffff_ffff) << 16) | (index as u64 & 0xffff))
    };
    let scale_f32 = scale as f32;
    for (index, run) in terminal.runs.into_iter().take(run_count).enumerate() {
        let child_id = run_id(index);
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
        && anchor.run_index < run_count
        && focus.run_index < run_count
    {
        described.set_text_selection(TextSelection {
            anchor: TextPosition {
                node: run_id(anchor.run_index),
                character_index: anchor.character_index,
            },
            focus: TextPosition {
                node: run_id(focus.run_index),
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
    if node.handlers.pressable() {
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

pub(crate) enum Asked<M> {
    Told(Vec<M>),
    Ran,
    PickedRan(NodeId),
    Focus(NodeId),
    Open(NodeId, Option<M>),
    Switch(NodeId, Key),
    ToggleReveal(NodeId),
    ToggleExpand(NodeId),
    Picked(M, NodeId),
}

fn toggle_action<M>(node: &Node<M>, handlers: &crate::view::Handlers<M>) -> Option<Asked<M>> {
    let id = id_of(node)?;
    if let Some(page) = handlers.switch_page {
        return Some(Asked::Switch(id, page));
    }
    if handlers.toggle_reveal {
        return Some(Asked::ToggleReveal(id));
    }
    handlers.toggle_expand.then_some(Asked::ToggleExpand(id))
}

enum PressOutcome<M> {
    Told(M),
    Ran,
}

fn press_outcome<M>(
    pressed: Option<M>,
    run: Option<&std::rc::Rc<dyn Fn()>>,
) -> Option<PressOutcome<M>> {
    if let Some(pressed) = pressed {
        return Some(PressOutcome::Told(pressed));
    }
    let run = run?;
    run();
    Some(PressOutcome::Ran)
}

fn act_click<M: Clone>(
    scope: &Node<M>,
    node: &Node<M>,
    anchor: Option<NodeId>,
) -> Option<(Asked<M>, Option<NodeId>)> {
    let handlers = node.handlers.get()?;
    if let Some(asked) = toggle_action(node, handlers) {
        return Some((asked, None));
    }
    let (awaits_field, step_msg) = crate::focus::read_step_target(scope, node).unzip();
    let pressed = step_msg.or_else(|| handlers.press.clone());
    let run = handlers.run.as_deref().and_then(|r| r.press.as_ref());
    if handlers.opens_popover {
        if let Some(run) = run {
            run();
        }
        return id_of(node).map(|id| (Asked::Open(id, pressed), awaits_field));
    }
    let outcome = press_outcome(pressed, run)?;
    if !handlers.keeps_popover
        && let Some(anchor) = anchor
    {
        return Some((
            match outcome {
                PressOutcome::Told(msg) => Asked::Picked(msg, anchor),
                PressOutcome::Ran => Asked::PickedRan(anchor),
            },
            awaits_field,
        ));
    }
    let mut messages = match outcome {
        PressOutcome::Told(msg) => vec![msg],
        PressOutcome::Ran => Vec::new(),
    };
    if !handlers.keeps_popover {
        crate::input::picked_within(scope, node, &mut messages);
    }
    Some((
        if messages.is_empty() {
            Asked::Ran
        } else {
            Asked::Told(messages)
        },
        awaits_field,
    ))
}

fn expanded_state<M>(node: &Node<M>) -> Option<bool> {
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

fn act_expand_collapse<M: Clone>(
    scope: &Node<M>,
    node: &Node<M>,
    anchor: Option<NodeId>,
    want_expanded: bool,
) -> Option<(Asked<M>, Option<NodeId>)> {
    let expanded = expanded_state(node)?;
    if expanded == want_expanded {
        return None;
    }
    if !want_expanded && node.handlers.opens_popover() {
        return node
            .popover_anchor_within()
            .map(|id| (Asked::PickedRan(id), None));
    }
    act_click(scope, node, anchor)
}

fn resolve_action<M: Clone>(
    root: &Node<M>,
    request: &ActionRequest,
) -> Option<(Asked<M>, Option<NodeId>)> {
    let (scope, insensitive) = modal_framed(root, Frame::SURFACE, false)
        .map_or((root, false), |(node, _, ins)| (node, ins));
    if insensitive {
        return None;
    }
    let Found {
        scope: tree_scope,
        node,
        space,
        anchor,
        insensitive,
    } = find(scope, scope, 0, request.target_node, None, false)?;
    if insensitive {
        return None;
    }
    let handlers = node.handlers.get();
    let value = handlers
        .and_then(|h| h.access.as_ref())
        .and_then(|access| access.value.as_ref());
    match (request.action, &request.data) {
        (Action::Click, _) => act_click(tree_scope, node, anchor),
        (Action::Expand, _) => act_expand_collapse(tree_scope, node, anchor, true),
        (Action::Collapse, _) => act_expand_collapse(tree_scope, node, anchor, false),
        // The focus on a popup is its own.
        (Action::Focus, _) => id_of(node)
            .filter(|_| space == 0)
            .map(|id| (Asked::Focus(id), None)),
        (Action::SetValue, Some(ActionData::Value(text))) => {
            if let Shown::CodeEditor(editor) = &node.shown {
                if editor.spec.read_only {
                    return None;
                }
                let messages = editor.set_accessible_value(text);
                return Some((
                    if messages.is_empty() {
                        Asked::Ran
                    } else {
                        Asked::Told(messages)
                    },
                    None,
                ));
            }
            if matches!(&node.shown, Shown::Entry(field) if field.read_only) {
                return None;
            }
            handlers
                .and_then(|h| h.input.as_ref())
                .map(|edited| (Asked::Told(vec![edited(text)]), None))
        }
        (Action::SetValue, Some(ActionData::NumericValue(number))) => {
            value.map(|value| (Asked::Told(vec![value.set(*number)]), None))
        }
        (Action::Increment, _) => value.map(|value| (Asked::Told(vec![value.stepped(1.0)]), None)),
        (Action::Decrement, _) => value.map(|value| (Asked::Told(vec![value.stepped(-1.0)]), None)),
        _ => None,
    }
}

pub(crate) fn act<M: Clone>(root: &mut Node<M>, request: &ActionRequest) -> Option<Asked<M>> {
    let (asked, awaits_field) = resolve_action(root, request)?;
    if let Some(field_id) = awaits_field {
        crate::focus::mark_entry_awaits(root, field_id);
    }
    Some(asked)
}

#[cfg(any(test, feature = "testing"))]
pub(crate) fn view_of<M>(root: &Node<M>, id: AccessId) -> Option<&Node<M>> {
    let scope = modal_framed(root, Frame::SURFACE, false).map_or(root, |(node, ..)| node);
    find(scope, scope, 0, id, None, false).map(|found| found.node)
}

struct Found<'a, M> {
    scope: &'a Node<M>,
    node: &'a Node<M>,
    space: u32,
    anchor: Option<NodeId>,
    insensitive: bool,
}

fn find<'a, M>(
    tree_scope: &'a Node<M>,
    node: &'a Node<M>,
    space: u32,
    id: AccessId,
    anchor: Option<NodeId>,
    insensitive: bool,
) -> Option<Found<'a, M>> {
    if skipped(node) {
        return None;
    }
    let insensitive = insensitive || node.handlers.insensitive();
    if access_id(node, space) == Some(id) {
        return Some(Found {
            scope: tree_scope,
            node,
            space,
            anchor,
            insensitive,
        });
    }
    node.children
        .iter()
        .filter(|child| node.shown.shows(child))
        .find_map(|child| find(tree_scope, child, space, id, anchor, insensitive))
        .or_else(|| {
            let popover = node.popover.as_ref()?;
            let at = id_of(node);
            let next_anchor = if popover.options.submenu {
                anchor.or(at)
            } else {
                at.or(anchor)
            };
            find(
                &popover.root,
                &popover.root,
                popup_space(space, at),
                id,
                next_anchor,
                insensitive,
            )
        })
}

#[derive(Debug)]
pub(crate) enum Request {
    Tree,
    Act(ActionRequest),
}

pub(crate) struct Window {
    adapter: accesskit_unix::Adapter,
    active: Arc<AtomicBool>,
}

impl Window {
    pub(crate) fn new(key: Key, asked: &async_channel::Sender<(Key, Request)>) -> Self {
        let active = Arc::new(AtomicBool::new(false));
        let adapter = accesskit_unix::Adapter::new(
            Asking {
                key,
                asked: asked.clone(),
                active: Arc::clone(&active),
            },
            Asking {
                key,
                asked: asked.clone(),
                active: Arc::clone(&active),
            },
            Unasked(Arc::clone(&active)),
        );
        Self { adapter, active }
    }

    pub(crate) fn active(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.active)
    }

    pub(crate) fn update(&mut self, build: impl FnOnce() -> TreeUpdate) {
        self.adapter.update_if_active(build);
    }

    pub(crate) fn focused(&mut self, on: bool) {
        self.adapter.update_window_focus_state(on);
    }
}

struct Asking {
    key: Key,
    asked: async_channel::Sender<(Key, Request)>,
    active: Arc<AtomicBool>,
}

impl ActivationHandler for Asking {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        self.active.store(true, Ordering::Release);
        // The tree is the loop's to build; it goes to the adapter as the
        // surface is drawn next.
        let _ = self.asked.try_send((self.key, Request::Tree));
        None
    }
}

impl ActionHandler for Asking {
    fn do_action(&mut self, request: ActionRequest) {
        let _ = self.asked.try_send((self.key, Request::Act(request)));
    }
}

struct Unasked(Arc<AtomicBool>);

impl DeactivationHandler for Unasked {
    fn deactivate_accessibility(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

#[cfg(test)]
mod tests;
