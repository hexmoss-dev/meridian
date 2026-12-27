//! Keyboard editing, undo/redo, clipboard, IME composition, and cursor movement.

use meridian_text::Typesetter;
use zeroize::Zeroizing;

use super::{Composed, Field, Secret, Struck};
use crate::view::{Keystroke, Keysym};

pub(super) const UNDOS: usize = 100;

/// Text-input tells an input method less than this much of a field's text,
/// in bytes.
pub(super) const SURROUNDING: usize = 4000;

#[derive(Clone)]
pub(super) struct Before {
    text: Secret,
    anchor: usize,
    caret: usize,
}

impl Field {
    pub(crate) fn key(&mut self, keystroke: &Keystroke, typesetter: &mut Typesetter) -> Struck {
        if !keystroke.pressed {
            return Struck::Passed;
        }
        let held = keystroke.modifiers;
        // Whatever the key does, the completion is the text's from now on.
        let completing = self.completing.take().is_some();
        if completing
            && matches!(keystroke.keysym, Keysym::Tab | Keysym::ISO_Left_Tab)
            && !held.control
            && !held.alt
        {
            return self.go(self.text.0.len(), false);
        }
        let typed = !keystroke.text.is_empty() && !held.control && !held.alt && !held.logo;
        if typed {
            if self.read_only {
                return Struck::Passed;
            }
            // A word and the space after it are undone together.
            let goes_on = self.typing
                && self.selection().is_empty()
                && !keystroke.text.starts_with(char::is_whitespace);
            if !goes_on {
                self.keep();
            }
            self.insert(&keystroke.text);
            self.typing = true;
            return Struck::Changed;
        }
        if !self.read_only && held.control && !held.alt && !held.logo {
            let sym = crate::accelerator::latin_fallback(keystroke).unwrap_or(keystroke.plain);
            match (sym, held.shift) {
                (Keysym::z | Keysym::Z, false) => return self.undo(),
                (Keysym::z | Keysym::Z, true) | (Keysym::y | Keysym::Y, false) => {
                    return self.redo();
                }
                _ => {}
            }
        }
        let before = self.before();
        let struck = self.struck(keystroke, typesetter);
        if matches!(struck, Struck::Changed | Struck::Copy { cut: true, .. }) {
            self.kept(before);
        } else if struck != Struck::Passed {
            self.typing = false;
        }
        struck
    }

    fn before(&self) -> Before {
        Before {
            text: self.text.clone(),
            anchor: self.anchor,
            caret: self.caret,
        }
    }

    pub(super) fn keep(&mut self) {
        let before = self.before();
        self.kept(before);
    }

    fn kept(&mut self, before: Before) {
        self.typing = false;
        if self.secret {
            return;
        }
        self.redos.clear();
        if self.undos.len() == UNDOS {
            self.undos.pop_front();
        }
        self.undos.push_back(before);
    }

    fn undo(&mut self) -> Struck {
        let Some(before) = self.undos.pop_back() else {
            self.typing = false;
            return Struck::Handled;
        };
        let now = self.before();
        self.redos.push(now);
        self.restore(before);
        Struck::Changed
    }

    fn redo(&mut self) -> Struck {
        let Some(after) = self.redos.pop() else {
            self.typing = false;
            return Struck::Handled;
        };
        let now = self.before();
        self.undos.push_back(now);
        self.restore(after);
        Struck::Changed
    }

    fn restore(&mut self, to: Before) {
        self.completing = None;
        self.preedit = None;
        self.text = to.text;
        self.anchor = to.anchor;
        self.caret = to.caret;
        self.typing = false;
        self.column = None;
        self.line_dirty = true;
        self.reflowed = true;
    }

