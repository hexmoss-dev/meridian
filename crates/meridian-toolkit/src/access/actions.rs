use accesskit::{Action, ActionData, ActionRequest, NodeId as AccessId};
use meridian_canvas::NodeId;

use super::tree::{access_id, expanded_state, modal_framed, popup_space, skipped};
use crate::{
    input::{Frame, id_of},
    tree::{Node, Shown},
    view::Key,
};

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
    let run = handlers
        .run
        .as_deref()
        .and_then(|r| r.press.as_ref())
        .or_else(|| handlers.access.as_deref().and_then(|a| a.activate.as_ref()));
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
        (Action::SetValue, Some(ActionData::NumericValue(number))) => number
            .is_finite()
            .then(|| value.map(|value| (Asked::Told(vec![value.set(*number)]), None)))
            .flatten(),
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
