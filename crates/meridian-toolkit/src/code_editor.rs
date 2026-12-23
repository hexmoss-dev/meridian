//! Viewport-virtualized code editor widget with line-indexed UTF-8 buffer,
//! pluggable syntax highlighting, line-number gutter, search match highlights,
//! soft wrap or horizontal scrolling, undo/redo, and IME/AT-SPI support.

mod buffer;
mod highlight;
mod input;
mod layout;
mod paint;
#[cfg(test)]
mod tests;

use std::{
    cell::{Ref, RefCell, RefMut},
    fmt,
    hash::{Hash, Hasher},
    ops::Range,
    rc::Rc,
    time::Instant,
};

use meridian_canvas::{Animation, Channel, Color, Curve, Motion, NodeId};
use meridian_style::Style;
use meridian_text::Typesetter;

pub(crate) use buffer::find_literal_ranges;
pub use buffer::{CodeBuffer, CodeMatch, CodePos, CodeSelection, LineEnding, SearchOptions};
pub use highlight::{CodeSpan, NoHighlighter, SyntaxHighlighter};
pub(crate) use input::CodeAction;
#[cfg(test)]
pub(crate) use paint::paint_code_editor;
pub(crate) use paint::{SentCodeEditor, send_code_editor};

use highlight::HighlightCache;
use layout::{LineLayoutCache, RevealCaret, ViewportMetrics, build_editor_font};

use crate::{
    IntoView, Widget, WidgetLayout, WidgetLook,
    entry::{Composed, Preedit, Secret},
    tree::Place,
    view::{Keystroke, Kind, Length, Modifiers, Paint, View},
};

/// Minimum and natural default size for a [`CodeEditor`] widget.
pub(crate) const MIN_WIDTH: f32 = 120.0;
pub(crate) const NATURAL_WIDTH: f32 = 480.0;
pub(crate) const MIN_HEIGHT: f32 = 60.0;
pub(crate) const NATURAL_HEIGHT: f32 = 320.0;

/// Cap on document text returned via AT-SPI `value` so screen readers and test
/// queries stay responsive on very large files.
const MAX_ACCESSIBLE_VALUE_BYTES: usize = 64 * 1024;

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

    fn wake_handle(&self) -> Option<Rc<dyn Fn()>> {
        self.on_widget.clone()
    }
}

/// Shared document, caret, selection, and viewport handle for a [`CodeEditor`].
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

pub(crate) struct CodeEditorSpec<M> {
    pub(crate) handle: CodeEditorHandle,
    pub(crate) highlighter: Option<Rc<dyn SyntaxHighlighter>>,
    pub(crate) show_line_numbers: bool,
    pub(crate) shade_alternate_lines: bool,
    pub(crate) highlight_current_line: bool,
    pub(crate) highlights: Vec<CodeMatch>,
    pub(crate) active_match: Option<usize>,
    pub(crate) font_family: Option<String>,
    pub(crate) font_size: f32,
    pub(crate) color: Option<Paint>,
    pub(crate) word_wrap: bool,
    pub(crate) read_only: bool,
    pub(crate) indent_with_spaces: Option<bool>,
    pub(crate) tab_width: Option<usize>,
    pub(crate) auto_indent: Option<bool>,
    pub(crate) on_change: Option<Rc<dyn Fn(u64) -> M>>,
    pub(crate) on_cursor: Option<Rc<dyn Fn(CodePos) -> M>>,
    pub(crate) on_scroll: Option<Rc<dyn Fn(f32, f32) -> M>>,
    pub(crate) dark_mode: bool,
    pub(crate) accent_color: Color,
    pub(crate) warning_color: Color,
    pub(crate) scroll_insets: (f32, f32),
}

impl<M> CodeEditorSpec<M> {
    pub(crate) fn in_style(&mut self, style: &Style) {
        if let Some(paint) = &mut self.color {
            *paint = paint.in_style(style);
        }
        self.dark_mode = style.scheme == meridian_style::Scheme::Dark;
        self.accent_color = style.accent.color;
        self.warning_color = style.warning.color;
    }

    pub(crate) fn has_callbacks(&self) -> bool {
        self.on_change.is_some() || self.on_cursor.is_some() || self.on_scroll.is_some()
    }

    pub(crate) fn map_messages<N: 'static>(self, told: &Rc<dyn Fn(M) -> N>) -> CodeEditorSpec<N>
    where
        M: 'static,
    {
        let on_change = self.on_change.map(|cb| {
            let told = Rc::clone(told);
            Rc::new(move |version| told(cb(version))) as Rc<dyn Fn(u64) -> N>
        });
        let on_cursor = self.on_cursor.map(|cb| {
            let told = Rc::clone(told);
            Rc::new(move |pos| told(cb(pos))) as Rc<dyn Fn(CodePos) -> N>
        });
        let on_scroll = self.on_scroll.map(|cb| {
            let told = Rc::clone(told);
            Rc::new(move |x, y| told(cb(x, y))) as Rc<dyn Fn(f32, f32) -> N>
        });
        CodeEditorSpec {
            handle: self.handle,
            highlighter: self.highlighter,
            show_line_numbers: self.show_line_numbers,
            shade_alternate_lines: self.shade_alternate_lines,
            highlight_current_line: self.highlight_current_line,
            highlights: self.highlights,
            active_match: self.active_match,
            font_family: self.font_family,
            font_size: self.font_size,
            color: self.color,
            word_wrap: self.word_wrap,
            read_only: self.read_only,
            indent_with_spaces: self.indent_with_spaces,
            tab_width: self.tab_width,
            auto_indent: self.auto_indent,
            on_change,
            on_cursor,
            on_scroll,
            dark_mode: self.dark_mode,
            accent_color: self.accent_color,
            warning_color: self.warning_color,
            scroll_insets: self.scroll_insets,
        }
    }

    fn sync_buffer_options(&self) {
        if self.indent_with_spaces.is_none()
            && self.tab_width.is_none()
            && self.auto_indent.is_none()
        {
            return;
        }
        let mut state = self.handle.borrow_mut();
        if let Some(spaces) = self.indent_with_spaces {
            state.buffer.set_indent_with_spaces(spaces);
        }
        if let Some(width) = self.tab_width {
            state.buffer.set_tab_width(width);
        }
        if let Some(auto) = self.auto_indent {
            state.buffer.set_auto_indent(auto);
        }
    }
}

/// Interactive, viewport-virtualized code editor view created by [`code_editor`].
#[must_use]
pub struct CodeEditor<M>(View<M>);

