use std::ops::ControlFlow;

use meridian_canvas::NodeId;
use meridian_text::Typesetter;

use super::{
    Clip, Focus,
    query::{
        activate_step_read, focusable, holding, is_inline_field_control, named_focusable,
        preceding, scope, sibling_entry_of,
    },
    text,
};
use crate::{
    access::Role,
    entry::{Secret, Struck},
    input::{Frame, Secondary, drawn_at, find, find_mut, id_of, secondary},
    tree::{Node, Shown},
    view::{Axis, HandlerBox, Keystroke, Keysym},
};

impl Focus {
    pub(crate) fn key<M: Clone>(
        &mut self,
        root: &mut Node<M>,
        keystroke: &Keystroke,
        typesetter: &mut Typesetter,
        told: &mut Vec<M>,
    ) -> Option<Clip> {
        if keystroke.pressed {
            self.touch.on_typing();
        }
        self.settle(root);
        let active = scope(root);
        let mut path = Vec::new();
        if let Some(id) = self.node {
            holding(active, id, &mut path);
        }
        if direct_key_consumed(active, &path, keystroke) {
            return None;
        }
        if let Some(message) = path.last().copied().and_then(|n| key_handler(n, keystroke)) {
            told.push(message);
            return None;
        }
        let focused = self.node.filter(|_| !path.is_empty());
        if let Some(id) = focused
            && let ControlFlow::Break(clip) = field_key(root, id, keystroke, typesetter, told)
        {
            self.sync_primary(root, id);
            return clip;
        }
        if plain_escape(keystroke) && text::clear_read_only_selections(root, None) {
            return None;
        }
        let active = scope(root);
        if let Some(switch) = key_switch_target(active, focused, keystroke) {
            self.pressed.switches.push(switch);
            return None;
        }
        if let Some(id) = submenu_open_target(active, focused, keystroke) {
            self.pressed.opened.push(id);
            return None;
        }
        if let Some(message) = ancestor_key(active, focused, keystroke) {
            told.push(message);
            return None;
        }
        if let Some(message) = self.stepped(root, keystroke) {
            told.push(message);
            return None;
        }
        if self.opened_or_jumped(root, keystroke) {
            return None;
        }
        let node =
            focused.and_then(|id| find_mut(root, id, Frame::SURFACE).map(|(node, _)| &*node));
        if keystroke.pressed
            && let Some(value) =
                node.and_then(|node| node.handlers.get()?.access.as_ref()?.value.as_ref())
            && let Some(message) = value.keyed(keystroke.keysym)
        {
            told.push(message);
            return None;
        }
        let action = FocusedAction::of(node);
        self.dispatch_navigation_key(root, keystroke, action, told);
        None
    }

