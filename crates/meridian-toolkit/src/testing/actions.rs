use std::{fmt::Write as _, hash::Hash};

use accesskit::{Action, ActionData, ActionRequest, Node as Described, NodeId as AccessId, TreeId};

use super::Driver;
use crate::{
    access::{self, Asked, Role},
    app::Component,
    tree::Node,
    view::{DragData, DropData, DropEvent, DropPhase, Key, Placed},
};

impl<C: Component + 'static> Driver<C> {
    /// Presses the one view called `name` that can be pressed, as a
    /// button or a switch, and settles.
    ///
    /// # Panics
    ///
    /// No view, or more than one, is called so and can be pressed.
    pub fn press(&mut self, name: &str) {
        self.act("press", name, None, Action::Click, None);
    }

    /// Presses the one view of `role` called `name`, and settles.
    ///
    /// # Panics
    ///
    /// No view of `role`, or more than one, is called so.
    pub fn press_as(&mut self, role: Role, name: &str) {
        self.act("press_as", name, Some(role), Action::Click, None);
    }

    /// Presses the `index`-th (0-based) pressable view called `name`, and
    /// settles.
    ///
    /// # Panics
    ///
    /// Fewer than `index + 1` pressable views are called `name`.
    pub fn press_nth(&mut self, name: &str, index: usize) {
        let (at, target, _) = self.nth("press_nth", name, index, Action::Click);
        self.dispatch_action(at, target, Action::Click, None);
    }

    /// Presses the one pressable view keyed `key` (or inside a subtree keyed
    /// `key`), and settles.
    ///
    /// # Panics
    ///
    /// No pressable view, or more than one, matches `key`.
    pub fn press_key(&mut self, key: impl Hash) {
        let (at, target, _) = self.by_key("press_key", Key::of(key), Action::Click);
        self.dispatch_action(at, target, Action::Click, None);
    }

    /// Carries the files at `uris` from another program over the one view
    /// called `name` and lets go of them there with no keys held, and
    /// settles.
    ///
    /// # Panics
    ///
    /// No view, or more than one, is called `name`, or the target does not
    /// handle or accept the drop.
    pub fn drop_files(&mut self, name: &str, uris: &[&str]) {
        let uris = uris.iter().map(|&uri| uri.to_owned()).collect();
        self.carry(
            "drop_files",
            name,
            &DragData::Files,
            DropData::Files(uris),
            (0.5, 0.5),
        );
    }

    /// Carries `text` from a view of this program's over the one view
    /// called `name` and lets go of it at `within` there, as shares of
    /// its width and height from its top left, as [`Driver::drop_files`]
    /// carries files.
    ///
    /// # Panics
    ///
    /// No view, or more than one, is called `name`, or the target does not
    /// handle or accept the drop.
    pub fn drop_text(&mut self, name: &str, text: &str, within: (f32, f32)) {
        let carried = DragData::Text(Some(text.to_owned()));
        self.carry(
            "drop_text",
            name,
            &carried,
            DropData::Text(text.to_owned()),
            within,
        );
    }

    fn carry(
        &mut self,
        caller: &str,
        name: &str,
        carried: &DragData,
        dropped: DropData,
        within: (f32, f32),
    ) {
        let (at, target, _) = self.only(caller, name, None, None);
        let laid = &self.surfaces[at];
        let view = access::view_of(&laid.root, target)
            .unwrap_or_else(|| panic!("{caller}: view {name:?} is not in the laid-out tree"));
        let (x, y) = (
            view.place.x + view.place.width * within.0,
            view.place.y + view.place.height * within.1,
        );
        let taker = view
            .handlers
            .get()
            .and_then(|h| h.carried.clone())
            .unwrap_or_else(|| {
                panic!(
                    "{caller}: view {name:?} at ({x:.1}, {y:.1}) has no drop handler (attach WidgetInput::on_drop)"
                )
            });
        let action = view.handlers.drop_action().unwrap_or_default();
        let place = Placed {
            x: view.place.x,
            y: view.place.y,
            width: view.place.width,
            height: view.place.height,
        };
        let event = |phase| DropEvent {
            carried: carried.clone(),
            phase,
            action,
            x,
            y,
            place,
        };
        let over = taker(event(DropPhase::Over)).unwrap_or_else(|| {
            panic!("{caller}: view {name:?} at ({x:.1}, {y:.1}) rejected the drop on hover")
        });
        let dropped = taker(event(DropPhase::Dropped(dropped)));
        self.inbox
            .borrow_mut()
            .extend([Some(over), dropped].into_iter().flatten());
        self.settle();
    }

    /// Gives the one field called `name` the text `text` in place of what
    /// it holds, as typing it does, and settles. A field is called by its
    /// row's title, else by what it asks for while empty.
    ///
    /// # Panics
    ///
    /// No field, or more than one, is called so.
    pub fn type_into(&mut self, name: &str, text: &str) {
        let data = ActionData::Value(text.into());
        self.act("type_into", name, None, Action::SetValue, Some(data));
    }

    /// Sets the text of the `index`-th (0-based) field called `name`, and
    /// settles.
    ///
    /// # Panics
    ///
    /// Fewer than `index + 1` fields are called `name`.
    pub fn type_into_nth(&mut self, name: &str, index: usize, text: &str) {
        let (at, target, _) = self.nth("type_into_nth", name, index, Action::SetValue);
        let data = ActionData::Value(text.into());
        self.dispatch_action(at, target, Action::SetValue, Some(data));
    }

    /// Sets the text of the one field keyed `key` (or inside a subtree keyed
    /// `key`), and settles.
    ///
    /// # Panics
    ///
    /// No field, or more than one, matches `key`.
    pub fn type_into_key(&mut self, key: impl Hash, text: &str) {
        let (at, target, _) = self.by_key("type_into_key", Key::of(key), Action::SetValue);
        let data = ActionData::Value(text.into());
        self.dispatch_action(at, target, Action::SetValue, Some(data));
    }

    /// Sets the numeric value of a slider or spin control called `name`, and
    /// settles.
    ///
    /// # Panics
    ///
    /// No numeric control, or more than one, is called `name`.
    pub fn set_value(&mut self, name: &str, value: f64) {
        let data = ActionData::NumericValue(value);
        self.act("set_value", name, None, Action::SetValue, Some(data));
    }

    /// Increments a slider or spin control called `name` by one step, and
    /// settles.
    ///
    /// # Panics
    ///
    /// No steppable control, or more than one, is called `name`.
    pub fn increment(&mut self, name: &str) {
        self.step_control("increment", name, Action::Increment);
    }

    /// Decrements a slider or spin control called `name` by one step, and
    /// settles.
    ///
    /// # Panics
    ///
    /// No steppable control, or more than one, is called `name`.
    pub fn decrement(&mut self, name: &str) {
        self.step_control("decrement", name, Action::Decrement);
    }

    /// Returns the numeric value reported by the view called `name`, if any.
    ///
    /// # Panics
    ///
    /// No view, or more than one, is called `name`.
    pub fn numeric_value_of(&self, name: &str) -> Option<f64> {
        let (_, _, described) = self.only("numeric_value_of", name, None, None);
        described.numeric_value()
    }

    /// Moves keyboard focus onto the view called `name`, and settles.
    ///
    /// # Panics
    ///
    /// No focusable view, or more than one, is called `name`.
    pub fn focus(&mut self, name: &str) {
        self.act("focus", name, None, Action::Focus, None);
    }

    /// Returns the accessible label (or text value) of the currently focused
    /// view on the active surface, if any.
    pub fn focused(&self) -> Option<String> {
        for laid in &self.surfaces {
            let Some(node_id) = laid.focus.focused() else {
                continue;
            };
            let focus = access::focus_of(Some(node_id), std::iter::empty());
            let update = access::tree(&laid.root, (Role::Window, ""), focus, &[]);
            if update.focus != AccessId(0)
                && let Some((_, described)) =
                    update.nodes.iter().find(|(id, _)| *id == update.focus)
            {
                return described
                    .label()
                    .or_else(|| described.value())
                    .map(str::to_owned);
            }
            for (id, described) in &update.nodes {
                if *id != AccessId(0)
                    && access::view_of(&laid.root, *id).and_then(crate::input::id_of)
                        == Some(node_id)
                {
                    return described
                        .label()
                        .or_else(|| described.value())
                        .map(str::to_owned);
                }
            }
        }
        None
    }

    /// Whether a view shows `text`, or is called it.
    pub fn shows(&self, text: &str) -> bool {
        self.described().any(|(_, _, described)| {
            described.value() == Some(text) || described.label() == Some(text)
        })
    }

    /// The text the views show, in order.
    pub fn texts(&self) -> Vec<String> {
        self.described()
            .filter(|(_, _, described)| described.role() == accesskit::Role::Label)
            .filter_map(|(_, _, described)| described.value().map(str::to_owned))
            .collect()
    }

    /// What the one view called `name` holds or shows: a field's text, a
    /// row's value.
    ///
    /// # Panics
    ///
    /// No view, or more than one, is called so.
    pub fn value_of(&self, name: &str) -> Option<String> {
        let (_, _, described) = self.only("value_of", name, None, None);
        described.value().map(str::to_owned)
    }

    /// The toggled state of the one view called `name`, as a checkbox, switch,
    /// or radio button reports it; none when the view is not toggleable.
    ///
    /// # Panics
    ///
    /// No view, or more than one, is called so.
    pub fn check_state(&self, name: &str) -> Option<crate::CheckState> {
        let (_, _, described) = self.only("check_state", name, None, None);
        described.toggled().map(crate::CheckState::from_accesskit)
    }

    /// Opens the node-owned context menu attached to the view called `name`,
    /// or its nearest enclosing view with one, and lays it out so its items
    /// can be queried and pressed.
    ///
    /// # Panics
    ///
    /// No view, or more than one, is called `name`, or none has a context menu.
    pub fn open_context_menu(&mut self, name: &str) {
        let (at, target, _) = self.only("open_context_menu", name, None, None);
        let Some(id) =
            access::view_of(&self.surfaces[at].root, target).and_then(crate::input::id_of)
        else {
            panic!("open_context_menu: view {name:?} has no canvas id");
        };
        let style = self.style;
        let menu = crate::input::ContextMenuOpen {
            id,
            local: (0.0, 0.0),
            keyed: true,
            touch: None,
            builtin_text: false,
        };
        let opened = crate::density::with_style(&style, || {
            let laid = &mut self.surfaces[at];
            laid.root.open_context_menu(menu)
                || laid.root.open_text_context_menu(
                    crate::input::ContextMenuOpen {
                        builtin_text: true,
                        ..menu
                    },
                    &laid.text_actions,
                    Some(&style),
                )
        });
        assert!(
            opened,
            "open_context_menu: view {name:?} has no context menu"
        );
        self.relayout(at);
    }

    fn described(&self) -> impl Iterator<Item = (usize, AccessId, Described)> + '_ {
        self.surfaces.iter().enumerate().flat_map(|(at, laid)| {
            let focus = access::focus_of(laid.focus.focused(), std::iter::empty());
            let update = access::tree(&laid.root, (Role::Window, ""), focus, &[]);
            update
                .nodes
                .into_iter()
                .map(move |(id, described)| (at, id, described))
        })
    }

    fn matching(
        &self,
        name: &str,
        role: Option<Role>,
        action: Option<Action>,
    ) -> Vec<(usize, AccessId, Described)> {
        let matches_role_action = |described: &Described| {
            role.is_none_or(|role| described.role() == role.kind())
                && action.is_none_or(|action| described.supports_action(action))
        };
        let by_label: Vec<_> = self
            .described()
            .filter(|(_, _, described)| {
                described.label() == Some(name) && matches_role_action(described)
            })
            .collect();
        if !by_label.is_empty() {
            return by_label;
        }
        self.described()
            .filter(|(_, _, described)| {
                described.label().is_none()
                    && described.value() == Some(name)
                    && matches_role_action(described)
            })
            .collect()
    }

    fn step_control(&mut self, caller: &str, name: &str, action: Action) {
        let mut found = self.matching(name, None, Some(action));
        if found.len() == 1 {
            let (at, target, _) = found.remove(0);
            self.dispatch_action(at, target, action, None);
            return;
        }
        if found.is_empty()
            && let Some((at, button)) = self.find_spin_step_button(name, action)
        {
            self.dispatch_action(at, button, Action::Click, None);
            return;
        }
        let (at, target, _) = self.only(caller, name, None, Some(action));
        self.dispatch_action(at, target, action, None);
    }

    fn find_spin_step_button(&self, name: &str, action: Action) -> Option<(usize, AccessId)> {
        let step_label = match action {
            Action::Increment => crate::i18n::tr!("increase"),
            Action::Decrement => crate::i18n::tr!("decrease"),
            _ => return None,
        };
        let groups = self.matching(name, Some(Role::Group), None);
        if groups.len() != 1 {
            return None;
        }
        let (at, group_id, _) = &groups[0];
        let laid = &self.surfaces[*at];
        let focus = access::focus_of(laid.focus.focused(), std::iter::empty());
        let update = access::tree(&laid.root, (Role::Window, ""), focus, &[]);
        let mut stack = vec![*group_id];
        let mut found = None;
        while let Some(id) = stack.pop() {
            let Some((_, described)) = update.nodes.iter().find(|(listed, _)| *listed == id) else {
                continue;
            };
            if described.role() == accesskit::Role::Button
                && described.supports_action(Action::Click)
                && described.label() == Some(step_label.as_str())
            {
                if found.is_some() {
                    return None;
                }
                found = Some((*at, id));
            }
            stack.extend(described.children().iter().copied());
        }
        found
    }

    pub(super) fn only(
        &self,
        caller: &str,
        name: &str,
        role: Option<Role>,
        action: Option<Action>,
    ) -> (usize, AccessId, Described) {
        let mut found = self.matching(name, role, action);
        match found.len() {
            1 => found.remove(0),
            0 => {
                let candidates: Vec<String> = self
                    .described()
                    .filter(|(_, _, described)| {
                        described.label().is_some()
                            || described.value().is_some()
                            || described.numeric_value().is_some()
                    })
                    .map(|(_, _, described)| describe_candidate(&described))
                    .collect();
                let role_note = role.map_or(String::new(), |r| format!(" of role {r:?}"));
                let action_note = action.map_or(String::new(), |a| format!(" supporting {a:?}"));
                panic!(
                    "{caller}: no view called {name:?}{role_note}{action_note}; visible views: {candidates:?}"
                );
            }
            many => {
                let matches: Vec<String> = found
                    .iter()
                    .enumerate()
                    .map(|(idx, (_, _, described))| {
                        format!("[{idx}] {}", describe_candidate(described))
                    })
                    .collect();
                panic!(
                    "{caller}: {many} views called {name:?} (disambiguate with press_as, press_nth, or press_key): {matches:?}"
                );
            }
        }
    }

    fn nth(
        &self,
        caller: &str,
        name: &str,
        index: usize,
        action: Action,
    ) -> (usize, AccessId, Described) {
        let mut found = self.matching(name, None, Some(action));
        if index < found.len() {
            return found.swap_remove(index);
        }
        let matches: Vec<String> = found
            .iter()
            .enumerate()
            .map(|(idx, (_, _, described))| format!("[{idx}] {}", describe_candidate(described)))
            .collect();
        panic!(
            "{caller}: index {index} out of range for {name:?} ({} matching views: {matches:?})",
            found.len()
        );
    }

    fn by_key(&self, caller: &str, key: Key, action: Action) -> (usize, AccessId, Described) {
        let mut found: Vec<_> = self
            .described()
            .filter(|(_, _, described)| described.supports_action(action))
            .filter(|(at, id, _)| {
                access::view_of(&self.surfaces[*at].root, *id).is_some_and(|target| {
                    subtree_has_key(&self.surfaces[*at].root, key, false, target)
                })
            })
            .collect();
        match found.len() {
            1 => found.remove(0),
            0 => panic!("{caller}: no view supporting {action:?} matches key {key:?}"),
            many => {
                let matches: Vec<String> = found
                    .iter()
                    .enumerate()
                    .map(|(idx, (_, _, described))| {
                        format!("[{idx}] {}", describe_candidate(described))
                    })
                    .collect();
                panic!(
                    "{caller}: {many} views supporting {action:?} match key {key:?}: {matches:?}"
                );
            }
        }
    }

    fn act(
        &mut self,
        caller: &str,
        name: &str,
        role: Option<Role>,
        action: Action,
        data: Option<ActionData>,
    ) {
        let (at, target, _) = self.only(caller, name, role, Some(action));
        self.dispatch_action(at, target, action, data);
    }

    fn dispatch_action(
        &mut self,
        at: usize,
        target: AccessId,
        action: Action,
        data: Option<ActionData>,
    ) {
        let request = ActionRequest {
            action,
            target_tree: TreeId::ROOT,
            target_node: target,
            data,
        };
        let style = self.style;
        let laid = &mut self.surfaces[at];
        let mut told = Vec::new();
        match access::act(&mut laid.root, &request) {
            Some(Asked::Told(messages)) => told.extend(messages),
            Some(Asked::Ran) => self.described = false,
            Some(Asked::PickedRan(anchor)) => {
                laid.root.close_popover_at(anchor, &mut told);
                self.described = false;
            }
            Some(Asked::Open(id, pressed)) => {
                told.extend(pressed);
                crate::density::with_style(&style, || {
                    laid.root.open_popover(id, false);
                });
                self.relayout(at);
                self.described = false;
            }
            Some(Asked::Switch(id, page)) => {
                laid.root.switch_stack(id, page);
                self.relayout(at);
            }
            Some(Asked::ToggleReveal(id)) => {
                laid.root.toggle_reveal(id);
                self.relayout(at);
            }
            Some(Asked::ToggleExpand(id)) => {
                laid.root.toggle_expand(id);
                self.relayout(at);
            }
            Some(Asked::Picked(message, anchor)) => {
                told.push(message);
                laid.root.close_popover_at(anchor, &mut told);
                self.described = false;
            }
            Some(Asked::Focus(id)) => {
                laid.focus.focus_on(id);
                laid.focus.tell(&mut laid.root, &mut told);
                laid.focus.mark(&mut laid.root);
            }
            None => {}
        }
        if self.drain_text_actions(at, &mut told) {
            self.relayout(at);
        }
        self.inbox.borrow_mut().extend(told);
        self.settle();
    }
}

fn describe_candidate(described: &Described) -> String {
    let mut out = format!("{:?}", described.role());
    if let Some(label) = described.label() {
        let _ = write!(out, " {label:?}");
    }
    if let Some(value) = described.value() {
        let _ = write!(out, " value={value:?}");
    } else if let Some(num) = described.numeric_value() {
        let _ = write!(out, " value={num}");
    }
    if described.is_disabled() {
        out.push_str(" (disabled)");
    }
    out
}

fn subtree_has_key<M>(node: &Node<M>, key: Key, in_keyed: bool, target: &Node<M>) -> bool {
    let matched = in_keyed || node.key == Some(key);
    if std::ptr::eq(node, target) {
        return matched;
    }
    for child in &node.children {
        if node.shown.shows(child) && subtree_has_key(child, key, matched, target) {
            return true;
        }
    }
    node.popover
        .as_ref()
        .is_some_and(|popover| subtree_has_key(&popover.root, key, matched, target))
}
