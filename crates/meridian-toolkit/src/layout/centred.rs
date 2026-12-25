//! Centered rows, and the views in them that give way when room runs short.

use meridian_text::Typesetter;

use super::{Grows, largest, share};
use crate::{
    tree::{Node, Place, Shown},
    view::Axis,
};

const LANES: usize = 3;
const INLINE_FLAGS: usize = 32;

enum Flags {
    Inline {
        buf: [bool; INLINE_FLAGS],
        len: usize,
    },
    Heap(Vec<bool>),
}

impl Flags {
    const fn new() -> Self {
        Self::Inline {
            buf: [false; INLINE_FLAGS],
            len: 0,
        }
    }

    fn len(&self) -> usize {
        match self {
            Self::Inline { len, .. } => *len,
            Self::Heap(vec) => vec.len(),
        }
    }

    fn clear(&mut self) {
        match self {
            Self::Inline { len, .. } => *len = 0,
            Self::Heap(vec) => vec.clear(),
        }
    }

    fn push(&mut self, value: bool) {
        match self {
            Self::Inline { buf, len } if *len < INLINE_FLAGS => {
                buf[*len] = value;
                *len += 1;
            }
            Self::Inline { buf, len } => {
                let mut vec = Vec::with_capacity(INLINE_FLAGS * 2);
                vec.extend_from_slice(&buf[..*len]);
                vec.push(value);
                *self = Self::Heap(vec);
            }
            Self::Heap(vec) => vec.push(value),
        }
    }

    fn as_slice(&self) -> &[bool] {
        match self {
            Self::Inline { buf, len } => &buf[..*len],
            Self::Heap(vec) => vec,
        }
    }
}

impl<M> Node<M> {
    pub(super) fn measure_centred(
        &mut self,
        axis: Axis,
        for_size: Option<f32>,
        typesetter: &mut Typesetter,
    ) -> (f32, f32) {
        let mut measures = [(0.0_f32, 0.0_f32); LANES];
        let count = self.children.len().min(LANES);
        let across = (axis == Axis::Across).then_some(for_size).flatten();
        for (slot, child) in measures[..count].iter_mut().zip(&mut self.children) {
            *slot = child.measure(axis, across, typesetter);
        }
        if axis == Axis::Down {
            return measures[..count].iter().copied().fold((0.0, 0.0), largest);
        }
        let least = measures[..count].iter().map(|measure| measure.0).sum();
        let [start, middle, end] = measures.map(|measure| measure.1);
        (least, 2.0 * start.max(end) + middle)
    }

    pub(super) fn allocate_centred(&mut self, whole: Place, typesetter: &mut Typesetter) {
        let count = self.children.len().min(LANES);
        let mut prior = Flags::new();
        let mut prior_ranges = [(0_usize, 0_usize); LANES];
        for (idx, child) in self.children.iter_mut().take(count).enumerate() {
            let lo = prior.len();
            child.snapshot_and_reset_giving(&mut prior);
            if idx == 1 {
                prior.push(child.left_out);
                if child.left_out {
                    child.left_out = false;
                    child.forget_measures();
                }
            }
            prior_ranges[idx] = (lo, prior.len());
        }
        let mut measures = self.measure_lanes(whole.height, typesetter);
        let mut limits = [None; LANES];
        for (slot, child) in limits[..count].iter_mut().zip(&self.children) {
            *slot = child.layout.shrink_limit;
        }
        if wanted(&measures[..count], &limits[..count]) > whole.width {
            self.apply_lane_overflow(
                &mut measures[..count],
                &limits[..count],
                whole.width,
                whole.height,
                typesetter,
            );
        }
        let [start, middle, end] = measures;
        let start_after = self.lane_min_after_all_overflow(0, start.0, whole.height, typesetter);
        let end_after = self.lane_min_after_all_overflow(2, end.0, whole.height, typesetter);
        if let Shown::Centred(fit) = &mut self.shown {
            fit.middle_available = (whole.width - start_after - end_after).max(0.0);
            fit.middle_natural = middle.1.ceil();
        }
        let middle_min_pill = self.children.get(1).map_or(0.0, |child| {
            if child.layout.least[0] > 0.0 {
                child.layout.least[0] + child.layout.margin.along(Axis::Across)
            } else {
                0.0
            }
        });
        let (spans, hide_middle) = centred(whole.width, &measures[..count], middle_min_pill);
        if hide_middle && let Some(middle_child) = self.children.get_mut(1) {
            middle_child.left_out = true;
        }
        self.place_lanes(whole, count, spans, &prior, prior_ranges, typesetter);
    }

