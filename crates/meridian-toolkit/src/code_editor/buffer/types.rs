//! Value types for [`super::CodeBuffer`] positions, selections, matches, line
//! endings, and search options.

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

/// A matched range in a [`super::CodeBuffer`], supporting single-line and multi-line matches.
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

/// Matching options for [`super::CodeBuffer::find_matches`].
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
