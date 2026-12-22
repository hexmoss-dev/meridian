//! Text fields: a line of text, or lines of it, edited by keys and the
//! pointer, with its caret and selection; secret ones show dots for their characters unless
//! revealed, are never copied out or told to input methods, and wipe what
//! they held from memory as it goes.

use std::{borrow::Cow, collections::VecDeque, fmt, ops::Range};

use meridian_text::{Editable, Font, Typesetter};
use zeroize::Zeroizing;

use crate::view::{Keystroke, Keysym};

/// Text kept secret, as a password: wiped from memory as it is dropped,
/// and never printed.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Secret(Zeroizing<String>);

impl Secret {
    /// Returns the secret text as a string slice without cloning.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Reports whether the secret text is empty.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn replaced(&self, range: Range<usize>, with: &str) -> Self {
        let mut text = String::with_capacity(self.0.len() - range.len() + with.len());
        text.push_str(&self.0[..range.start]);
        text.push_str(with);
        text.push_str(&self.0[range.end..]);
        Self(Zeroizing::new(text))
    }
}

impl From<String> for Secret {
    fn from(text: String) -> Self {
        Self(Zeroizing::new(text))
    }
}

impl From<&str> for Secret {
    fn from(text: &str) -> Self {
        Self(Zeroizing::new(text.to_owned()))
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Secret(\u{2026})")
    }
}

const UNDOS: usize = 100;

#[derive(Clone)]
struct Before {
    text: Secret,
    anchor: usize,
    caret: usize,
}

/// The room a field takes across at least, a few characters, and as it
/// would, a short phrase; it never grows with its text.
pub(crate) const WIDTH: (f32, f32) = (40.0, 160.0);

const DOT: char = '\u{25CF}';