    fn place_lanes(
        &mut self,
        whole: Place,
        count: usize,
        spans: [(f32, f32); LANES],
        prior: &Flags,
        prior_ranges: [(usize, usize); LANES],
        typesetter: &mut Typesetter,
    ) {
        let mut after = Flags::new();
        for ((idx, child), (span_start, span_end)) in
            self.children.iter_mut().take(count).enumerate().zip(spans)
        {
            after.clear();
            child.collect_left_out(&mut after);
            if idx == 1 {
                after.push(child.left_out);
            }
            let (lo, hi) = prior_ranges[idx];
            if &prior.as_slice()[lo..hi] != after.as_slice() {
                child.unlay();
            }
            if child.left_out {
                child.place = Place {
                    x: span_start,
                    y: whole.y,
                    width: 0.0,
                    height: 0.0,
                };
                continue;
            }
            let place = Place {
                x: span_start,
                width: (span_end - span_start).max(0.0),
                ..whole
            };
            child.allocate(place, typesetter);
        }
    }

    fn snapshot_and_reset_giving(&mut self, snapshot: &mut Flags) {
        self.collect_left_out(snapshot);
        let mut changed = self.reset_giving_rows();
        changed |= self.collapse_emptied();
        if changed {
            self.forget_measures();
        }
    }

    fn reset_giving_rows(&mut self) -> bool {
        if self.holds_giving() {
            return self.leave_out(&[], false);
        }
        let mut changed = false;
        for child in &mut self.children {
            changed |= child.reset_giving_rows();
        }
        changed
    }

    fn measure_lanes(&mut self, height: f32, typesetter: &mut Typesetter) -> [(f32, f32); LANES] {
        let mut measures = [(0.0_f32, 0.0_f32); LANES];
        for (slot, child) in measures.iter_mut().zip(&mut self.children) {
            *slot = child.measure(Axis::Across, Some(height), typesetter);
        }
        measures
    }

    fn apply_lane_overflow(
        &mut self,
        measures: &mut [(f32, f32)],
        limits: &[Option<f32>],
        width: f32,
        height: f32,
        typesetter: &mut Typesetter,
    ) {
        let mut giving = Vec::new();
        let mut row_counts = [0_usize; LANES];
        for (lane, child) in self.children.iter().take(LANES).enumerate() {
            let mut rows = 0;
            child.collect_giving(lane, &mut rows, &mut giving);
            row_counts[lane] = rows;
        }
        giving.sort_unstable();
        let mut left: [Vec<Vec<usize>>; LANES] = row_counts.map(|rows| vec![Vec::new(); rows]);
        for (_, lane, row, at) in giving {
            if wanted(measures, limits) <= width {
                break;
            }
            left[lane][row].push(at);
            self.children[lane].apply_left_out(&left[lane]);
            // Re-measuring the lane captures exact freed room when
            // `collapse_when_empty` removes a pill's padding, floor, and lane gap.
            measures[lane] = self.children[lane].measure(Axis::Across, Some(height), typesetter);
        }
    }

    fn lane_min_after_all_overflow(
        &mut self,
        lane: usize,
        current_min: f32,
        height: f32,
        typesetter: &mut Typesetter,
    ) -> f32 {
        let Some(child) = self.children.get_mut(lane) else {
            return 0.0;
        };
        if !child.has_visible_giving() {
            return current_min;
        }
        let mut saved = Flags::new();
        child.save_giving_state(&mut saved);
        child.drop_all_giving();
        child.collapse_emptied();
        child.forget_measures();
        let min_after = child.measure(Axis::Across, Some(height), typesetter).0;
        let mut cursor = 0;
        child.restore_giving_state(saved.as_slice(), &mut cursor);
        child.collapse_emptied();
        child.forget_measures();
        let _ = child.measure(Axis::Across, Some(height), typesetter);
        min_after
    }

    fn collect_giving(
        &self,
        lane: usize,
        row_index: &mut usize,
        out: &mut Vec<(u32, usize, usize, usize)>,
    ) {
        if self.holds_giving() {
            let row = *row_index;
            *row_index += 1;
            for (at, child) in self.children.iter().enumerate() {
                if let Some(rank) = child.layout.gives_way {
                    out.push((rank, lane, row, at));
                }
            }
            return;
        }
        for child in &self.children {
            child.collect_giving(lane, row_index, out);
        }
    }

    fn apply_left_out(&mut self, left: &[Vec<usize>]) {
        let more = left.iter().any(|row| !row.is_empty());
        let mut cursor = 0;
        self.apply_left_out_rows(left, more, &mut cursor);
        self.collapse_emptied();
        self.forget_measures();
    }

    fn apply_left_out_rows(&mut self, left: &[Vec<usize>], more: bool, cursor: &mut usize) {
        if self.holds_giving() {
            if let Some(dropped) = left.get(*cursor) {
                self.leave_out(dropped, more);
            }
            *cursor += 1;
            return;
        }
        for child in &mut self.children {
            child.apply_left_out_rows(left, more, cursor);
        }
    }

    fn has_visible_giving(&self) -> bool {
        if self.holds_giving() {
            return self
                .children
                .iter()
                .any(|child| child.layout.gives_way.is_some() && !child.left_out);
        }
        self.children.iter().any(Self::has_visible_giving)
    }

    fn save_giving_state(&self, out: &mut Flags) {
        if self.holds_giving() {
            for child in &self.children {
                out.push(child.left_out);
            }
            return;
        }
        for child in &self.children {
            child.save_giving_state(out);
        }
    }