    fn dispatch_navigation_key<M: Clone>(
        &mut self,
        root: &mut Node<M>,
        keystroke: &Keystroke,
        action: FocusedAction<M>,
        told: &mut Vec<M>,
    ) {
        let keysym = keystroke.keysym;
        let held = keystroke.modifiers;
        // With Alt or Super held, Return and Space are a shortcut's, and
        // with Ctrl but in a field, where Ctrl+Return sends its lines.
        let alone = !keystroke.repeat && !held.alt && !held.logo && (action.field || !held.control);
        let activates = action.activates();
        match (keysym, keystroke.pressed) {
            (Keysym::Tab | Keysym::ISO_Left_Tab, true) if !held.control && !held.alt => {
                let back = held.shift || keysym == Keysym::ISO_Left_Tab;
                let before = self.node;
                self.step(root, back);
                self.select_taken(root, before);
            }
            (Keysym::Up | Keysym::Down, true) if !held.control && !held.alt => {
                let before = self.node;
                if self.arrow(root, keysym == Keysym::Up, false)
                    || self.role_arrow(root, keysym == Keysym::Up, false, Some(Axis::Down))
                {
                    self.select_taken(root, before);
                } else {
                    self.fire_shortcut(root, keystroke, told);
                }
            }
            (Keysym::Home | Keysym::End, true) if !held.control && !held.alt => {
                let before = self.node;
                if self.arrow(root, keysym == Keysym::Home, true)
                    || self.role_arrow(root, keysym == Keysym::Home, true, None)
                {
                    self.select_taken(root, before);
                } else {
                    self.fire_shortcut(root, keystroke, told);
                }
            }
            (Keysym::Left | Keysym::Right, true) if !held.control && !held.alt && !held.logo => {
                let before = self.node;
                if self.role_arrow(root, keysym == Keysym::Left, false, Some(Axis::Across)) {
                    self.select_taken(root, before);
                } else {
                    self.fire_shortcut(root, keystroke, told);
                }
            }
            (Keysym::Return | Keysym::KP_Enter | Keysym::ISO_Enter, true) if alone => {
                if activates {
                    self.activate_action(root, action, told);
                } else {
                    self.fire_shortcut(root, keystroke, told);
                }
            }
            (_, true) if asks_menu(keystroke) => match self.menu(root) {
                Some(Secondary::Tell(message)) => told.push(message),
                Some(Secondary::Menu(id, local)) => {
                    self.pressed
                        .context_menus
                        .push(crate::input::ContextMenuOpen {
                            id,
                            local,
                            keyed: true,
                            touch: None,
                            builtin_text: false,
                        });
                }
                Some(Secondary::TextMenu(id, local)) => {
                    self.pressed
                        .context_menus
                        .push(crate::input::ContextMenuOpen {
                            id,
                            local,
                            keyed: true,
                            touch: None,
                            builtin_text: true,
                        });
                }
                None => {}
            },
            (Keysym::space | Keysym::KP_Space, true) if alone && activates => {
                self.spaced = self.node;
            }
            (Keysym::space | Keysym::KP_Space, false)
                if self
                    .spaced
                    .take()
                    .is_some_and(|spaced| Some(spaced) == self.node) =>
            {
                self.activate_action(root, action, told);
            }
            _ => self.fire_shortcut(root, keystroke, told),
        }
    }

    fn activate_action<M: Clone>(
        &mut self,
        root: &mut Node<M>,
        mut action: FocusedAction<M>,
        told: &mut Vec<M>,
    ) {
        if let Some(id) = self.node {
            self.fallback_field = find(root, id, Frame::SURFACE)
                .filter(|(node, _)| is_inline_field_control(node))
                .and_then(|_| sibling_entry_of(root, id));
            if let Some(step) = activate_step_read(root, id) {
                action.pressing = Some(crate::view::Sink::Tell(step));
            }
        }
        self.press(
            action.pressing,
            action.opens,
            action.keeps,
            action.switch,
            (action.toggle_reveal, action.toggle_expand),
            told,
        );
    }

    fn menu<M>(&self, root: &Node<M>) -> Option<Secondary<M>> {
        let (node, frame) = find(root, self.node?, Frame::SURFACE)?;
        let cell = match (
            &node.shown,
            node.handlers.get().and_then(|h| h.step.as_ref()),
        ) {
            (Shown::LazyGrid(lazy), Some((Some(at), _))) => lazy
                .built
                .iter()
                .position(|built| built == at)
                .and_then(|child| node.children.get(child)),
            _ => None,
        };
        let (node, frame) = match cell {
            Some(cell) => (cell, frame.within(node).of(cell)),
            None => (node, frame),
        };
        let place = drawn_at(node);
        secondary(
            root,
            frame.x + place.width * frame.scale / 2.0,
            frame.y + place.height * frame.scale / 2.0,
        )
    }

    fn press<M>(
        &mut self,
        pressing: Option<crate::view::Sink<M>>,
        opens: bool,
        keeps: bool,
        switch: Option<crate::view::Key>,
        (toggle_reveal, toggle_expand): (bool, bool),
        told: &mut Vec<M>,
    ) {
        self.pressed.opened.extend(self.node.filter(|_| opens));
        if let (Some(id), Some(page)) = (self.node, switch) {
            self.pressed.switches.push((id, page));
        }
        if let Some(id) = self.node.filter(|_| toggle_reveal) {
            self.pressed.toggles_reveal.push(id);
        }
        if let Some(id) = self.node.filter(|_| toggle_expand) {
            self.pressed.toggles_expand.push(id);
        }
        self.pressed.picked |= pressing.is_some() && !keeps;
        match pressing {
            Some(crate::view::Sink::Tell(message)) => told.push(message),
            Some(crate::view::Sink::Run(run)) => run(),
            None => {}
        }
    }

