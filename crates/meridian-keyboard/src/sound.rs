//! Tactile key-press pops played through meridian-daemon's persistent low-latency stream.

use crate::layout::Action;

const DAEMON: &str = "io.github.meridian_de.Daemon";
const AUDIO_PATH: &str = "/io/github/meridian_de/Audio";
const AUDIO: &str = "io.github.meridian_de.Audio";

pub const PRESS: &str = "keyboard-key-press";
pub const ACTION: &str = "keyboard-key-action";

pub fn for_action(action: &Action) -> &'static str {
    match action {
        Action::Text { .. } => PRESS,
        Action::Space
        | Action::Backspace
        | Action::Enter
        | Action::Shift
        | Action::Modifier(_)
        | Action::Page(_)
        | Action::NextLayout
        | Action::Control(_) => ACTION,
    }
}

pub fn play(name: &'static str, volume: f64) {
    let volume = volume.clamp(0.0, 1.0);
    if volume <= 0.0 {
        return;
    }
    meridian_loop::spawn(async move {
        let asked = async {
            meridian_loop::bus::session()
                .await?
                .call_method(
                    Some(DAEMON),
                    AUDIO_PATH,
                    Some(AUDIO),
                    "PlayKey",
                    &(name, volume),
                )
                .await
        };
        if let Err(error) = asked.await {
            tracing::debug!("{name} not played: {error}");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{Control, Modifier, Page};

    #[test]
    fn character_and_action_keys_map_to_distinct_pop_sounds() {
        let letter = Action::Text {
            plain: "a".to_owned(),
            shifted: "A".to_owned(),
        };
        assert_eq!(for_action(&letter), PRESS);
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
            assert_eq!(for_action(&action), ACTION, "{action:?}");
        }
    }
}
