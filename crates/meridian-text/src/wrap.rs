use std::ops::Range;

use parley::{Alignment, AlignmentOptions, Layout, Line};

use crate::{Font, Set, StyleSpan, Typesetter, set::Kept};

/// Where each line of wrapped text goes along the widest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Justify {
    #[default]
    Start,
    Centre,
}

/// Where wrapped text breaks its lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Breaks {
    /// Between words, and inside a word wider than its line.
    #[default]
    Anywhere,
    /// Only between words, a word wider than its line cut short there with
    /// an ellipsis, as a title is.
    BetweenWords,
}

// Minimum characters kept on the trailing line of a mid-word emergency wrap
// when pulling the break back still fits within the line width, preventing
// single-character orphans and split filename extensions.
const MIN_BROKEN_TAIL: usize = 3;

type RebalancedSplit = (Range<usize>, usize, usize);

type Prelaid = (Layout<()>, Option<RebalancedSplit>);

enum Rebalance {
    Cached(Option<RebalancedSplit>),
    Compute,
}

struct Wrapping<'a> {
    font: &'a Font,
    width: f32,
    align_width: f32,
    justify: Justify,
    breaks: Breaks,
    in_middle: bool,
}

impl Typesetter {
    /// `text` in `font`, its lines wrapped to `width` where `breaks` lets
    /// them break, each put along the widest as `justify` says: at most
    /// `lines` of them, the last cut short with an ellipsis when text is
    /// left over.
    pub fn wrapped(
        &mut self,
        text: &str,
        font: &Font,
        width: f32,
        lines: Option<usize>,
        laid: (Justify, Breaks),
    ) -> Set {
        self.wrap(text, font, width, lines, laid, false)
    }

    /// `text` wrapped as [`Typesetter::wrapped`] wraps it, but with text
    /// left over the last line takes the rest of its paragraph, cut in its
    /// middle, as a file's name keeps its extension.
    pub fn wrapped_cut_in_middle(
        &mut self,
        text: &str,
        font: &Font,
        width: f32,
        lines: Option<usize>,
        laid: (Justify, Breaks),
    ) -> Set {
        self.wrap(text, font, width, lines, laid, true)
    }

    /// `text` wrapped to `width` with inline `spans`.
    pub fn wrapped_styled(
        &mut self,
        text: &str,
        font: &Font,
        width: f32,
        lines: Option<usize>,
        (justify, breaks): (Justify, Breaks),
        spans: &[StyleSpan],
    ) -> Set {
        let alignment = match justify {
            Justify::Start => Alignment::Start,
            Justify::Centre => Alignment::Center,
        };
        let laid = self.lay_out_styled(text, font, Some(width), breaks, alignment, spans);
        let mut set = Set::default();
        if let Some(limit) = lines {
            set.add_lines(laid.lines().take(limit), 0);
        } else {
            set.add(&laid, Kept::Whole, 0);
        }
        set
    }

    /// The least room `text` wraps in where it breaks as `breaks` says, as
    /// wide as the widest of what it cannot be broken between: a glyph
    /// where it breaks anywhere, a word where only between words.
    pub fn narrowest(&mut self, text: &str, font: &Font, breaks: Breaks) -> f32 {
        text.split('\n')
            .map(|paragraph| {
                self.lay_out_breaking(paragraph, font, None, breaks, Alignment::Start)
                    .calculate_content_widths()
                    .min
            })
            .fold(0.0, f32::max)
    }

    fn wrap(
        &mut self,
        text: &str,
        font: &Font,
        width: f32,
        lines: Option<usize>,
        (justify, breaks): (Justify, Breaks),
        in_middle: bool,
    ) -> Set {
        // Lines are centered along the widest of them, which re-breaking them
        // to that width aligns without re-shaping.
        let (align_width, prelaid) = match justify {
            Justify::Start => (width, Vec::new()),
            Justify::Centre => self.prelay_centered(text, font, width, lines, breaks),
        };
        let wrapping = Wrapping {
            font,
            width,
            align_width,
            justify,
            breaks,
            in_middle,
        };
        let mut set = Set::default();
        let mut left = lines.unwrap_or(usize::MAX);
        let mut at = 0;
        let mut paragraphs = text.split('\n').peekable();
        let mut prelaid = prelaid.into_iter();
        while let Some(paragraph) = paragraphs.next() {
            let more = paragraphs.peek().is_some();
            if !self.wrap_paragraph(
                &mut set,
                (paragraph, at),
                prelaid.next(),
                &wrapping,
                &mut left,
                more,
            ) {
                break;
            }
            at += paragraph.len() + 1;
        }
        set
    }

