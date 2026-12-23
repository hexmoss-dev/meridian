//! Atomic initial audio/theme snapshot and live `meridian-daemon` D-Bus stream.

use std::rc::Rc;

use futures_util::{StreamExt, future::join4};
use meridian_services::audio::{self, DAEMON, INTERFACE as AUDIO, PATH as AUDIO_PATH};
use meridian_themes::{Theme, folders, sound_themes};
use meridian_toolkit::Sender;

use super::Message;
use crate::{
    bus::{self, Properties},
    window::Message as Shown,
};

/// Atomic initial sound state: daemon ownership, audio properties, and off-thread sound themes.
#[derive(Clone)]
pub struct Initial {
    pub owner: Option<String>,
    pub audio: Properties,
    pub themes: Vec<Theme>,
}

/// Reads initial `(owner, audio, themes)` concurrently, sends one atomic snapshot
/// via `wrap`, and then streams live audio property, owner, and level updates.
pub(crate) fn follow(
    sender: &Sender<Shown>,
    only_if_owned: bool,
    wrap: fn(Message) -> Shown,
    on_skipped: Option<fn() -> Shown>,
) {
    let sender = sender.clone();
    meridian_loop::spawn(async move {
        let bus = match meridian_loop::bus::session().await {
            Ok(bus) => bus,
            Err(error) => {
                tracing::warn!("the sound is not followed: {error}");
                if only_if_owned {
                    if let Some(skipped) = on_skipped {
                        sender.send(skipped());
                    }
                } else {
                    let themes = meridian_loop::off_thread(|| sound_themes(&folders("sounds")))
                        .await
                        .unwrap_or_default();
                    sender.send(wrap(Message::Ready(Rc::new(Initial {
                        owner: None,
                        audio: Properties::new(),
                        themes,
                    }))));
                }
                return;
            }
        };
        if only_if_owned && !bus::name_has_owner(&bus, DAEMON).await {
            if let Some(skipped) = on_skipped {
                sender.send(skipped());
            }
            return;
        }
        let (audio_res, owners_res, said_res, themes_res) = join4(
            meridian_loop::bus::watch_properties(&bus, (DAEMON, AUDIO_PATH, AUDIO), !only_if_owned),
            meridian_loop::bus::owners(&bus, DAEMON),
            meridian_loop::bus::signals_of(&bus, DAEMON),
            meridian_loop::off_thread(|| sound_themes(&folders("sounds"))),
        )
        .await;
        let themes = themes_res.unwrap_or_default();
        let (audio_stream, owners_stream, said_stream) = match (audio_res, owners_res, said_res) {
            (Ok(audio), Ok(owners), Ok(said)) => (audio, owners, said),
            (Err(error), _, _) | (_, Err(error), _) | (_, _, Err(error)) => {
                tracing::warn!("the sound is not followed: {error}");
                sender.send(wrap(Message::Ready(Rc::new(Initial {
                    owner: None,
                    audio: Properties::new(),
                    themes,
                }))));
                return;
            }
        };
        let mut audio_stream = Box::pin(audio_stream);
        let mut owners_stream = Box::pin(owners_stream);
        let (initial_audio, initial_owner) =
            futures_util::future::join(audio_stream.next(), owners_stream.next()).await;
        sender.send(wrap(Message::Ready(Rc::new(Initial {
            owner: initial_owner.flatten(),
            audio: initial_audio.unwrap_or_default(),
            themes,
        }))));

        let audio = audio_stream.map(SoundEvent::Audio);
        let owners = owners_stream.map(SoundEvent::Owner);
        let said = said_stream.map(SoundEvent::Said);
        let told = futures_util::stream::select(futures_util::stream::select(audio, owners), said);
        let mut told = std::pin::pin!(told);
        while let Some(told) = told.next().await {
            let message = match told {
                SoundEvent::Audio(audio) => Message::Audio(audio),
                SoundEvent::Owner(owner) => Message::Owner(owner),
                SoundEvent::Said(signal) => match audio::levels_from_signal(&signal) {
                    Some((output, input)) => Message::Levels(output, input),
                    None => continue,
                },
            };
            sender.send(wrap(message));
        }
    });
}

enum SoundEvent {
    Audio(Properties),
    Owner(Option<String>),
    Said(zbus::Message),
}
