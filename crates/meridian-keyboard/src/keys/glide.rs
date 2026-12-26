//! Glides: a finger moving off the letter it came down on traces a word
//! over the letters, typed as it lifts with a space after it, one before
//! it where the text would run on, and a capital where a sentence starts.
//! The words are those of the layout's language, read on another thread
//! as the layout changes. A trail in the accent follows the finger,
//! thinning and fading behind it.

use std::sync::Arc;

use meridian_toolkit::{
    Paint, Segment, Spring, Trace, View, Widget, WidgetMotion, path,
    style::{Style, alpha},
};
use meridian_typing::Modifiers;
use meridian_words::{Keys as Letters, Lexicon, capitalized};

use super::{Grid, Keys, Message, Shift, Shown, look, press::Press, strip::Strip};
use crate::{
    layout::{Action, Page},
    seat::Field,
};

#[derive(Debug, Default)]
pub(super) struct GlideFence {
    generation: u64,
}

impl GlideFence {
    pub(super) fn start(&mut self) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.generation
    }

    pub(super) fn cancel(&mut self) {
        self.generation = self.generation.wrapping_add(1);
    }

    pub(super) fn accepts(
        &self,
        generation: u64,
        shown: Shown,
        page: Page,
        field: &Field,
        restricted: bool,
    ) -> bool {
        generation == self.generation
            && shown == Shown::Keys
            && page == Page::Letters
            && !restricted
            && !field.secret
            && (!field.active || field.words)
    }
}

fn valid_fallback_letter(grid: &Grid, key: Option<usize>) -> Option<usize> {
    key.filter(|&index| {
        grid.keys
            .get(index)
            .and_then(|placed| letter(&placed.key.action))
            .is_some()
    })
}

const GLIDE_FROM: f32 = 0.85;
const TRAIL: f32 = 2.5;
const TRAIL_WIDTH: f32 = 8.0;
const TRAIL_PIECES: usize = 6;
const STRIP: usize = 3;
const OPENING: [char; 11] = ['(', '[', '{', '"', '\'', '«', '„', '“', '‘', '¿', '¡'];

impl Keys {
    pub(super) fn read_words(&mut self) {
        let Some(layout) = self
            .layouts
            .names
            .get(self.layouts.active.max(1) - 1)
            .cloned()
        else {
            return;
        };
        if self.words_of.as_ref() == Some(&layout) {
            return;
        }
        self.words_of = Some(layout.clone());
        self.words = None;
        let sender = self.sender.clone();
        let own = self.kept.own_words();
        meridian_loop::spawn(async move {
            let read = layout.clone();
            let words = meridian_loop::off_thread(move || {
                let mut words = Lexicon::of_layout(&read)?;
                for word in &own {
                    words.add(word);
                }
                Some(words)
            })
            .await
            .ok()
            .flatten();
            if words.is_none() {
                tracing::info!("no words for the layout {layout}: the letters glide no words");
            }
            sender.send(Message::Words(layout, words.map(Arc::new)));
        });
    }

    pub(super) fn take_words(&mut self, layout: &str, words: Option<Arc<Lexicon>>) {
        if self.words_of.as_deref() == Some(layout) {
            self.words = words;
        }
    }

    pub(super) fn glides_from(&self, key: usize, at: (f32, f32), away: f32) -> bool {
        let field = self.seat.field();
        self.grid
            .keys
            .get(key)
            .and_then(|placed| letter(&placed.key.action))
            .is_some()
            && self
                .key_width(key)
                .is_some_and(|width| away > GLIDE_FROM * width)
            && self.key_at(at).is_some_and(|other| {
                other != key
                    && self
                        .grid
                        .keys
                        .get(other)
                        .and_then(|placed| letter(&placed.key.action))
                        .is_some()
            })
            && self.words.is_some()
            && self.modifiers_held() == Modifiers::NONE
            && !self.restricted()
            && !field.secret
            && (!field.active || field.words)
            && self.kept.glides()
    }

    pub(super) fn begin_glide(&mut self, at: (f32, f32)) {
        let Some(press) = self.presses.first_mut() else {
            return;
        };
        press.gliding = true;
        press.done = true;
        press.held = None;
        press.path.push(at);
        if let Some(key) = press.key {
            self.let_go_of_key(key);
        }
    }

    pub(super) fn end_glide(&mut self, press: &Press) {
        let generation = self.glide.start();
        let Some((words, letters)) = self.words.clone().zip(self.letters()) else {
            if let Some(key) = press.key {
                self.type_key(key, 0);
            }
            return;
        };
        let path = press.path.clone();
        let fallback_key = press.key;
        let sender = self.sender.clone();
        meridian_loop::spawn(async move {
            let found = meridian_loop::off_thread(move || words.glide(&path, &letters, STRIP))
                .await
                .unwrap_or_default();
            sender.send(Message::Glided(generation, fallback_key, found));
        });
    }