/// Creates a [`CodeEditor`] view bound to `handle`.
#[doc(alias = "editor")]
#[doc(alias = "source")]
#[track_caller]
pub fn code_editor<M>(handle: &CodeEditorHandle) -> CodeEditor<M> {
    let spec = CodeEditorSpec {
        handle: handle.clone(),
        highlighter: None,
        show_line_numbers: true,
        shade_alternate_lines: false,
        highlight_current_line: true,
        highlights: Vec::new(),
        active_match: None,
        font_family: None,
        font_size: 11.0,
        color: None,
        word_wrap: false,
        read_only: false,
        indent_with_spaces: None,
        tab_width: None,
        auto_indent: None,
        on_change: None,
        on_cursor: None,
        on_scroll: None,
        dark_mode: false,
        accent_color: [0.2, 0.55, 0.85, 1.0],
        warning_color: [0.9, 0.65, 0.04, 1.0],
        scroll_insets: (0.0, 0.0),
    };
    CodeEditor(
        crate::view::view_of(Kind::CodeEditor(Box::new(spec)))
            .expand()
            .no_focus_ring(),
    )
}

impl<M> CodeEditor<M> {
    fn edit_spec(mut self, edit: impl FnOnce(&mut CodeEditorSpec<M>)) -> Self {
        if let Kind::CodeEditor(spec) = &mut self.0.kind {
            edit(spec);
        }
        self
    }

    /// Attaches a syntax highlighter to color and style visible lines.
    pub fn highlighter(self, highlighter: impl SyntaxHighlighter + 'static) -> Self {
        self.highlighter_rc(Rc::new(highlighter))
    }

    /// Attaches a shared syntax highlighter without reallocating on view rebuilds.
    pub fn highlighter_rc(self, highlighter: Rc<dyn SyntaxHighlighter>) -> Self {
        self.edit_spec(|spec| spec.highlighter = Some(highlighter))
    }

    /// Shows or hides the right-aligned line-number gutter (default `true`).
    pub fn show_line_numbers(self, show: bool) -> Self {
        self.edit_spec(|spec| spec.show_line_numbers = show)
    }

    /// Enables subtle alternating row shading below the text (default `false`).
    pub fn shade_alternate_lines(self, shade: bool) -> Self {
        self.edit_spec(|spec| spec.shade_alternate_lines = shade)
    }

    /// Highlights the line holding the active caret (default `true`).
    pub fn highlight_current_line(self, highlight: bool) -> Self {
        self.edit_spec(|spec| spec.highlight_current_line = highlight)
    }

    /// Sets search match highlight ranges and the optional active match index.
    pub fn highlights(self, matches: Vec<CodeMatch>, active_match: Option<usize>) -> Self {
        self.edit_spec(|spec| {
            spec.highlights = matches;
            spec.active_match = active_match;
        })
    }

    /// Overrides the editor font family (`None` uses the session monospace font).
    pub fn font_family(self, family: Option<String>) -> Self {
        self.edit_spec(|spec| spec.font_family = family)
    }

    /// Sets the editor font size in typographic points (default `11.0`, clamped `6.0..=72.0`).
    pub fn font_size(self, points: f32) -> Self {
        self.edit_spec(|spec| spec.font_size = points)
    }

    /// Overrides the base text ink paint.
    pub fn color(self, color: impl Into<Paint>) -> Self {
        let paint = color.into();
        self.edit_spec(|spec| spec.color = Some(paint))
    }

    /// Enables soft word wrap (`true`) or horizontal scrolling (`false`, default).
    pub fn word_wrap(self, wrap: bool) -> Self {
        self.edit_spec(|spec| spec.word_wrap = wrap)
    }

    /// Disables editing while keeping navigation, selection, copy, and scrolling enabled.
    pub fn read_only(self, read_only: bool) -> Self {
        self.edit_spec(|spec| spec.read_only = read_only)
    }

    /// Configures whether Tab inserts spaces (`true`) or `\t` (`false`).
    pub fn indent_with_spaces(self, spaces: bool) -> Self {
        self.edit_spec(|spec| spec.indent_with_spaces = Some(spaces))
    }

    /// Configures tab stop width in columns (`1..=16`).
    pub fn tab_width(self, width: usize) -> Self {
        self.edit_spec(|spec| spec.tab_width = Some(width))
    }

    /// Configures automatic indentation on newline insertion.
    pub fn auto_indent(self, enabled: bool) -> Self {
        self.edit_spec(|spec| spec.auto_indent = Some(enabled))
    }

    /// Emits a message with the new buffer revision whenever user editing changes text.
    pub fn on_change(self, on_change: impl Fn(u64) -> M + 'static) -> Self {
        self.edit_spec(|spec| spec.on_change = Some(Rc::new(on_change)))
    }

    /// Emits a message with the new [`CodePos`] whenever the caret moves.
    pub fn on_cursor(self, on_cursor: impl Fn(CodePos) -> M + 'static) -> Self {
        self.edit_spec(|spec| spec.on_cursor = Some(Rc::new(on_cursor)))
    }

    /// Emits a message with `(scroll_x, scroll_y)` whenever the viewport scrolls.
    pub fn on_scroll(self, on_scroll: impl Fn(f32, f32) -> M + 'static) -> Self {
        self.edit_spec(|spec| spec.on_scroll = Some(Rc::new(on_scroll)))
    }

    /// Keeps line 1 clear of `top` (such as a floating toolbar) and the last
    /// line clear of `bottom` (such as floating bottom controls), letting
    /// scrolled lines and the gutter flow behind those regions while aligning
    /// hit-testing, caret reveal, and overlay scrollbars to the insets.
    pub fn scroll_insets(self, top: impl Into<Length>, bottom: impl Into<Length>) -> Self {
        let clean = |value: f32| {
            if value.is_finite() {
                value.max(0.0)
            } else {
                0.0
            }
        };
        let insets = (clean(top.into().0), clean(bottom.into().0));
        self.edit_spec(|spec| spec.scroll_insets = insets)
    }
}

impl<M> From<CodeEditor<M>> for View<M> {
    fn from(editor: CodeEditor<M>) -> Self {
        editor.0
    }
}

impl<M> IntoView<M> for CodeEditor<M> {}

impl<M> Widget for CodeEditor<M> {
    type Message = M;

    fn with_view(self, change: impl FnOnce(View<M>) -> View<M>) -> Self {
        Self(change(self.0))
    }
}

pub(crate) struct ImeSnapshot {
    pub(crate) surrounding: Option<(String, usize, usize)>,
    pub(crate) caret: (f32, f32, f32),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct CodeEditorBars {
    pub(crate) v_hovered: bool,
    pub(crate) v_held: bool,
    pub(crate) h_hovered: bool,
    pub(crate) h_held: bool,
}

impl CodeEditorBars {
    pub(crate) fn v_wide(self) -> bool {
        self.v_hovered || self.v_held
    }

