//! Text mutation, indentation, replacement, and coalescing undo/redo for
//! [`super::CodeBuffer`].

use super::{CodeBuffer, CodeMatch, CodePos, LineEntry, SearchOptions};

/// Maximum grouped undo entries retained per buffer, bounding memory while
/// covering long editing sessions.
const MAX_UNDO_ENTRIES: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CoalesceKind {
    None,
    Insert,
    DeleteBack,
}

#[derive(Debug, Clone)]
pub(super) struct EditOp {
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
pub(super) struct UndoEntry {
    ops: Vec<EditOp>,
    coalesce: CoalesceKind,
    before_state: u64,
    after_state: u64,
}

impl CodeBuffer {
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

    pub(super) fn break_coalescing(&mut self) {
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
}

pub(super) fn normalize_newlines(text: &str) -> String {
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
