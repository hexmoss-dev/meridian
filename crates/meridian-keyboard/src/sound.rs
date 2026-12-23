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
mod tests {
    use meridian_services::audio::{KEY_ACTION, KEY_PRESS};

    use super::for_action;
    use crate::layout::{Action, Control, Modifier, Page};

    #[test]
    fn character_and_action_keys_map_to_distinct_pop_sounds() {
        let letter = Action::Text {
            plain: "a".to_owned(),
            shifted: "A".to_owned(),
        };
        assert_eq!(for_action(&letter), KEY_PRESS);
        for action in [
            Action::Space,
            Action::Backspace,
            Action::Enter,
            Action::Shift,
            Action::Modifier(Modifier::Control),
            Action::Page(Page::Numbers),
            Action::NextLayout,
            Action::Control(Control::Left),
        ] {
            assert_eq!(for_action(&action), KEY_ACTION, "{action:?}");
        }
    }
}
