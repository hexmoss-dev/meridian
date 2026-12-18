//! Line-indexed UTF-8 code document buffer with incremental undo/redo,
//! caret and selection navigation, indentation, and literal search.

use std::{collections::VecDeque, ops::Range};

/// Maximum grouped undo entries retained per buffer, bounding memory while
/// covering long editing sessions.
const MAX_UNDO_ENTRIES: usize = 512;

/// Maximum tab stop width accepted by [`CodeBuffer::set_tab_width`].
const MAX_TAB_WIDTH: usize = 16;

/// Line ending convention detected from input and preserved when exporting text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum LineEnding {
    /// Unix line feed (`\n`).
    #[default]
    Lf,
    /// Windows carriage return + line feed (`\r\n`).
    CrLf,
}

impl LineEnding {
    /// Returns the line separator string (`"\n"` or `"\r\n"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Lf => "\n",
            Self::CrLf => "\r\n",
        }
    }

    /// Detects the line ending convention from the first newline in `text`.
    #[must_use]
    pub fn detect(text: &str) -> Self {
        match text.find('\n') {
            Some(idx) if idx > 0 && text.as_bytes()[idx - 1] == b'\r' => Self::CrLf,
            _ => Self::Lf,
        }
    }
}

/// Zero-based line index and UTF-8 byte column within that line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Hash)]
pub struct CodePos {
    pub line: usize,
    pub col: usize,
}

impl CodePos {
    /// Creates a position at 0-based `line` and UTF-8 byte column `col`.
    #[must_use]
    pub const fn new(line: usize, col: usize) -> Self {
        Self { line, col }
    }
}

/// Directed selection spanning from `anchor` to `focus` (the active caret).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct CodeSelection {
    pub anchor: CodePos,
    pub focus: CodePos,
}

impl CodeSelection {
    /// Creates a selection from `anchor` to `focus`.
    #[must_use]
    pub const fn new(anchor: CodePos, focus: CodePos) -> Self {
        Self { anchor, focus }
    }

    /// Returns `(start, end)` ordered in document order.
    #[must_use]
    pub fn ordered(self) -> (CodePos, CodePos) {
        if self.anchor <= self.focus {
            (self.anchor, self.focus)
        } else {
            (self.focus, self.anchor)
        }
    }

    /// Reports whether the selection is empty (`anchor == focus`).
    #[must_use]
    pub fn is_empty(self) -> bool {
        self.anchor == self.focus
    }
}

/// A matched range in a [`CodeBuffer`], supporting single-line and multi-line matches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CodeMatch {
    pub start: CodePos,
    pub end: CodePos,
}

impl CodeMatch {
    /// Creates a match range from `start` to `end`.
    #[must_use]
    pub const fn new(start: CodePos, end: CodePos) -> Self {
        Self { start, end }
    }
}

/// Matching options for [`CodeBuffer::find_matches`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct SearchOptions {
    pub case_sensitive: bool,
    pub whole_word: bool,
}

impl SearchOptions {
    /// Default options: case-insensitive substring matching.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            case_sensitive: false,
            whole_word: false,
        }
    }

    /// Sets case sensitivity.
    #[must_use]
    pub const fn case_sensitive(mut self, enabled: bool) -> Self {
        self.case_sensitive = enabled;
        self
    }

    /// Restricts matches to word boundaries on both sides.
    #[must_use]
    pub const fn whole_word(mut self, enabled: bool) -> Self {
        self.whole_word = enabled;
        self
    }
}

#[derive(Debug, Clone)]
struct LineEntry {
    text: String,
    version: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CoalesceKind {
    None,
    Insert,
    DeleteBack,
}

#[derive(Debug, Clone)]
struct EditOp {
    start: CodePos,
    old_end: CodePos,
    new_end: CodePos,
    removed: String,
    inserted: String,
    before_cursor: CodePos,
    before_anchor: CodePos,
    after_cursor: CodePos,
    after_anchor: CodePos,
}

#[derive(Debug, Clone)]
struct UndoEntry {
    ops: Vec<EditOp>,
    coalesce: CoalesceKind,
    before_state: u64,
    after_state: u64,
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

