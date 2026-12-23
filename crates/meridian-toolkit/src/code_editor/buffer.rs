//! Line-indexed UTF-8 code document buffer with incremental undo/redo,
//! caret and selection navigation, indentation, and literal search.

mod edit;
mod search;
mod types;

pub(crate) use search::find_literal_ranges;
pub use types::{CodeMatch, CodePos, CodeSelection, LineEnding, SearchOptions};

use std::collections::VecDeque;

use edit::UndoEntry;
use search::is_word_char;

/// Maximum tab stop width accepted by [`CodeBuffer::set_tab_width`].
const MAX_TAB_WIDTH: usize = 16;

#[derive(Debug, Clone)]
struct LineEntry {
    text: String,
    version: u64,
}

/// Line-indexed UTF-8 text buffer designed for interactive code editing.
#[derive(Debug, Clone)]
pub struct CodeBuffer {
    lines: Vec<LineEntry>,
    line_ending: LineEnding,
    cursor: CodePos,
    anchor: CodePos,
    preferred_char_col: Option<usize>,
    version: u64,
    last_single_line_edit: Option<(u64, u64, usize)>,
    next_line_version: u64,
    current_state: u64,
    next_state: u64,
    saved_state: Option<u64>,
    undos: VecDeque<UndoEntry>,
    redos: Vec<UndoEntry>,
    indent_with_spaces: bool,
    tab_width: usize,
    auto_indent: bool,
}

impl Default for CodeBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl From<&str> for CodeBuffer {
    fn from(text: &str) -> Self {
        Self::from_str(text)
    }
}

impl From<String> for CodeBuffer {
    fn from(text: String) -> Self {
        Self::from_str(&text)
    }
}

impl CodeBuffer {
    /// Creates an empty buffer containing a single empty line.
    #[must_use]
    pub fn new() -> Self {
        Self {
            lines: vec![LineEntry {
                text: String::new(),
                version: 1,
            }],
            line_ending: LineEnding::Lf,
            cursor: CodePos::default(),
            anchor: CodePos::default(),
            preferred_char_col: None,
            version: 0,
            last_single_line_edit: None,
            next_line_version: 2,
            current_state: 0,
            next_state: 1,
            saved_state: Some(0),
            undos: VecDeque::new(),
            redos: Vec::new(),
            indent_with_spaces: true,
            tab_width: 4,
            auto_indent: true,
        }
    }

