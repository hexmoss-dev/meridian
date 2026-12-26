use std::ops::Range;

use parley::{Affinity, Alignment, AlignmentOptions, Cluster, Cursor, Layout, Selection};

use crate::{Breaks, Font, Run, Set, Spot, StyleSpan, Typesetter, set::Kept};

struct Paragraph {
    text: String,
    spans: Vec<StyleSpan>,
    byte_start: usize,
    y_top: f32,
    height: f32,
    layout: Layout<()>,
    set: Set,
}

/// Lines of text laid out to be edited: cached per paragraph so edits only
/// re-shape changed paragraphs and drawing only walks visible paragraphs.
/// Places are byte indices into its text.
pub struct Editable {
    paragraphs: Vec<Paragraph>,
    text: String,
    font: Font,
    width: Option<f32>,
    line_height: f32,
    content_width: f32,
    content_height: f32,
}

impl Typesetter {
    /// `text` in `font` on one line, to be edited.
    pub fn editable(&mut self, text: &str, font: &Font) -> Editable {
        self.editable_in(text, font, None)
    }

    /// `text` in `font` to be edited, its lines broken where they would be
    /// wider than `width` when it is given, and at each of its newlines.
    pub fn editable_in(&mut self, text: &str, font: &Font, width: Option<f32>) -> Editable {
        self.editable_in_styled(text, font, width, &[])
    }

    /// Like [`Self::editable_in`], applying inline typographic `spans` (weight,
    /// italic, monospace) to their byte ranges across paragraphs.
    pub fn editable_in_styled(
        &mut self,
        text: &str,
        font: &Font,
        width: Option<f32>,
        spans: &[StyleSpan],
    ) -> Editable {
        let line_height = self.cached_line_height(font);
        let paragraphs = if text.contains('\n') {
            let slices: Vec<&str> = text.split('\n').collect();
            let local_spans = partition_paragraph_spans(&slices, spans);
            slices
                .into_iter()
                .zip(local_spans)
                .map(|(slice, para_spans)| {
                    self.shape_paragraph(slice, font, width, line_height, para_spans)
                })
                .collect()
        } else {
            let local_spans = clamp_single_paragraph_spans(text.len(), spans);
            vec![self.shape_paragraph(text, font, width, line_height, local_spans)]
        };
        let mut editable = Editable {
            paragraphs,
            text: text.to_owned(),
            font: font.clone(),
            width,
            line_height,
            content_width: 0.0,
            content_height: 0.0,
        };
        editable.recompute_layout();
        editable
    }

    fn cached_line_height(&mut self, font: &Font) -> f32 {
        if let Some(height) = self.sets.line_height(font) {
            return height;
        }
        let height = self.lay_out(" ", font, None).height();
        self.sets.insert_line_height(font, height);
        height
    }

    fn shape_paragraph(
        &mut self,
        slice: &str,
        font: &Font,
        width: Option<f32>,
        line_height: f32,
        spans: Vec<StyleSpan>,
    ) -> Paragraph {
        let layout = if spans.is_empty() {
            self.lay_out(slice, font, width)
        } else {
            self.lay_out_styled(
                slice,
                font,
                width,
                Breaks::Anywhere,
                Alignment::Start,
                &spans,
            )
        };
        let mut set = Set::default();
        set.add(&layout, Kept::Whole, 0);
        let height = if slice.is_empty() {
            line_height
        } else {
            set.height.max(line_height)
        };
        Paragraph {
            text: slice.to_owned(),
            spans,
            byte_start: 0,
            y_top: 0.0,
            height,
            layout,
            set,
        }
    }
}

impl Editable {
    /// Width of the widest shaped line in pixels.
    #[must_use]
    pub const fn width(&self) -> f32 {
        self.content_width
    }

    /// Total laid-out height across all paragraphs in pixels.
    #[must_use]
    pub const fn height(&self) -> f32 {
        self.content_height
    }

    /// Single-line height for this editable's font in logical pixels.
    #[must_use]
    pub const fn line_height(&self) -> f32 {
        self.line_height
    }

    /// First line's typographic baseline down from the top of the text, in
    /// logical pixels.
    #[must_use]
    pub fn baseline(&self) -> Option<f32> {
        self.paragraphs
            .first()
            .and_then(|para| para.set.baseline.map(|baseline| para.y_top + baseline))
    }