    fn fire_shortcut<M: Clone>(&self, root: &Node<M>, keystroke: &Keystroke, told: &mut Vec<M>) {
        match self.shortcut(root, keystroke) {
            Some(crate::view::Sink::Tell(message)) => told.push(message),
            Some(crate::view::Sink::Run(run)) => run(),
            None => {}
        }
    }

    fn shortcut<M: Clone>(
        &self,
        root: &Node<M>,
        keystroke: &Keystroke,
    ) -> Option<crate::view::Sink<M>> {
        if !keystroke.pressed {
            return None;
        }
        let scope = scope(root);
        let mut path = Vec::new();
        if let Some(id) = self.node {
            holding(scope, id, &mut path);
        }
        path.iter()
            .rev()
            .find_map(|node| said(node, keystroke))
            .or_else(|| topmost_shortcut(scope, keystroke))
    }

    fn step<M>(&mut self, root: &Node<M>, back: bool) {
        let mut order = Vec::new();
        focusable(scope(root), &mut order);
        if order.is_empty() {
            return;
        }
        let count = order.len();
        let current = self.node.map(|node| {
            let mut path = Vec::new();
            holding(root, node, &mut path);
            path.into_iter()
                .find(|node| node.handlers.get().is_some_and(|h| h.step.is_some()))
                .and_then(id_of)
                .unwrap_or(node)
        });
        let at = current.and_then(|node| order.iter().position(|&id| id == node));
        // From a view outside the order, as one that asked for the focus
        // without taking it, the next is the first after it.
        let between = self.node.filter(|_| at.is_none()).and_then(|node| {
            let mut before = 0;
            preceding(scope(root), node, &mut before).then_some(before)
        });
        let next = match (at, between, back) {
            (Some(at), _, false) => (at + 1) % count,
            (Some(at), _, true) => (at + count - 1) % count,
            (None, Some(before), false) => before % count,
            (None, Some(before), true) => (before + count - 1) % count,
            (None, None, false) => 0,
            (None, None, true) => count - 1,
        };
        self.node = Some(order[next]);
        self.visible = true;
        self.revealing = true;
        self.spaced = None;
    }

    fn arrow<M>(&mut self, root: &Node<M>, back: bool, to_end: bool) -> bool {
        let active = scope(root);
        let mut path = Vec::new();
        if let Some(id) = self.node {
            holding(active, id, &mut path);
        }
        let scope = match self.node {
            Some(_) => path.into_iter().rev().find(|node| node.handlers.arrows()),
            // With nothing focused, the first view the arrows move in.
            None => first_with_arrows(active),
        };
        let Some(scope) = scope else {
            return false;
        };
        let mut order = Vec::new();
        focusable(scope, &mut order);
        let at = self
            .node
            .and_then(|node| order.iter().position(|&id| id == node));
        let wraps = scope.handlers.get().is_some_and(|h| {
            h.access
                .as_ref()
                .is_some_and(|access| access.role == Some(crate::access::Role::Menu))
        });
        let next = match (at, back) {
            _ if to_end && back => order.first(),
            _ if to_end => order.last(),
            (None, false) => order.first(),
            (None, true) => order.last(),
            (Some(at), false) => order
                .get(at + 1)
                .or_else(|| if wraps { order.first() } else { order.last() }),
            (Some(0), true) if wraps => order.last(),
            (Some(at), true) => order.get(at.saturating_sub(1)),
        };
        let Some(&next) = next else {
            return false;
        };
        self.node = Some(next);
        self.visible = true;
        self.revealing = true;
        self.spaced = None;
        true
    }

    fn role_arrow<M>(
        &mut self,
        root: &Node<M>,
        back: bool,
        to_end: bool,
        axis: Option<Axis>,
    ) -> bool {
        let Some(focused) = self.node else {
            return false;
        };
        let active = scope(root);
        let mut path = Vec::new();
        holding(active, focused, &mut path);
        let Some((container, item_role)) = path.into_iter().rev().find_map(|node| {
            let (container_axis, item_role) = role_container_spec(node)?;
            axis.is_none_or(|wanted| wanted == container_axis)
                .then_some((node, item_role))
        }) else {
            return false;
        };
        let mut order = Vec::new();
        focusable_with_role(container, item_role, &mut order);
        let Some(at) = order.iter().position(|&id| id == focused) else {
            return false;
        };
        let count = order.len();
        let next = if to_end {
            if back { 0 } else { count - 1 }
        } else if back {
            (at + count - 1) % count
        } else {
            (at + 1) % count
        };
        self.node = Some(order[next]);
        self.visible = true;
        self.revealing = true;
        self.spaced = None;
        true
    }