    /// Creates a buffer initialized from `text`, preserving its detected line ending.
    #[expect(
        clippy::should_implement_trait,
        reason = "infallible buffer construction from a string slice"
    )]
    #[must_use]
    pub fn from_str(text: &str) -> Self {
        let mut buffer = Self::new();
        buffer.load_text(text);
        buffer
    }

    /// Replaces the entire buffer as a freshly loaded document, clearing undo
    /// history and marking it unmodified.
    pub fn load_text(&mut self, text: &str) {
        self.line_ending = LineEnding::detect(text);
        self.lines.clear();
        for segment in split_normalized_lines(text) {
            let line_ver = self.alloc_line_version();
            self.lines.push(LineEntry {
                text: segment,
                version: line_ver,
            });
        }
        if self.lines.is_empty() {
            let line_ver = self.alloc_line_version();
            self.lines.push(LineEntry {
                text: String::new(),
                version: line_ver,
            });
        }
        self.cursor = CodePos::default();
        self.anchor = CodePos::default();
        self.preferred_char_col = None;
        self.undos.clear();
        self.redos.clear();
        self.version = self.version.wrapping_add(1);
        self.last_single_line_edit = None;
        self.current_state = self.alloc_state_id();
        self.saved_state = Some(self.current_state);
    }

    /// Exports the full document text joined with [`Self::line_ending`].
    #[must_use]
    pub fn text(&self) -> String {
        let sep = self.line_ending.as_str();
        let total: usize = self
            .lines
            .iter()
            .map(|entry| entry.text.len())
            .sum::<usize>()
            + sep.len() * self.lines.len().saturating_sub(1);
        let mut out = String::with_capacity(total);
        for (idx, entry) in self.lines.iter().enumerate() {
            if idx > 0 {
                out.push_str(sep);
            }
            out.push_str(&entry.text);
        }
        out
    }

    /// Reports whether the buffer contains a single empty line.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.lines.len() == 1 && self.lines[0].text.is_empty()
    }

    /// Number of logical lines (always at least `1`).
    #[must_use]
    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    /// Returns the text of 0-based line `idx` without trailing newline bytes.
    #[must_use]
    pub fn line(&self, idx: usize) -> Option<&str> {
        self.lines.get(idx).map(|entry| entry.text.as_str())
    }

    /// Monotonic revision counter for 0-based line `idx`, incremented whenever
    /// that line's text changes.
    ///
    /// External [`SyntaxHighlighter`](super::SyntaxHighlighter) implementations
    /// can compare line versions to skip re-tokenizing unchanged lines in O(1)
    /// without hashing line text.
    #[must_use]
    pub fn line_version(&self, idx: usize) -> Option<u64> {
        self.lines.get(idx).map(|entry| entry.version)
    }

    /// Active line ending convention used by [`Self::text`].
    #[must_use]
    pub const fn line_ending(&self) -> LineEnding {
        self.line_ending
    }

    /// Sets the line ending convention used when exporting text.
    pub fn set_line_ending(&mut self, ending: LineEnding) {
        if self.line_ending != ending {
            self.line_ending = ending;
            self.version = self.version.wrapping_add(1);
            self.last_single_line_edit = None;
        }
    }

    /// Monotonic revision counter incremented on every content change.
    #[must_use]
    pub const fn version(&self) -> u64 {
        self.version
    }

    pub(crate) fn single_line_edit_from(&self, from_version: u64) -> Option<usize> {
        self.last_single_line_edit
            .filter(|&(from, to, _)| from == from_version && to == self.version)
            .map(|(_, _, line)| line)
    }

    /// Current caret position.
    #[must_use]
    pub const fn cursor(&self) -> CodePos {
        self.cursor
    }

    /// Current selection anchor position.
    #[must_use]
    pub const fn anchor(&self) -> CodePos {
        self.anchor
    }

    /// Current caret position as 1-based `(line, char_column)` for status display.
    #[must_use]
    pub fn cursor_line_col(&self) -> (usize, usize) {
        (self.cursor.line + 1, self.char_col(self.cursor) + 1)
    }

    /// Converts a byte-indexed [`CodePos`] to its 0-based character column on that line.
    #[must_use]
    pub fn char_col(&self, pos: CodePos) -> usize {
        let clamped = self.clamp_pos(pos);
        self.lines[clamped.line].text[..clamped.col].chars().count()
    }

    /// Converts a 0-based `(line, char_col)` into a clamped byte-indexed [`CodePos`].
    #[must_use]
    pub fn pos_from_char_col(&self, line: usize, char_col: usize) -> CodePos {
        let line = line.min(self.lines.len() - 1);
        let text = &self.lines[line].text;
        let col = text
            .char_indices()
            .nth(char_col)
            .map_or(text.len(), |(idx, _)| idx);
        CodePos::new(line, col)
    }

    /// Clamps `pos` to a valid line index and UTF-8 character boundary.
    #[must_use]
    pub fn clamp_pos(&self, pos: CodePos) -> CodePos {
        let line = pos.line.min(self.lines.len() - 1);
        let text = &self.lines[line].text;
        let col = text.floor_char_boundary(pos.col.min(text.len()));
        CodePos::new(line, col)
    }

    /// Maps a byte offset into [`Self::text`] to a clamped [`CodePos`].
    #[must_use]
    pub fn byte_offset_to_pos(&self, byte_offset: usize) -> CodePos {
        let sep_len = self.line_ending.as_str().len();
        let mut cursor = 0_usize;
        for (line_idx, entry) in self.lines.iter().enumerate() {
            let line_end = cursor + entry.text.len();
            if byte_offset <= line_end {
                let col = entry
                    .text
                    .floor_char_boundary(byte_offset.saturating_sub(cursor));
                return CodePos::new(line_idx, col);
            }
            cursor = line_end + sep_len;
        }
        let last = self.lines.len() - 1;
        CodePos::new(last, self.lines[last].text.len())
    }

    /// Maps a [`CodePos`] to its byte offset inside [`Self::text`].
    #[must_use]
    pub fn pos_to_byte_offset(&self, pos: CodePos) -> usize {
        let clamped = self.clamp_pos(pos);
        let sep_len = self.line_ending.as_str().len();
        let prefix: usize = self.lines[..clamped.line]
            .iter()
            .map(|entry| entry.text.len() + sep_len)
            .sum();
        prefix + clamped.col
    }

    /// Returns the active non-empty selection ordered as `(start, end)`.
    #[must_use]
    pub fn selection(&self) -> Option<(CodePos, CodePos)> {
        let sel = CodeSelection::new(self.anchor, self.cursor);
        (!sel.is_empty()).then(|| sel.ordered())
    }

    /// Returns the directed selection (`anchor` and `focus`).
    #[must_use]
    pub const fn code_selection(&self) -> CodeSelection {
        CodeSelection::new(self.anchor, self.cursor)
    }

    /// Returns the currently selected text, or `None` when nothing is selected.
    #[must_use]
    pub fn selected_text(&self) -> Option<String> {
        let (start, end) = self.selection()?;
        Some(self.slice_range(start, end))
    }

    /// Extracts text between `start` and `end`, joined with `\n`.
    #[must_use]
    pub fn slice_range(&self, start: CodePos, end: CodePos) -> String {
        let (a, b) = if start <= end {
            (self.clamp_pos(start), self.clamp_pos(end))
        } else {
            (self.clamp_pos(end), self.clamp_pos(start))
        };
        if a.line == b.line {
            return self.lines[a.line].text[a.col..b.col].to_owned();
        }
        let mut out = String::new();
        out.push_str(&self.lines[a.line].text[a.col..]);
        for line in &self.lines[(a.line + 1)..b.line] {
            out.push('\n');
            out.push_str(&line.text);
        }
        out.push('\n');
        out.push_str(&self.lines[b.line].text[..b.col]);
        out
    }

    /// Whether Tab inserts spaces (`true`) or a literal `\t` (`false`).
    #[must_use]
    pub const fn indent_with_spaces(&self) -> bool {
        self.indent_with_spaces
    }

    /// Configures whether Tab inserts spaces (`true`) or `\t` (`false`).
    pub const fn set_indent_with_spaces(&mut self, spaces: bool) {
        self.indent_with_spaces = spaces;
    }

    /// Configured tab width in spaces (clamped to `1..=16`).
    #[must_use]
    pub const fn tab_width(&self) -> usize {
        self.tab_width
    }

    /// Sets the tab stop width (clamped to `1..=16`).
    pub fn set_tab_width(&mut self, width: usize) {
        self.tab_width = width.clamp(1, MAX_TAB_WIDTH);
    }

    /// Whether Enter preserves leading indentation from the current line.
    #[must_use]
    pub const fn auto_indent(&self) -> bool {
        self.auto_indent
    }

    /// Configures automatic indentation on newline insertion.
    pub const fn set_auto_indent(&mut self, enabled: bool) {
        self.auto_indent = enabled;
    }

    /// Whether an edit can be undone.
    #[must_use]
    pub fn can_undo(&self) -> bool {
        !self.undos.is_empty()
    }

    /// Whether an undone edit can be redone.
    #[must_use]
    pub fn can_redo(&self) -> bool {
        !self.redos.is_empty()
    }

    /// Marks the current buffer state as saved.
    pub const fn mark_saved(&mut self) {
        self.saved_state = Some(self.current_state);
    }

    /// Marks the buffer as modified without altering its text, line endings, or
    /// undo history.
    pub const fn mark_modified(&mut self) {
        self.saved_state = None;
    }

    /// Reports whether the buffer differs from its last saved state.
    #[must_use]
    pub fn is_modified(&self) -> bool {
        self.saved_state != Some(self.current_state)
    }

    /// Places the caret at 0-based `(line, col)` (clamped) and clears selection.
    pub fn set_cursor(&mut self, line: usize, col: usize) {
        let pos = self.clamp_pos(CodePos::new(line, col));
        self.cursor = pos;
        self.anchor = pos;
        self.preferred_char_col = None;
        self.break_coalescing();
    }

    /// Moves the caret to `pos`, extending selection when `extend` is `true`.
    pub fn set_cursor_extending(&mut self, pos: CodePos, extend: bool) {
        let pos = self.clamp_pos(pos);
        self.cursor = pos;
        if !extend {
            self.anchor = pos;
        }
        self.preferred_char_col = None;
        self.break_coalescing();
    }

    /// Sets both selection `anchor` and `focus` (clamped).
    pub fn set_selection(&mut self, anchor: CodePos, focus: CodePos) {
        self.anchor = self.clamp_pos(anchor);
        self.cursor = self.clamp_pos(focus);
        self.preferred_char_col = None;
        self.break_coalescing();
    }

    /// Navigates to 1-based `(line_1based, col_1based)` (character column),
    /// clamping cleanly to document and line bounds.
    pub fn go_to_line(&mut self, line_1based: usize, col_1based: usize) {
        let line = line_1based.saturating_sub(1).min(self.lines.len() - 1);
        let char_col = col_1based.saturating_sub(1);
        let pos = self.pos_from_char_col(line, char_col);
        self.cursor = pos;
        self.anchor = pos;
        self.preferred_char_col = None;
        self.break_coalescing();
    }

    /// Selects the entire document from `(0, 0)` to the end of the last line.
    pub fn select_all(&mut self) {
        let last_line = self.lines.len() - 1;
        let last_col = self.lines[last_line].text.len();
        self.anchor = CodePos::new(0, 0);
        self.cursor = CodePos::new(last_line, last_col);
        self.preferred_char_col = None;
        self.break_coalescing();
    }

    /// Returns the word span `(start, end)` surrounding `pos` on its line.
    #[must_use]
    pub fn word_span_at(&self, pos: CodePos) -> (CodePos, CodePos) {
        let pos = self.clamp_pos(pos);
        let text = &self.lines[pos.line].text;
        let (start, end) = word_bounds_at(text, pos.col);
        (CodePos::new(pos.line, start), CodePos::new(pos.line, end))
    }

    /// Returns the line span `(start, end)` for 0-based `line` (including its
    /// trailing newline when another line follows).
    #[must_use]
    pub fn line_span(&self, line: usize) -> (CodePos, CodePos) {
        let line = line.min(self.lines.len() - 1);
        let start = CodePos::new(line, 0);
        let end = if line + 1 < self.lines.len() {
            CodePos::new(line + 1, 0)
        } else {
            CodePos::new(line, self.lines[line].text.len())
        };
        (start, end)
    }

    /// Selects the word surrounding `pos` on its line.
    pub fn select_word_at(&mut self, pos: CodePos) {
        let (start, end) = self.word_span_at(pos);
        self.anchor = start;
        self.cursor = end;
        self.preferred_char_col = None;
        self.break_coalescing();
    }

    /// Selects the entire 0-based `line` (including its trailing newline when
    /// another line follows).
    pub fn select_line(&mut self, line: usize) {
        let (start, end) = self.line_span(line);
        self.anchor = start;
        self.cursor = end;
        self.preferred_char_col = None;
        self.break_coalescing();
    }

    /// Collapses any active selection to the current caret.
    pub fn clear_selection(&mut self) {
        self.anchor = self.cursor;
    }

    /// Moves the caret one character left (or collapses selection to its start).
    pub fn move_left(&mut self, extend: bool) {
        if !extend && let Some((start, _)) = self.selection() {
            self.set_cursor(start.line, start.col);
            return;
        }
        let next = self.prev_char_pos(self.cursor);
        self.set_cursor_extending(next, extend);
    }

    /// Moves the caret one character right (or collapses selection to its end).
    pub fn move_right(&mut self, extend: bool) {
        if !extend && let Some((_, end)) = self.selection() {
            self.set_cursor(end.line, end.col);
            return;
        }
        let next = self.next_char_pos(self.cursor);
        self.set_cursor_extending(next, extend);
    }

    /// Moves the caret to the previous word boundary.
    pub fn move_word_left(&mut self, extend: bool) {
        let next = self.prev_word_pos(self.cursor);
        self.set_cursor_extending(next, extend);
    }

    /// Moves the caret to the next word boundary.
    pub fn move_word_right(&mut self, extend: bool) {
        let next = self.next_word_pos(self.cursor);
        self.set_cursor_extending(next, extend);
    }

    /// Moves the caret up one logical line, preserving preferred character column.
    pub fn move_up(&mut self, extend: bool) {
        self.move_vertical(-1, extend);
    }

    /// Moves the caret down one logical line, preserving preferred character column.
    pub fn move_down(&mut self, extend: bool) {
        self.move_vertical(1, extend);
    }

    /// Moves the caret vertically by `delta_lines` logical lines.
    pub fn move_page(&mut self, delta_lines: isize, extend: bool) {
        self.move_vertical(delta_lines, extend);
    }

    /// Moves the caret to the start of the current logical line.
    pub fn move_line_start(&mut self, extend: bool) {
        self.set_cursor_extending(CodePos::new(self.cursor.line, 0), extend);
    }

    /// Moves the caret to the end of the current logical line.
    pub fn move_line_end(&mut self, extend: bool) {
        let end_col = self.lines[self.cursor.line].text.len();
        self.set_cursor_extending(CodePos::new(self.cursor.line, end_col), extend);
    }

    /// Moves the caret to `(0, 0)`.
    pub fn move_doc_start(&mut self, extend: bool) {
        self.set_cursor_extending(CodePos::new(0, 0), extend);
    }

    /// Moves the caret to the end of the last line.
    pub fn move_doc_end(&mut self, extend: bool) {
        let last = self.lines.len() - 1;
        let end_col = self.lines[last].text.len();
        self.set_cursor_extending(CodePos::new(last, end_col), extend);
    }

    fn alloc_line_version(&mut self) -> u64 {
        let ver = self.next_line_version;
        self.next_line_version = self.next_line_version.wrapping_add(1);
        ver
    }

    fn alloc_state_id(&mut self) -> u64 {
        let id = self.next_state;
        self.next_state = self.next_state.wrapping_add(1);
        id
    }

    fn move_vertical(&mut self, delta_lines: isize, extend: bool) {
        let target_char_col = self
            .preferred_char_col
            .unwrap_or_else(|| self.char_col(self.cursor));
        let last_line = self.lines.len() - 1;
        let next_line = if delta_lines < 0 {
            self.cursor.line.saturating_sub(delta_lines.unsigned_abs())
        } else {
            self.cursor
                .line
                .saturating_add(delta_lines.unsigned_abs())
                .min(last_line)
        };
        let pos = self.pos_from_char_col(next_line, target_char_col);
        self.cursor = pos;
        if !extend {
            self.anchor = pos;
        }
        self.preferred_char_col = Some(target_char_col);
        self.break_coalescing();
    }

    fn prev_char_pos(&self, pos: CodePos) -> CodePos {
        let pos = self.clamp_pos(pos);
        if pos.col > 0 {
            let prev_col = self.lines[pos.line].text[..pos.col]
                .char_indices()
                .next_back()
                .map_or(0, |(idx, _)| idx);
            CodePos::new(pos.line, prev_col)
        } else if pos.line > 0 {
            let prev_line = pos.line - 1;
            CodePos::new(prev_line, self.lines[prev_line].text.len())
        } else {
            pos
        }
    }

    fn next_char_pos(&self, pos: CodePos) -> CodePos {
        let pos = self.clamp_pos(pos);
        let text = &self.lines[pos.line].text;
        if pos.col < text.len() {
            let step = text[pos.col..].chars().next().map_or(0, char::len_utf8);
            CodePos::new(pos.line, pos.col + step)
        } else if pos.line + 1 < self.lines.len() {
            CodePos::new(pos.line + 1, 0)
        } else {
            pos
        }
    }

    fn prev_word_pos(&self, pos: CodePos) -> CodePos {
        let pos = self.clamp_pos(pos);
        if pos.col == 0 {
            return self.prev_char_pos(pos);
        }
        let before = &self.lines[pos.line].text[..pos.col];
        let mut chars = before.char_indices().rev().peekable();
        while chars.peek().is_some_and(|&(_, ch)| !is_word_char(ch)) {
            chars.next();
        }
        let mut boundary = chars.peek().map_or(0, |&(idx, _)| idx);
        for (idx, ch) in chars {
            if !is_word_char(ch) {
                break;
            }
            boundary = idx;
        }
        CodePos::new(pos.line, boundary)
    }

    fn next_word_pos(&self, pos: CodePos) -> CodePos {
        let pos = self.clamp_pos(pos);
        let text = &self.lines[pos.line].text;
        if pos.col >= text.len() {
            return self.next_char_pos(pos);
        }
        let rest = &text[pos.col..];
        let mut chars = rest.char_indices().peekable();
        while chars.peek().is_some_and(|&(_, ch)| !is_word_char(ch)) {
            chars.next();
        }
        let mut end = text.len();
        for (rel, ch) in chars {
            if !is_word_char(ch) {
                return CodePos::new(pos.line, pos.col + rel);
            }
            end = pos.col + rel + ch.len_utf8();
        }
        CodePos::new(pos.line, end)
    }
}

