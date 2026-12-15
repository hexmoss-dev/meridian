//! Words tapped out letter by letter: while one is typed the strip offers
//! the words it may go on to or have been meant as, and space corrects
//! one the words do not know to the likeliest, which the strip shows in
//! bold. Text typed in place of other, a word glided, tapped on the strip
//! or corrected, is put back by Backspace right after, and punctuation
//! right after a word given its space takes the place of the space. The
//! word typed is read from the field's text before the cursor, so none of
//! it is offered where a field does not tell its text, nor in fields for
//! secrets, numbers, addresses or terminals.

use std::sync::Arc;

use meridian_typing::Modifiers;
use meridian_words::{Keys as Letters, Lexicon};

use super::{Keys, Message, strip::Strip};
use crate::seat::Field;

/// What takes the place of the space after a word given one.
const CLOSING: [char; 6] = ['.', ',', '!', '?', ';', ':'];
const OFFERED: usize = 2;

/// Text typed in place of other, which Backspace right after puts back.
pub struct Replaced {
    typed: String,
    was: String,
    spaced: bool,
}

/// Tracks single-in-flight coalescing for off-thread word-strip offers.
#[derive(Debug, Default)]
pub(super) struct OfferQueue {
    generation: u64,
    in_flight: bool,
    pending: bool,
}

impl OfferQueue {
    /// Cancels any pending offer when word assistance is inactive or cleared.
    pub(super) fn clear(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.pending = false;
    }

    /// Requests a new offer; returns `Some(generation)` to dispatch now, or
    /// `None` if coalesced behind an in-flight worker job.
    pub(super) fn request(&mut self) -> Option<u64> {
        self.generation = self.generation.wrapping_add(1);
        if self.in_flight {
            self.pending = true;
            return None;
        }
        self.in_flight = true;
        self.pending = false;
        Some(self.generation)
    }

    /// Completes an in-flight worker job; returns `(is_current, should_redispatch)`.
    pub(super) fn finish(&mut self, generation: u64) -> (bool, bool) {
        self.in_flight = false;
        let current = generation == self.generation;
        let redispatch = std::mem::take(&mut self.pending);
        (current, redispatch)
    }
}

impl Keys {
    pub(super) fn replace(&mut self, deleting: &str, typed: String, was: String, spaced: bool) {
        self.seat.replace_before(deleting, &typed);
        self.took(&typed);
        self.strip = None;
        self.replaced = Some(Replaced { typed, was, spaced });
    }

    pub(super) fn still_replaced(&mut self) -> Option<(String, String)> {
        let replaced = self.replaced.take()?;
        let field = self.seat.field();
        (!field.active || !field.tells_text || field.before.ends_with(&replaced.typed))
            .then_some((replaced.typed, replaced.was))
    }

    pub(super) fn take_back(&mut self) -> bool {
        let Some((typed, was)) = self.still_replaced() else {
            return false;
        };
        self.seat.replace_before(&typed, &was);
        self.took(&was);
        true
    }

    pub(super) fn type_tapped(&mut self, text: &str) {
        let mut characters = text.chars();
        let closing = characters
            .next()
            .is_some_and(|first| CLOSING.contains(&first))
            && characters.next().is_none();
        let spaced = self
            .replaced
            .as_ref()
            .is_some_and(|replaced| replaced.spaced);
        if closing && spaced && self.still_replaced().is_some() {
            self.seat.replace_before(" ", text);
            self.took(text);
        } else {
            self.type_text(text);
        }
    }

    pub(super) fn type_space(&mut self) {
        let corrected = self.strip.as_ref().and_then(Strip::correction);
        match corrected {
            Some(corrected) => {
                let word = self.word.clone();
                self.replace(&word, format!("{corrected} "), format!("{word} "), true);
            }
            None => self.type_text(" "),
        }
    }