    fn stepped<M>(&self, root: &Node<M>, keystroke: &Keystroke) -> Option<M> {
        if !keystroke.pressed || keystroke.modifiers.alt {
            return None;
        }
        // Control with a page key goes from tab to tab, so it is left to
        // the shortcuts.
        if keystroke.modifiers.control
            && matches!(
                keystroke.keysym,
                Keysym::Page_Up | Keysym::KP_Page_Up | Keysym::Page_Down | Keysym::KP_Page_Down
            )
        {
            return None;
        }
        let mut path = Vec::new();
        holding(root, self.node?, &mut path);
        let at = path
            .iter()
            .rposition(|node| node.handlers.get().is_some_and(|h| h.step.is_some()))?;
        let grid = path[at];
        let (row, laid_columns, count) = match &grid.shown {
            Shown::LazyGrid(lazy) => (
                lazy.cell[1] + lazy.spacing[1],
                lazy.laid_columns.max(1),
                lazy.count,
            ),
            Shown::LazyList(lazy) => (lazy.estimated + lazy.spacing, 1, lazy.count),
            _ => return None,
        };
        let (from, stepped) = grid.handlers.get().and_then(|h| h.step.as_ref())?;
        let page = path[..at]
            .iter()
            .rev()
            .find(|node| matches!(node.shown, Shown::Scroll(_)))
            .and_then(|scroll| {
                (row.is_finite() && row > 0.0 && scroll.place.height.is_finite())
                    .then(|| (scroll.place.height / row).floor())
                    .filter(|rows| rows.is_finite())
            })
            .unwrap_or(1.0);
        let page = page.max(1.0) as usize;
        let to = step_to(*from, keystroke.keysym, laid_columns, count, page)?;
        Some(stepped(to, keystroke.modifiers))
    }

    fn opened_or_jumped<M>(&mut self, root: &Node<M>, keystroke: &Keystroke) -> bool {
        if !keystroke.pressed || keystroke.repeat {
            return false;
        }
        if let Some(id) = opened_by(scope(root), keystroke) {
            self.pressed.opened.push(id);
            return true;
        }
        !keystroke.modifiers.control && !keystroke.modifiers.alt && self.jump(root, &keystroke.text)
    }

    fn jump<M>(&mut self, root: &Node<M>, text: &str) -> bool {
        let mut letters = text.chars();
        let (Some(letter), None) = (letters.next(), letters.next()) else {
            return false;
        };
        let Some(id) = self.node.filter(|_| letter.is_alphanumeric()) else {
            return false;
        };
        let mut path = Vec::new();
        holding(root, id, &mut path);
        let Some(menu) = path.into_iter().rev().find(|node| {
            node.handlers.get().is_some_and(|h| {
                h.arrows
                    && h.access
                        .as_ref()
                        .is_some_and(|access| access.role == Some(Role::Menu))
            })
        }) else {
            return false;
        };
        let mut items = Vec::new();
        named_focusable(menu, &mut items);
        let at = items.iter().position(|(item, _)| *item == id).unwrap_or(0);
        let starts = |name: &str| {
            name.chars()
                .next()
                .is_some_and(|first| first.to_lowercase().eq(letter.to_lowercase()))
        };
        let Some(&(next, _)) = items
            .iter()
            .cycle()
            .skip(at + 1)
            .take(items.len())
            .find(|(_, name)| starts(name))
        else {
            return false;
        };
        self.node = Some(next);
        self.visible = true;
        self.revealing = true;
        self.spaced = None;
        true
    }
}

