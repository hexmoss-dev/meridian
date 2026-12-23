mod editing;
mod grid;
mod menus;
mod shortcuts;
mod traversal;

use super::Focus;
use crate::WidgetInput;
use crate::WidgetLayout;
use crate::tree::Node;
use crate::view::Keystroke;
use crate::view::Keysym;
use crate::view::Modifiers;
use crate::view::View;
use crate::view::empty;
use meridian_text::Typesetter;

#[derive(Debug, Clone, PartialEq)]
enum Told {
    Pressed(u8),
    Typed(String),
    Focused(u8, bool),
    Stepped(usize, bool),
}

fn struck(keysym: Keysym, pressed: bool, shift: bool) -> Keystroke {
    Keystroke {
        keysym,
        plain: keysym,
        text: String::new(),
        modifiers: Modifiers {
            shift,
            ..Modifiers::default()
        },
        pressed,
        repeat: false,
        keycode: 0,
        latin_keysym: None,
    }
}

fn tap(focus: &mut Focus, root: &mut Node<Told>, keysym: Keysym, shift: bool) -> Vec<Told> {
    let mut typesetter = Typesetter::default();
    let mut told = Vec::new();
    focus.key(
        root,
        &struck(keysym, true, shift),
        &mut typesetter,
        &mut told,
    );
    focus.key(
        root,
        &struck(keysym, false, shift),
        &mut typesetter,
        &mut told,
    );
    told
}

fn buttons() -> View<Told> {
    crate::column![
        empty().min_size(10.0, 10.0).on_press(Told::Pressed(0)),
        empty().min_size(10.0, 10.0),
        empty().min_size(10.0, 10.0).on_press(Told::Pressed(1)),
    ]
    .into()
}

fn focused(root: &Node<Told>) -> Vec<bool> {
    root.children
        .iter()
        .map(|child| child.touched.focused)
        .collect()
}