    /// Inserts `text` at the caret (replacing any active selection).
    pub fn insert(&mut self, text: &str) {
        if text.is_empty() && self.selection().is_none() {
            return;
        }
        let normalized = normalize_newlines(text);
        let (start, end) = self.selection().unwrap_or((self.cursor, self.cursor));
        let coalesce = if start == end
            && !normalized.contains('\n')
            && normalized.chars().count() == 1
            && !normalized.starts_with(char::is_whitespace)
        {
            CoalesceKind::Insert
        } else {
            CoalesceKind::None
        };
        self.apply_single_edit(start, end, &normalized, coalesce);
    }

    /// Inserts a newline at the caret, copying leading indentation when
    /// [`Self::auto_indent`] is enabled.
    pub fn insert_newline(&mut self) {
        let (start, end) = self.selection().unwrap_or((self.cursor, self.cursor));
        let prefix = if self.auto_indent {
            let line = &self.lines[start.line].text[..start.col];
            let indent_bytes = line
                .bytes()
                .take_while(|b| *b == b' ' || *b == b'\t')
                .count();
            &line[..indent_bytes]
        } else {
            ""
        };
        let mut inserted = String::with_capacity(1 + prefix.len());
        inserted.push('\n');
        inserted.push_str(prefix);
        self.apply_single_edit(start, end, &inserted, CoalesceKind::None);
    }

    /// Deletes the active selection, or one character before the caret.
    pub fn delete_backward(&mut self) {
        if let Some((start, end)) = self.selection() {
            self.apply_single_edit(start, end, "", CoalesceKind::None);
            return;
        }
        let start = self.prev_char_pos(self.cursor);
        if start == self.cursor {
            return;
        }
        let coalesce = if start.line == self.cursor.line {
            CoalesceKind::DeleteBack
        } else {
            CoalesceKind::None
        };
        self.apply_single_edit(start, self.cursor, "", coalesce);
    }

    /// Deletes the active selection, or one character after the caret.
    pub fn delete_forward(&mut self) {
        if let Some((start, end)) = self.selection() {
            self.apply_single_edit(start, end, "", CoalesceKind::None);
            return;
        }
        let end = self.next_char_pos(self.cursor);
        if end == self.cursor {
            return;
        }
        self.apply_single_edit(self.cursor, end, "", CoalesceKind::None);
    }

    /// Deletes the active selection, or the word before the caret.
    pub fn delete_word_backward(&mut self) {
        if let Some((start, end)) = self.selection() {
            self.apply_single_edit(start, end, "", CoalesceKind::None);
            return;
        }
        let start = self.prev_word_pos(self.cursor);
        if start != self.cursor {
            self.apply_single_edit(start, self.cursor, "", CoalesceKind::None);
        }
    }

    /// Deletes the active selection, or the word after the caret.
    pub fn delete_word_forward(&mut self) {
        if let Some((start, end)) = self.selection() {
            self.apply_single_edit(start, end, "", CoalesceKind::None);
            return;
        }
        let end = self.next_word_pos(self.cursor);
        if end != self.cursor {
            self.apply_single_edit(self.cursor, end, "", CoalesceKind::None);
        }
    }

    /// Cuts the active selection, returning the removed text if non-empty.
    pub fn cut_selection(&mut self) -> Option<String> {
        let (start, end) = self.selection()?;
        let text = self.slice_range(start, end);
        self.apply_single_edit(start, end, "", CoalesceKind::None);
        Some(text)
    }

    /// Indents the caret position or every line covered by a multi-line selection.
    pub fn indent(&mut self) {
        let unit = self.indent_unit();
        let Some((start, end)) = self.selection() else {
            self.apply_single_edit(self.cursor, self.cursor, &unit, CoalesceKind::None);
            return;
        };
        if start.line == end.line {
            self.apply_single_edit(start, end, &unit, CoalesceKind::None);
            return;
        }
        let last_line = if end.col == 0 && end.line > start.line {
            end.line - 1
        } else {
            end.line
        };
        let range_start = CodePos::new(start.line, 0);
        let range_end = CodePos::new(last_line, self.lines[last_line].text.len());
        let mut replacement = String::new();
        for (offset, line) in self.lines[start.line..=last_line].iter().enumerate() {
            if offset > 0 {
                replacement.push('\n');
            }
            replacement.push_str(&unit);
            replacement.push_str(&line.text);
        }
        let shift = unit.len();
        let new_anchor = shift_pos_for_indent(self.anchor, start.line, last_line, shift);
        let new_cursor = shift_pos_for_indent(self.cursor, start.line, last_line, shift);
        self.apply_edit_with_caret(range_start, range_end, &replacement, new_anchor, new_cursor);
    }