fn field_key<M>(
    root: &mut Node<M>,
    id: NodeId,
    keystroke: &Keystroke,
    typesetter: &mut Typesetter,
    told: &mut Vec<M>,
) -> ControlFlow<Option<Clip>> {
    let Some((node, _)) = find_mut(root, id, Frame::SURFACE) else {
        return ControlFlow::Continue(());
    };
    let Shown::Entry(field) = &mut node.shown else {
        if let Shown::CodeEditor(editor) = &mut node.shown {
            return match editor.handle_key(keystroke, typesetter, told) {
                crate::code_editor::CodeAction::Passed => ControlFlow::Continue(()),
                crate::code_editor::CodeAction::Handled => ControlFlow::Break(None),
                crate::code_editor::CodeAction::Paste => ControlFlow::Break(Some(Clip::Paste(id))),
                crate::code_editor::CodeAction::Copy(copied) => {
                    ControlFlow::Break(Some(Clip::Copy(copied)))
                }
            };
        }
        if let Shown::Label(text) = &mut node.shown
            && text.label.selectable
        {
            if plain_escape(keystroke) && text.clear_selection() {
                node.sent.subtree_clean = false;
                return ControlFlow::Break(None);
            }
            return match text.key(keystroke) {
                crate::layout::LabelKey::Passed => ControlFlow::Continue(()),
                crate::layout::LabelKey::Changed => {
                    node.sent.subtree_clean = false;
                    ControlFlow::Break(None)
                }
                crate::layout::LabelKey::Copy(copied) => {
                    ControlFlow::Break(Some(Clip::Copy(copied)))
                }
            };
        }
        if let Shown::RichText(rich) = &mut node.shown
            && rich.spec.selectable
        {
            if plain_escape(keystroke) && rich.clear_selection() {
                node.sent.subtree_clean = false;
                return ControlFlow::Break(None);
            }
            return match rich.key(keystroke) {
                crate::layout::LabelKey::Passed => ControlFlow::Continue(()),
                crate::layout::LabelKey::Changed => {
                    node.sent.subtree_clean = false;
                    ControlFlow::Break(None)
                }
                crate::layout::LabelKey::Copy(copied) => {
                    ControlFlow::Break(Some(Clip::Copy(copied)))
                }
            };
        }
        return ControlFlow::Continue(());
    };
    let completing = field.completes();
    let struck = field.key(keystroke, typesetter);
    let completed = completing && !field.completes();
    if completed || matches!(struck, Struck::Changed | Struck::Copy { cut: true, .. }) {
        edited(&node.handlers, &field.text, told);
    }
    let entered = keystroke.pressed
        && matches!(
            keystroke.keysym,
            Keysym::Return | Keysym::KP_Enter | Keysym::ISO_Enter
        );
    ControlFlow::Break(match struck {
        Struck::Passed if entered && node.handlers.get().is_some_and(|h| h.read.is_some()) => {
            told.extend(node.read_field());
            None
        }
        Struck::Passed => return ControlFlow::Continue(()),
        Struck::Handled | Struck::Moved | Struck::Changed => None,
        Struck::Paste => entry_paste(&node.handlers, id, told),
        Struck::Copy { text, .. } => Some(Clip::Copy(text)),
    })
}

pub(super) fn edited<M>(handlers: &HandlerBox<M>, text: &Secret, told: &mut Vec<M>) {
    told.extend(
        handlers
            .get()
            .and_then(|h| h.input.as_ref())
            .map(|edited| edited(text.as_str())),
    );
}

pub(super) fn entry_paste<M>(
    handlers: &HandlerBox<M>,
    id: NodeId,
    told: &mut Vec<M>,
) -> Option<Clip> {
    if let Some(message) = handlers
        .get()
        .and_then(|h| h.paste.as_ref())
        .and_then(|paste| paste())
    {
        told.push(message);
        None
    } else {
        Some(Clip::Paste(id))
    }
}

pub(super) fn step_to(
    at: Option<usize>,
    key: Keysym,
    columns: usize,
    count: usize,
    page: usize,
) -> Option<usize> {
    let last = count.checked_sub(1)?;
    let across = columns > 1;
    let moves = match key {
        Keysym::Left | Keysym::KP_Left | Keysym::Right | Keysym::KP_Right => across,
        Keysym::Up
        | Keysym::KP_Up
        | Keysym::Down
        | Keysym::KP_Down
        | Keysym::Home
        | Keysym::KP_Home
        | Keysym::End
        | Keysym::KP_End
        | Keysym::Page_Up
        | Keysym::KP_Page_Up
        | Keysym::Page_Down
        | Keysym::KP_Page_Down => true,
        _ => false,
    };
    if !moves {
        return None;
    }
    let Some(at) = at.map(|at| at.min(last)) else {
        return Some(if matches!(key, Keysym::End | Keysym::KP_End) {
            last
        } else {
            0
        });
    };
    let step = columns.saturating_mul(page);
    Some(match key {
        Keysym::Left | Keysym::KP_Left => at.saturating_sub(1),
        Keysym::Right | Keysym::KP_Right => at.saturating_add(1).min(last),
        Keysym::Up | Keysym::KP_Up if at >= columns => at - columns,
        Keysym::Down | Keysym::KP_Down if at.saturating_add(columns) <= last => at + columns,
        // From the row above the last, short of a cell below, to the last.
        Keysym::Down | Keysym::KP_Down if at / columns < last / columns => last,
        Keysym::Home | Keysym::KP_Home => 0,
        Keysym::End | Keysym::KP_End => last,
        Keysym::Page_Up | Keysym::KP_Page_Up => at.saturating_sub(step),
        Keysym::Page_Down | Keysym::KP_Page_Down => at.saturating_add(step).min(last),
        _ => at,
    })
}