    fn prelay_centered(
        &mut self,
        text: &str,
        font: &Font,
        width: f32,
        lines: Option<usize>,
        breaks: Breaks,
    ) -> (f32, Vec<Prelaid>) {
        let mut prelaid = Vec::new();
        let mut widest_all = 0.0_f32;
        let mut left = lines.unwrap_or(usize::MAX);
        let mut paragraphs = text.split('\n').peekable();
        while let Some(paragraph) = paragraphs.next() {
            let more = paragraphs.peek().is_some();
            let laid =
                self.lay_out_breaking(paragraph, font, Some(width), breaks, Alignment::Start);
            let fits_width = !laid.lines().any(|line| line_overhangs(&line, width));
            let fits_whole = fits_width && fits_within_lines(laid.len(), left, more);
            let rebalanced = (breaks == Breaks::Anywhere && fits_whole)
                .then(|| self.rebalanced_split(paragraph, &laid, font, width))
                .flatten();
            let para_width = if let Some((ref prev_slice, new_split, last_end)) = rebalanced {
                self.rebalanced_width(
                    paragraph,
                    &laid,
                    (prev_slice.clone(), new_split, last_end),
                    font,
                )
                .min(width)
            } else {
                laid.width().min(width)
            };
            widest_all = widest_all.max(para_width);
            let count = laid.len();
            prelaid.push((laid, rebalanced));
            if !fits_whole {
                break;
            }
            left -= count;
            if left == 0 {
                break;
            }
        }
        (widest_all, prelaid)
    }

    fn rebalanced_width(
        &mut self,
        paragraph: &str,
        laid: &Layout<()>,
        (prev_slice, new_split, last_end): RebalancedSplit,
        font: &Font,
    ) -> f32 {
        let prefix_widest = laid
            .lines()
            .take(laid.len().saturating_sub(2))
            .map(|line| {
                let metrics = line.metrics();
                metrics.advance - metrics.hanging_advance
            })
            .fold(0.0_f32, f32::max);
        let prev_width = self.lay_out(&paragraph[prev_slice], font, None).width();
        let last_width = self
            .lay_out(&paragraph[new_split..last_end], font, None)
            .width();
        prefix_widest.max(prev_width).max(last_width)
    }

    fn wrap_paragraph(
        &mut self,
        set: &mut Set,
        (paragraph, at): (&str, usize),
        mut prelaid: Option<Prelaid>,
        wrapping: &Wrapping,
        left: &mut usize,
        more: bool,
    ) -> bool {
        let Wrapping {
            font,
            width,
            align_width,
            justify,
            breaks,
            in_middle: _,
        } = *wrapping;
        let (mut rest, mut from) = (paragraph, at);
        loop {
            let (mut laid, rebalance) = match prelaid.take() {
                Some((laid, rebalanced)) => (laid, Rebalance::Cached(rebalanced)),
                None => (
                    self.lay_out_breaking(rest, font, Some(width), breaks, Alignment::Start),
                    Rebalance::Compute,
                ),
            };
            // A word kept whole that is wider than its line overhangs it.
            let over = laid.lines().position(|line| line_overhangs(&line, width));
            let Some(over) = over.filter(|&over| over < *left) else {
                return self.finish_paragraph(
                    set,
                    (rest, from),
                    (laid, rebalance, over.is_none()),
                    wrapping,
                    left,
                    more,
                );
            };
            align_in_place(&mut laid, align_width, justify);
            set.add_lines(laid.lines().take(over), from);
            let range = line_range(&laid.get(over).expect("the line overhanging"), rest);
            let (cut, cut_kept) = self.fitted(rest[range.clone()].trim_end(), font, width, false);
            set.add(&cut, cut_kept, from + range.start);
            *left -= over + 1;
            rest = &rest[range.end..];
            from += range.end;
            if rest.trim().is_empty() {
                return *left > 0;
            }
            if *left == 0 {
                return false;
            }
        }
    }

