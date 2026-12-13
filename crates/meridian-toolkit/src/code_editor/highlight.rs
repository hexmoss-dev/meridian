//! Pluggable syntax highlighting trait, styled token spans, and bounded
//! per-line highlight caching.

use std::{collections::HashMap, ops::Range, rc::Rc};

use meridian_canvas::Color;

use super::buffer::CodeBuffer;

/// Maximum cached highlighted lines retained per editor instance, covering
/// several viewports of scrollback while keeping memory bounded on large files.
const MAX_CACHED_HIGHLIGHT_LINES: usize = 512;

/// Styled byte range within a single logical line returned by a
/// [`SyntaxHighlighter`].
#[derive(Debug, Clone, PartialEq)]
pub struct CodeSpan {
    pub range: Range<usize>,
    pub color: Option<Color>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
}

impl CodeSpan {
    /// Creates an unstyled span covering UTF-8 byte `range` within a line.
    #[must_use]
    pub const fn new(range: Range<usize>) -> Self {
        Self {
            range,
            color: None,
            bold: false,
            italic: false,
            underline: false,
        }
    }

    /// Sets the foreground color of this span.
    #[must_use]
    pub const fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }

    /// Enables bold weight for this span.
    #[must_use]
    pub const fn bold(mut self) -> Self {
        self.bold = true;
        self
    }

    /// Enables italic style for this span.
    #[must_use]
    pub const fn italic(mut self) -> Self {
        self.italic = true;
        self
    }

    /// Enables underline decoration for this span.
    #[must_use]
    pub const fn underline(mut self) -> Self {
        self.underline = true;
        self
    }
}

/// Pluggable syntax highlighter supplying styled spans per logical line.
pub trait SyntaxHighlighter {
    /// Returns styled spans (UTF-8 byte ranges within `line_text`) for 0-based
    /// `line_idx` under `dark_mode`.
    fn highlight_line(&self, line_idx: usize, line_text: &str, dark_mode: bool) -> Vec<CodeSpan>;

    /// Generation counter for cache invalidation. Return a new value whenever
    /// syntax grammar, theme, or multi-line parser state changes.
    fn generation(&self) -> u64 {
        0
    }

    /// Called before visible lines are highlighted so stateful multi-line
    /// highlighters can advance checkpoints up to `visible_lines`.
    fn prepare(&self, _buffer: &CodeBuffer, _visible_lines: Range<usize>, _dark_mode: bool) {}
}

/// Default no-op highlighter producing plain unstyled text.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoHighlighter;

impl SyntaxHighlighter for NoHighlighter {
    fn highlight_line(
        &self,
        _line_idx: usize,
        _line_text: &str,
        _dark_mode: bool,
    ) -> Vec<CodeSpan> {
        Vec::new()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct CacheScope {
    highlighter_ptr: usize,
    highlighter_gen: u64,
    invalidation_gen: u64,
    dark_mode: bool,
}

#[derive(Debug, Clone)]
struct CachedSpans {
    line_version: u64,
    spans: Vec<CodeSpan>,
}

#[derive(Default)]
pub(crate) struct HighlightCache {
    scope: CacheScope,
    lines: HashMap<usize, CachedSpans>,
}

impl HighlightCache {
    pub(crate) fn clear(&mut self) {
        self.lines.clear();
    }

    pub(crate) fn prepare(
        &mut self,
        highlighter: Option<&Rc<dyn SyntaxHighlighter>>,
        buffer: &CodeBuffer,
        visible_lines: Range<usize>,
        dark_mode: bool,
        invalidation_gen: u64,
    ) {
        let Some(highlighter) = highlighter else {
            self.scope = CacheScope::default();
            self.lines.clear();
            return;
        };
        highlighter.prepare(buffer, visible_lines, dark_mode);
        let ptr = Rc::as_ptr(highlighter).cast::<()>() as usize;
        let next_scope = CacheScope {
            highlighter_ptr: ptr,
            highlighter_gen: highlighter.generation(),
            invalidation_gen,
            dark_mode,
        };
        if self.scope != next_scope {
            self.scope = next_scope;
            self.lines.clear();
        }
    }

    pub(crate) fn spans_for(
        &mut self,
        highlighter: Option<&Rc<dyn SyntaxHighlighter>>,
        buffer: &CodeBuffer,
        line_idx: usize,
        visible_center: usize,
    ) -> &[CodeSpan] {
        let Some(highlighter) = highlighter else {
            return &[];
        };
        let Some(line_text) = buffer.line(line_idx) else {
            return &[];
        };
        let line_version = buffer.line_version(line_idx).unwrap_or(0);
        let needs_compute = self
            .lines
            .get(&line_idx)
            .is_none_or(|entry| entry.line_version != line_version);
        if needs_compute {
            let spans = highlighter.highlight_line(line_idx, line_text, self.scope.dark_mode);
            self.evict_if_full(visible_center);
            self.lines.insert(
                line_idx,
                CachedSpans {
                    line_version,
                    spans,
                },
            );
        }
        self.lines
            .get(&line_idx)
            .map_or(&[], |entry| entry.spans.as_slice())
    }

    pub(crate) fn scope_generation(&self) -> (usize, u64, u64, bool) {
        (
            self.scope.highlighter_ptr,
            self.scope.highlighter_gen,
            self.scope.invalidation_gen,
            self.scope.dark_mode,
        )
    }

    fn evict_if_full(&mut self, center: usize) {
        if self.lines.len() < MAX_CACHED_HIGHLIGHT_LINES {
            return;
        }
        let target = MAX_CACHED_HIGHLIGHT_LINES * 3 / 4;
        let mut keys: Vec<usize> = self.lines.keys().copied().collect();
        keys.sort_unstable_by_key(|&idx| idx.abs_diff(center));
        for key in keys.into_iter().skip(target) {
            self.lines.remove(&key);
        }
    }
}
