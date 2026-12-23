//! Mapping on-screen keyboard actions to `meridian-daemon` key-press sounds.

use meridian_services::audio::{KEY_ACTION, KEY_PRESS};

use crate::layout::Action;

pub fn for_action(action: &Action) -> &'static str {
    match action {
        Action::Text { .. } => KEY_PRESS,
        Action::Space
        | Action::Backspace
        | Action::Enter
        | Action::Shift
        | Action::Modifier(_)
        | Action::Page(_)
        | Action::NextLayout
        | Action::Control(_) => KEY_ACTION,
    }
}

#[cfg(test)]
mod tests;