    /// Dedents the current line or every line covered by the active selection.
    pub fn dedent(&mut self) {
        let (first_line, last_line) = self.dedent_line_span();
        let mut removed_per_line = Vec::with_capacity(last_line - first_line + 1);
        let mut any_removed = false;
        for line in &self.lines[first_line..=last_line] {
            let count = leading_dedent_bytes(&line.text, self.tab_width);
            any_removed |= count > 0;
            removed_per_line.push(count);
        }
        if !any_removed {
            return;
        }
        let range_start = CodePos::new(first_line, 0);
        let range_end = CodePos::new(last_line, self.lines[last_line].text.len());
        let mut replacement = String::new();
        for (offset, &cut) in removed_per_line.iter().enumerate() {
            if offset > 0 {
                replacement.push('\n');
            }
            replacement.push_str(&self.lines[first_line + offset].text[cut..]);
        }
        let shift_back = |pos: CodePos| {
            if pos.line >= first_line && pos.line <= last_line {
                let cut = removed_per_line[pos.line - first_line];
                CodePos::new(pos.line, pos.col.saturating_sub(cut))
            } else {
                pos
            }
        };
        let new_anchor = shift_back(self.anchor);
        let new_cursor = shift_back(self.cursor);
        self.apply_edit_with_caret(range_start, range_end, &replacement, new_anchor, new_cursor);
    }

    /// Replaces `start..end` with `replacement` as one undoable edit, returning
    /// the end position of the inserted text.
    pub fn replace_range(&mut self, start: CodePos, end: CodePos, replacement: &str) -> CodePos {
        let (a, b) = if start <= end {
            (self.clamp_pos(start), self.clamp_pos(end))
        } else {
            (self.clamp_pos(end), self.clamp_pos(start))
        };
        let normalized = normalize_newlines(replacement);
        self.apply_single_edit(a, b, &normalized, CoalesceKind::None)
    }

    /// Replaces all non-overlapping `matches` with `replacement` in a single
    /// undoable transaction, returning the number of replacements applied.
    pub fn replace_all(&mut self, matches: &[CodeMatch], replacement: &str) -> usize {
        if matches.is_empty() {
            return 0;
        }
        let mut ordered: Vec<(CodePos, CodePos)> = matches
            .iter()
            .map(|hit| {
                if hit.start <= hit.end {
                    (self.clamp_pos(hit.start), self.clamp_pos(hit.end))
                } else {
                    (self.clamp_pos(hit.end), self.clamp_pos(hit.start))
                }
            })
            .collect();
        ordered.sort_by_key(|&(start, end)| (start, end));
        let mut non_overlapping: Vec<(CodePos, CodePos)> = Vec::with_capacity(ordered.len());
        for (start, end) in ordered {
            if non_overlapping
                .last()
                .is_none_or(|&(_, prev_end)| start >= prev_end)
            {
                non_overlapping.push((start, end));
            }
        }
        let normalized = normalize_newlines(replacement);
        let before_state = self.current_state;
        let mut ops = Vec::with_capacity(non_overlapping.len());
        for (start, end) in non_overlapping.into_iter().rev() {
            let before_cursor = self.cursor;
            let before_anchor = self.anchor;
            let removed = self.slice_range(start, end);
            let new_end = self.splice_raw(start, end, &normalized);
            self.cursor = new_end;
            self.anchor = new_end;
            ops.push(EditOp {
                start,
                old_end: end,
                new_end,
                removed,
                inserted: normalized.clone(),
                before_cursor,
                before_anchor,
                after_cursor: new_end,
                after_anchor: new_end,
            });
        }
        let count = ops.len();
        self.push_undo_group(ops, CoalesceKind::None, before_state);
        self.preferred_char_col = None;
        count
    }

