//! Flat visible-range find-match index reused across code editor paints.

use crate::code_editor::{
    MatchIndex,
    buffer::{CodeBuffer, CodeMatch, CodePos},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct LineMatch {
    pub(super) start_col: usize,
    pub(super) end_col: usize,
    pub(super) active: bool,
}

#[derive(Default)]
pub(super) struct VisibleMatches {
    first_vis: usize,
    line_count: usize,
    offsets: Vec<usize>,
    cursors: Vec<usize>,
    segments: Vec<LineMatch>,
}

fn ordered_match(hit: &CodeMatch) -> (CodePos, CodePos) {
    if hit.start <= hit.end {
        (hit.start, hit.end)
    } else {
        (hit.end, hit.start)
    }
}

fn visible_match_window(
    matches: &[CodeMatch],
    index: MatchIndex,
    first_vis: usize,
    last_vis: usize,
) -> (usize, &[CodeMatch]) {
    if !index.sorted {
        return (0, matches);
    }
    let start_idx = matches
        .partition_point(|hit| hit.start.line.saturating_add(index.max_line_span) < first_vis);
    let tail = &matches[start_idx..];
    let end_rel = tail.partition_point(|hit| hit.start.line <= last_vis);
    (start_idx, &tail[..end_rel])
}

impl VisibleMatches {
    pub(super) fn collect(
        &mut self,
        matches: &[CodeMatch],
        index: MatchIndex,
        active: Option<usize>,
        line_tops: &[(usize, f32, f32)],
        buffer: &CodeBuffer,
    ) {
        self.first_vis = 0;
        self.line_count = 0;
        self.offsets.clear();
        self.cursors.clear();
        self.segments.clear();
        if matches.is_empty() || line_tops.is_empty() {
            return;
        }
        let first_vis = line_tops[0].0;
        let last_vis = line_tops[line_tops.len() - 1].0;
        let Some(span) = last_vis
            .checked_sub(first_vis)
            .and_then(|diff| diff.checked_add(1))
        else {
            return;
        };
        let (start_idx, window) = visible_match_window(matches, index, first_vis, last_vis);
        if window.is_empty() {
            return;
        }
        self.offsets.resize(span + 1, 0);
        let mut total = 0_usize;
        for hit in window {
            let (start, end) = ordered_match(hit);
            if end.line < first_vis || start.line > last_vis {
                continue;
            }
            for line_idx in start.line.max(first_vis)..=end.line.min(last_vis) {
                self.offsets[line_idx - first_vis + 1] += 1;
                total += 1;
            }
        }
        if total == 0 {
            self.offsets.clear();
            return;
        }
        let mut sum = 0_usize;
        for offset in &mut self.offsets[1..] {
            sum += *offset;
            *offset = sum;
        }
        self.cursors.extend_from_slice(&self.offsets[..span]);
        self.segments.resize(
            total,
            LineMatch {
                start_col: 0,
                end_col: 0,
                active: false,
            },
        );
        self.scatter(window, start_idx, active, (first_vis, last_vis), buffer);
        self.first_vis = first_vis;
        self.line_count = span;
    }

    fn scatter(
        &mut self,
        window: &[CodeMatch],
        start_idx: usize,
        active: Option<usize>,
        (first_vis, last_vis): (usize, usize),
        buffer: &CodeBuffer,
    ) {
        for (rel_idx, hit) in window.iter().enumerate() {
            let (start, end) = ordered_match(hit);
            if end.line < first_vis || start.line > last_vis {
                continue;
            }
            let is_active = active == Some(start_idx + rel_idx);
            for line_idx in start.line.max(first_vis)..=end.line.min(last_vis) {
                let line_len = buffer.line(line_idx).map_or(0, str::len);
                let seg_start = if line_idx == start.line { start.col } else { 0 };
                let seg_end = if line_idx == end.line {
                    end.col
                } else {
                    line_len
                };
                let slot = &mut self.cursors[line_idx - first_vis];
                self.segments[*slot] = LineMatch {
                    start_col: seg_start,
                    end_col: seg_end,
                    active: is_active,
                };
                *slot += 1;
            }
        }
    }

    pub(super) fn for_line(&self, line_idx: usize) -> &[LineMatch] {
        let Some(rel) = line_idx.checked_sub(self.first_vis) else {
            return &[];
        };
        if rel >= self.line_count {
            return &[];
        }
        &self.segments[self.offsets[rel]..self.offsets[rel + 1]]
    }

    #[cfg(test)]
    pub(super) fn storage_layout(&self) -> [usize; 6] {
        [
            self.offsets.as_ptr() as usize,
            self.offsets.capacity(),
            self.cursors.as_ptr() as usize,
            self.cursors.capacity(),
            self.segments.as_ptr() as usize,
            self.segments.capacity(),
        ]
    }
}