/// Text-input tells an input method less than this much of a field's text,
/// in bytes.
const SURROUNDING: usize = 4000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Struck {
    Passed,
    Moved,
    Changed,
    Paste,
    Copy { text: String, cut: bool },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Preedit {
    pub(crate) text: Secret,
    pub(crate) caret: Option<Range<usize>>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Composed {
    pub(crate) delete: (usize, usize),
    pub(crate) commit: Option<Secret>,
    pub(crate) preedit: Option<Preedit>,
}

#[derive(Debug, Default)]
pub(crate) struct Marks {
    pub(crate) caret: Option<(f32, f32, f32)>,
    pub(crate) selected: Vec<[f32; 4]>,
    pub(crate) composed: Vec<[f32; 4]>,
}

pub(crate) struct Field {
    pub(crate) text: Secret,
    described: Secret,
    pub(crate) kept: bool,
    pub(crate) awaits: bool,
    pub(crate) secret: bool,
    pub(crate) revealed: bool,
    pub(crate) owned_reveal: bool,
    pub(crate) read_only: bool,
    pub(crate) natural_width: bool,
    pub(crate) placeholder: String,
    pub(crate) digits: bool,
    pub(crate) font: Font,
    pub(crate) color: Option<crate::view::Paint>,
    pub(crate) centred: bool,
    pub(crate) lines: bool,
    pub(crate) submit_on_enter: bool,
    wrap: Option<f32>,
    /// Its text changed since it was last laid out, which can change how
    /// tall its lines are.
    pub(crate) reflowed: bool,
    anchor: usize,
    caret: usize,
    pub(crate) scroll: f32,
    pub(crate) scroll_down: f32,
    column: Option<f32>,
    undos: VecDeque<Before>,
    redos: Vec<Before>,
    typing: bool,
    preedit: Option<Preedit>,
    line: Option<Editable>,
    line_dirty: bool,
    pub(crate) completion: String,
    completing: Option<usize>,
    pub(crate) focus_selects: Option<Range<usize>>,
    pub(crate) line_numbers: bool,
    pub(crate) highlights: Vec<Range<usize>>,
    pub(crate) active_highlight: Option<usize>,
    pub(crate) spans: Vec<crate::view::TextSpan>,
}

impl Field {
    pub(crate) fn new(text: Secret, secret: bool, placeholder: String, font: Font) -> Self {
        let end = text.0.len();
        Self {
            described: text.clone(),
            kept: false,
            awaits: false,
            text,
            secret,
            revealed: false,
            owned_reveal: false,
            read_only: false,
            natural_width: false,
            placeholder,
            digits: false,
            font,
            color: None,
            centred: false,
            lines: false,
            submit_on_enter: false,
            wrap: None,
            reflowed: false,
            anchor: end,
            caret: end,
            scroll: 0.0,
            scroll_down: 0.0,
            column: None,
            undos: VecDeque::new(),
            redos: Vec::new(),
            typing: false,
            preedit: None,
            line: None,
            line_dirty: false,
            completion: String::new(),
            completing: None,
            focus_selects: None,
            line_numbers: false,
            highlights: Vec::new(),
            active_highlight: None,
            spans: Vec::new(),
        }
    }

    pub(crate) fn describe(&mut self, text: Secret, secret: bool, revealed: bool, font: Font) {
        let revealed = if self.owned_reveal {
            self.revealed
        } else {
            revealed
        };
        if secret != self.secret || revealed != self.revealed || font != self.font {
            self.secret = secret;
            self.revealed = revealed;
            self.font = font;
            self.line_dirty = true;
        }
        let typed = match self.completing {
            Some(at) => &self.text.as_str()[..at],
            None => self.text.as_str(),
        };
        let taken = if self.kept {
            text != self.described || std::mem::take(&mut self.awaits)
        } else {
            text.as_str() != typed
        };
        self.described = text;
        if taken {
            self.revert();
        }
        self.complete();
    }

    pub(crate) fn complete(&mut self) {
        if let Some(at) = self.completing
            && self.text.as_str()[at..] != self.completion
        {
            self.strip_completion();
        }
        let end = self.text.0.len();
        if self.completing.is_some()
            || self.completion.is_empty()
            || self.secret
            || self.preedit.is_some()
            || self.text != self.described
            || self.anchor != end
            || self.caret != end
        {
            return;
        }
        self.text = self.text.replaced(end..end, &self.completion);
        self.anchor = end;
        self.caret = self.text.0.len();
        self.completing = Some(end);
        self.line_dirty = true;
        self.reflowed = true;
    }

    fn strip_completion(&mut self) {
        if let Some(at) = self.completing.take() {
            self.text = self.text.replaced(at..self.text.0.len(), "");
            self.anchor = self.anchor.min(at);
            self.caret = self.caret.min(at);
            self.line_dirty = true;
            self.reflowed = true;
        }
    }

    pub(crate) fn completes(&self) -> bool {
        self.completing.is_some()
    }

    pub(crate) fn revert(&mut self) {
        if self.preedit.take().is_some() {
            self.line_dirty = true;
            self.reflowed = true;
        }
        if self.text == self.described {
            return;
        }
        self.undos.clear();
        self.redos.clear();
        self.typing = false;
        self.completing = None;
        self.text = self.described.clone();
        self.anchor = self.text.0.len();
        self.caret = self.anchor;
        self.line_dirty = true;
        self.reflowed = true;
    }

    pub(crate) fn redescribed(&mut self, new: &Self) -> bool {
        self.kept = new.kept;
        self.owned_reveal = new.owned_reveal;
        self.read_only = new.read_only;
        let width_changed = self.natural_width != new.natural_width;
        self.natural_width = new.natural_width;
        self.completion.clone_from(&new.completion);
        self.focus_selects.clone_from(&new.focus_selects);
        // `new` shows its completion already, after the text described.
        self.describe(
            new.described.clone(),
            new.secret,
            new.revealed,
            new.font.clone(),
        );
        self.placeholder.clone_from(&new.placeholder);
        self.digits = new.digits;
        self.color = new.color;
        self.centred = new.centred;
        let gutter_changed = self.line_numbers != new.line_numbers;
        self.line_numbers = new.line_numbers;
        self.highlights.clone_from(&new.highlights);
        self.active_highlight = new.active_highlight;
        let spans_changed = self.spans != new.spans;
        let shape_spans_changed = spans_changed
            && crate::layout::text::style_spans(&self.spans)
                != crate::layout::text::style_spans(&new.spans);
        if spans_changed {
            self.spans.clone_from(&new.spans);
            if shape_spans_changed {
                self.line_dirty = true;
                self.reflowed = true;
            }
        }
        let changed = width_changed
            || gutter_changed
            || shape_spans_changed
            || self.lines != new.lines
            || ((new.lines || new.natural_width) && std::mem::take(&mut self.reflowed));
        self.lines = new.lines;
        self.submit_on_enter = new.submit_on_enter;
        changed
    }

    pub(crate) fn retypeset(&mut self) {
        self.line = None;
    }

    fn dotted(&self) -> bool {
        self.secret && !self.revealed
    }

    pub(crate) fn shown(&self) -> Cow<'_, str> {
        let text = self.text.as_str();
        let part = |part: &str| -> Cow<'_, str> {
            if self.dotted() {
                Cow::Owned(std::iter::repeat_n(DOT, part.chars().count()).collect())
            } else {
                Cow::Owned(part.to_owned())
            }
        };
        match &self.preedit {
            None if !self.dotted() => Cow::Borrowed(text),
            None => part(text),
            Some(preedit) => {
                let (before, after) = text.split_at(self.caret);
                Cow::Owned([part(before), part(preedit.text.as_str()), part(after)].concat())
            }
        }
    }

    pub(crate) fn blank(&self) -> bool {
        self.text.is_empty() && self.preedit.is_none()
    }

    fn shown_len(&self, part: &str) -> usize {
        if self.dotted() {
            part.chars().count() * DOT.len_utf8()
        } else {
            part.len()
        }
    }

    fn composing(&self) -> Option<(usize, usize)> {
        let preedit = self.preedit.as_ref()?;
        Some((
            self.shown_len(&self.text.0[..self.caret]),
            self.shown_len(preedit.text.as_str()),
        ))
    }

    fn to_shown(&self, index: usize) -> usize {
        let composed = self
            .composing()
            .filter(|_| index > self.caret)
            .map_or(0, |(_, length)| length);
        self.shown_len(&self.text.0[..index]) + composed
    }

    fn to_text(&self, mut index: usize) -> usize {
        if let Some((start, length)) = self.composing() {
            if (start..start + length).contains(&index) {
                return self.caret;
            }
            if index >= start + length {
                index -= length;
            }
        }
        if self.dotted() {
            self.text
                .0
                .char_indices()
                .nth(index / DOT.len_utf8())
                .map_or(self.text.0.len(), |(at, _)| at)
        } else {
            index
        }
    }

    fn shown_caret(&self) -> usize {
        match (&self.preedit, self.composing()) {
            (Some(preedit), Some((start, _))) => {
                let text = preedit.text.as_str();
                let at = preedit.caret.as_ref().map_or(text.len(), |caret| caret.end);
                start + self.shown_len(&text[..text.floor_char_boundary(at)])
            }
            _ => self.to_shown(self.caret),
        }
    }

    pub(crate) fn active_spans(&self) -> &[crate::view::TextSpan] {
        if !self.dotted() && self.preedit.is_none() {
            &self.spans
        } else {
            &[]
        }
    }

    pub(crate) fn line(&mut self, typesetter: &mut Typesetter) -> &Editable {
        if self.line.is_none() || self.line_dirty {
            let shown = self.shown().into_owned();
            let wrap = self.wrap.filter(|_| self.lines);
            let styled = crate::layout::text::style_spans(self.active_spans());
            match &mut self.line {
                Some(editable) => {
                    editable.update_styled(typesetter, &shown, &self.font, wrap, &styled);
                }
                None => {
                    self.line =
                        Some(typesetter.editable_in_styled(&shown, &self.font, wrap, &styled));
                }
            }
            self.line_dirty = false;
        }
        self.line.as_ref().expect("just laid out")
    }

    pub(crate) fn selection(&self) -> Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }

    pub(crate) fn marks(&mut self, typesetter: &mut Typesetter) -> Marks {
        let caret = self.shown_caret();
        if let Some((start, length)) = self.composing() {
            let preedit = self.preedit.as_ref().expect("composing");
            let text = preedit.text.as_str();
            let at =
                |index: usize| start + self.shown_len(&text[..text.floor_char_boundary(index)]);
            let chosen = preedit
                .caret
                .as_ref()
                .map(|caret| at(caret.start)..at(caret.end));
            let line = self.line(typesetter);
            return Marks {
                caret: chosen
                    .as_ref()
                    .filter(|chosen| chosen.is_empty())
                    .map(|_| line.caret_place(caret)),
                selected: chosen
                    .filter(|chosen| !chosen.is_empty())
                    .map_or_else(Vec::new, |chosen| line.boxes(chosen)),
                composed: line.boxes(start..start + length),
            };
        }
        let selection = self.selection();
        let range = self.to_shown(selection.start)..self.to_shown(selection.end);
        let read_only = self.read_only;
        let line = self.line(typesetter);
        if range.is_empty() {
            Marks {
                caret: (!read_only).then(|| line.caret_place(caret)),
                ..Marks::default()
            }
        } else {
            Marks {
                selected: line.boxes(range),
                ..Marks::default()
            }
        }
    }

    pub(crate) fn top(&mut self, height: f32, typesetter: &mut Typesetter) -> f32 {
        if self.lines {
            return -self.scroll_down;
        }
        ((height - self.line(typesetter).height()) / 2.0).floor()
    }

    pub(crate) fn caret(&mut self, typesetter: &mut Typesetter) -> (f32, f32, f32) {
        let caret = self.shown_caret();
        self.line(typesetter).caret_place(caret)
    }

    pub(crate) fn caret_at(&mut self, byte: usize, typesetter: &mut Typesetter) -> (f32, f32, f32) {
        let shown = self.to_shown(byte.min(self.text.0.len()));
        self.line(typesetter).caret_place(shown)
    }

    pub(crate) fn wrap_in(&mut self, width: f32) {
        if self.lines && self.wrap != Some(width) {
            self.wrap = Some(width);
            self.line_dirty = true;
        }
    }

    pub(crate) fn gutter_width(&self, typesetter: &mut Typesetter) -> f32 {
        if !(self.line_numbers && self.lines) {
            return 0.0;
        }
        let lines = self.text.as_str().matches('\n').count() + 1;
        let digits = lines.ilog10().max(1) + 1;
        let sample: String = std::iter::repeat_n('8', digits as usize).collect();
        let font = self.font.clone().tabular();
        (typesetter.set(&sample, &font, None).width + 18.0).ceil()
    }

    pub(crate) fn fit_scroll(
        &mut self,
        width: f32,
        height: f32,
        focused: bool,
        typesetter: &mut Typesetter,
    ) {
        if focused {
            self.follow_caret(width, height, typesetter);
            return;
        }
        if self.lines {
            let gutter = self.gutter_width(typesetter);
            self.wrap_in((width - gutter).max(1.0));
            self.scroll = 0.0;
            let max_scroll = (self.line(typesetter).height() - height).max(0.0);
            self.scroll_down = self.scroll_down.clamp(0.0, max_scroll);
            return;
        }
        let centred = self.centred;
        let length = self.line(typesetter).width();
        self.scroll = if centred && length <= width {
            -((width - length) / 2.0).floor()
        } else {
            0.0
        };
    }

    /// Moves the line so that the caret shows in `width`, and so that no
    /// room is left at its end while it is longer than that; a centered one
    /// fitting there into the middle. Lines are broken in `width` and moved
    /// up so that the caret shows in `height`.
    pub(crate) fn follow_caret(&mut self, width: f32, height: f32, typesetter: &mut Typesetter) {
        if self.lines {
            let gutter = self.gutter_width(typesetter);
            self.wrap_in((width - gutter).max(1.0));
            self.scroll = 0.0;
            let (_, top, tall) = self.caret(typesetter);
            let most = (self.line(typesetter).height() - height).max(0.0);
            let mut scroll = self.scroll_down.clamp(0.0, most);
            if top < scroll {
                scroll = top;
            } else if top + tall > scroll + height {
                scroll = (top + tall - height).min(most);
            }
            self.scroll_down = scroll;
            return;
        }
        let caret = self.shown_caret();
        let centred = self.centred;
        let line = self.line(typesetter);
        let (at, length) = (line.caret(caret), line.width());
        if centred && length <= width {
            self.scroll = -((width - length) / 2.0).floor();
            return;
        }
        let most = (length - width).max(0.0);
        let mut scroll = self.scroll.clamp(0.0, most);
        if at < scroll {
            scroll = at;
        } else if at > scroll + width {
            scroll = at - width;
        }
        self.scroll = scroll;
    }

    pub(crate) fn index_at_point(&mut self, x: f32, y: f32, typesetter: &mut Typesetter) -> usize {
        let lines = self.lines;
        let line = self.line(typesetter);
        let shown = if lines {
            line.index_at_point(x, y)
        } else {
            line.index_at(x)
        };
        self.to_text(shown)
    }

    pub(crate) fn point(&mut self, x: f32, y: f32, extend: bool, typesetter: &mut Typesetter) {
        let at = self.index_at_point(x, y, typesetter);
        self.column = None;
        self.caret = at;
        if !extend {
            self.anchor = self.caret;
        }
    }

    pub(crate) fn set_selection(&mut self, anchor: usize, caret: usize) {
        let len = self.text.0.len();
        self.column = None;
        self.anchor = self.text.0.floor_char_boundary(anchor.min(len));
        self.caret = self.text.0.floor_char_boundary(caret.min(len));
    }

    pub(crate) fn word_span_at(
        &mut self,
        x: f32,
        y: f32,
        typesetter: &mut Typesetter,
    ) -> (usize, usize) {
        if self.dotted() {
            return (0, self.text.0.len());
        }
        let at = self.index_at_point(x, y, typesetter);
        crate::layout::text::word_span(self.text.as_str(), at)
    }

    pub(crate) fn line_span_at(
        &mut self,
        x: f32,
        y: f32,
        typesetter: &mut Typesetter,
    ) -> (usize, usize) {
        if self.dotted() || !self.lines {
            return (0, self.text.0.len());
        }
        let at = self.index_at_point(x, y, typesetter);
        crate::layout::text::line_span(self.text.as_str(), at)
    }

    pub(crate) fn select_word(&mut self, typesetter: &mut Typesetter) -> (usize, usize) {
        if self.dotted() {
            self.select_all();
            return (self.anchor, self.caret);
        }
        let caret = self.to_shown(self.caret);
        let word = self.line(typesetter).word_at(caret);
        let span = if word.start < word.end {
            (self.to_text(word.start), self.to_text(word.end))
        } else {
            crate::layout::text::word_span(self.text.as_str(), self.caret)
        };
        self.anchor = span.0;
        self.caret = span.1;
        span
    }

    pub(crate) fn select_line(&mut self) -> (usize, usize) {
        if self.dotted() || !self.lines {
            self.select_all();
            return (self.anchor, self.caret);
        }
        let span = crate::layout::text::line_span(self.text.as_str(), self.caret);
        self.anchor = span.0;
        self.caret = span.1;
        span
    }

    pub(crate) fn selected_text(&self) -> Option<String> {
        let range = self.selection();
        (!self.secret && !range.is_empty()).then(|| self.text.0[range].to_owned())
    }

    pub(crate) fn cut_selection(&mut self) -> Option<String> {
        if self.read_only || self.secret || self.selection().is_empty() {
            return None;
        }
        self.keep();
        match self.copy(true) {
            Struck::Copy { text, cut: true } => Some(text),
            _ => None,
        }
    }

    pub(crate) fn max_scroll_x(&mut self, width: f32, typesetter: &mut Typesetter) -> f32 {
        if self.lines {
            0.0
        } else {
            (self.line(typesetter).width() - width).max(0.0)
        }
    }

    pub(crate) fn max_scroll_y(
        &mut self,
        width: f32,
        height: f32,
        typesetter: &mut Typesetter,
    ) -> f32 {
        if !self.lines {
            return 0.0;
        }
        let gutter = self.gutter_width(typesetter);
        self.wrap_in((width - gutter).max(1.0));
        (self.line(typesetter).height() - height).max(0.0)
    }

    pub(crate) fn select_all(&mut self) {
        self.anchor = 0;
        self.caret = self.text.0.len();
    }

    pub(crate) fn select_focused(&mut self) {
        let text = self.text.as_str();
        match &self.focus_selects {
            Some(range) => {
                let end = text.floor_char_boundary(range.end);
                self.anchor = text.floor_char_boundary(range.start.min(end));
                self.caret = end;
            }
            None => self.select_all(),
        }
    }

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
        if !self.read_only && held.control && !held.alt {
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

    fn keep(&mut self) {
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
            return Struck::Passed;
        };
        let now = self.before();
        self.redos.push(now);
        self.restore(before);
        Struck::Changed
    }

    fn redo(&mut self) -> Struck {
        let Some(after) = self.redos.pop() else {
            return Struck::Passed;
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
        let words = held.control;
        let keysym = crate::accelerator::latin_fallback(keystroke).unwrap_or(keystroke.keysym);
        match keysym {
            Keysym::Return | Keysym::KP_Enter | Keysym::ISO_Enter
                if self.lines
                    && !self.read_only
                    && !held.control
                    && !held.alt
                    && (!self.submit_on_enter || held.shift) =>
            {
                self.insert("\n");
                Struck::Changed
            }
            Keysym::Up | Keysym::KP_Up if self.lines => {
                self.vertical(false, held.shift, typesetter)
            }
            Keysym::Down | Keysym::KP_Down if self.lines => {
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
            Keysym::Delete | Keysym::KP_Delete if held.shift && !self.read_only => self.copy(true),
            Keysym::Delete | Keysym::KP_Delete if !self.read_only => {
                self.delete(true, words, typesetter)
            }
            Keysym::Left | Keysym::KP_Left => self.step(false, words, held.shift, typesetter),
            Keysym::Right | Keysym::KP_Right => self.step(true, words, held.shift, typesetter),
            Keysym::Home | Keysym::KP_Home => self.go(0, held.shift),
            Keysym::End | Keysym::KP_End => self.go(self.text.0.len(), held.shift),
            Keysym::a | Keysym::A if held.control => {
                self.select_all();
                Struck::Moved
            }
            Keysym::v | Keysym::V if held.control && !self.read_only => Struck::Paste,
            Keysym::Insert | Keysym::KP_Insert if held.shift && !self.read_only => Struck::Paste,
            Keysym::c | Keysym::C | Keysym::Insert | Keysym::KP_Insert if held.control => {
                self.copy(false)
            }
            Keysym::x | Keysym::X if held.control && !self.read_only => self.copy(true),
            _ => Struck::Passed,
        }
    }

    fn copy(&mut self, cut: bool) -> Struck {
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
            let caret = self.to_shown(self.caret);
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

    fn go(&mut self, to: usize, extend: bool) -> Struck {
        self.column = None;
        self.caret = to;
        if !extend {
            self.anchor = to;
        }
        Struck::Moved
    }
}

#[cfg(test)]
mod tests;