    fn struck(&mut self, keystroke: &Keystroke, typesetter: &mut Typesetter) -> Struck {
        let held = keystroke.modifiers;
        if held.alt || held.logo {
            return Struck::Passed;
        }
        let words = held.control;
        let plain_ctrl = held.control && !held.shift;
        let keysym = crate::accelerator::latin_fallback(keystroke).unwrap_or(keystroke.keysym);
        match keysym {
            Keysym::Return | Keysym::KP_Enter | Keysym::ISO_Enter
                if self.lines
                    && !self.read_only
                    && !held.control
                    && (!self.submit_on_enter || held.shift) =>
            {
                self.insert("\n");
                Struck::Changed
            }
            Keysym::Up | Keysym::KP_Up if self.lines && !held.control => {
                self.vertical(false, held.shift, typesetter)
            }
            Keysym::Down | Keysym::KP_Down if self.lines && !held.control => {
                self.vertical(true, held.shift, typesetter)
            }
            Keysym::Home | Keysym::KP_Home if self.lines && !held.control => {
                let to = self.line_end(false, typesetter);
                self.go(to, held.shift)
            }
            Keysym::End | Keysym::KP_End if self.lines && !held.control => {
                let to = self.line_end(true, typesetter);
                self.go(to, held.shift)
            }
            Keysym::BackSpace if !self.read_only => self.delete(false, words, typesetter),
            Keysym::Delete | Keysym::KP_Delete
                if held.shift && !held.control && !self.read_only =>
            {
                self.copy(true)
            }
            Keysym::Delete | Keysym::KP_Delete if !self.read_only => {
                self.delete(true, words, typesetter)
            }
            Keysym::Left | Keysym::KP_Left => self.step(false, words, held.shift, typesetter),
            Keysym::Right | Keysym::KP_Right => self.step(true, words, held.shift, typesetter),
            Keysym::Home | Keysym::KP_Home => self.go(0, held.shift),
            Keysym::End | Keysym::KP_End => self.go(self.text.0.len(), held.shift),
            Keysym::a | Keysym::A if plain_ctrl => {
                self.select_all();
                Struck::Moved
            }
            Keysym::v | Keysym::V if plain_ctrl && !self.read_only => Struck::Paste,
            Keysym::Insert | Keysym::KP_Insert
                if held.shift && !held.control && !self.read_only =>
            {
                Struck::Paste
            }
            Keysym::c | Keysym::C | Keysym::Insert | Keysym::KP_Insert if plain_ctrl => {
                self.copy(false)
            }
            Keysym::x | Keysym::X if plain_ctrl && !self.read_only => self.copy(true),
            _ => Struck::Passed,
        }
    }

    pub(super) fn copy(&mut self, cut: bool) -> Struck {
        let selection = self.selection();
        if self.secret || selection.is_empty() {
            return Struck::Passed;
        }
        let text = self.text.0[selection].to_owned();
        if cut {
            self.insert("");
        }
        Struck::Copy { text, cut }
    }

    pub(crate) fn paste(&mut self, pasted: &Secret) -> bool {
        if self.read_only {
            return false;
        }
        let lines = self.lines;
        let kept = Secret(Zeroizing::new(
            pasted
                .0
                .chars()
                .filter(|&c| !c.is_control() || (lines && c == '\n'))
                .collect(),
        ));
        if kept.is_empty() && self.selection().is_empty() {
            return false;
        }
        self.keep();
        self.insert(kept.as_str());
        true
    }

    pub(crate) fn compose(&mut self, composed: Composed) -> bool {
        if self.read_only {
            return false;
        }
        let preedit = composed.preedit.filter(|preedit| !preedit.text.is_empty());
        if composed.delete != (0, 0) || composed.commit.is_some() || preedit.is_some() {
            self.strip_completion();
        }
        let clears_selection = preedit.is_some() && !self.selection().is_empty();
        if composed.commit.is_some() || composed.delete != (0, 0) || clears_selection {
            self.keep();
        }
        self.preedit = None;
        self.line_dirty = true;
        self.reflowed = true;
        let mut changed = false;
        let (before, after) = composed.delete;
        if before > 0 || after > 0 {
            let text = self.text.as_str();
            let selection = self.selection();
            let start = text.floor_char_boundary(selection.start.saturating_sub(before));
            let end = text.ceil_char_boundary(selection.end.saturating_add(after));
            changed = start < selection.start || end > selection.end;
            self.text = self
                .text
                .replaced(selection.end..end, "")
                .replaced(start..selection.start, "");
            let moved = selection.start - start;
            self.anchor -= moved;
            self.caret -= moved;
        }
        if let Some(commit) = composed.commit {
            changed |= !commit.is_empty() || !self.selection().is_empty();
            self.insert(commit.as_str());
        }
        if let Some(preedit) = preedit {
            if !self.selection().is_empty() {
                self.insert("");
                changed = true;
            }
            self.preedit = Some(preedit);
        }
        changed
    }