fn first_with_arrows<M>(node: &Node<M>) -> Option<&Node<M>> {
    if node.handlers.insensitive() || node.leaving.is_some() {
        return None;
    }
    if node.handlers.arrows() {
        return Some(node);
    }
    node.children
        .iter()
        .filter(|child| node.shown.shows(child))
        .find_map(first_with_arrows)
}

fn said<M: Clone>(node: &Node<M>, keystroke: &Keystroke) -> Option<crate::view::Sink<M>> {
    let handlers = node.handlers.get()?;
    handlers
        .shortcuts
        .iter()
        .find(|(accelerator, _)| crate::accelerator::struck(keystroke, accelerator))
        .map(|(_, message)| crate::view::Sink::Tell(message.clone()))
        .or_else(|| {
            handlers
                .run
                .as_deref()?
                .shortcuts
                .iter()
                .find(|(accelerator, _)| crate::accelerator::struck(keystroke, accelerator))
                .map(|(_, run)| crate::view::Sink::Run(std::rc::Rc::clone(run)))
        })
}

fn topmost_shortcut<M: Clone>(
    node: &Node<M>,
    keystroke: &Keystroke,
) -> Option<crate::view::Sink<M>> {
    if !node.holds.shortcuts || node.handlers.insensitive() || node.leaving.is_some() {
        return None;
    }
    node.children
        .iter()
        .rev()
        .filter(|child| node.shown.shows(child))
        .find_map(|child| topmost_shortcut(child, keystroke))
        .or_else(|| said(node, keystroke))
}

fn opened_by<M>(node: &Node<M>, keystroke: &Keystroke) -> Option<NodeId> {
    if !node.holds.opened_by || node.handlers.insensitive() || node.leaving.is_some() {
        return None;
    }
    node.children
        .iter()
        .rev()
        .filter(|child| node.shown.shows(child))
        .find_map(|child| opened_by(child, keystroke))
        .or_else(|| {
            node.handlers
                .get()?
                .opened_by
                .as_ref()
                .filter(|accelerator| crate::accelerator::struck(keystroke, accelerator))
                .and_then(|_| id_of(node))
        })
}

fn asks_menu(keystroke: &Keystroke) -> bool {
    let held = keystroke.modifiers;
    let menu = keystroke.keysym == Keysym::Menu;
    (menu || keystroke.keysym == Keysym::F10) && !held.control && !held.alt && held.shift != menu
}

fn direct_key_consumed<M>(root: &Node<M>, path: &[&Node<M>], keystroke: &Keystroke) -> bool {
    let fires = |node: &Node<M>| {
        node.handlers
            .get()
            .and_then(|h| h.direct.as_deref())
            .and_then(|d| d.key.as_ref())
            .is_some_and(|f| f(keystroke))
    };
    if path.is_empty() {
        fires(root)
    } else {
        path.iter().rev().any(|node| fires(node))
    }
}

fn key_handler<M>(node: &Node<M>, keystroke: &Keystroke) -> Option<M> {
    node.handlers
        .get()?
        .key
        .as_ref()
        .and_then(|struck| struck(keystroke))
}

fn ancestor_key<M>(root: &Node<M>, focused: Option<NodeId>, keystroke: &Keystroke) -> Option<M> {
    let mut path = Vec::new();
    if let Some(id) = focused {
        holding(root, id, &mut path);
        path.pop();
    }
    if path.is_empty() && focused.is_none() {
        path.push(root);
    }
    path.iter()
        .rev()
        .find_map(|node| key_handler(node, keystroke))
}