    pub(super) fn follow_word(&mut self, field: &Field) {
        let replaced = self.replaced.as_ref().is_some_and(|replaced| {
            !field.active || !field.tells_text || field.before.ends_with(&replaced.typed)
        });
        if replaced {
            return;
        }
        self.replaced = None;
        self.word = if field.active && field.tells_text && field.words {
            word_before(&field.before)
        } else {
            String::new()
        };
        self.offer();
    }

    pub(super) fn offer(&mut self) {
        let completes = self.kept.completes();
        let corrects = self.kept.corrects();
        if self.word.is_empty()
            || !(completes || corrects)
            || self.modifiers_held() != Modifiers::NONE
        {
            self.offers.clear();
            self.strip = None;
            return;
        }
        let Some((words, letters)) = self.words.clone().zip(self.letters()) else {
            self.offers.clear();
            self.strip = None;
            return;
        };
        let Some(generation) = self.offers.request() else {
            return;
        };
        let word = self.word.clone();
        let sender = self.sender.clone();
        meridian_loop::spawn(async move {
            let strip = meridian_loop::off_thread(move || {
                compute_word_strip(&words, &letters, &word, completes, corrects)
            })
            .await
            .ok()
            .flatten();
            sender.send(Message::Offered(generation, strip));
        });
    }

    pub(super) fn take_offered(&mut self, generation: u64, strip: Option<Strip>) -> bool {
        let (current, redispatch) = self.offers.finish(generation);
        let mut changed = false;
        if current && self.strip != strip {
            self.strip = strip;
            changed = true;
        }
        if redispatch {
            let had_strip = self.strip.is_some();
            self.offer();
            changed |= had_strip && self.strip.is_none();
        }
        changed
    }
}

fn compute_word_strip(
    words: &Arc<Lexicon>,
    letters: &Arc<Letters>,
    word: &str,
    completes: bool,
    corrects: bool,
) -> Option<Strip> {
    let corrections = words.corrections(word, letters, OFFERED + 1);
    let correction = corrections
        .first()
        .filter(|likeliest| corrects && words.corrects(word) && **likeliest != word)
        .cloned();
    let mut offered: Vec<String> = correction.iter().cloned().collect();
    if completes {
        let likely = corrections
            .into_iter()
            .chain(words.complete(word, OFFERED + 1));
        for candidate in likely {
            if offered.len() == OFFERED {
                break;
            }
            if candidate.to_lowercase() != word.to_lowercase() && !offered.contains(&candidate) {
                offered.push(candidate);
            }
        }
    } else if correction.is_none() {
        return None;
    }
    Some(Strip::typed(word.to_owned(), offered, correction.is_some()))
}

fn word_before(before: &str) -> String {
    let start = before
        .char_indices()
        .rev()
        .take_while(|&(_, character)| character.is_alphabetic() || character == '\'')
        .last()
        .map_or(before.len(), |(at, _)| at);
    before[start..].trim_start_matches('\'').to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_word_before_the_cursor_is_its_letters_and_apostrophes() {
        assert_eq!(word_before("say hel"), "hel");
        assert_eq!(word_before("it's don't"), "don't");
        assert_eq!(word_before("'quoted"), "quoted");
        assert_eq!(word_before("end. "), "");
        assert_eq!(word_before("слово"), "слово");
        assert_eq!(word_before(""), "");
    }

    #[test]
    fn offer_queue_coalesces_overlapping_requests_and_discards_stale_results() {
        let mut queue = OfferQueue::default();
        let first = queue.request().expect("first request dispatches");
        // Rapid burst while first job is in flight coalesces instead of spawning overlapping jobs.
        assert_eq!(queue.request(), None);
        assert_eq!(queue.request(), None);

        // Completing the first job marks it stale and requests one redispatch for the latest word.
        assert_eq!(queue.finish(first), (false, true));
        let second = queue.request().expect("redispatch launches latest word");
        assert_eq!(queue.finish(second), (true, false));

        // Clearing while in flight discards both the stale result and any queued redispatch.
        let third = queue.request().expect("third request dispatches");
        assert_eq!(queue.request(), None);
        queue.clear();
        assert_eq!(queue.finish(third), (false, false));
    }
}
