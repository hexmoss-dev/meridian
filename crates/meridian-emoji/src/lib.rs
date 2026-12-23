//! The emoji there are to pick, as Unicode's emoji list has them: each one
//! fully qualified, in the list's groups, without the tones of skin, and
//! without what no font draws; and the emoji picked last, which the
//! shell's picker and the on-screen keyboard keep alike.

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use meridian_config::{Store, groups::PickedEmoji};
use meridian_locale::tr_noop;

const SKIN_TONES: std::ops::RangeInclusive<u32> = 0x1F3FB..=0x1F3FF;

pub struct Emoji {
    pub text: String,
    /// In lower case.
    pub name: String,
}

pub struct Group {
    pub name: String,
    pub icon: &'static str,
    pub emoji: Vec<Emoji>,
}

/// How many of the emoji picked last are kept.
pub const RECENT: usize = 18;

fn read(drawn: impl Fn(&str) -> bool) -> Vec<Group> {
    groups_of(
        emojis::iter().map(|emoji| (emoji.as_str(), emoji.name(), emoji.group())),
        drawn,
    )
}

/// The groups of the list, with what the session's fonts have for `font`.
pub fn read_drawn_in(font: &meridian_text::Font) -> Vec<Group> {
    let typesetter = std::cell::RefCell::new(meridian_text::Typesetter::default());
    read(|text| typesetter.borrow_mut().draws(text, font))
}

fn groups_of<'a>(
    list: impl IntoIterator<Item = (&'a str, &'a str, emojis::Group)>,
    drawn: impl Fn(&str) -> bool,
) -> Vec<Group> {
    let mut groups: Vec<(emojis::Group, Group)> = emojis::Group::iter()
        .map(|group| {
            let (name, icon) = described(group);
            let described = Group {
                name: name.to_owned(),
                icon,
                emoji: Vec::new(),
            };
            (group, described)
        })
        .collect();
    for (text, name, group) in list {
        let Some((_, group)) = groups.iter_mut().find(|(kind, _)| *kind == group) else {
            continue;
        };
        if shown(text, &drawn) {
            group.emoji.push(Emoji {
                text: text.to_owned(),
                name: name.to_lowercase(),
            });
        }
    }
    groups
        .into_iter()
        .map(|(_, group)| group)
        .filter(|group| !group.emoji.is_empty())
        .collect()
}

fn shown(text: &str, drawn: impl Fn(&str) -> bool) -> bool {
    !text
        .chars()
        .any(|point| SKIN_TONES.contains(&u32::from(point)))
        && drawn(text)
}

fn described(group: emojis::Group) -> (&'static str, &'static str) {
    match group {
        emojis::Group::SmileysAndEmotion => (tr_noop!("smileys-emotion"), "emoji-people-symbolic"),
        emojis::Group::PeopleAndBody => (tr_noop!("people-body"), "emoji-body-symbolic"),
        emojis::Group::AnimalsAndNature => (tr_noop!("animals-nature"), "emoji-nature-symbolic"),
        emojis::Group::FoodAndDrink => (tr_noop!("food-drink"), "emoji-food-symbolic"),
        emojis::Group::TravelAndPlaces => (tr_noop!("travel-places"), "emoji-travel-symbolic"),
        emojis::Group::Activities => (tr_noop!("activities"), "emoji-activities-symbolic"),
        emojis::Group::Objects => (tr_noop!("objects"), "emoji-objects-symbolic"),
        emojis::Group::Flags => (tr_noop!("flags"), "emoji-flags-symbolic"),
        emojis::Group::Symbols => (tr_noop!("symbols"), "emoji-symbols-symbolic"),
    }
}

/// The emoji of `groups` whose name has, at the start of its words, each
/// word of `query`: those named so first, then those whose name starts
/// with it, then the rest, each in the list's order.
pub fn find<'a>(groups: &'a [Group], query: &str) -> Vec<&'a Emoji> {
    let query = query.trim().to_lowercase();
    let wanted: Vec<&str> = query.split_whitespace().collect();
    let mut found: Vec<(u8, &Emoji)> = groups
        .iter()
        .flat_map(|group| &group.emoji)
        .filter(|emoji| {
            let words: Vec<&str> = emoji
                .name
                .split(|letter: char| !letter.is_alphanumeric())
                .collect();
            wanted
                .iter()
                .all(|wanted| words.iter().any(|word| word.starts_with(wanted)))
        })
        .map(|emoji| {
            let rank = if emoji.name == query {
                0
            } else if emoji.name.starts_with(&query) {
                1
            } else {
                2
            };
            (rank, emoji)
        })
        .collect();
    found.sort_by_key(|(rank, _)| *rank);
    found.into_iter().map(|(_, emoji)| emoji).collect()
}

/// The emoji picked last, the latest first.
pub fn recent() -> Vec<String> {
    Store::desktop().get::<PickedEmoji>().recent
}

/// Inserts `text` at the front of `recent` without duplicates, capped at `RECENT`.
pub fn record_recent(recent: &mut Vec<String>, text: &str) {
    recent.retain(|kept| kept != text);
    recent.insert(0, text.to_owned());
    recent.truncate(RECENT);
}

/// Serializes `picked-emoji.toml` writes onto one background thread.
pub struct RecentWriter {
    store: Store,
    writer: Option<meridian_config::Writer>,
    pending: Arc<AtomicUsize>,
}

impl Default for RecentWriter {
    fn default() -> Self {
        Self::new()
    }
}

impl RecentWriter {
    pub fn new() -> Self {
        Self::in_store(Store::desktop())
    }

    pub fn in_store(store: Store) -> Self {
        let writer = meridian_config::Writer::start()
            .inspect_err(|error| tracing::warn!("emoji writer thread did not start: {error}"))
            .ok();
        Self {
            store,
            writer,
            pending: Arc::new(AtomicUsize::new(0)),
        }
    }

    /// Reports whether any queued `picked-emoji.toml` write is still in flight.
    pub fn has_pending(&self) -> bool {
        self.pending.load(Ordering::Acquire) > 0
    }

    /// Keeps `text` first among the emoji picked last, written off the UI thread.
    pub fn keep(&self, text: &str) {
        let text = text.to_owned();
        if let Some(writer) = &self.writer {
            self.pending.fetch_add(1, Ordering::AcqRel);
            let pending = Arc::clone(&self.pending);
            writer.update(
                self.store.clone(),
                move |picked: &mut PickedEmoji| record_recent(&mut picked.recent, &text),
                move |written| {
                    pending.fetch_sub(1, Ordering::AcqRel);
                    if let Err(error) = written {
                        tracing::warn!("cannot keep recent emoji: {error}");
                    }
                },
            );
        } else {
            keep_picked_in(&self.store, &text);
        }
    }
}

fn keep_picked_in(store: &Store, text: &str) {
    let kept = store.update(|picked: &mut PickedEmoji| record_recent(&mut picked.recent, text));
    if let Err(error) = kept {
        tracing::warn!("cannot keep {text} as picked: {error}");
    }
}

#[cfg(test)]
mod tests;
