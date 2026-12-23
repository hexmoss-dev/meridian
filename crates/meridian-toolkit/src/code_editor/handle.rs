//! Shared mutable document, selection, and viewport handle for [`super::CodeEditor`].

use std::{
    cell::{Ref, RefCell, RefMut},
    fmt,
    hash::{Hash, Hasher},
    ops::Range,
    rc::Rc,
};

use super::{
    buffer::{CodeBuffer, CodeMatch, CodePos, LineEnding, SearchOptions},
    layout::RevealCaret,
};
use crate::entry::Preedit;

pub(crate) struct CodeEditorState {
    pub(crate) buffer: CodeBuffer,
    pub(crate) scroll_x: f32,
    pub(crate) scroll_y: f32,
    pub(crate) reveal_caret: RevealCaret,
    pub(crate) scroll_target_line: Option<usize>,
    pub(crate) visible_lines: Range<usize>,
    pub(crate) viewport_size: (f32, f32),
    pub(crate) highlight_generation: u64,
    pub(crate) preedit: Option<Preedit>,
    on_widget: Option<Rc<dyn Fn()>>,
}

impl CodeEditorState {
    fn from_buffer(buffer: CodeBuffer) -> Self {
        Self {
            buffer,
            scroll_x: 0.0,
            scroll_y: 0.0,
            reveal_caret: RevealCaret::None,
            scroll_target_line: None,
            visible_lines: 0..1,
            viewport_size: (0.0, 0.0),
            highlight_generation: 0,
            preedit: None,
            on_widget: None,
        }
    }

    pub(super) fn wake_handle(&self) -> Option<Rc<dyn Fn()>> {
        self.on_widget.clone()
    }
}

/// Shared document, caret, selection, and viewport handle for a [`super::CodeEditor`].
///
/// Keystrokes, pointer selections, and handle methods mutate the buffer in
/// place without cloning document text into application messages, while
/// lightweight callbacks notify `App::update` when content, cursor, or scroll
/// position changes.
#[derive(Clone)]
pub struct CodeEditorHandle(Rc<RefCell<CodeEditorState>>);

impl Default for CodeEditorHandle {
    fn default() -> Self {
        Self::new()
    }
}

impl PartialEq for CodeEditorHandle {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for CodeEditorHandle {}

impl Hash for CodeEditorHandle {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Rc::as_ptr(&self.0).hash(state);
    }
}

impl fmt::Debug for CodeEditorHandle {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = self.0.borrow();
        formatter
            .debug_struct("CodeEditorHandle")
            .field("lines", &state.buffer.line_count())
            .field("cursor", &state.buffer.cursor())
            .field("version", &state.buffer.version())
            .finish()
    }
}

impl CodeEditorHandle {
    /// Creates a handle with an empty [`CodeBuffer`].
    #[must_use]
    pub fn new() -> Self {
        Self::from_buffer(CodeBuffer::new())
    }