    /// Finds all matches for `query` under `options` and replaces them in one
    /// undoable transaction.
    pub fn replace_all_query(
        &mut self,
        query: &str,
        replacement: &str,
        options: SearchOptions,
    ) -> usize {
        let matches = self.find_matches(query, options);
        self.replace_all(&matches, replacement)
    }

    /// Finds all literal occurrences of `query` according to `options`.
    #[must_use]
    pub fn find_matches(&self, query: &str, options: SearchOptions) -> Vec<CodeMatch> {
        if query.is_empty() {
            return Vec::new();
        }
        let normalized = normalize_newlines(query);
        if normalized.contains('\n') {
            return self.find_multiline_matches(&normalized, options);
        }
        let mut matches = Vec::new();
        for (line_idx, entry) in self.lines.iter().enumerate() {
            find_in_line(&entry.text, &normalized, options, line_idx, &mut matches);
        }
        matches
    }

    /// Undoes the most recent edit group, returning `true` if the buffer changed.
    pub fn undo(&mut self) -> bool {
        let Some(entry) = self.undos.pop_back() else {
            return false;
        };
        for op in entry.ops.iter().rev() {
            self.splice_raw(op.start, op.new_end, &op.removed);
            self.cursor = self.clamp_pos(op.before_cursor);
            self.anchor = self.clamp_pos(op.before_anchor);
        }
        self.current_state = entry.before_state;
        self.version = self.version.wrapping_add(1);
        self.last_single_line_edit = None;
        self.preferred_char_col = None;
        self.redos.push(entry);
        true
    }