    pub(crate) fn surrounding(&self) -> Option<(String, usize, usize)> {
        if self.secret {
            return None;
        }
        let text = self.text.as_str();
        let start = text.floor_char_boundary(self.caret.saturating_sub(SURROUNDING / 2));
        let end = text.floor_char_boundary(start + SURROUNDING - 1);
        let anchor = self.anchor.clamp(start, end);
        Some((
            text[start..end].to_owned(),
            self.caret - start,
            anchor - start,
        ))
    }

    pub(crate) fn insert(&mut self, text: &str) {
        self.column = None;
        self.completing = None;
        self.preedit = None;
        let selection = self.selection();
        self.text = self.text.replaced(selection.clone(), text);
        self.caret = selection.start + text.len();
        self.anchor = self.caret;
        self.line_dirty = true;
        self.reflowed = true;
    }

    fn delete(&mut self, forward: bool, words: bool, typesetter: &mut Typesetter) -> Struck {
        let mut range = self.selection();
        if range.is_empty() {
            let caret = if forward {
                self.composing()
                    .map_or_else(|| self.to_shown(self.caret), |(at, len)| at + len)
            } else {
                self.to_shown(self.caret)
            };
            let shown = self.shown().into_owned();
            let line = self.line(typesetter);
            let span = match (forward, words) {
                (false, false) => line.before(&shown, caret),
                (false, true) => line.previous_word(caret)..caret,
                (true, false) => line.after(caret),
                (true, true) => caret..line.next_word(caret),
            };
            range = self.to_text(span.start)..self.to_text(span.end);
        }
        if range.is_empty() {
            return Struck::Passed;
        }
        self.anchor = range.start;
        self.caret = range.end;
        self.insert("");
        Struck::Changed
    }

    fn step(
        &mut self,
        right: bool,
        words: bool,
        extend: bool,
        typesetter: &mut Typesetter,
    ) -> Struck {
        let selection = self.selection();
        if !extend && !selection.is_empty() && !words {
            let to = if right {
                selection.end
            } else {
                selection.start
            };
            return self.go(to, false);
        }
        let caret = self.to_shown(self.caret);
        let line = self.line(typesetter);
        let to = match (right, words) {
            (true, false) => line.right(caret),
            (true, true) => line.next_word(caret),
            (false, false) => line.left(caret),
            (false, true) => line.previous_word(caret),
        };
        let to = self.to_text(to);
        self.go(to, extend)
    }

    fn vertical(&mut self, down: bool, extend: bool, typesetter: &mut Typesetter) -> Struck {
        let caret = self.to_shown(self.caret);
        let column = self.column;
        let line = self.line(typesetter);
        let across = column.unwrap_or_else(|| line.caret_place(caret).0);
        let to = line.vertical(caret, across, down);
        let to = match to {
            Some(to) => self.to_text(to),
            None if down => self.text.0.len(),
            None => 0,
        };
        self.go(to, extend);
        self.column = Some(across);
        Struck::Moved
    }

    fn line_end(&mut self, end: bool, typesetter: &mut Typesetter) -> usize {
        let caret = self.to_shown(self.caret);
        let (start, finish) = self.line(typesetter).line_ends(caret);
        self.to_text(if end { finish } else { start })
    }

    pub(super) fn go(&mut self, to: usize, extend: bool) -> Struck {
        self.column = None;
        self.caret = to;
        if !extend {
            self.anchor = to;
        }
        Struck::Moved
    }
}
