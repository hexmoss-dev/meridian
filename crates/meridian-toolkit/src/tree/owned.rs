//! Toolkit-owned stack switches, password reveal toggles, expanders, and field reads.

use meridian_canvas::NodeId;

use super::{Node, Shown};
use crate::view::Key;

enum StackSearch {
    No,
    Switch,
    Switched,
    Done,
}

fn switch_owned_stack_here<M>(node: &mut Node<M>, page: Key) -> bool {
    let Shown::Stack {
        owned: true, shown, ..
    } = &mut node.shown
    else {
        return false;
    };
    if !node.children.iter().any(|child| child.key == Some(page)) {
        return false;
    }
    *shown = page;
    if let Some(active) = node
        .children
        .iter_mut()
        .find(|child| child.key == Some(page))
    {
        active.arrived();
    }
    node.measured.clear();
    node.laid_in = None;
    node.sent.subtree_clean = false;
    node.sum();
    true
}

fn walk_switch_stack<M>(node: &mut Node<M>, target: NodeId, page: Key) -> StackSearch {
    if crate::input::id_of(node) == Some(target) {
        return if switch_owned_stack_here(node, page) {
            StackSearch::Switched
        } else {
            StackSearch::Switch
        };
    }
    if let Some(popover) = &mut node.popover
        && popover.root.switch_stack(target, page)
    {
        return StackSearch::Done;
    }
    for at in 0..node.children.len() {
        if !node.shown.shows(&node.children[at]) {
            continue;
        }
        match walk_switch_stack(&mut node.children[at], target, page) {
            StackSearch::No => {}
            StackSearch::Switch => {
                return if switch_owned_stack_here(node, page) {
                    StackSearch::Switched
                } else {
                    StackSearch::Switch
                };
            }
            StackSearch::Switched => {
                if let Shown::Scroll(scrolled) = &mut node.shown {
                    scrolled.offset = 0.0;
                    scrolled.overscroll = 0.0;
                    scrolled.cancel_glide();
                }
                node.measured.clear();
                node.laid_in = None;
                node.sent.subtree_clean = false;
                node.sum();
                return StackSearch::Done;
            }
            StackSearch::Done => {
                node.measured.clear();
                node.laid_in = None;
                node.sent.subtree_clean = false;
                node.sum();
                return StackSearch::Done;
            }
        }
    }
    StackSearch::No
}

impl<M> Node<M> {
    pub(crate) fn switch_stack(&mut self, target: NodeId, page: Key) -> bool {
        matches!(
            walk_switch_stack(self, target, page),
            StackSearch::Switched | StackSearch::Done
        )
    }

    pub(crate) fn reset_owned_stacks(&mut self) {
        if let Shown::Stack {
            owned: true, shown, ..
        } = &mut self.shown
            && let Some(first) = self.children.first().and_then(|child| child.key)
            && *shown != first
        {
            *shown = first;
            self.measured.clear();
            self.laid_in = None;
            self.sent.subtree_clean = false;
        }
        let wraps_owned_stack = self
            .children
            .iter()
            .any(|child| matches!(child.shown, Shown::Stack { owned: true, .. }));
        if wraps_owned_stack
            && let Shown::Scroll(scrolled) = &mut self.shown
            && (scrolled.offset != 0.0 || scrolled.overscroll != 0.0)
        {
            scrolled.offset = 0.0;
            scrolled.overscroll = 0.0;
            scrolled.cancel_glide();
            self.sent.subtree_clean = false;
        }
        for child in &mut self.children {
            child.reset_owned_stacks();
            if !child.sent.subtree_clean {
                self.sent.subtree_clean = false;
            }
        }
        self.sent.subtree_undrawn_focusable = self.compute_undrawn_focusable();
    }