    fn finish_paragraph(
        &mut self,
        set: &mut Set,
        (rest, from): (&str, usize),
        (mut laid, rebalance, fits_width): (Layout<()>, Rebalance, bool),
        wrapping: &Wrapping,
        left: &mut usize,
        more: bool,
    ) -> bool {
        let Wrapping {
            font,
            width,
            align_width,
            justify,
            breaks,
            in_middle,
        } = *wrapping;
        if fits_width && fits_within_lines(laid.len(), *left, more) {
            let rebalanced = match rebalance {
                Rebalance::Cached(cached) => cached,
                Rebalance::Compute if breaks == Breaks::Anywhere => {
                    self.rebalanced_split(rest, &laid, font, width)
                }
                Rebalance::Compute => None,
            };
            if let Some(rebalanced) = rebalanced {
                *left -= self.add_rebalanced_lines(set, rest, from, laid, rebalanced, wrapping);
                return true;
            }
            align_in_place(&mut laid, align_width, justify);
            *left -= laid.len();
            set.add(&laid, Kept::Whole, from);
            return true;
        }
        align_in_place(&mut laid, align_width, justify);
        let kept = left.saturating_sub(1);
        set.add_lines(laid.lines().take(kept), from);
        if let Some(last) = laid.get(kept) {
            let range = line_range(&last, rest);
            let (cut, cut_kept) = if in_middle && laid.len() > kept + 1 {
                self.fitted_in_middle(rest[range.start..].trim_end(), font, width)
            } else {
                self.fitted(rest[range.clone()].trim_end(), font, width, true)
            };
            set.add(&cut, cut_kept, from + range.start);
        }
        false
    }

    fn lay_out_single_line(
        &mut self,
        slice: &str,
        font: &Font,
        align_width: f32,
        justify: Justify,
    ) -> Layout<()> {
        let mut laid = self.lay_out(slice, font, None);
        if justify == Justify::Centre {
            let target = align_width.max(laid.width());
            laid.set_alignment(Alignment::Center, AlignmentOptions::default());
            laid.break_all_lines(Some(target));
            if laid.len() > 1 {
                laid.break_all_lines(None);
            }
        }
        laid
    }

    fn add_rebalanced_lines(
        &mut self,
        set: &mut Set,
        rest: &str,
        from: usize,
        mut laid: Layout<()>,
        (prev_slice, new_split, last_end): RebalancedSplit,
        wrapping: &Wrapping,
    ) -> usize {
        let line_count = laid.len();
        if line_count > 2 {
            align_in_place(&mut laid, wrapping.align_width, wrapping.justify);
            set.add_lines(laid.lines().take(line_count - 2), from);
        }
        let prev_laid = self.lay_out_single_line(
            &rest[prev_slice.clone()],
            wrapping.font,
            wrapping.align_width,
            wrapping.justify,
        );
        set.add(&prev_laid, Kept::Whole, from + prev_slice.start);
        let last_laid = self.lay_out_single_line(
            &rest[new_split..last_end],
            wrapping.font,
            wrapping.align_width,
            wrapping.justify,
        );
        set.add(&last_laid, Kept::Whole, from + new_split);
        line_count
    }