    /// Returns the shaped [`Set`] directly when this editable contains a single
    /// paragraph, avoiding a clone of its runs and cluster spots.
    #[must_use]
    pub fn single_set(&self) -> Option<&Set> {
        (self.paragraphs.len() == 1).then(|| &self.paragraphs[0].set)
    }

    /// Re-breaks already-shaped paragraphs to `width` without repeating font
    /// resolution or shaping. Returns whether the wrap width changed.
    pub fn rewrap(&mut self, width: Option<f32>) -> bool {
        if self.width.map(f32::to_bits) == width.map(f32::to_bits) {
            return false;
        }
        self.width = width;
        for para in &mut self.paragraphs {
            para.layout
                .set_alignment(Alignment::Start, AlignmentOptions::default());
            para.layout.break_all_lines(width);
            let mut set = Set::default();
            set.add(&para.layout, Kept::Whole, 0);
            para.height = if para.text.is_empty() {
                self.line_height
            } else {
                set.height.max(self.line_height)
            };
            para.set = set;
        }
        self.recompute_layout();
        true
    }

    fn matches_content(&self, text: &str, spans: &[StyleSpan]) -> bool {
        if self.text != text {
            return false;
        }
        if spans.is_empty() {
            return self.paragraphs.iter().all(|para| para.spans.is_empty());
        }
        if !text.contains('\n') {
            return self.paragraphs.len() == 1
                && self.paragraphs[0].spans == clamp_single_paragraph_spans(text.len(), spans);
        }
        let slices: Vec<&str> = text.split('\n').collect();
        if slices.len() != self.paragraphs.len() {
            return false;
        }
        let local_spans = partition_paragraph_spans(&slices, spans);
        self.paragraphs
            .iter()
            .zip(&local_spans)
            .all(|(para, expected)| para.spans == *expected)
    }

    /// Incrementally updates `self` for `text`, `font`, and `width`,
    /// re-shaping only paragraphs whose text changed when `font` and `width`
    /// are unchanged, and re-breaking existing shaped layouts when only
    /// `width` changes. Returns the number of paragraphs shaped.
    pub fn update(
        &mut self,
        typesetter: &mut Typesetter,
        text: &str,
        font: &Font,
        width: Option<f32>,
    ) -> usize {
        self.update_styled(typesetter, text, font, width, &[])
    }

    /// Incrementally updates `self` for `text`, `font`, `width`, and inline
    /// typographic `spans`, re-shaping only paragraphs whose text or local
    /// spans changed and re-breaking in place when only `width` changed.
    /// Returns the number of paragraphs shaped.
    pub fn update_styled(
        &mut self,
        typesetter: &mut Typesetter,
        text: &str,
        font: &Font,
        width: Option<f32>,
        spans: &[StyleSpan],
    ) -> usize {
        if self.font != *font {
            *self = typesetter.editable_in_styled(text, font, width, spans);
            return self.paragraphs.len();
        }
        let width_changed = self.width.map(f32::to_bits) != width.map(f32::to_bits);
        if width_changed && self.matches_content(text, spans) {
            self.rewrap(width);
            return 0;
        }
        if width_changed {
            *self = typesetter.editable_in_styled(text, font, width, spans);
            return self.paragraphs.len();
        }
        if self.text == text
            && spans.is_empty()
            && self.paragraphs.iter().all(|para| para.spans.is_empty())
        {
            return 0;
        }
        let slices: Vec<&str> = text.split('\n').collect();
        let mut local_spans = partition_paragraph_spans(&slices, spans);
        let old_len = self.paragraphs.len();
        let new_len = slices.len();
        let same_para = |old_idx: usize, new_idx: usize| {
            self.paragraphs[old_idx].text == slices[new_idx]
                && self.paragraphs[old_idx].spans == local_spans[new_idx]
        };
        let prefix = (0..old_len.min(new_len))
            .take_while(|&i| same_para(i, i))
            .count();
        if prefix == old_len && prefix == new_len {
            return 0;
        }
        let max_suffix = (old_len - prefix).min(new_len - prefix);
        let suffix = (0..max_suffix)
            .take_while(|&i| same_para(old_len - 1 - i, new_len - 1 - i))
            .count();
        let changed_range = prefix..(new_len - suffix);
        let shaped = changed_range.len();
        let replacement: Vec<Paragraph> = changed_range
            .map(|i| {
                typesetter.shape_paragraph(
                    slices[i],
                    font,
                    width,
                    self.line_height,
                    std::mem::take(&mut local_spans[i]),
                )
            })
            .collect();
        self.paragraphs
            .splice(prefix..old_len - suffix, replacement);
        self.text.clear();
        self.text.push_str(text);
        self.recompute_layout();
        shaped
    }

