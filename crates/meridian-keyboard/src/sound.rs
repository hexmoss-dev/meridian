//! Tactile key-press pops played through meridian-daemon's persistent low-latency stream.

use zbus::message::Flags;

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

fn build_play_key_message(name: &str, volume: f64) -> zbus::Result<zbus::Message> {
    zbus::Message::method_call(AUDIO_PATH, "PlayKey")?
        .destination(DAEMON)?
        .interface(AUDIO)?
        .with_flags(Flags::NoAutoStart)?
        .with_flags(Flags::NoReplyExpected)?
        .build(&(name, volume))
}

pub fn play(name: &'static str, volume: f64) {
    let volume = volume.clamp(0.0, 1.0);
    if volume <= 0.0 {
        return;
    }
    let message = match build_play_key_message(name, volume) {
        Ok(message) => message,
        Err(error) => {
            tracing::debug!("{name} not built: {error}");
            return;
        }
    };
    meridian_loop::spawn(async move {
        let sent = async { meridian_loop::bus::session().await?.send(&message).await };
        if let Err(error) = sent.await {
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

    #[test]
    fn play_key_message_sets_no_reply_and_no_auto_start_flags() {
        let message = build_play_key_message(PRESS, 0.5).expect("method call builds");
        let header = message.header();
        let flags = header.primary().flags();
        assert!(flags.contains(Flags::NoReplyExpected));
        assert!(flags.contains(Flags::NoAutoStart));
        assert_eq!(
            header.member().map(zbus::names::MemberName::as_str),
            Some("PlayKey")
        );
        assert_eq!(
            header.interface().map(zbus::names::InterfaceName::as_str),
            Some("io.github.meridian_de.Audio")
        );
        let body: (String, f64) = message.body().deserialize().expect("body deserializes");
        assert_eq!(body.0, PRESS);
        assert!((body.1 - 0.5).abs() < f64::EPSILON);
    }
}