    fn rebalanced_split(
        &mut self,
        rest: &str,
        laid: &Layout<()>,
        font: &Font,
        width: f32,
    ) -> Option<RebalancedSplit> {
        let count = laid.len();
        if count < 2 {
            return None;
        }
        let prev_range = line_range(&laid.get(count - 2)?, rest);
        let last_range = line_range(&laid.get(count - 1)?, rest);
        let split_at = last_range.start;
        if prev_range.end != split_at || prev_range.start >= split_at || split_at >= last_range.end
        {
            return None;
        }
        let before = rest[prev_range.start..split_at].chars().next_back()?;
        let after = rest[split_at..last_range.end].chars().next()?;
        if before.is_whitespace() || after.is_whitespace() {
            return None;
        }
        let word_start = word_start_before(rest, prev_range.start, split_at);
        let prefix = &rest[word_start..split_at];
        let tail_chars = rest[split_at..last_range.end].trim_end().chars().count();
        let split_extension = before == '.'
            || prefix
                .rfind('.')
                .is_some_and(|dot| dot > 0 && prefix[dot + 1..].chars().count() <= 4);
        if tail_chars >= MIN_BROKEN_TAIL && !split_extension {
            return None;
        }
        if let Some(cand) =
            self.delimiter_split(rest, word_start..split_at, last_range.end, font, width)
        {
            return Some((prev_range.start..cand, cand, last_range.end));
        }
        if tail_chars >= MIN_BROKEN_TAIL {
            return None;
        }
        let cand = self.character_pullback_split(
            rest,
            word_start..split_at,
            last_range.end,
            tail_chars,
            font,
            width,
        )?;
        Some((prev_range.start..cand, cand, last_range.end))
    }

    fn delimiter_split(
        &mut self,
        rest: &str,
        prefix_range: Range<usize>,
        last_end: usize,
        font: &Font,
        width: f32,
    ) -> Option<usize> {
        let mut delimiters = Vec::new();
        for (idx, ch) in rest[prefix_range.clone()].char_indices() {
            let cand = match ch {
                '.' => prefix_range.start + idx,
                '_' | '-' | '/' => prefix_range.start + idx + ch.len_utf8(),
                _ => continue,
            };
            if cand > prefix_range.start && cand < prefix_range.end {
                delimiters.push(cand);
            }
        }
        delimiters.into_iter().rev().find(|&cand| {
            let new_tail = rest[cand..last_end].trim_end();
            new_tail.chars().count() >= MIN_BROKEN_TAIL
                && self.lay_out(new_tail, font, None).width() <= width
        })
    }

    fn character_pullback_split(
        &mut self,
        rest: &str,
        prefix_range: Range<usize>,
        last_end: usize,
        tail_chars: usize,
        font: &Font,
        width: f32,
    ) -> Option<usize> {
        let char_starts: Vec<usize> = rest[prefix_range.clone()]
            .char_indices()
            .map(|(idx, _)| prefix_range.start + idx)
            .collect();
        for target_tail in (tail_chars + 1..=MIN_BROKEN_TAIL).rev() {
            let pull = target_tail - tail_chars;
            if char_starts.len() < pull + 2 {
                continue;
            }
            let cand = char_starts[char_starts.len() - pull];
            let new_tail = rest[cand..last_end].trim_end();
            if self.lay_out(new_tail, font, None).width() <= width {
                return Some(cand);
            }
        }
        None
    }
}

fn line_overhangs(line: &Line<'_, ()>, width: f32) -> bool {
    let metrics = line.metrics();
    metrics.advance - metrics.hanging_advance > width + 0.5
}

fn fits_within_lines(line_count: usize, left: usize, more: bool) -> bool {
    line_count < left || (line_count == left && !more)
}

fn line_range(line: &Line<'_, ()>, text: &str) -> Range<usize> {
    let range = line.text_range();
    range.start.min(text.len())..range.end.min(text.len())
}

fn align_in_place(laid: &mut Layout<()>, align_width: f32, justify: Justify) {
    if justify == Justify::Centre {
        laid.set_alignment(Alignment::Center, AlignmentOptions::default());
        laid.break_all_lines(Some(align_width));
    }
}

fn word_start_before(text: &str, line_start: usize, split_at: usize) -> usize {
    text[line_start..split_at]
        .rfind(char::is_whitespace)
        .map_or(line_start, |idx| {
            let ch_len = text[line_start + idx..]
                .chars()
                .next()
                .map_or(1, char::len_utf8);
            line_start + idx + ch_len
        })
}

#[cfg(test)]
mod tests;