    fn recompute_layout(&mut self) {
        let mut byte_start = 0_usize;
        let mut y_top = 0.0_f32;
        let mut max_width = 0.0_f32;
        for para in &mut self.paragraphs {
            para.byte_start = byte_start;
            para.y_top = y_top;
            max_width = max_width.max(para.set.width);
            y_top += para.height;
            byte_start += para.text.len() + 1;
        }
        self.content_width = max_width;
        self.content_height = y_top;
    }

    fn paragraph_for_byte(&self, index: usize) -> usize {
        let clamped = index.min(self.text.len());
        self.paragraphs
            .partition_point(|para| para.byte_start <= clamped)
            .saturating_sub(1)
    }

    fn paragraph_for_y(&self, y: f32) -> usize {
        if y <= 0.0 || self.paragraphs.len() <= 1 {
            return 0;
        }
        let idx = self
            .paragraphs
            .partition_point(|para| para.y_top + para.height <= y);
        idx.min(self.paragraphs.len() - 1)
    }

    fn cursor_in(para: &Paragraph, index: usize) -> Cursor {
        let local = index.saturating_sub(para.byte_start).min(para.text.len());
        Cursor::from_byte_index(&para.layout, local, Affinity::Downstream)
    }

    /// How far from the line's start a caret at `index` stands.
    pub fn caret(&self, index: usize) -> f32 {
        self.caret_place(index).0
    }

    /// The place nearest `x` from the line's start.
    pub fn index_at(&self, x: f32) -> usize {
        self.index_at_point(x, 0.0)
    }

    /// Where a caret at `index` stands: across from the start of its line,
    /// down from the top of the first, and how tall it is.
    pub fn caret_place(&self, index: usize) -> (f32, f32, f32) {
        let para = &self.paragraphs[self.paragraph_for_byte(index)];
        if para.text.is_empty() {
            return (0.0, para.y_top, para.height);
        }
        let place = Self::cursor_in(para, index).geometry(&para.layout, 0.0);
        (
            place.x0 as f32,
            para.y_top + place.y0 as f32,
            (place.y1 - place.y0).max(f64::from(self.line_height)) as f32,
        )
    }

    /// The place nearest (`x`, `y`) from the top left of its lines.
    pub fn index_at_point(&self, x: f32, y: f32) -> usize {
        let para = &self.paragraphs[self.paragraph_for_y(y)];
        let local_y = (y - para.y_top).clamp(0.0, para.height);
        para.byte_start + Cursor::from_point(&para.layout, x, local_y).index()
    }

    /// The place nearest `x` on the line above `index`, or below it when
    /// `down`; none from its first line up or its last down.
    pub fn vertical(&self, index: usize, x: f32, down: bool) -> Option<usize> {
        let p_idx = self.paragraph_for_byte(index);
        let para = &self.paragraphs[p_idx];
        if !para.text.is_empty()
            && let Some(line_idx) = Self::adjacent_line_in(para, index, down)
            && let Some(line) = para.layout.get(line_idx)
        {
            let metrics = line.metrics();
            let local_y = f32::midpoint(metrics.block_min_coord, metrics.block_max_coord);
            return Some(para.byte_start + Cursor::from_point(&para.layout, x, local_y).index());
        }
        let next_p_idx = if down {
            p_idx
                .checked_add(1)
                .filter(|&next| next < self.paragraphs.len())?
        } else {
            p_idx.checked_sub(1)?
        };
        let target = &self.paragraphs[next_p_idx];
        if target.text.is_empty() {
            return Some(target.byte_start);
        }
        let target_line = if down {
            0
        } else {
            target.layout.len().saturating_sub(1)
        };
        let local_y = target.layout.get(target_line).map_or(0.0, |line| {
            let metrics = line.metrics();
            f32::midpoint(metrics.block_min_coord, metrics.block_max_coord)
        });
        Some(target.byte_start + Cursor::from_point(&target.layout, x, local_y).index())
    }