    fn drop_all_giving(&mut self) {
        if self.holds_giving() {
            for child in &mut self.children {
                if child.layout.for_left_out {
                    child.left_out = false;
                } else if child.layout.gives_way.is_some() {
                    child.left_out = true;
                }
            }
            return;
        }
        for child in &mut self.children {
            child.drop_all_giving();
        }
    }

    fn restore_giving_state(&mut self, saved: &[bool], cursor: &mut usize) {
        if self.holds_giving() {
            for child in &mut self.children {
                if let Some(&was) = saved.get(*cursor) {
                    child.left_out = was;
                    *cursor += 1;
                }
            }
            return;
        }
        for child in &mut self.children {
            child.restore_giving_state(saved, cursor);
        }
    }

    fn collect_left_out(&self, out: &mut Flags) {
        if self.layout.collapses {
            out.push(self.left_out);
        }
        if self.holds_giving() {
            for child in &self.children {
                out.push(child.left_out);
            }
            return;
        }
        for child in &self.children {
            child.collect_left_out(out);
        }
    }

    fn holds_giving(&self) -> bool {
        matches!(self.shown, Shown::Boxed { .. })
            && self
                .children
                .iter()
                .any(|child| child.layout.gives_way.is_some() || child.layout.for_left_out)
    }

    fn leave_out(&mut self, left: &[usize], more: bool) -> bool {
        let mut changed = false;
        for (at, child) in self.children.iter_mut().enumerate() {
            let left_out = if child.layout.for_left_out {
                !more
            } else {
                left.contains(&at)
            };
            changed |= child.left_out != left_out;
            child.left_out = left_out;
        }
        changed
    }

    fn collapse_emptied(&mut self) -> bool {
        let mut changed = false;
        for child in &mut self.children {
            if child.layout.collapses {
                let emptied = child.emptied();
                changed |= child.left_out != emptied;
                child.left_out = emptied;
            }
            changed |= child.collapse_emptied();
        }
        changed
    }

    /// Forgets how much room it and all in it were measured to take.
    fn forget_measures(&mut self) {
        self.measured.clear();
        for child in &mut self.children {
            child.forget_measures();
        }
    }

    fn emptied_state(&self) -> (bool, bool) {
        if self.holds_giving() {
            return (true, self.children.iter().all(|child| child.left_out));
        }
        let mut has_row = false;
        let mut all_left_out = true;
        for child in &self.children {
            let (child_has, child_left_out) = child.emptied_state();
            has_row |= child_has;
            all_left_out &= child_left_out;
        }
        (has_row, all_left_out)
    }

    fn emptied(&self) -> bool {
        let (has_row, all_left_out) = self.emptied_state();
        has_row && all_left_out
    }
}

/// How much room a centered row's start, middle and end measured as
/// `measures`, least and natural, want before what gives way in them
/// leaves: their least, or for one with a limit, its natural width up to
/// that.
fn wanted(measures: &[(f32, f32)], limits: &[Option<f32>]) -> f32 {
    measures
        .iter()
        .zip(limits)
        .map(|(&(least, natural), limit)| match limit {
            Some(limit) => least.max(natural.min(*limit)),
            None => least,
        })
        .sum()
}

/// Where a start, a middle and an end measured as `measures` start and
/// end across `room`: the middle in the middle unless that crowds an end,
/// each end given non-overlapping room up to it. When `middle_min_pill` is
/// positive and remaining space cannot hold it, the middle is hidden rather
/// than compressed narrower than a circle.
fn centred(
    room: f32,
    measures: &[(f32, f32)],
    middle_min_pill: f32,
) -> ([(f32, f32); LANES], bool) {
    let [start, middle, end] = [0, 1, 2].map(|at| measures.get(at).copied().unwrap_or_default());
    let start_min = start.0.ceil();
    let end_min = end.0.ceil();
    let available = (room - start_min - end_min).max(0.0).floor();
    let hide_middle = middle_min_pill > 0.0 && available < middle_min_pill.ceil();
    let middle_width = if hide_middle {
        0.0
    } else {
        middle.1.ceil().min(available)
    };
    let sides = (room - middle_width).max(0.0);
    let raw_middle_at = if start.1 + end.1 <= sides {
        ((room - middle_width) / 2.0).clamp(start.1, (room - end.1 - middle_width).max(start.1))
    } else if start_min + end_min <= sides {
        share(sides, &[start, end], &[Grows::Not, Grows::Not])[0]
    } else if start_min + end_min > 0.0 {
        (sides - end_min).max(0.0)
    } else {
        0.0
    };
    let min_at = if start_min + end_min <= sides {
        start_min
    } else {
        0.0
    };
    let max_at = if start_min + end_min <= sides {
        (room - end_min - middle_width).max(min_at)
    } else {
        sides
    };
    let middle_at = raw_middle_at.round().clamp(min_at, max_at);
    let middle_end = (middle_at + middle_width).round().clamp(middle_at, room);
    (
        [
            (0.0, middle_at),
            (middle_at, middle_end),
            (middle_end, room),
        ],
        hide_middle,
    )
}

#[cfg(test)]
mod tests;