    pub(super) fn take_glided(
        &mut self,
        generation: u64,
        fallback_key: Option<usize>,
        found: &[String],
    ) -> bool {
        let field = self.seat.field();
        if !self
            .glide
            .accepts(generation, self.shown, self.page, &field, self.restricted())
        {
            return false;
        }
        self.glide.cancel();
        if found.is_empty() {
            if let Some(key) = valid_fallback_letter(&self.grid, fallback_key) {
                self.type_key(key, 0);
                return true;
            }
            return false;
        }
        // In capitals while shift is, with a capital while it is on for a
        // letter, and after a space unless the text before the cursor ends
        // in one or opens there.
        let found: Vec<String> = found
            .iter()
            .map(|word| {
                if self.shift == Shift::Locked {
                    word.to_uppercase()
                } else if self.upper() {
                    capitalized(word)
                } else {
                    word.clone()
                }
            })
            .collect();
        let lead = self
            .last_before()
            .is_some_and(|last| !last.is_whitespace() && !OPENING.contains(&last));
        // Taken back, the word leaves the space put before it, for the next.
        let was = if lead { " " } else { "" };
        self.replace("", spaced(&found[0], lead), was.to_owned(), true);
        self.strip = Some(Strip::after_glide(found, lead));
        true
    }

    fn last_before(&self) -> Option<char> {
        let field = self.seat.field();
        if field.active && field.tells_text {
            field.before.chars().next_back()
        } else {
            self.last_typed
        }
    }

    pub(super) fn letters(&mut self) -> Option<Arc<Letters>> {
        let signature = (
            self.grid.keys.len(),
            self.grid.columns,
            self.grid.rows,
            self.grid.size.0.round() as i32,
            self.grid.size.1.round() as i32,
        );
        if let Some((cached, letters)) = &self.letter_keys
            && *cached == signature
        {
            return Some(Arc::clone(letters));
        }
        let mut letters: Option<Letters> = None;
        for (index, placed) in self.grid.keys.iter().enumerate() {
            let (Some(letter), Some(width), Some((x, y, w, h))) = (
                letter(&placed.key.action),
                self.key_width(index),
                self.key_place(index),
            ) else {
                continue;
            };
            letters
                .get_or_insert_with(|| Letters::new(width))
                .place(letter, (x + w / 2.0, y + h / 2.0));
        }
        let built = letters.map(Arc::new);
        if let Some(built) = &built {
            self.letter_keys = Some((signature, Arc::clone(built)));
        }
        built
    }

    pub(super) fn key_width(&self, index: usize) -> Option<f32> {
        self.key_place(index)
            .map(|(_, _, width, _)| width + 2.0 * look::KEY_MARGIN)
            .filter(|width| width.is_finite() && *width > 0.0)
    }

    pub(super) fn trail(&self, style: &Style) -> Vec<View<Message>> {
        let Some(press) = self.presses.iter().find(|press| press.gliding) else {
            return Vec::new();
        };
        let Some(letter) = press.key.and_then(|key| self.key_width(key)) else {
            return Vec::new();
        };
        if !self.kept.glide_trail() {
            return Vec::new();
        }
        let points = behind(&press.path, TRAIL * letter);
        let last = points.len().saturating_sub(1);
        let (width, height) = self.grid.size;
        if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
            return Vec::new();
        }
        (0..TRAIL_PIECES)
            .filter_map(|piece| {
                let (from, to) = (
                    piece * last / TRAIL_PIECES,
                    (piece + 1) * last / TRAIL_PIECES,
                );
                if to <= from {
                    return None;
                }
                let segments: Vec<_> = (from..=to)
                    .map(|at| {
                        let (x, y) = (points[at].0 / width, points[at].1 / height);
                        if at == from {
                            Segment::Move(x, y)
                        } else {
                            Segment::Line(x, y)
                        }
                    })
                    .collect();
                let share = (piece + 1) as f32 / TRAIL_PIECES as f32;
                let paint = Paint::Color(alpha(style.accent.background, share));
                Some(
                    path(segments, Trace::Line(TRAIL_WIDTH * share, paint))
                        .key(("trail", piece))
                        .animate(Spring::QUICK)
                        .into(),
                )
            })
            .collect()
    }
}

pub(super) fn spaced(word: &str, lead: bool) -> String {
    if lead {
        format!(" {word} ")
    } else {
        format!("{word} ")
    }
}

fn letter(action: &Action) -> Option<char> {
    let Action::Text { plain, .. } = action else {
        return None;
    };
    let mut characters = plain.chars();
    let letter = characters.next().filter(|first| first.is_alphabetic())?;
    characters.next().is_none().then_some(letter)
}

fn behind(path: &[(f32, f32)], length: f32) -> &[(f32, f32)] {
    let mut start = path.len().saturating_sub(1);
    let mut along = 0.0;
    while start > 0 && along < length {
        let (one, other) = (path[start], path[start - 1]);
        along += (one.0 - other.0).hypot(one.1 - other.1);
        start -= 1;
    }
    &path[start..]
}

#[cfg(test)]
mod tests;
