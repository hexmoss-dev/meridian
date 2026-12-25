mod layout;
mod search;
mod spin;
mod styling;

use crate::tree::Node;
use crate::view::Key;

fn keyed<M>(node: &Node<M>, key: Key) -> Option<&Node<M>> {
    if node.key == Some(key) {
        return Some(node);
    }
    node.children.iter().find_map(|child| keyed(child, key))
}

fn take_popover<M>(view: crate::View<M>) -> Option<crate::View<M>> {
    if let Some(popover) = view.popover {
        return Some(*popover.root);
    }
    if let crate::view::Kind::Overlay(children)
    | crate::view::Kind::Boxed(crate::view::Boxed { children, .. })
    | crate::view::Kind::Form(_, children) = view.kind
    {
        return children.into_iter().find_map(take_popover);
    }
    None
}

fn click_point<M: Clone + 'static>(
    root: &mut Node<M>,
    focus: &mut crate::focus::Focus,
    fingers: &mut crate::input::Fingers,
    typesetter: &mut meridian_text::Typesetter,
    at: (f32, f32),
    told: &mut Vec<M>,
) {
    let now = std::time::Instant::now();
    let down = crate::seat::Input::Down {
        by: crate::Finger::Pointer,
        x: at.0,
        y: at.1,
        keys: crate::Modifiers::default(),
    };
    focus.pressed(root, at, true, false, now, typesetter);
    let mut lifts = Vec::new();
    let _ = fingers.take(root, &down, now, now, told, &mut lifts);
    focus.tell(root, told);
    focus.mark(root);
    let up = crate::seat::Input::Up {
        by: crate::Finger::Pointer,
    };
    focus.let_go();
    let _ = fingers.take(root, &up, now, now, told, &mut lifts);
    focus.tell(root, told);
    focus.mark(root);
}
