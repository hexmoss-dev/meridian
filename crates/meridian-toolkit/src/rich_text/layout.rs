//! Document preparation, segment offset mapping, hit-testing, and selection
//! geometry for [`RichText`](super::RichText).

use std::ops::Range;

use meridian_text::{InlineBoxSpec, Set, Spot, StyleSpan, Weight};

use super::{RichRun, RichSegment};
use crate::layout::text::is_word_char;

#[derive(Debug, Clone)]
pub(crate) struct SegmentEntry {
    pub(crate) run_index: usize,
    pub(crate) shaped: Range<usize>,
    pub(crate) plain: Range<usize>,
    pub(crate) is_inline_box: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct LinkEntry {
    pub(crate) shaped: Range<usize>,
    pub(crate) href: String,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct PreparedDoc {
    pub(crate) plain_text: String,
    pub(crate) shaped_text: String,
    pub(crate) style_spans: Vec<StyleSpan>,
    pub(crate) inline_boxes: Vec<InlineBoxSpec>,
    pub(crate) segments: Vec<SegmentEntry>,
    pub(crate) links: Vec<LinkEntry>,
}

impl PreparedDoc {
    pub(crate) fn from_runs(runs: &[RichRun]) -> Self {
        let mut doc = Self::default();
        for (run_index, run) in runs.iter().enumerate() {
            match run.segment() {
                RichSegment::Text { text, style } => {
                    doc.push_text_run(run_index, text, style);
                }
                RichSegment::InlineBox {
                    width,
                    ascent,
                    descent,
                    alt_text,
                    link,
                    ..
                } => {
                    doc.push_inline_box_run(
                        run_index,
                        (*width, *ascent, *descent),
                        alt_text,
                        link.as_deref(),
                    );
                }
            }
        }
        doc
    }

    fn push_text_run(&mut self, run_index: usize, text: &str, style: &super::RichStyle) {
        if text.is_empty() {
            return;
        }
        let plain_start = self.plain_text.len();
        let shaped_start = self.shaped_text.len();
        self.plain_text.push_str(text);
        self.shaped_text.push_str(text);
        let plain_end = self.plain_text.len();
        let shaped_end = self.shaped_text.len();
        self.segments.push(SegmentEntry {
            run_index,
            shaped: shaped_start..shaped_end,
            plain: plain_start..plain_end,
            is_inline_box: false,
        });
        if style.bold
            || style.italic
            || style.code
            || style.font_family.is_some()
            || style.font_size.is_some()
        {
            self.style_spans.push(StyleSpan {
                range: shaped_start..shaped_end,
                weight: style.bold.then_some(Weight::BOLD),
                italic: style.italic,
                monospace: style.code,
                font_family: style.font_family.clone(),
                font_size: style.font_size,
            });
        }
        if let Some(href) = &style.link {
            self.links.push(LinkEntry {
                shaped: shaped_start..shaped_end,
                href: href.clone(),
            });
        }
    }

    fn push_inline_box_run(
        &mut self,
        run_index: usize,
        (width, ascent, descent): (f32, f32, f32),
        alt_text: &str,
        link: Option<&str>,
    ) {
        let plain_start = self.plain_text.len();
        let shaped_start = self.shaped_text.len();
        self.plain_text.push_str(alt_text);
        self.shaped_text.push('\u{FFFC}');
        let plain_end = self.plain_text.len();
        let shaped_end = self.shaped_text.len();
        self.segments.push(SegmentEntry {
            run_index,
            shaped: shaped_start..shaped_end,
            plain: plain_start..plain_end,
            is_inline_box: true,
        });
        self.inline_boxes.push(InlineBoxSpec {
            id: run_index as u64,
            index: shaped_start,
            width,
            ascent,
            descent,
        });
        if let Some(href) = link {
            self.links.push(LinkEntry {
                shaped: shaped_start..shaped_end,
                href: href.to_owned(),
            });
        }
    }

    pub(crate) fn segment_for_shaped(&self, byte_start: usize) -> Option<&SegmentEntry> {
        let idx = self
            .segments
            .partition_point(|seg| seg.shaped.end <= byte_start);
        self.segments
            .get(idx)
            .filter(|seg| seg.shaped.start <= byte_start && byte_start < seg.shaped.end)
    }

    pub(crate) fn extract_plain(&self, runs: &[RichRun], shaped_range: Range<usize>) -> String {
        let mut out = String::new();
        for seg in &self.segments {
            if seg.shaped.end <= shaped_range.start {
                continue;
            }
            if seg.shaped.start >= shaped_range.end {
                break;
            }
            if seg.is_inline_box {
                out.push_str(runs[seg.run_index].text_content());
            } else {
                let start = seg.shaped.start.max(shaped_range.start);
                let end = seg.shaped.end.min(shaped_range.end);
                if let Some(slice) = self.shaped_text.get(start..end) {
                    out.push_str(slice);
                }
            }
        }
        out
    }

    pub(crate) fn plain_range_to_shaped(&self, plain_range: Range<usize>) -> Vec<Range<usize>> {
        if plain_range.start >= plain_range.end {
            return Vec::new();
        }
        let mut out = Vec::new();
        for seg in &self.segments {
            if seg.plain.is_empty() || seg.plain.end <= plain_range.start {
                continue;
            }
            if seg.plain.start >= plain_range.end {
                break;
            }
            if seg.is_inline_box {
                out.push(seg.shaped.clone());
            } else {
                let overlap_start = seg.plain.start.max(plain_range.start);
                let overlap_end = seg.plain.end.min(plain_range.end);
                let s0 = seg.shaped.start + (overlap_start - seg.plain.start);
                let s1 = seg.shaped.start + (overlap_end - seg.plain.start);
                if s0 < s1 {
                    out.push(s0..s1);
                }
            }
        }
        out
    }
}

pub(crate) fn layout_equal(a: &[RichRun], b: &[RichRun]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter()
        .zip(b)
        .all(|(left, right)| match (left.segment(), right.segment()) {
            (
                RichSegment::Text {
                    text: lt,
                    style: ls,
                },
                RichSegment::Text {
                    text: rt,
                    style: rs,
                },
            ) => {
                lt == rt
                    && ls.bold == rs.bold
                    && ls.italic == rs.italic
                    && ls.code == rs.code
                    && ls.font_family == rs.font_family
                    && ls.font_size.map(f32::to_bits) == rs.font_size.map(f32::to_bits)
            }
            (
                RichSegment::InlineBox {
                    width: lw,
                    ascent: la,
                    descent: ld,
                    alt_text: lalt,
                    ..
                },
                RichSegment::InlineBox {
                    width: rw,
                    ascent: ra,
                    descent: rd,
                    alt_text: ralt,
                    ..
                },
            ) => {
                lw.to_bits() == rw.to_bits()
                    && la.to_bits() == ra.to_bits()
                    && ld.to_bits() == rd.to_bits()
                    && lalt == ralt
            }
            _ => false,
        })
}

pub(crate) fn spot_byte_at(set: &Set, shaped_len: usize, (x, y): (f32, f32)) -> usize {
    let spots: Vec<&Spot> = set
        .spots
        .iter()
        .filter(|spot| !spot.text.is_empty())
        .collect();
    if spots.is_empty() {
        return 0;
    }
    let best_line_top = nearest_line_top(&spots, y);
    let mut best = None;
    let mut nearest_col = f32::INFINITY;
    for spot in spots
        .into_iter()
        .filter(|spot| (spot.top - best_line_top).abs() < 1.0)
    {
        let gap = if x < spot.left {
            spot.left - x
        } else if x > spot.right {
            x - spot.right
        } else {
            0.0
        };
        if gap < nearest_col {
            nearest_col = gap;
            best = Some(spot);
        }
    }
    let Some(best) = best else {
        return 0;
    };
    let mid = f32::midpoint(best.left, best.right);
    if x >= mid {
        best.text.end.min(shaped_len)
    } else {
        best.text.start.min(shaped_len)
    }
}

fn nearest_line_top(spots: &[&Spot], y: f32) -> f32 {
    let mut nearest_gap = f32::INFINITY;
    let mut best_top = spots[0].top;
    for spot in spots {
        let gap = if y < spot.top {
            spot.top - y
        } else if y > spot.bottom {
            y - spot.bottom
        } else {
            0.0
        };
        if gap < nearest_gap {
            nearest_gap = gap;
            best_top = spot.top;
        }
    }
    best_top
}

pub(crate) fn select_word_range(shaped_text: &str, at: usize) -> Option<(usize, usize)> {
    if shaped_text.is_empty() {
        return None;
    }
    let clamped = shaped_text.floor_char_boundary(at.min(shaped_text.len()));
    if let Some(ch) = shaped_text[clamped..].chars().next()
        && ch == '\u{FFFC}'
    {
        return Some((clamped, clamped + ch.len_utf8()));
    }
    if clamped > 0
        && let Some((prev_idx, ch)) = shaped_text[..clamped].char_indices().next_back()
        && ch == '\u{FFFC}'
        && !shaped_text[clamped..]
            .chars()
            .next()
            .is_some_and(is_word_char)
    {
        return Some((prev_idx, clamped));
    }
    let start = shaped_text[..clamped]
        .char_indices()
        .rev()
        .take_while(|&(_, c)| is_word_char(c))
        .last()
        .map_or(clamped, |(idx, _)| idx);
    let end = shaped_text[clamped..]
        .char_indices()
        .take_while(|&(_, c)| is_word_char(c))
        .last()
        .map_or(clamped, |(idx, c)| clamped + idx + c.len_utf8());
    (start < end).then_some((start, end))
}

#[derive(Default)]
pub(crate) struct SpotIndex {
    order: Option<OrderedSpots>,
}

struct OrderedSpots {
    indices: Vec<usize>,
    prefix_max_end: Vec<usize>,
}

impl SpotIndex {
    pub(crate) fn from_spots(spots: &[Spot]) -> Self {
        let sorted = spots.windows(2).all(|pair| {
            pair[0].text.start <= pair[1].text.start && pair[0].text.end <= pair[1].text.end
        });
        if sorted {
            return Self { order: None };
        }
        let mut indices: Vec<usize> = spots
            .iter()
            .enumerate()
            .filter_map(|(idx, spot)| (!spot.text.is_empty()).then_some(idx))
            .collect();
        indices.sort_by_key(|&idx| (spots[idx].text.start, spots[idx].text.end));
        let mut prefix_max_end = Vec::with_capacity(indices.len());
        let mut max_end = 0_usize;
        for &idx in &indices {
            max_end = max_end.max(spots[idx].text.end);
            prefix_max_end.push(max_end);
        }
        Self {
            order: Some(OrderedSpots {
                indices,
                prefix_max_end,
            }),
        }
    }
}

fn push_spot_box(line_boxes: &mut Vec<[f32; 4]>, spot: &Spot) {
    if let Some(last) = line_boxes.last_mut()
        && (last[1] - spot.top).abs() < 1.0
        && (last[3] - spot.bottom).abs() < 1.0
    {
        last[0] = last[0].min(spot.left);
        last[2] = last[2].max(spot.right);
    } else {
        line_boxes.push([spot.left, spot.top, spot.right, spot.bottom]);
    }
}

pub(crate) fn merged_spot_boxes(
    spots: &[Spot],
    index: &SpotIndex,
    ranges: &[Range<usize>],
) -> Vec<[f32; 4]> {
    let mut boxes: Vec<[f32; 4]> = Vec::new();
    for range in ranges {
        if range.start >= range.end {
            continue;
        }
        let mut line_boxes: Vec<[f32; 4]> = Vec::new();
        match &index.order {
            None => {
                let first = spots.partition_point(|spot| spot.text.end <= range.start);
                for spot in &spots[first..] {
                    if spot.text.start >= range.end {
                        break;
                    }
                    if !spot.text.is_empty() && spot.text.end > range.start {
                        push_spot_box(&mut line_boxes, spot);
                    }
                }
            }
            Some(ordered) => {
                let first = ordered
                    .prefix_max_end
                    .partition_point(|&max_end| max_end <= range.start);
                for &idx in &ordered.indices[first..] {
                    let spot = &spots[idx];
                    if spot.text.start >= range.end {
                        break;
                    }
                    if spot.text.end > range.start {
                        push_spot_box(&mut line_boxes, spot);
                    }
                }
            }
        }
        boxes.extend(line_boxes);
    }
    boxes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_spot(range: Range<usize>, left: f32, right: f32, line: u32) -> Spot {
        let top = (line as f32) * 20.0;
        Spot {
            text: range,
            left,
            right,
            top,
            bottom: top + 18.0,
            underline: top + 16.0,
            underline_size: 1.0,
            strikethrough: top + 9.0,
            strikethrough_size: 1.0,
        }
    }

    #[test]
    fn merged_spot_boxes_binary_searches_sorted_and_rtl_spots() {
        // Sorted LTR spots across two lines plus an empty ellipsis spot.
        let ltr = vec![
            make_spot(0..4, 0.0, 32.0, 0),
            make_spot(4..8, 32.0, 64.0, 0),
            make_spot(8..8, 64.0, 72.0, 0),
            make_spot(8..12, 0.0, 36.0, 1),
            make_spot(12..16, 36.0, 72.0, 1),
        ];
        let ltr_index = SpotIndex::from_spots(&ltr);
        assert!(
            ltr_index.order.is_none(),
            "sorted LTR spots must stay zero-allocation"
        );
        assert_eq!(
            merged_spot_boxes(&ltr, &ltr_index, std::slice::from_ref(&(2..14))),
            vec![[0.0, 0.0, 64.0, 18.0], [0.0, 20.0, 72.0, 38.0]]
        );
        assert_eq!(
            merged_spot_boxes(&ltr, &ltr_index, std::slice::from_ref(&(20..25))),
            Vec::<[f32; 4]>::new()
        );

        // Visually reversed RTL spots on one line followed by a second line.
        let rtl = vec![
            make_spot(4..8, 10.0, 40.0, 0),
            make_spot(0..4, 40.0, 70.0, 0),
            make_spot(8..12, 20.0, 50.0, 1),
        ];
        let rtl_index = SpotIndex::from_spots(&rtl);
        assert!(rtl_index.order.is_some());
        assert_eq!(
            merged_spot_boxes(&rtl, &rtl_index, std::slice::from_ref(&(0..8))),
            vec![[10.0, 0.0, 70.0, 18.0]]
        );
        assert_eq!(
            merged_spot_boxes(&rtl, &rtl_index, std::slice::from_ref(&(6..10))),
            vec![[10.0, 0.0, 40.0, 18.0], [20.0, 20.0, 50.0, 38.0]]
        );
    }
}