    fn adjacent_line_in(para: &Paragraph, index: usize, down: bool) -> Option<usize> {
        let line_count = para.layout.len();
        if line_count == 0 {
            return None;
        }
        let place = Self::cursor_in(para, index).geometry(&para.layout, 0.0);
        let mid = f64::midpoint(place.y0, place.y1);
        let current = para
            .layout
            .lines()
            .enumerate()
            .find(|(_, line)| {
                let metrics = line.metrics();
                mid >= f64::from(metrics.block_min_coord)
                    && mid <= f64::from(metrics.block_max_coord)
            })
            .map_or(0, |(idx, _)| idx);
        if down {
            current.checked_add(1).filter(|&next| next < line_count)
        } else {
            current.checked_sub(1)
        }
    }

    /// Where the line `index` is on starts and ends, as Home and End move.
    pub fn line_ends(&self, index: usize) -> (usize, usize) {
        let para = &self.paragraphs[self.paragraph_for_byte(index)];
        let cursor = Self::cursor_in(para, index);
        let selection = Selection::new(cursor, cursor);
        (
            para.byte_start + selection.line_start(&para.layout, false).focus().index(),
            para.byte_start + selection.line_end(&para.layout, false).focus().index(),
        )
    }

    /// Collects glyph runs from paragraphs intersecting `band` (`Some((min_y, max_y))`)
    /// or from all paragraphs when `band` is `None`.
    pub fn runs_in_band(&self, band: Option<(f32, f32)>) -> Set {
        let range = self.paragraph_band(band);
        let mut runs = Vec::new();
        let mut spots = Vec::new();
        for para in &self.paragraphs[range] {
            runs.extend(
                para.set
                    .runs
                    .iter()
                    .filter_map(|run| shift_run(run, para.y_top, para.byte_start, band)),
            );
            spots.extend(
                para.set
                    .spots
                    .iter()
                    .filter_map(|spot| shift_spot(spot, para.y_top, para.byte_start, band)),
            );
        }
        Set {
            width: self.content_width,
            height: self.content_height,
            baseline: self.baseline(),
            runs,
            spots,
            inline_boxes: Vec::new(),
        }
    }

    fn paragraph_band(&self, band: Option<(f32, f32)>) -> Range<usize> {
        let Some((min_y, max_y)) = band else {
            return 0..self.paragraphs.len();
        };
        if !min_y.is_finite() || !max_y.is_finite() || min_y > max_y {
            return 0..0;
        }
        let first = self
            .paragraphs
            .partition_point(|para| para.y_top + para.height < min_y);
        let last = self.paragraphs.partition_point(|para| para.y_top <= max_y);
        first.min(last)..last
    }

    /// 1-based line number, top, and bottom of the first visual line of each
    /// newline-delimited logical line in the text.
    pub fn logical_line_tops(&self) -> Vec<(usize, f32, f32)> {
        self.logical_line_tops_in_band(None)
    }

    /// Same as [`Self::logical_line_tops`], restricted to logical lines
    /// intersecting `band`.
    pub fn logical_line_tops_in_band(&self, band: Option<(f32, f32)>) -> Vec<(usize, f32, f32)> {
        let range = self.paragraph_band(band);
        let mut out = Vec::with_capacity(range.len());
        for (offset, para) in self.paragraphs[range.clone()].iter().enumerate() {
            let line_no = range.start + offset + 1;
            let first_height = if para.text.is_empty() {
                para.height
            } else {
                para.layout
                    .get(0)
                    .map(|line| line.metrics().line_height)
                    .filter(|&height| height > 0.0)
                    .unwrap_or(para.height)
            };
            out.push((line_no, para.y_top, para.y_top + first_height));
        }
        out
    }

    /// Where `range` is drawn: each span's left, top, right and bottom from
    /// the top left of its lines.
    pub fn boxes(&self, range: Range<usize>) -> Vec<[f32; 4]> {
        if range.start >= range.end {
            return Vec::new();
        }
        let first = self.paragraph_for_byte(range.start);
        let last = self.paragraph_for_byte(range.end);
        let mut out = Vec::new();
        for para in &self.paragraphs[first..=last] {
            let para_end = para.byte_start + para.text.len();
            let local_start = range
                .start
                .saturating_sub(para.byte_start)
                .min(para.text.len());
            let local_end = range
                .end
                .saturating_sub(para.byte_start)
                .min(para.text.len());
            if local_start < local_end {
                let selection = Selection::new(
                    Cursor::from_byte_index(&para.layout, local_start, Affinity::Downstream),
                    Cursor::from_byte_index(&para.layout, local_end, Affinity::Downstream),
                );
                for (rect, _) in selection.geometry(&para.layout) {
                    out.push([
                        rect.x0 as f32,
                        para.y_top + rect.y0 as f32,
                        rect.x1 as f32,
                        para.y_top + rect.y1 as f32,
                    ]);
                }
            } else if para.text.is_empty() && range.start <= para.byte_start && range.end > para_end
            {
                out.push([0.0, para.y_top, 4.0, para.y_top + para.height]);
            }
        }
        out
    }