fn split_normalized_lines(text: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::new();
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            lines.push(std::mem::take(&mut current));
        } else if ch == '\n' {
            lines.push(std::mem::take(&mut current));
        } else {
            current.push(ch);
        }
    }
    lines.push(current);
    lines
}

fn word_bounds_at(line: &str, col: usize) -> (usize, usize) {
    if line.is_empty() {
        return (0, 0);
    }
    let col = line.floor_char_boundary(col.min(line.len()));
    let probe = if col < line.len() {
        col
    } else {
        line.char_indices().next_back().map_or(0, |(idx, _)| idx)
    };
    let Some(pivot) = line[probe..].chars().next() else {
        return (col, col);
    };
    let same_class = |ch: char| {
        if is_word_char(pivot) {
            is_word_char(ch)
        } else if pivot.is_whitespace() {
            ch.is_whitespace()
        } else {
            !is_word_char(ch) && !ch.is_whitespace()
        }
    };
    let start = line[..probe]
        .char_indices()
        .rev()
        .take_while(|&(_, ch)| same_class(ch))
        .last()
        .map_or(probe, |(idx, _)| idx);
    let end = line[probe..]
        .char_indices()
        .take_while(|&(_, ch)| same_class(ch))
        .last()
        .map_or(probe, |(idx, ch)| probe + idx + ch.len_utf8());
    (start, end)
}