fn key_switch_target<M>(
    root: &Node<M>,
    focused: Option<NodeId>,
    keystroke: &Keystroke,
) -> Option<(NodeId, crate::view::Key)> {
    if !keystroke.pressed
        || keystroke.repeat
        || keystroke.modifiers.control
        || keystroke.modifiers.alt
        || keystroke.modifiers.logo
    {
        return None;
    }
    let mut full = Vec::new();
    if let Some(id) = focused {
        holding(root, id, &mut full);
    } else {
        full.push(root);
    }
    full.iter().rev().find_map(|node| {
        let page = node
            .handlers
            .get()?
            .key_switch
            .iter()
            .find(|(sym, _)| *sym == keystroke.keysym)
            .map(|(_, page)| *page)?;
        Some((id_of(node)?, page))
    })
}

fn submenu_open_target<M>(
    root: &Node<M>,
    focused: Option<NodeId>,
    keystroke: &Keystroke,
) -> Option<NodeId> {
    if !keystroke.pressed
        || keystroke.repeat
        || keystroke.keysym != Keysym::Right
        || keystroke.modifiers.control
        || keystroke.modifiers.alt
        || keystroke.modifiers.logo
    {
        return None;
    }
    let id = focused?;
    let (node, _) = find(root, id, Frame::SURFACE)?;
    (node.handlers.opens_popover() && node.has_submenu_popover()).then_some(id)
}

struct FocusedAction<M> {
    pressing: Option<crate::view::Sink<M>>,
    opens: bool,
    keeps: bool,
    switch: Option<crate::view::Key>,
    toggle_reveal: bool,
    toggle_expand: bool,
    field: bool,
}

impl<M: Clone> FocusedAction<M> {
    fn of(node: Option<&Node<M>>) -> Self {
        let pressing = node.and_then(|node| match (&node.shown, node.handlers.get()?) {
            (Shown::Entry(_), handlers) => handlers.submit.clone().map(crate::view::Sink::Tell),
            (_, handlers) => handlers
                .press
                .clone()
                .map(crate::view::Sink::Tell)
                .or_else(|| {
                    handlers
                        .run
                        .as_deref()?
                        .press
                        .clone()
                        .map(crate::view::Sink::Run)
                }),
        });
        Self {
            pressing,
            opens: node.is_some_and(|node| node.handlers.opens_popover()),
            keeps: node.is_some_and(|node| node.handlers.keeps_popover()),
            switch: node.and_then(|node| node.handlers.get()?.switch_page),
            toggle_reveal: node
                .is_some_and(|node| node.handlers.get().is_some_and(|h| h.toggle_reveal)),
            toggle_expand: node
                .is_some_and(|node| node.handlers.get().is_some_and(|h| h.toggle_expand)),
            field: node
                .is_some_and(|node| matches!(node.shown, Shown::Entry(_) | Shown::CodeEditor(_))),
        }
    }

    fn activates(&self) -> bool {
        self.pressing.is_some()
            || self.opens
            || self.switch.is_some()
            || self.toggle_reveal
            || self.toggle_expand
    }
}

fn plain_escape(keystroke: &Keystroke) -> bool {
    keystroke.pressed
        && keystroke.keysym == Keysym::Escape
        && !keystroke.modifiers.control
        && !keystroke.modifiers.alt
        && !keystroke.modifiers.logo
}

fn role_container_spec<M>(node: &Node<M>) -> Option<(Axis, Role)> {
    let role = node.handlers.get()?.access.as_deref()?.role?;
    match role {
        Role::RadioGroup => Some((Axis::Across, Role::RadioButton)),
        Role::TabList => {
            let axis = match &node.shown {
                Shown::Scroll(scroll) if scroll.axis == Axis::Down => Axis::Down,
                _ => Axis::Across,
            };
            Some((axis, Role::Tab))
        }
        _ => None,
    }
}

fn focusable_with_role<M>(node: &Node<M>, target: Role, order: &mut Vec<NodeId>) {
    if node.leaving.is_some() || node.handlers.insensitive() {
        return;
    }
    if node.tab_focusable()
        && node
            .handlers
            .get()
            .and_then(|h| h.access.as_deref())
            .is_some_and(|access| access.role == Some(target))
        && let Some(id) = id_of(node)
    {
        order.push(id);
    }
    for child in node.children.iter().filter(|child| node.shown.shows(child)) {
        focusable_with_role(child, target, order);
    }
}