    /// The place a character or cluster right of `index`, as the right
    /// arrow moves.
    pub fn right(&self, index: usize) -> usize {
        let p_idx = self.paragraph_for_byte(index);
        let para = &self.paragraphs[p_idx];
        if !para.text.is_empty() {
            let cursor = Self::cursor_in(para, index);
            let next = cursor.next_visual(&para.layout);
            if next.index() != cursor.index() {
                return para.byte_start + next.index();
            }
        }
        self.paragraphs.get(p_idx + 1).map_or_else(
            || index.min(self.text.len()),
            |next| Self::visual_edge(next, true),
        )
    }

    pub fn left(&self, index: usize) -> usize {
        let p_idx = self.paragraph_for_byte(index);
        let para = &self.paragraphs[p_idx];
        if !para.text.is_empty() {
            let cursor = Self::cursor_in(para, index);
            let prev = cursor.previous_visual(&para.layout);
            if prev.index() != cursor.index() {
                return para.byte_start + prev.index();
            }
        }
        p_idx.checked_sub(1).map_or_else(
            || index.min(self.text.len()),
            |prev| Self::visual_edge(&self.paragraphs[prev], false),
        )
    }

    fn visual_edge(para: &Paragraph, left: bool) -> usize {
        if para.text.is_empty() {
            return para.byte_start;
        }
        let x = if left { 0.0 } else { f32::MAX };
        let y = if left { 0.0 } else { para.height };
        para.byte_start + Cursor::from_point(&para.layout, x, y).index()
    }

    fn clamp_index(&self, index: usize) -> usize {
        self.text.floor_char_boundary(index.min(self.text.len()))
    }

    /// Where the word after `index` ends, past what is no word before
    /// it, as Ctrl with the right arrow moves and with Delete deletes.
    pub fn next_word(&self, index: usize) -> usize {
        let index = self.clamp_index(index);
        let rest = &self.text[index..];
        let start = rest.find(is_word).unwrap_or(rest.len());
        let end = rest[start..]
            .find(|character| !is_word(character))
            .map_or(rest.len(), |end| start + end);
        index + end
    }

    /// Where the word before `index` starts, past what is no word after
    /// it, as Ctrl with the left arrow moves and with Backspace deletes.
    pub fn previous_word(&self, index: usize) -> usize {
        let index = self.clamp_index(index);
        let before = &self.text[..index];
        let end = before
            .rfind(is_word)
            .map_or(0, |at| at + next_len(before, at));
        before[..end]
            .rfind(|character| !is_word(character))
            .map_or(0, |at| at + next_len(before, at))
    }

    /// What Backspace at `index` deletes of `text`, the text laid out: the
    /// character before it, or the whole emoji.
    pub fn before(&self, text: &str, index: usize) -> Range<usize> {
        let Some(prev) = index.checked_sub(1) else {
            return index..index;
        };
        if text.as_bytes().get(prev) == Some(&b'\n') {
            return prev..index;
        }
        let para = &self.paragraphs[self.paragraph_for_byte(prev)];
        let local_prev = prev.saturating_sub(para.byte_start);
        let Some(cluster) = Cluster::from_byte_index(&para.layout, local_prev) else {
            return index..index;
        };
        let end = para.byte_start + cluster.text_range().end;
        let start = if cluster.is_emoji() {
            para.byte_start + cluster.text_range().start
        } else {
            text.get(..end)
                .and_then(|text| text.char_indices().next_back())
                .map_or(end, |(start, _)| start)
        };
        start..end
    }

    /// What Delete at `index` deletes: the cluster after it.
    pub fn after(&self, index: usize) -> Range<usize> {
        if self.text.as_bytes().get(index) == Some(&b'\n') {
            return index..(index + 1);
        }
        let para = &self.paragraphs[self.paragraph_for_byte(index)];
        let local = index.saturating_sub(para.byte_start);
        Cluster::from_byte_index(&para.layout, local).map_or(index..index, |cluster| {
            let range = cluster.text_range();
            (para.byte_start + range.start)..(para.byte_start + range.end)
        })
    }