    pub(crate) fn h_wide(self) -> bool {
        self.h_hovered || self.h_held
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct MatchIndex {
    pub(crate) sorted: bool,
    pub(crate) max_line_span: usize,
}

impl MatchIndex {
    fn of(matches: &[CodeMatch]) -> Self {
        let mut sorted = true;
        let mut max_line_span = 0_usize;
        let mut prev_start_line = 0_usize;
        for (idx, hit) in matches.iter().enumerate() {
            if hit.start > hit.end || (idx > 0 && hit.start.line < prev_start_line) {
                sorted = false;
                break;
            }
            prev_start_line = hit.start.line;
            max_line_span = max_line_span.max(hit.end.line - hit.start.line);
        }
        Self {
            sorted,
            max_line_span,
        }
    }
}

pub(crate) struct CodeEditorNode<M> {
    pub(crate) spec: CodeEditorSpec<M>,
    pub(crate) layout: LineLayoutCache,
    pub(crate) highlights: HighlightCache,
    pub(crate) bars: CodeEditorBars,
    pub(crate) match_index: MatchIndex,
    font: meridian_text::Font,
    glide: Option<Motion>,
    preferred_visual_x: Option<f32>,
    told_version: u64,
    told_cursor: CodePos,
    told_scroll: (u32, u32),
}

impl<M> CodeEditorNode<M> {
    pub(crate) fn new(spec: CodeEditorSpec<M>) -> Self {
        spec.sync_buffer_options();
        let match_index = MatchIndex::of(&spec.highlights);
        let font = build_editor_font(spec.font_family.as_deref(), spec.font_size);
        let (version, cursor, sx, sy) = {
            let state = spec.handle.borrow();
            (
                state.buffer.version(),
                state.buffer.cursor(),
                state.scroll_x.to_bits(),
                state.scroll_y.to_bits(),
            )
        };
        let mut layout = LineLayoutCache::default();
        layout.set_insets(spec.scroll_insets);
        Self {
            spec,
            layout,
            highlights: HighlightCache::default(),
            bars: CodeEditorBars::default(),
            match_index,
            font,
            glide: None,
            preferred_visual_x: None,
            told_version: version,
            told_cursor: cursor,
            told_scroll: (sx, sy),
        }
    }

    pub(crate) fn update_spec(&mut self, new_spec: CodeEditorSpec<M>) -> (bool, bool) {
        let same_handle = self.spec.handle == new_spec.handle;
        let font_changed = self.spec.font_family != new_spec.font_family
            || self.spec.font_size.to_bits() != new_spec.font_size.to_bits();
        let wrap_changed = self.spec.word_wrap != new_spec.word_wrap;
        let gutter_changed = self.spec.show_line_numbers != new_spec.show_line_numbers;
        let tab_width_changed = self.spec.tab_width != new_spec.tab_width;
        let insets_changed = self.spec.scroll_insets.0.to_bits()
            != new_spec.scroll_insets.0.to_bits()
            || self.spec.scroll_insets.1.to_bits() != new_spec.scroll_insets.1.to_bits();
        let same_highlighter = match (&self.spec.highlighter, &new_spec.highlighter) {
            (Some(old), Some(new)) => Rc::ptr_eq(old, new),
            (None, None) => true,
            _ => false,
        };
        let layout_changed = font_changed
            || wrap_changed
            || gutter_changed
            || tab_width_changed
            || insets_changed
            || !same_handle;
        let look_changed = layout_changed
            || !same_highlighter
            || self.spec.shade_alternate_lines != new_spec.shade_alternate_lines
            || self.spec.highlight_current_line != new_spec.highlight_current_line
            || self.spec.highlights != new_spec.highlights
            || self.spec.active_match != new_spec.active_match
            || self.spec.color != new_spec.color
            || self.spec.read_only != new_spec.read_only
            || self.spec.dark_mode != new_spec.dark_mode
            || self.spec.accent_color.map(f32::to_bits) != new_spec.accent_color.map(f32::to_bits)
            || self.spec.warning_color.map(f32::to_bits)
                != new_spec.warning_color.map(f32::to_bits);
        self.spec = new_spec;
        self.spec.sync_buffer_options();
        self.layout.set_insets(self.spec.scroll_insets);
        self.match_index = MatchIndex::of(&self.spec.highlights);
        if font_changed {
            self.font = build_editor_font(self.spec.font_family.as_deref(), self.spec.font_size);
        }
        if !same_handle {
            self.layout.clear();
            self.highlights.clear();
            self.glide = None;
            self.preferred_visual_x = None;
            let state = self.spec.handle.borrow();
            self.told_version = state.buffer.version();
            self.told_cursor = state.buffer.cursor();
            self.told_scroll = (state.scroll_x.to_bits(), state.scroll_y.to_bits());
        } else if font_changed || wrap_changed || tab_width_changed {
            self.layout.clear();
            self.glide = None;
            self.preferred_visual_x = None;
        }
        (layout_changed, look_changed)
    }

    pub(crate) fn retypeset(&mut self) {
        self.layout.clear();
    }

    pub(crate) fn visible_lines(&self) -> Range<usize> {
        self.spec.handle.borrow().visible_lines.clone()
    }

    pub(crate) fn scroll_offset(&self) -> (f32, f32) {
        self.spec.handle.scroll_offset()
    }

    pub(crate) fn caret_revision(&self) -> usize {
        let state = self.spec.handle.borrow();
        let pos = state.buffer.cursor();
        (state.buffer.version() as usize) ^ pos.line.rotate_left(13) ^ pos.col.rotate_left(27)
    }

    pub(crate) fn current_metrics(
        &mut self,
        width: f32,
        height: f32,
        typesetter: &mut Typesetter,
    ) -> ViewportMetrics {
        let state = self.spec.handle.borrow();
        self.layout.sync_font_and_viewport(
            &self.font,
            &state.buffer,
            (width, height),
            self.spec.show_line_numbers,
            self.spec.word_wrap,
            typesetter,
        )
    }

    pub(crate) fn sync_viewport(
        &mut self,
        width: f32,
        height: f32,
        _typing: bool,
        typesetter: &mut Typesetter,
    ) -> ViewportMetrics {
        let mut metrics = self.current_metrics(width, height, typesetter);
        let handle = self.spec.handle.clone();
        let mut state = handle.borrow_mut();
        state.viewport_size = (width, height);
        if let Some(target_line) = state.scroll_target_line.take() {
            self.glide = None;
            let line_top = self.layout.line_top(
                &state.buffer,
                target_line,
                self.spec.word_wrap,
                metrics.text_width,
            );
            state.scroll_y = (line_top - metrics.pad_top()).clamp(0.0, metrics.max_scroll_y);
        }
        let reveal = std::mem::take(&mut state.reveal_caret);
        if reveal != RevealCaret::None {
            self.glide = None;
            metrics =
                self.apply_caret_reveal(&mut state, (width, height), metrics, reveal, typesetter);
        }
        self.converge_visible_viewport(&mut state, (width, height), metrics, typesetter)
    }

    fn converge_visible_viewport(
        &mut self,
        state: &mut CodeEditorState,
        viewport: (f32, f32),
        mut metrics: ViewportMetrics,
        typesetter: &mut Typesetter,
    ) -> ViewportMetrics {
        for _ in 0..4 {
            let probe_y = state.scroll_y.clamp(0.0, metrics.max_scroll_y);
            let visible = self.layout.visible_range(
                &state.buffer,
                probe_y,
                viewport.1,
                self.spec.word_wrap,
                metrics.text_width,
            );
            let geometry_changed = self.shape_visible_range(state, visible.clone(), typesetter);
            if !geometry_changed
                && (!self.spec.word_wrap
                    || layout::has_vertical_scrollbar(
                        metrics.total_height,
                        viewport.1,
                        metrics.top_inset,
                        metrics.bottom_inset,
                    ) == self.layout.vbar_reserved())
            {
                state.scroll_x = if self.spec.word_wrap {
                    0.0
                } else {
                    state.scroll_x.clamp(0.0, metrics.max_scroll_x)
                };
                state.scroll_y = probe_y;
                state.visible_lines = visible;
                break;
            }
            if let Some(updated) =
                self.sync_wrapped_scrollbar(&state.buffer, viewport, metrics, typesetter)
            {
                metrics = updated;
                continue;
            }
            let next_metrics = self.layout.metrics(
                &state.buffer,
                viewport,
                self.spec.show_line_numbers,
                self.spec.word_wrap,
                typesetter,
            );
            let next_x = if self.spec.word_wrap {
                0.0
            } else {
                state.scroll_x.clamp(0.0, next_metrics.max_scroll_x)
            };
            let next_y = state.scroll_y.clamp(0.0, next_metrics.max_scroll_y);
            let next_visible = self.layout.visible_range(
                &state.buffer,
                next_y,
                viewport.1,
                self.spec.word_wrap,
                next_metrics.text_width,
            );
            let settled = next_visible == visible
                && next_x.to_bits() == state.scroll_x.to_bits()
                && next_y.to_bits() == state.scroll_y.to_bits();
            state.scroll_x = next_x;
            state.scroll_y = next_y;
            state.visible_lines = next_visible;
            metrics = next_metrics;
            if settled {
                break;
            }
        }
        metrics
    }

    fn sync_wrapped_scrollbar(
        &mut self,
        buffer: &CodeBuffer,
        viewport: (f32, f32),
        metrics: ViewportMetrics,
        typesetter: &mut Typesetter,
    ) -> Option<ViewportMetrics> {
        if !self.spec.word_wrap {
            return None;
        }
        let exact_h = self.layout.total_height(buffer, true, metrics.text_width);
        let needs_vbar = layout::has_vertical_scrollbar(
            exact_h,
            viewport.1,
            metrics.top_inset,
            metrics.bottom_inset,
        );
        if needs_vbar == self.layout.vbar_reserved() {
            return None;
        }
        Some(self.layout.set_vbar_reserved(
            needs_vbar,
            buffer,
            viewport,
            self.spec.show_line_numbers,
            typesetter,
        ))
    }

    fn shape_visible_range(
        &mut self,
        state: &CodeEditorState,
        visible: Range<usize>,
        typesetter: &mut Typesetter,
    ) -> bool {
        let center = usize::midpoint(visible.start, visible.end);
        self.highlights.prepare(
            self.spec.highlighter.as_ref(),
            &state.buffer,
            visible.clone(),
            self.spec.dark_mode,
            state.highlight_generation,
        );
        let mut geometry_changed = false;
        for line_idx in visible {
            geometry_changed |= self.layout.ensure_line_measured(
                &state.buffer,
                line_idx,
                self.spec.highlighter.as_ref(),
                &mut self.highlights,
                state.preedit.as_ref(),
                center,
                typesetter,
            );
        }
        geometry_changed
    }

    fn apply_caret_reveal(
        &mut self,
        state: &mut CodeEditorState,
        viewport: (f32, f32),
        metrics: ViewportMetrics,
        reveal: RevealCaret,
        typesetter: &mut Typesetter,
    ) -> ViewportMetrics {
        let caret = self.layout.caret_geometry(
            &state.buffer,
            self.spec.word_wrap,
            metrics.text_width,
            self.spec.highlighter.as_ref(),
            &mut self.highlights,
            state.preedit.as_ref(),
            typesetter,
        );
        let updated = self.layout.metrics(
            &state.buffer,
            viewport,
            self.spec.show_line_numbers,
            self.spec.word_wrap,
            typesetter,
        );
        let (next_x, next_y) = layout::reveal_scroll_targets(
            (state.scroll_x, state.scroll_y),
            caret,
            updated,
            reveal,
            self.spec.word_wrap,
        );
        state.scroll_x = next_x;
        state.scroll_y = next_y;
        updated
    }

    pub(crate) fn handle_key(
        &mut self,
        keystroke: &Keystroke,
        typesetter: &mut Typesetter,
        told: &mut Vec<M>,
    ) -> CodeAction {
        self.glide = None;
        let viewport = self.spec.handle.borrow().viewport_size;
        let (action, wake) = if self.spec.word_wrap
            && viewport.0 > 0.0
            && viewport.1 > 0.0
            && let Some(wrapped_move) = input::wrapped_nav_for_key(keystroke)
        {
            self.apply_wrapped_nav(wrapped_move, viewport, typesetter)
        } else {
            self.preferred_visual_x = None;
            let line_h = self.layout.line_height().max(1.0);
            let usable_h =
                (viewport.1 - self.spec.scroll_insets.0 - self.spec.scroll_insets.1).max(line_h);
            let page_lines = ((usable_h / line_h).floor() as usize)
                .saturating_sub(1)
                .max(1);
            let mut state = self.spec.handle.borrow_mut();
            let (action, reveal) = input::handle_key(
                &mut state.buffer,
                keystroke,
                self.spec.read_only,
                page_lines,
            );
            if reveal != RevealCaret::None {
                state.reveal_caret = reveal;
            }
            let wake = (action != CodeAction::Passed)
                .then(|| state.wake_handle())
                .flatten();
            (action, wake)
        };
        if action != CodeAction::Passed {
            if viewport.0 > 0.0 && viewport.1 > 0.0 {
                let _ = self.sync_viewport(viewport.0, viewport.1, true, typesetter);
            }
            self.emit_callbacks(told);
            if let Some(wake) = wake {
                wake();
            }
        }
        action
    }

    fn apply_wrapped_nav(
        &mut self,
        wrapped_move: input::WrappedMove,
        viewport: (f32, f32),
        typesetter: &mut Typesetter,
    ) -> (CodeAction, Option<Rc<dyn Fn()>>) {
        let _ = self.current_metrics(viewport.0, viewport.1, typesetter);
        let handle = self.spec.handle.clone();
        let mut state = handle.borrow_mut();
        match wrapped_move {
            input::WrappedMove::Up { shift } => {
                self.move_wrapped_vertical(&mut state, false, shift, typesetter);
            }
            input::WrappedMove::Down { shift } => {
                self.move_wrapped_vertical(&mut state, true, shift, typesetter);
            }
            input::WrappedMove::Home { shift } => {
                self.preferred_visual_x = None;
                self.move_wrapped_row_end(&mut state, false, shift, typesetter);
            }
            input::WrappedMove::End { shift } => {
                self.preferred_visual_x = None;
                self.move_wrapped_row_end(&mut state, true, shift, typesetter);
            }
        }
        state.reveal_caret = RevealCaret::EnsureVisible;
        (CodeAction::Handled, state.wake_handle())
    }

    fn move_wrapped_vertical(
        &mut self,
        state: &mut CodeEditorState,
        down: bool,
        shift: bool,
        typesetter: &mut Typesetter,
    ) {
        let cursor = state.buffer.cursor();
        let (across, in_line) = {
            let shaped = self.layout.ensure_line(
                &state.buffer,
                cursor.line,
                self.spec.highlighter.as_ref(),
                &mut self.highlights,
                state.preedit.as_ref(),
                cursor.line,
                typesetter,
            );
            let disp_col = shaped.raw_to_display(cursor.col);
            let across = self
                .preferred_visual_x
                .unwrap_or_else(|| shaped.editable.caret_place(disp_col).0);
            let next = shaped
                .editable
                .vertical(disp_col, across, down)
                .map(|disp| shaped.display_to_raw(disp));
            (across, next)
        };
        if let Some(raw_col) = in_line {
            state
                .buffer
                .set_cursor_extending(CodePos::new(cursor.line, raw_col), shift);
        } else if !down && cursor.line > 0 {
            let prev_line = cursor.line - 1;
            let raw_col = self.wrapped_col_at_x(state, prev_line, across, true, typesetter);
            state
                .buffer
                .set_cursor_extending(CodePos::new(prev_line, raw_col), shift);
        } else if down && cursor.line + 1 < state.buffer.line_count() {
            let next_line = cursor.line + 1;
            let raw_col = self.wrapped_col_at_x(state, next_line, across, false, typesetter);
            state
                .buffer
                .set_cursor_extending(CodePos::new(next_line, raw_col), shift);
        } else if !shift {
            state.buffer.clear_selection();
        }
        self.preferred_visual_x = Some(across);
    }

    fn wrapped_col_at_x(
        &mut self,
        state: &CodeEditorState,
        line_idx: usize,
        across: f32,
        last_row: bool,
        typesetter: &mut Typesetter,
    ) -> usize {
        let shaped = self.layout.ensure_line(
            &state.buffer,
            line_idx,
            self.spec.highlighter.as_ref(),
            &mut self.highlights,
            state.preedit.as_ref(),
            line_idx,
            typesetter,
        );
        let y = if last_row {
            (shaped.editable.height() - 1.0).max(0.0)
        } else {
            0.0
        };
        shaped.display_to_raw(shaped.editable.index_at_point(across, y))
    }

    fn move_wrapped_row_end(
        &mut self,
        state: &mut CodeEditorState,
        to_end: bool,
        shift: bool,
        typesetter: &mut Typesetter,
    ) {
        let cursor = state.buffer.cursor();
        let raw_col = {
            let shaped = self.layout.ensure_line(
                &state.buffer,
                cursor.line,
                self.spec.highlighter.as_ref(),
                &mut self.highlights,
                state.preedit.as_ref(),
                cursor.line,
                typesetter,
            );
            let disp_col = shaped.raw_to_display(cursor.col);
            let (row_start, row_end) = shaped.editable.line_ends(disp_col);
            let target_disp = if to_end {
                let (_, cur_y, _) = shaped.editable.caret_place(disp_col);
                let (_, end_y, _) = shaped.editable.caret_place(row_end);
                if row_end > row_start && end_y > cur_y + 0.5 {
                    shaped.editable.left(row_end)
                } else {
                    row_end
                }
            } else {
                row_start
            };
            shaped.display_to_raw(target_disp)
        };
        state
            .buffer
            .set_cursor_extending(CodePos::new(cursor.line, raw_col), shift);
    }

    pub(crate) fn handle_paste(&mut self, pasted: &Secret, told: &mut Vec<M>) {
        self.preferred_visual_x = None;
        let wake = {
            let mut state = self.spec.handle.borrow_mut();
            if !input::apply_paste(&mut state.buffer, pasted, self.spec.read_only) {
                return;
            }
            state.reveal_caret = RevealCaret::EnsureVisible;
            state.wake_handle()
        };
        self.emit_callbacks(told);
        if let Some(wake) = wake {
            wake();
        }
    }

    pub(crate) fn handle_compose(&mut self, composed: Composed, told: &mut Vec<M>) {
        self.preferred_visual_x = None;
        let wake = {
            let mut guard = self.spec.handle.borrow_mut();
            let state = &mut *guard;
            let changed = input::apply_compose(
                &mut state.buffer,
                &mut state.preedit,
                composed,
                self.spec.read_only,
            );
            if changed {
                state.reveal_caret = RevealCaret::EnsureVisible;
            }
            state.wake_handle()
        };
        self.emit_callbacks(told);
        if let Some(wake) = wake {
            wake();
        }
    }

    pub(crate) fn clear_preedit(&mut self) {
        self.spec.handle.borrow_mut().preedit = None;
    }

    pub(crate) fn handle_pointer_press(
        &mut self,
        local: (f32, f32),
        place: Place,
        click_count: u8,
        extend: bool,
        typesetter: &mut Typesetter,
    ) -> (CodePos, CodePos) {
        self.glide = None;
        self.preferred_visual_x = None;
        let metrics = self.current_metrics(place.width, place.height, typesetter);
        let (anchor, wake) = {
            let mut state = self.spec.handle.borrow_mut();
            let scroll = (state.scroll_x, state.scroll_y);
            let pos = self.layout.point_to_pos(
                &state.buffer,
                local,
                scroll,
                metrics.text_x,
                metrics.text_width,
                self.spec.word_wrap,
                self.spec.highlighter.as_ref(),
                &mut self.highlights,
                typesetter,
            );
            let span = match click_count {
                2 if !extend => {
                    state.buffer.select_word_at(pos);
                    state.buffer.word_span_at(pos)
                }
                3 if !extend => {
                    state.buffer.select_line(pos.line);
                    state.buffer.line_span(pos.line)
                }
                _ => {
                    state.buffer.set_cursor_extending(pos, extend);
                    (state.buffer.anchor(), state.buffer.anchor())
                }
            };
            state.reveal_caret = RevealCaret::EnsureVisible;
            (span, state.wake_handle())
        };
        if let Some(wake) = wake {
            wake();
        }
        anchor
    }

    pub(crate) fn handle_pointer_drag(
        &mut self,
        local: (f32, f32),
        place: Place,
        granularity: crate::focus::SelectionGranularity,
        anchor: (CodePos, CodePos),
        typesetter: &mut Typesetter,
    ) {
        let metrics = self.current_metrics(place.width, place.height, typesetter);
        let top_edge = metrics.top_inset;
        let bottom_edge = (place.height - metrics.bottom_inset).max(top_edge);
        let clamped_local = (
            local
                .0
                .clamp(metrics.text_x, place.width.max(metrics.text_x)),
            local.1.clamp(top_edge, bottom_edge),
        );
        let outside = local.1 < top_edge
            || local.1 > bottom_edge
            || (!self.spec.word_wrap && (local.0 < metrics.text_x || local.0 > place.width));
        let wake = {
            let mut state = self.spec.handle.borrow_mut();
            let scroll = (state.scroll_x, state.scroll_y);
            let pos = self.layout.point_to_pos(
                &state.buffer,
                clamped_local,
                scroll,
                metrics.text_x,
                metrics.text_width,
                self.spec.word_wrap,
                self.spec.highlighter.as_ref(),
                &mut self.highlights,
                typesetter,
            );
            match granularity {
                crate::focus::SelectionGranularity::Caret => {
                    state.buffer.set_cursor_extending(pos, false);
                }
                crate::focus::SelectionGranularity::Char => {
                    state.buffer.set_cursor_extending(pos, true);
                }
                crate::focus::SelectionGranularity::Word => {
                    let current = state.buffer.word_span_at(pos);
                    let (a, f) = crate::layout::text::extend_span(anchor, current);
                    state.buffer.set_selection(a, f);
                }
                crate::focus::SelectionGranularity::Line => {
                    let current = state.buffer.line_span(pos.line);
                    let (a, f) = crate::layout::text::extend_span(anchor, current);
                    state.buffer.set_selection(a, f);
                }
            }
            if !outside {
                state.reveal_caret = RevealCaret::EnsureVisible;
            }
            state.wake_handle()
        };
        if let Some(wake) = wake {
            wake();
        }
    }

    pub(crate) fn auto_scroll_edge(
        &mut self,
        local: (f32, f32),
        place: Place,
        dt: f32,
        typesetter: &mut Typesetter,
        told: &mut Vec<M>,
    ) -> (bool, bool) {
        let metrics = self.current_metrics(place.width, place.height, typesetter);
        let top_edge = metrics.top_inset;
        let bottom_edge = (place.height - metrics.bottom_inset).max(top_edge);
        let depth_y = crate::focus::outside_edge_depth(local.1, top_edge, bottom_edge);
        let depth_x = if self.spec.word_wrap {
            0.0
        } else {
            crate::focus::outside_edge_depth(local.0, metrics.text_x, place.width)
        };
        let (has_room, moved, wake) = {
            let mut state = self.spec.handle.borrow_mut();
            let room_y = (depth_y < 0.0 && state.scroll_y > 0.0)
                || (depth_y > 0.0 && state.scroll_y < metrics.max_scroll_y);
            let room_x = (depth_x < 0.0 && state.scroll_x > 0.0)
                || (depth_x > 0.0 && state.scroll_x < metrics.max_scroll_x);
            if !room_y && !room_x {
                return (false, false);
            }
            let prev = (state.scroll_x, state.scroll_y);
            if room_y && dt > 0.0 {
                let by = crate::focus::edge_scroll_delta(depth_y, dt);
                state.scroll_y = (state.scroll_y + by).clamp(0.0, metrics.max_scroll_y);
            }
            if room_x && dt > 0.0 {
                let by = crate::focus::edge_scroll_delta(depth_x, dt);
                state.scroll_x = (state.scroll_x + by).clamp(0.0, metrics.max_scroll_x);
            }
            let moved = state.scroll_x.to_bits() != prev.0.to_bits()
                || state.scroll_y.to_bits() != prev.1.to_bits();
            if moved {
                state.reveal_caret = RevealCaret::None;
                state.visible_lines = self.layout.visible_range(
                    &state.buffer,
                    state.scroll_y,
                    place.height,
                    self.spec.word_wrap,
                    metrics.text_width,
                );
            }
            (true, moved, moved.then(|| state.wake_handle()).flatten())
        };
        if moved {
            self.emit_callbacks(told);
            if let Some(wake) = wake {
                wake();
            }
        }
        (has_room, moved)
    }

    pub(crate) fn cut_selection(&mut self, told: &mut Vec<M>) -> Option<String> {
        self.preferred_visual_x = None;
        if self.spec.read_only {
            return None;
        }
        let (cut, wake) = {
            let mut state = self.spec.handle.borrow_mut();
            let cut = state.buffer.cut_selection();
            if cut.is_some() {
                state.reveal_caret = RevealCaret::EnsureVisible;
            }
            (cut, state.wake_handle())
        };
        if cut.is_some() {
            self.emit_callbacks(told);
            if let Some(wake) = wake {
                wake();
            }
        }
        cut
    }

    pub(crate) fn select_all_text(&mut self, told: &mut Vec<M>) {
        self.preferred_visual_x = None;
        let wake = {
            let mut state = self.spec.handle.borrow_mut();
            state.buffer.select_all();
            state.wake_handle()
        };
        self.emit_callbacks(told);
        if let Some(wake) = wake {
            wake();
        }
    }

    pub(crate) fn scrollbar_metrics(&self, place: Place) -> Option<ViewportMetrics> {
        let metrics = self.layout.last_metrics()?;
        (place.width > 0.0 && place.height > 0.0).then_some(metrics)
    }

    pub(crate) fn scrollbar_at(
        &self,
        place: Place,
        local: (f32, f32),
    ) -> Option<layout::ScrollbarTrack> {
        let metrics = self.scrollbar_metrics(place)?;
        layout::scrollbar_at(metrics, self.scroll_offset(), self.spec.word_wrap, local)
    }

    pub(crate) fn scrollbar_track(
        &self,
        place: Place,
        axis: crate::view::Axis,
    ) -> Option<layout::ScrollbarTrack> {
        let metrics = self.scrollbar_metrics(place)?;
        let (scroll_x, scroll_y) = self.scroll_offset();
        match axis {
            crate::view::Axis::Down => layout::ScrollbarTrack::vertical(metrics, scroll_y),
            crate::view::Axis::Across => {
                layout::ScrollbarTrack::horizontal(metrics, scroll_x, self.spec.word_wrap)
            }
        }
    }

    pub(crate) fn over_gutter_or_scrollbar(&self, place: Place, local: (f32, f32)) -> bool {
        if self.scrollbar_at(place, local).is_some() {
            return true;
        }
        self.spec.show_line_numbers
            && self
                .scrollbar_metrics(place)
                .is_some_and(|metrics| metrics.gutter_width > 0.0 && local.0 < metrics.gutter_width)
    }

    pub(crate) fn set_bar_hover(&mut self, v_hovered: bool, h_hovered: bool) -> bool {
        let changed = self.bars.v_hovered != v_hovered || self.bars.h_hovered != h_hovered;
        self.bars.v_hovered = v_hovered;
        self.bars.h_hovered = h_hovered;
        changed
    }

    pub(crate) fn set_bar_held(&mut self, axis: crate::view::Axis, held: bool) -> bool {
        let slot = match axis {
            crate::view::Axis::Down => &mut self.bars.v_held,
            crate::view::Axis::Across => &mut self.bars.h_held,
        };
        let changed = *slot != held;
        *slot = held;
        changed
    }

    pub(crate) fn scroll_along(&self, axis: crate::view::Axis) -> f32 {
        let (x, y) = self.scroll_offset();
        match axis {
            crate::view::Axis::Across => x,
            crate::view::Axis::Down => y,
        }
    }

    pub(crate) fn can_touch_scroll(&self, place: Place) -> bool {
        self.scrollbar_metrics(place).is_some_and(|metrics| {
            metrics.max_scroll_y > 0.5 || (!self.spec.word_wrap && metrics.max_scroll_x > 0.5)
        })
    }

    pub(crate) fn clear_glides(&mut self) {
        self.glide = None;
    }

    pub(crate) fn has_active_glide(&self) -> bool {
        self.glide.is_some()
    }

    pub(crate) fn set_scroll_along(
        &mut self,
        axis: crate::view::Axis,
        target: f32,
        place: Place,
        told: &mut Vec<M>,
    ) -> bool {
        self.glide = None;
        let (cur_x, cur_y) = self.scroll_offset();
        let wanted = match axis {
            crate::view::Axis::Across => (target, cur_y),
            crate::view::Axis::Down => (cur_x, target),
        };
        self.apply_scroll_xy(wanted, place, told)
    }

    pub(crate) fn set_scroll_xy(
        &mut self,
        wanted: (f32, f32),
        place: Place,
        told: &mut Vec<M>,
    ) -> bool {
        self.glide = None;
        self.apply_scroll_xy(wanted, place, told)
    }

    fn apply_scroll_xy(&mut self, wanted: (f32, f32), place: Place, told: &mut Vec<M>) -> bool {
        let (changed, wake) = {
            let mut state = self.spec.handle.borrow_mut();
            let metrics = self.layout.cached_metrics(
                &state.buffer,
                (place.width, place.height),
                self.spec.show_line_numbers,
                self.spec.word_wrap,
            );
            let before = (state.scroll_x, state.scroll_y);
            state.scroll_x = if self.spec.word_wrap {
                0.0
            } else {
                wanted.0.clamp(0.0, metrics.max_scroll_x)
            };
            state.scroll_y = wanted.1.clamp(0.0, metrics.max_scroll_y);
            let changed = before.0.to_bits() != state.scroll_x.to_bits()
                || before.1.to_bits() != state.scroll_y.to_bits();
            if changed {
                state.reveal_caret = RevealCaret::None;
                state.scroll_target_line = None;
                state.visible_lines = self.layout.visible_range(
                    &state.buffer,
                    state.scroll_y,
                    place.height,
                    self.spec.word_wrap,
                    metrics.text_width,
                );
            }
            (changed, changed.then(|| state.wake_handle()).flatten())
        };
        if changed {
            self.emit_callbacks(told);
            if let Some(wake) = wake {
                wake();
            }
        }
        changed
    }

    pub(crate) fn start_fling(
        &mut self,
        velocity: (f32, f32),
        rate: f32,
        bounds: Place,
        now: Instant,
        pace: f64,
    ) {
        if !pace.is_finite() {
            self.glide = None;
            return;
        }
        let (sx, sy, metrics) = {
            let state = self.spec.handle.borrow();
            let metrics = self.layout.cached_metrics(
                &state.buffer,
                (bounds.width, bounds.height),
                self.spec.show_line_numbers,
                self.spec.word_wrap,
            );
            (state.scroll_x, state.scroll_y, metrics)
        };
        let vx = if self.spec.word_wrap { 0.0 } else { velocity.0 };
        let vy = velocity.1;
        let to_x = if self.spec.word_wrap {
            0.0
        } else {
            (sx + vx / rate).clamp(0.0, metrics.max_scroll_x)
        };
        let to_y = (sy + vy / rate).clamp(0.0, metrics.max_scroll_y);
        if to_x.to_bits() == sx.to_bits() && to_y.to_bits() == sy.to_bits() {
            self.glide = None;
            return;
        }
        let animation = Animation {
            node: NodeId(std::num::NonZeroU32::MIN),
            channel: Channel::Translation,
            target: [to_x, to_y, 0.0, 0.0],
            velocity: Some([vx, vy, 0.0, 0.0]),
            curve: Curve::Decay { rate },
            cookie: 0,
        };
        let speed = if pace > 0.0 { pace } else { 1.0 };
        self.glide = Some(Motion::new(
            &animation,
            [sx, sy, 0.0, 0.0],
            [0.0; 4],
            now,
            speed,
        ));
    }

    pub(crate) fn step_glide(
        &mut self,
        place: Place,
        now: Instant,
        told: &mut Vec<M>,
    ) -> (bool, bool) {
        let Some(motion) = self.glide.as_ref() else {
            return (false, false);
        };
        let [x, y, ..] = motion.value(now);
        let done = motion.done(now);
        let moved = self.apply_scroll_xy((x, y), place, told);
        if done {
            self.glide = None;
        }
        (moved, self.glide.is_some())
    }

    pub(crate) fn stop_glide(&mut self, place: Place, now: Instant, told: &mut Vec<M>) -> bool {
        let Some(motion) = self.glide.take() else {
            return false;
        };
        let [x, y, ..] = motion.value(now);
        self.apply_scroll_xy((x, y), place, told)
    }

    pub(crate) fn handle_wheel(
        &mut self,
        delta: (f32, f32),
        notches: bool,
        keys: Modifiers,
        place: Place,
        told: &mut Vec<M>,
    ) -> bool {
        self.glide = None;
        let (changed, wake) = {
            let mut state = self.spec.handle.borrow_mut();
            let metrics = self.layout.cached_metrics(
                &state.buffer,
                (place.width, place.height),
                self.spec.show_line_numbers,
                self.spec.word_wrap,
            );
            let before = (state.scroll_x, state.scroll_y);
            let (next_x, next_y) = input::apply_wheel_delta(
                before,
                delta,
                notches,
                keys,
                self.spec.word_wrap,
                metrics,
            );
            let changed =
                before.0.to_bits() != next_x.to_bits() || before.1.to_bits() != next_y.to_bits();
            state.scroll_x = next_x;
            state.scroll_y = next_y;
            state.visible_lines = self.layout.visible_range(
                &state.buffer,
                next_y,
                place.height,
                self.spec.word_wrap,
                metrics.text_width,
            );
            (changed, changed.then(|| state.wake_handle()).flatten())
        };
        if changed {
            self.emit_callbacks(told);
            if let Some(wake) = wake {
                wake();
            }
        }
        true
    }

    #[cfg(any(test, feature = "testing"))]
    pub(crate) fn scroll_by_y(&mut self, dy: f32, place: Place, told: &mut Vec<M>) -> bool {
        self.handle_wheel((0.0, dy), false, Modifiers::default(), place, told)
    }

    pub(crate) fn ime_state(
        &mut self,
        width: f32,
        height: f32,
        typesetter: &mut Typesetter,
    ) -> ImeSnapshot {
        let metrics = self.sync_viewport(width, height, true, typesetter);
        let state = self.spec.handle.borrow();
        let surrounding = input::surrounding_for_ime(&state.buffer);
        let (caret_x, caret_y, caret_h) = self.layout.caret_geometry(
            &state.buffer,
            self.spec.word_wrap,
            metrics.text_width,
            self.spec.highlighter.as_ref(),
            &mut self.highlights,
            state.preedit.as_ref(),
            typesetter,
        );
        let local_x = metrics.text_x + caret_x - state.scroll_x;
        let local_y = caret_y - state.scroll_y;
        ImeSnapshot {
            surrounding,
            caret: (local_x, local_y, caret_h),
        }
    }

    pub(crate) fn pos_local_geometry(
        &mut self,
        pos: CodePos,
        width: f32,
        height: f32,
        typesetter: &mut Typesetter,
    ) -> ((f32, f32, f32), f32) {
        let metrics = self.current_metrics(width, height, typesetter);
        let state = self.spec.handle.borrow();
        let (x, y, h) = self.layout.pos_geometry(
            &state.buffer,
            pos,
            self.spec.word_wrap,
            metrics.text_width,
            self.spec.highlighter.as_ref(),
            &mut self.highlights,
            None,
            typesetter,
        );
        (
            (metrics.text_x + x - state.scroll_x, y - state.scroll_y, h),
            metrics.text_x,
        )
    }

    pub(crate) fn set_accessible_value(&self, text: &str) -> Vec<M> {
        if self.spec.read_only {
            return Vec::new();
        }
        let (version, cursor, wake) = {
            let mut state = self.spec.handle.borrow_mut();
            let last_line = state.buffer.line_count().saturating_sub(1);
            let last_col = state.buffer.line(last_line).map_or(0, str::len);
            state
                .buffer
                .replace_range(CodePos::new(0, 0), CodePos::new(last_line, last_col), text);
            state.reveal_caret = RevealCaret::EnsureVisible;
            (
                state.buffer.version(),
                state.buffer.cursor(),
                state.wake_handle(),
            )
        };
        if let Some(wake) = wake {
            wake();
        }
        let mut messages = Vec::new();
        if let Some(on_change) = &self.spec.on_change {
            messages.push(on_change(version));
        }
        if let Some(on_cursor) = &self.spec.on_cursor {
            messages.push(on_cursor(cursor));
        }
        messages
    }

    pub(crate) fn accessible_value(&self) -> String {
        let state = self.spec.handle.borrow();
        let sep = state.buffer.line_ending().as_str();
        let mut out = String::new();
        for idx in 0..state.buffer.line_count() {
            let line = state.buffer.line(idx).unwrap_or("");
            let needed = line.len() + if idx > 0 { sep.len() } else { 0 };
            if out.len() + needed > MAX_ACCESSIBLE_VALUE_BYTES {
                let remaining = MAX_ACCESSIBLE_VALUE_BYTES.saturating_sub(out.len());
                if idx > 0 && remaining >= sep.len() {
                    out.push_str(sep);
                }
                let room = MAX_ACCESSIBLE_VALUE_BYTES.saturating_sub(out.len());
                out.push_str(&line[..line.floor_char_boundary(room.min(line.len()))]);
                break;
            }
            if idx > 0 {
                out.push_str(sep);
            }
            out.push_str(line);
        }
        out
    }

    pub(crate) fn emit_callbacks(&mut self, told: &mut Vec<M>) {
        let (version, cursor, sx, sy) = {
            let state = self.spec.handle.borrow();
            (
                state.buffer.version(),
                state.buffer.cursor(),
                state.scroll_x,
                state.scroll_y,
            )
        };
        if version != self.told_version {
            self.told_version = version;
            if let Some(on_change) = &self.spec.on_change {
                told.push(on_change(version));
            }
        }
        if cursor != self.told_cursor {
            self.told_cursor = cursor;
            if let Some(on_cursor) = &self.spec.on_cursor {
                told.push(on_cursor(cursor));
            }
        }
        let scroll_bits = (sx.to_bits(), sy.to_bits());
        if scroll_bits != self.told_scroll {
            self.told_scroll = scroll_bits;
            if let Some(on_scroll) = &self.spec.on_scroll {
                told.push(on_scroll(sx, sy));
            }
        }
    }
}