    /// Reapplies the most recently undone edit group, returning `true` if changed.
    pub fn redo(&mut self) -> bool {
        let Some(entry) = self.redos.pop() else {
            return false;
        };
        for op in &entry.ops {
            self.splice_raw(op.start, op.old_end, &op.inserted);
            self.cursor = self.clamp_pos(op.after_cursor);
            self.anchor = self.clamp_pos(op.after_anchor);
        }
        self.current_state = entry.after_state;
        self.version = self.version.wrapping_add(1);
        self.last_single_line_edit = None;
        self.preferred_char_col = None;
        self.undos.push_back(entry);
        true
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

    fn break_coalescing(&mut self) {
        if let Some(last) = self.undos.back_mut() {
            last.coalesce = CoalesceKind::None;
        }
    }

    fn indent_unit(&self) -> String {
        if self.indent_with_spaces {
            " ".repeat(self.tab_width)
        } else {
            "\t".to_owned()
        }
    }

    fn dedent_line_span(&self) -> (usize, usize) {
        match self.selection() {
            Some((start, end)) if start.line != end.line => {
                let last = if end.col == 0 && end.line > start.line {
                    end.line - 1
                } else {
                    end.line
                };
                (start.line, last)
            }
            _ => (self.cursor.line, self.cursor.line),
        }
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

    fn apply_single_edit(
        &mut self,
        start: CodePos,
        end: CodePos,
        inserted: &str,
        coalesce: CoalesceKind,
    ) -> CodePos {
        let before_cursor = self.cursor;
        let before_anchor = self.anchor;
        let before_state = self.current_state;
        let removed = self.slice_range(start, end);
        let new_end = self.splice_raw(start, end, inserted);
        self.cursor = new_end;
        self.anchor = new_end;
        self.preferred_char_col = None;

        let op = EditOp {
            start,
            old_end: end,
            new_end,
            removed,
            inserted: inserted.to_owned(),
            before_cursor,
            before_anchor,
            after_cursor: new_end,
            after_anchor: new_end,
        };
        if !self.try_coalesce(&op, coalesce) {
            self.push_undo_group(vec![op], coalesce, before_state);
        }
        new_end
    }

    fn apply_edit_with_caret(
        &mut self,
        start: CodePos,
        end: CodePos,
        inserted: &str,
        new_anchor: CodePos,
        new_cursor: CodePos,
    ) {
        let before_cursor = self.cursor;
        let before_anchor = self.anchor;
        let before_state = self.current_state;
        let removed = self.slice_range(start, end);
        let new_end = self.splice_raw(start, end, inserted);
        self.anchor = self.clamp_pos(new_anchor);
        self.cursor = self.clamp_pos(new_cursor);
        self.preferred_char_col = None;
        let op = EditOp {
            start,
            old_end: end,
            new_end,
            removed,
            inserted: inserted.to_owned(),
            before_cursor,
            before_anchor,
            after_cursor: self.cursor,
            after_anchor: self.anchor,
        };
        self.push_undo_group(vec![op], CoalesceKind::None, before_state);
    }

    fn try_coalesce(&mut self, op: &EditOp, kind: CoalesceKind) -> bool {
        if kind == CoalesceKind::None {
            return false;
        }
        let Some(last) = self.undos.back_mut() else {
            return false;
        };
        if last.coalesce != kind || last.ops.len() != 1 {
            return false;
        }
        let prev = &mut last.ops[0];
        match kind {
            CoalesceKind::Insert
                if prev.removed.is_empty() && op.removed.is_empty() && op.start == prev.new_end =>
            {
                prev.inserted.push_str(&op.inserted);
                prev.new_end = op.new_end;
                prev.after_cursor = op.after_cursor;
                prev.after_anchor = op.after_anchor;
            }
            CoalesceKind::DeleteBack
                if prev.inserted.is_empty()
                    && op.inserted.is_empty()
                    && op.old_end == prev.start =>
            {
                let mut combined = op.removed.clone();
                combined.push_str(&prev.removed);
                prev.removed = combined;
                prev.start = op.start;
                prev.new_end = op.new_end;
                prev.after_cursor = op.after_cursor;
                prev.after_anchor = op.after_anchor;
            }
            _ => return false,
        }
        self.redos.clear();
        let next_state = self.next_state;
        self.next_state = self.next_state.wrapping_add(1);
        last.after_state = next_state;
        self.current_state = next_state;
        true
    }

    fn push_undo_group(&mut self, ops: Vec<EditOp>, coalesce: CoalesceKind, before_state: u64) {
        self.redos.clear();
        let after_state = self.alloc_state_id();
        self.current_state = after_state;
        if self.undos.len() >= MAX_UNDO_ENTRIES {
            self.undos.pop_front();
        }
        self.undos.push_back(UndoEntry {
            ops,
            coalesce,
            before_state,
            after_state,
        });
    }

    fn splice_raw(&mut self, start: CodePos, end: CodePos, inserted: &str) -> CodePos {
        let start = self.clamp_pos(start);
        let end = self.clamp_pos(end);
        let prefix = self.lines[start.line].text[..start.col].to_owned();
        let suffix = self.lines[end.line].text[end.col..].to_owned();
        let parts: Vec<&str> = inserted.split('\n').collect();

        let (replacement_lines, new_end) = if parts.len() == 1 {
            let mut merged = String::with_capacity(prefix.len() + parts[0].len() + suffix.len());
            merged.push_str(&prefix);
            merged.push_str(parts[0]);
            let end_col = merged.len();
            merged.push_str(&suffix);
            let ver = self.alloc_line_version();
            (
                vec![LineEntry {
                    text: merged,
                    version: ver,
                }],
                CodePos::new(start.line, end_col),
            )
        } else {
            let mut entries = Vec::with_capacity(parts.len());
            let first_ver = self.alloc_line_version();
            entries.push(LineEntry {
                text: format!("{prefix}{}", parts[0]),
                version: first_ver,
            });
            for middle in &parts[1..parts.len() - 1] {
                let ver = self.alloc_line_version();
                entries.push(LineEntry {
                    text: (*middle).to_owned(),
                    version: ver,
                });
            }
            let last_part = parts[parts.len() - 1];
            let end_col = last_part.len();
            let last_ver = self.alloc_line_version();
            entries.push(LineEntry {
                text: format!("{last_part}{suffix}"),
                version: last_ver,
            });
            (entries, CodePos::new(start.line + parts.len() - 1, end_col))
        };

        let single_line = start.line == end.line && replacement_lines.len() == 1;
        self.lines.splice(start.line..=end.line, replacement_lines);
        let prev_version = self.version;
        self.version = self.version.wrapping_add(1);
        self.last_single_line_edit =
            single_line.then_some((prev_version, self.version, start.line));
        new_end
    }

    fn find_multiline_matches(&self, query: &str, options: SearchOptions) -> Vec<CodeMatch> {
        let parts: Vec<&str> = query.split('\n').collect();
        let span = parts.len();
        if self.lines.len() < span {
            return Vec::new();
        }
        let mut matches = Vec::new();
        for start_line in 0..=(self.lines.len() - span) {
            let first_text = &self.lines[start_line].text;
            let Some(start_col) = suffix_match_start(first_text, parts[0], options.case_sensitive)
            else {
                continue;
            };
            let middle_ok = parts[1..span - 1].iter().enumerate().all(|(offset, part)| {
                lines_equal(
                    &self.lines[start_line + 1 + offset].text,
                    part,
                    options.case_sensitive,
                )
            });
            if !middle_ok {
                continue;
            }
            let last_line = start_line + span - 1;
            let last_text = &self.lines[last_line].text;
            let Some(end_col) =
                prefix_match_end(last_text, parts[span - 1], options.case_sensitive)
            else {
                continue;
            };
            if options.whole_word
                && (!left_word_boundary(first_text, start_col)
                    || !right_word_boundary(last_text, end_col))
            {
                continue;
            }
            matches.push(CodeMatch::new(
                CodePos::new(start_line, start_col),
                CodePos::new(last_line, end_col),
            ));
        }
        matches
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

fn normalize_newlines(text: &str) -> String {
    if !text.contains('\r') {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push('\n');
        } else {
            out.push(ch);
        }
    }
    out
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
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

fn leading_dedent_bytes(line: &str, tab_width: usize) -> usize {
    if line.starts_with('\t') {
        return 1;
    }
    line.bytes()
        .take(tab_width)
        .take_while(|&byte| byte == b' ')
        .count()
}

fn shift_pos_for_indent(pos: CodePos, first: usize, last: usize, shift: usize) -> CodePos {
    if pos.line >= first && pos.line <= last {
        CodePos::new(pos.line, pos.col + shift)
    } else {
        pos
    }
}

fn left_word_boundary(line: &str, byte_start: usize) -> bool {
    line[..byte_start]
        .chars()
        .next_back()
        .is_none_or(|ch| !is_word_char(ch))
}

fn right_word_boundary(line: &str, byte_end: usize) -> bool {
    line[byte_end..]
        .chars()
        .next()
        .is_none_or(|ch| !is_word_char(ch))
}

pub(crate) fn find_literal_ranges(
    haystack: &str,
    query: &str,
    options: SearchOptions,
) -> Vec<Range<usize>> {
    if query.is_empty() || haystack.is_empty() {
        return Vec::new();
    }
    let mut ranges = Vec::new();
    if options.case_sensitive {
        find_case_sensitive(haystack, query, options.whole_word, &mut ranges);
    } else if haystack.is_ascii() && query.is_ascii() {
        find_ascii_case_insensitive(haystack, query, options.whole_word, &mut ranges);
    } else {
        find_unicode_case_insensitive(haystack, query, options.whole_word, &mut ranges);
    }
    ranges
}

fn find_in_line(
    line: &str,
    query: &str,
    options: SearchOptions,
    line_idx: usize,
    out: &mut Vec<CodeMatch>,
) {
    out.extend(
        find_literal_ranges(line, query, options)
            .into_iter()
            .map(|range| {
                CodeMatch::new(
                    CodePos::new(line_idx, range.start),
                    CodePos::new(line_idx, range.end),
                )
            }),
    );
}

fn find_case_sensitive(line: &str, query: &str, whole_word: bool, out: &mut Vec<Range<usize>>) {
    let mut offset = 0_usize;
    while let Some(rel) = line[offset..].find(query) {
        let start = offset + rel;
        let end = start + query.len();
        if !whole_word || (left_word_boundary(line, start) && right_word_boundary(line, end)) {
            out.push(start..end);
            offset = end;
        } else {
            offset = start + line[start..].chars().next().map_or(1, char::len_utf8);
        }
    }
}

fn find_ascii_case_insensitive(
    line: &str,
    query: &str,
    whole_word: bool,
    out: &mut Vec<Range<usize>>,
) {
    let hay = line.as_bytes();
    let needle = query.as_bytes();
    if hay.len() < needle.len() {
        return;
    }
    let mut at = 0_usize;
    while at + needle.len() <= hay.len() {
        if hay[at..at + needle.len()].eq_ignore_ascii_case(needle) {
            let end = at + needle.len();
            if !whole_word || (left_word_boundary(line, at) && right_word_boundary(line, end)) {
                out.push(at..end);
                at = end;
            } else {
                at += 1;
            }
        } else {
            at += 1;
        }
    }
}

fn fold_chars_with_spans(text: &str) -> (Vec<char>, Vec<(usize, usize)>) {
    let mut folded = Vec::with_capacity(text.len());
    let mut spans = Vec::with_capacity(text.len());
    for (byte_start, ch) in text.char_indices() {
        let byte_end = byte_start + ch.len_utf8();
        for lower in ch.to_lowercase() {
            folded.push(lower);
            spans.push((byte_start, byte_end));
        }
    }
    (folded, spans)
}

fn find_unicode_case_insensitive(
    line: &str,
    query: &str,
    whole_word: bool,
    out: &mut Vec<Range<usize>>,
) {
    let needle: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
    if needle.is_empty() {
        return;
    }
    let (folded, spans) = fold_chars_with_spans(line);
    if folded.len() < needle.len() {
        return;
    }
    let mut idx = 0_usize;
    while idx + needle.len() <= folded.len() {
        if folded[idx..idx + needle.len()] == needle[..] {
            let byte_start = spans[idx].0;
            let byte_end = spans[idx + needle.len() - 1].1;
            if !whole_word
                || (left_word_boundary(line, byte_start) && right_word_boundary(line, byte_end))
            {
                out.push(byte_start..byte_end);
                idx += needle.len();
            } else {
                idx += 1;
            }
        } else {
            idx += 1;
        }
    }
}

fn lines_equal(line: &str, part: &str, case_sensitive: bool) -> bool {
    if case_sensitive {
        line == part
    } else if line.is_ascii() && part.is_ascii() {
        line.eq_ignore_ascii_case(part)
    } else {
        line.chars()
            .flat_map(char::to_lowercase)
            .eq(part.chars().flat_map(char::to_lowercase))
    }
}

fn suffix_match_start(line: &str, suffix: &str, case_sensitive: bool) -> Option<usize> {
    if suffix.is_empty() {
        return Some(line.len());
    }
    if case_sensitive {
        return line.ends_with(suffix).then(|| line.len() - suffix.len());
    }
    if line.is_ascii() && suffix.is_ascii() {
        return (line.len() >= suffix.len()
            && line[line.len() - suffix.len()..].eq_ignore_ascii_case(suffix))
        .then(|| line.len() - suffix.len());
    }
    let needle: Vec<char> = suffix.chars().flat_map(char::to_lowercase).collect();
    let (folded, spans) = fold_chars_with_spans(line);
    (folded.len() >= needle.len() && folded[folded.len() - needle.len()..] == needle[..])
        .then(|| spans[folded.len() - needle.len()].0)
}

fn prefix_match_end(line: &str, prefix: &str, case_sensitive: bool) -> Option<usize> {
    if prefix.is_empty() {
        return Some(0);
    }
    if case_sensitive {
        return line.starts_with(prefix).then_some(prefix.len());
    }
    if line.is_ascii() && prefix.is_ascii() {
        return (line.len() >= prefix.len() && line[..prefix.len()].eq_ignore_ascii_case(prefix))
            .then_some(prefix.len());
    }
    let needle: Vec<char> = prefix.chars().flat_map(char::to_lowercase).collect();
    let (folded, spans) = fold_chars_with_spans(line);
    (folded.len() >= needle.len() && folded[..needle.len()] == needle[..])
        .then(|| spans[needle.len() - 1].1)
}