    /// The word around `index`, as a double click picks; none where there
    /// is no word.
    pub fn word_at(&self, index: usize) -> Range<usize> {
        let index = self.clamp_index(index);
        let start = self.text[..index]
            .rfind(|character| !is_word(character))
            .map_or(0, |at| at + next_len(&self.text, at));
        let end = self.text[index..]
            .find(|character| !is_word(character))
            .map_or(self.text.len(), |end| index + end);
        start..end
    }

    /// Where `range` is drawn, from the line's start: each span's start and
    /// end, left to right.
    pub fn spans(&self, range: Range<usize>) -> Vec<(f32, f32)> {
        self.boxes(range)
            .into_iter()
            .map(|[x0, _, x1, _]| (x0, x1))
            .collect()
    }
}

fn shift_run(run: &Run, y_top: f32, byte_start: usize, band: Option<(f32, f32)>) -> Option<Run> {
    let top = run.top + y_top;
    let bottom = run.bottom + y_top;
    if run.glyphs.is_empty() || band.is_some_and(|(min_y, max_y)| bottom < min_y || top > max_y) {
        return None;
    }
    let mut shifted = run.clone();
    shifted.top = top;
    shifted.bottom = bottom;
    if y_top != 0.0 || byte_start != 0 {
        for glyph in &mut shifted.glyphs {
            glyph.y += y_top;
            glyph.start += byte_start;
            glyph.end += byte_start;
        }
    }
    Some(shifted)
}

fn shift_spot(
    spot: &Spot,
    y_top: f32,
    byte_start: usize,
    band: Option<(f32, f32)>,
) -> Option<Spot> {
    let top = spot.top + y_top;
    let bottom = spot.bottom + y_top;
    band.is_none_or(|(min_y, max_y)| bottom >= min_y && top <= max_y)
        .then(|| Spot {
            left: spot.left,
            top,
            right: spot.right,
            bottom,
            text: (spot.text.start + byte_start)..(spot.text.end + byte_start),
            underline: spot.underline + y_top,
            underline_size: spot.underline_size,
            strikethrough: spot.strikethrough + y_top,
            strikethrough_size: spot.strikethrough_size,
        })
}

fn clamp_single_paragraph_spans(len: usize, spans: &[StyleSpan]) -> Vec<StyleSpan> {
    spans
        .iter()
        .filter_map(|span| {
            let end = span.range.end.min(len);
            (span.range.start < end).then(|| StyleSpan {
                range: span.range.start..end,
                weight: span.weight,
                italic: span.italic,
                monospace: span.monospace,
                font_family: span.font_family.clone(),
                font_size: span.font_size,
            })
        })
        .collect()
}

fn partition_paragraph_spans(slices: &[&str], spans: &[StyleSpan]) -> Vec<Vec<StyleSpan>> {
    let mut out = vec![Vec::new(); slices.len()];
    if spans.is_empty() || slices.is_empty() {
        return out;
    }
    let mut starts = Vec::with_capacity(slices.len());
    let mut offset = 0_usize;
    for slice in slices {
        starts.push(offset);
        offset += slice.len() + 1;
    }
    for span in spans {
        if span.range.start >= span.range.end {
            continue;
        }
        let first = starts
            .partition_point(|&start| start <= span.range.start)
            .saturating_sub(1);
        for idx in first..slices.len() {
            let byte_start = starts[idx];
            if byte_start >= span.range.end {
                break;
            }
            let start = span.range.start.max(byte_start);
            let end = span.range.end.min(byte_start + slices[idx].len());
            if start < end {
                out[idx].push(StyleSpan {
                    range: (start - byte_start)..(end - byte_start),
                    weight: span.weight,
                    italic: span.italic,
                    monospace: span.monospace,
                    font_family: span.font_family.clone(),
                    font_size: span.font_size,
                });
            }
        }
    }
    out
}

fn is_word(character: char) -> bool {
    character.is_alphanumeric() || character == '_'
}

fn next_len(text: &str, at: usize) -> usize {
    text[at..].chars().next().map_or(0, char::len_utf8)
}

#[cfg(test)]
mod tests;