    pub(crate) fn toggle_reveal(&mut self, target: NodeId) -> bool {
        enum Found {
            No,
            Toggle,
            Done,
        }
        fn flip_entry<M>(node: &mut Node<M>) -> bool {
            if let Shown::Entry(field) = &mut node.shown
                && field.owned_reveal
            {
                field.revealed = !field.revealed;
                field.retypeset();
                node.sent.drawn_from = None;
                node.sent.subtree_clean = false;
                return true;
            }
            let flipped = node.children.iter_mut().any(flip_entry);
            if flipped {
                node.sent.subtree_clean = false;
            }
            flipped
        }
        fn flip_stack<M>(node: &mut Node<M>) -> bool {
            let mut flipped = false;
            if let Shown::Stack {
                owned: true, shown, ..
            } = &mut node.shown
            {
                *shown = if *shown == Key::of(false) {
                    Key::of(true)
                } else {
                    Key::of(false)
                };
                flipped = true;
            }
            for child in &mut node.children {
                flipped |= flip_stack(child);
            }
            if flipped {
                node.measured.clear();
                node.laid_in = None;
                node.sent.subtree_clean = false;
                node.sum();
            }
            flipped
        }
        fn walk<M>(node: &mut Node<M>, target: NodeId) -> Found {
            if crate::input::id_of(node) == Some(target) {
                flip_stack(node);
                return Found::Toggle;
            }
            if let Some(popover) = &mut node.popover
                && popover.root.toggle_reveal(target)
            {
                return Found::Done;
            }
            for at in 0..node.children.len() {
                match walk(&mut node.children[at], target) {
                    Found::No => {}
                    Found::Toggle => {
                        if node
                            .children
                            .iter_mut()
                            .enumerate()
                            .any(|(i, child)| i != at && flip_entry(child))
                        {
                            node.measured.clear();
                            node.laid_in = None;
                            node.sent.subtree_clean = false;
                            node.sum();
                            return Found::Done;
                        }
                        return Found::Toggle;
                    }
                    Found::Done => {
                        node.measured.clear();
                        node.laid_in = None;
                        node.sent.subtree_clean = false;
                        node.sum();
                        return Found::Done;
                    }
                }
            }
            Found::No
        }
        matches!(walk(self, target), Found::Done)
    }

    pub(crate) fn toggle_expand(&mut self, target: NodeId) -> bool {
        enum Found {
            No,
            Toggle,
            Done,
        }
        fn flip_bool_stacks<M>(node: &mut Node<M>) -> bool {
            let mut flipped = false;
            if let Some(open) = &mut node.owned_open {
                *open = !*open;
                node.sent.drawn_from = None;
                node.sent.subtree_clean = false;
                flipped = true;
            }
            if let Shown::Stack {
                owned: true, shown, ..
            } = &mut node.shown
                && (*shown == Key::of(false) || *shown == Key::of(true))
            {
                *shown = if *shown == Key::of(false) {
                    Key::of(true)
                } else {
                    Key::of(false)
                };
                node.measured.clear();
                node.laid_in = None;
                node.sent.subtree_clean = false;
                node.sum();
                return true;
            }
            for child in &mut node.children {
                // Do not descend into a nested expander row.
                if child.handlers.get().is_some_and(|h| h.toggle_expand) {
                    continue;
                }
                flipped |= flip_bool_stacks(child);
            }
            if flipped {
                node.measured.clear();
                node.laid_in = None;
                node.sent.subtree_clean = false;
                node.sum();
            }
            flipped
        }
        fn walk<M>(node: &mut Node<M>, target: NodeId) -> Found {
            if crate::input::id_of(node) == Some(target) {
                return Found::Toggle;
            }
            if let Some(popover) = &mut node.popover
                && popover.root.toggle_expand(target)
            {
                return Found::Done;
            }
            for child in &mut node.children {
                match walk(child, target) {
                    Found::No => {}
                    Found::Toggle => {
                        let mut flipped = false;
                        for sibling in &mut node.children {
                            flipped |= flip_bool_stacks(sibling);
                        }
                        if flipped {
                            node.measured.clear();
                            node.laid_in = None;
                            node.sent.subtree_clean = false;
                            node.sum();
                            return Found::Done;
                        }
                        return Found::Toggle;
                    }
                    Found::Done => {
                        node.measured.clear();
                        node.laid_in = None;
                        node.sent.subtree_clean = false;
                        node.sum();
                        return Found::Done;
                    }
                }
            }
            Found::No
        }
        matches!(walk(self, target), Found::Done)
    }

    pub(crate) fn expander_open(&self) -> Option<bool> {
        if let Some(open) = self.owned_open {
            return Some(open);
        }
        if let Shown::Stack {
            owned: true, shown, ..
        } = self.shown
        {
            if shown == Key::of(true) {
                return Some(true);
            }
            if shown == Key::of(false) {
                return Some(false);
            }
        }
        self.children.iter().find_map(Self::expander_open)
    }

    pub(crate) fn read_field(&mut self) -> Option<M> {
        let (Shown::Entry(field), Some(read)) = (
            &mut self.shown,
            self.handlers.get().and_then(|h| h.read.as_ref()),
        ) else {
            return None;
        };
        let told = read(field.text.as_str());
        // Told, it keeps what was read until the component describes what
        // came of it, avoiding a one-frame flash of the previous value.
        if told.is_some() {
            field.awaits = true;
        } else {
            field.revert();
        }
        told
    }
}
