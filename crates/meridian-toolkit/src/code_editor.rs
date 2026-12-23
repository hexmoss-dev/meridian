//! Viewport-virtualized code editor widget with line-indexed UTF-8 buffer,
//! pluggable syntax highlighting, line-number gutter, search match highlights,
//! soft wrap or horizontal scrolling, undo/redo, and IME/AT-SPI support.

mod buffer;
mod handle;
mod highlight;
mod input;
mod interaction;
mod layout;
mod node;
mod paint;
#[cfg(test)]
mod tests;

use std::rc::Rc;

use meridian_canvas::Color;
use meridian_style::Style;

pub(crate) use buffer::find_literal_ranges;
pub use buffer::{CodeBuffer, CodeMatch, CodePos, CodeSelection, LineEnding, SearchOptions};
pub use handle::CodeEditorHandle;
pub(crate) use handle::CodeEditorState;
pub use highlight::{CodeSpan, NoHighlighter, SyntaxHighlighter};
pub(crate) use input::CodeAction;
pub(crate) use node::{CodeEditorBars, CodeEditorNode, MatchIndex};
#[cfg(test)]
pub(crate) use paint::paint_code_editor;
pub(crate) use paint::{SentCodeEditor, send_code_editor};

use crate::{
    IntoView, Widget, WidgetLayout, WidgetLook,
    view::{Kind, Length, Paint, View},
};

/// Minimum and natural default size for a [`CodeEditor`] widget.
pub(crate) const MIN_WIDTH: f32 = 120.0;
pub(crate) const NATURAL_WIDTH: f32 = 480.0;
pub(crate) const MIN_HEIGHT: f32 = 60.0;
pub(crate) const NATURAL_HEIGHT: f32 = 320.0;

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

    pub(super) fn sync_buffer_options(&self) {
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
