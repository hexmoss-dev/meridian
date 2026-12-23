//! Literal single-line and multi-line search across [`super::CodeBuffer`].

use std::ops::Range;

use super::{CodeBuffer, CodeMatch, CodePos, SearchOptions, edit::normalize_newlines};

impl CodeBuffer {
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

pub(super) fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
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