    /// Creates a handle initialized from `text`, preserving its detected line ending.
    #[expect(
        clippy::should_implement_trait,
        reason = "infallible editor handle construction from a string slice"
    )]
    #[must_use]
    pub fn from_str(text: &str) -> Self {
        Self::from_buffer(CodeBuffer::from_str(text))
    }

    /// Creates a handle wrapping an existing [`CodeBuffer`].
    #[must_use]
    pub fn from_buffer(buffer: CodeBuffer) -> Self {
        Self(Rc::new(RefCell::new(CodeEditorState::from_buffer(buffer))))
    }

    /// Runs `read` with shared access to the underlying [`CodeBuffer`].
    pub fn with_buffer<R>(&self, read: impl FnOnce(&CodeBuffer) -> R) -> R {
        let state = self.0.borrow();
        read(&state.buffer)
    }

    /// Runs `edit` with mutable access to the underlying [`CodeBuffer`] and
    /// schedules a redraw.
    pub fn mutate_buffer<R>(&self, edit: impl FnOnce(&mut CodeBuffer) -> R) -> R {
        let (out, wake) = {
            let mut state = self.0.borrow_mut();
            let out = edit(&mut state.buffer);
            (out, state.wake_handle())
        };
        if let Some(wake) = wake {
            wake();
        }
        out
    }

    /// Replaces the document as freshly loaded text, clearing undo history,
    /// resetting scroll to `(0, 0)`, and marking it unmodified.
    pub fn load_text(&self, text: &str) {
        let wake = {
            let mut state = self.0.borrow_mut();
            state.buffer.load_text(text);
            state.scroll_x = 0.0;
            state.scroll_y = 0.0;
            state.reveal_caret = RevealCaret::None;
            state.scroll_target_line = None;
            state.preedit = None;
            state.wake_handle()
        };
        if let Some(wake) = wake {
            wake();
        }
    }

    /// Exports the full document text joined with its active [`LineEnding`].
    #[must_use]
    pub fn text(&self) -> String {
        self.0.borrow().buffer.text()
    }

    /// Reports whether the document contains a single empty line.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.borrow().buffer.is_empty()
    }

    /// Number of logical lines in the document (always at least `1`).
    #[must_use]
    pub fn line_count(&self) -> usize {
        self.0.borrow().buffer.line_count()
    }

    /// Returns an owned copy of 0-based line `idx`, if in bounds.
    #[must_use]
    pub fn line(&self, idx: usize) -> Option<String> {
        self.0.borrow().buffer.line(idx).map(str::to_owned)
    }

    /// Active line ending convention.
    #[must_use]
    pub fn line_ending(&self) -> LineEnding {
        self.0.borrow().buffer.line_ending()
    }

    /// Sets the line ending convention used when exporting text.
    pub fn set_line_ending(&self, ending: LineEnding) {
        self.mutate_buffer(|buffer| buffer.set_line_ending(ending));
    }

    /// Monotonic revision counter incremented on every content change.
    #[must_use]
    pub fn version(&self) -> u64 {
        self.0.borrow().buffer.version()
    }

    /// Current caret position.
    #[must_use]
    pub fn cursor(&self) -> CodePos {
        self.0.borrow().buffer.cursor()
    }

    /// Current caret as 1-based `(line, char_column)`.
    #[must_use]
    pub fn cursor_line_col(&self) -> (usize, usize) {
        self.0.borrow().buffer.cursor_line_col()
    }

    /// Ordered active selection `(start, end)`, or `None` when empty.
    #[must_use]
    pub fn selection(&self) -> Option<(CodePos, CodePos)> {
        self.0.borrow().buffer.selection()
    }

    /// Selected text, or `None` when nothing is selected.
    #[must_use]
    pub fn selected_text(&self) -> Option<String> {
        self.0.borrow().buffer.selected_text()
    }

    /// Moves the caret to 0-based `(line, col)` and scrolls it into view.
    pub fn set_cursor(&self, line: usize, col: usize) {
        let wake = {
            let mut state = self.0.borrow_mut();
            state.buffer.set_cursor(line, col);
            state.reveal_caret = RevealCaret::EnsureVisible;
            state.wake_handle()
        };
        if let Some(wake) = wake {
            wake();
        }
    }

    /// Sets selection `anchor` and `focus` and scrolls `focus` into view.
    pub fn set_selection(&self, anchor: CodePos, focus: CodePos) {
        let wake = {
            let mut state = self.0.borrow_mut();
            state.buffer.set_selection(anchor, focus);
            state.reveal_caret = RevealCaret::EnsureVisible;
            state.wake_handle()
        };
        if let Some(wake) = wake {
            wake();
        }
    }

    /// Moves the caret to 1-based `(line_1based, col_1based)` (clamped) and
    /// centers the line in the viewport.
    pub fn go_to_line(&self, line_1based: usize, col_1based: usize) {
        let wake = {
            let mut state = self.0.borrow_mut();
            state.buffer.go_to_line(line_1based, col_1based);
            state.reveal_caret = RevealCaret::Center;
            state.scroll_target_line = None;
            state.wake_handle()
        };
        if let Some(wake) = wake {
            wake();
        }
    }

    /// Selects the entire document.
    pub fn select_all(&self) {
        self.mutate_buffer(CodeBuffer::select_all);
    }

    /// Inserts `text` at the caret (replacing any selection) and reveals the caret.
    pub fn insert(&self, text: &str) {
        let wake = {
            let mut state = self.0.borrow_mut();
            state.buffer.insert(text);
            state.reveal_caret = RevealCaret::EnsureVisible;
            state.wake_handle()
        };
        if let Some(wake) = wake {
            wake();
        }
    }

    /// Replaces `start..end` with `replacement`, returning the new end position.
    pub fn replace_range(&self, start: CodePos, end: CodePos, replacement: &str) -> CodePos {
        let (pos, wake) = {
            let mut state = self.0.borrow_mut();
            let pos = state.buffer.replace_range(start, end, replacement);
            state.reveal_caret = RevealCaret::EnsureVisible;
            (pos, state.wake_handle())
        };
        if let Some(wake) = wake {
            wake();
        }
        pos
    }

    /// Replaces all non-overlapping `matches` in one undoable transaction.
    pub fn replace_all(&self, matches: &[CodeMatch], replacement: &str) -> usize {
        let (count, wake) = {
            let mut state = self.0.borrow_mut();
            let count = state.buffer.replace_all(matches, replacement);
            if count > 0 {
                state.reveal_caret = RevealCaret::EnsureVisible;
            }
            (count, state.wake_handle())
        };
        if let Some(wake) = wake {
            wake();
        }
        count
    }

    /// Finds and replaces all literal occurrences of `query` in one undoable transaction.
    pub fn replace_all_query(
        &self,
        query: &str,
        replacement: &str,
        options: SearchOptions,
    ) -> usize {
        let (count, wake) = {
            let mut state = self.0.borrow_mut();
            let count = state.buffer.replace_all_query(query, replacement, options);
            if count > 0 {
                state.reveal_caret = RevealCaret::EnsureVisible;
            }
            (count, state.wake_handle())
        };
        if let Some(wake) = wake {
            wake();
        }
        count
    }

    /// Undoes the most recent edit group.
    pub fn undo(&self) -> bool {
        let (changed, wake) = {
            let mut state = self.0.borrow_mut();
            let changed = state.buffer.undo();
            if changed {
                state.reveal_caret = RevealCaret::EnsureVisible;
            }
            (changed, changed.then(|| state.wake_handle()).flatten())
        };
        if let Some(wake) = wake {
            wake();
        }
        changed
    }

    /// Reapplies the most recently undone edit group.
    pub fn redo(&self) -> bool {
        let (changed, wake) = {
            let mut state = self.0.borrow_mut();
            let changed = state.buffer.redo();
            if changed {
                state.reveal_caret = RevealCaret::EnsureVisible;
            }
            (changed, changed.then(|| state.wake_handle()).flatten())
        };
        if let Some(wake) = wake {
            wake();
        }
        changed
    }

    /// Whether an edit can be undone.
    #[must_use]
    pub fn can_undo(&self) -> bool {
        self.0.borrow().buffer.can_undo()
    }

    /// Whether an undone edit can be redone.
    #[must_use]
    pub fn can_redo(&self) -> bool {
        self.0.borrow().buffer.can_redo()
    }

    /// Marks the current buffer state as saved.
    pub fn mark_saved(&self) {
        self.0.borrow_mut().buffer.mark_saved();
    }

    /// Marks the buffer as modified without altering its text, line endings, or
    /// undo history.
    pub fn mark_modified(&self) {
        self.0.borrow_mut().buffer.mark_modified();
    }

    /// Reports whether the document has unsaved edits.
    #[must_use]
    pub fn is_modified(&self) -> bool {
        self.0.borrow().buffer.is_modified()
    }

    /// Configures whether Tab inserts spaces (`true`) or `\t` (`false`).
    pub fn set_indent_with_spaces(&self, spaces: bool) {
        self.0.borrow_mut().buffer.set_indent_with_spaces(spaces);
    }

    /// Configures tab stop width (`1..=16`).
    pub fn set_tab_width(&self, width: usize) {
        self.mutate_buffer(|buffer| buffer.set_tab_width(width));
    }

    /// Configures automatic indentation on Enter.
    pub fn set_auto_indent(&self, enabled: bool) {
        self.0.borrow_mut().buffer.set_auto_indent(enabled);
    }

    /// Finds all literal matches for `query` under `options`.
    #[must_use]
    pub fn find_matches(&self, query: &str, options: SearchOptions) -> Vec<CodeMatch> {
        self.0.borrow().buffer.find_matches(query, options)
    }

    /// Current viewport scroll offset `(scroll_x, scroll_y)` in logical pixels.
    #[must_use]
    pub fn scroll_offset(&self) -> (f32, f32) {
        let state = self.0.borrow();
        (state.scroll_x, state.scroll_y)
    }

    /// Sets the viewport scroll offset in logical pixels (clamped on next layout).
    pub fn set_scroll_offset(&self, x: f32, y: f32) {
        let wake = {
            let mut state = self.0.borrow_mut();
            state.scroll_x = if x.is_finite() { x.max(0.0) } else { 0.0 };
            state.scroll_y = if y.is_finite() { y.max(0.0) } else { 0.0 };
            state.reveal_caret = RevealCaret::None;
            state.scroll_target_line = None;
            state.wake_handle()
        };
        if let Some(wake) = wake {
            wake();
        }
    }

    /// Scrolls the viewport so 0-based `line` is brought near the top without
    /// moving the caret.
    pub fn scroll_to_line(&self, line: usize) {
        let wake = {
            let mut state = self.0.borrow_mut();
            let clamped = line.min(state.buffer.line_count().saturating_sub(1));
            state.scroll_target_line = Some(clamped);
            state.reveal_caret = RevealCaret::None;
            state.wake_handle()
        };
        if let Some(wake) = wake {
            wake();
        }
    }

    /// Range of 0-based logical lines last laid out in the visible viewport
    /// (including overscan).
    #[must_use]
    pub fn visible_line_range(&self) -> Range<usize> {
        self.0.borrow().visible_lines.clone()
    }

    /// Invalidates cached syntax highlights and schedules a redraw.
    pub fn invalidate_highlights(&self) {
        let wake = {
            let mut state = self.0.borrow_mut();
            state.highlight_generation = state.highlight_generation.wrapping_add(1);
            state.wake_handle()
        };
        if let Some(wake) = wake {
            wake();
        }
    }

    pub(crate) fn bind(&self, notify: Rc<dyn Fn()>) {
        self.0.borrow_mut().on_widget = Some(notify);
    }

    pub(crate) fn identity(&self) -> usize {
        Rc::as_ptr(&self.0).addr()
    }

    pub(crate) fn borrow(&self) -> Ref<'_, CodeEditorState> {
        self.0.borrow()
    }

    pub(crate) fn borrow_mut(&self) -> RefMut<'_, CodeEditorState> {
        self.0.borrow_mut()
    }
}
