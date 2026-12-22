//! Centered rows, and the views in them that give way when room runs short.

use meridian_text::Typesetter;

use super::{Grows, largest, share};
use crate::{
    tree::{Node, Place, Shown},
    view::Axis,
};

impl<M> Node<M> {
    pub(super) fn measure_centred(
        &mut self,
        axis: Axis,
        for_size: Option<f32>,
        typesetter: &mut Typesetter,
    ) -> (f32, f32) {
        let measures: Vec<(f32, f32)> = self
            .children
            .iter_mut()
            .map(|child| {
                child.measure(
                    axis,
                    (axis == Axis::Across).then_some(for_size).flatten(),
                    typesetter,
                )
            })
            .collect();
        if axis == Axis::Down {
            return measures.into_iter().fold((0.0, 0.0), largest);
        }
        let least = measures.iter().map(|measure| measure.0).sum();
        let [start, middle, end] =
            [0, 1, 2].map(|at| measures.get(at).map_or(0.0, |measure| measure.1));
        (least, 2.0 * start.max(end) + middle)
    }

    pub(super) fn allocate_centred(&mut self, whole: Place, typesetter: &mut Typesetter) {
        let prior_left_out: Vec<Vec<bool>> = self
            .children
            .iter_mut()
            .enumerate()
            .map(|(idx, child)| {
                let mut snapshot = child.snapshot_and_reset_giving();
                if idx == 1 {
                    snapshot.push(child.left_out);
                    if child.left_out {
                        child.left_out = false;
                        child.forget_measures();
                    }
                }
                snapshot
            })
            .collect();
        let mut measures = self.measure_lanes(whole.height, typesetter);
        let limits: Vec<Option<f32>> = (self.children.iter())
            .map(|child| child.layout.shrink_limit)
            .collect();
        if wanted(&measures, &limits) > whole.width {
            self.apply_lane_overflow(
                &mut measures,
                &limits,
                whole.width,
                whole.height,
                typesetter,
            );
        }
        let [start, middle, end] =
            [0, 1, 2].map(|at| measures.get(at).copied().unwrap_or_default());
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
        let (spans, hide_middle) = centred(whole.width, &measures, middle_min_pill);
        if hide_middle && let Some(middle_child) = self.children.get_mut(1) {
            middle_child.left_out = true;
        }
        for ((idx, (child, prior)), (start, end)) in self
            .children
            .iter_mut()
            .zip(&prior_left_out)
            .enumerate()
            .zip(spans)
        {
            let mut after = Vec::with_capacity(prior.len());
            child.collect_left_out(&mut after);
            if idx == 1 {
                after.push(child.left_out);
            }
            if *prior != after {
                child.unlay();
            }
            if child.left_out {
                child.place = Place {
                    x: start,
                    y: whole.y,
                    width: 0.0,
                    height: 0.0,
                };
                continue;
            }
            let place = Place {
                x: start,
                width: (end - start).max(0.0),
                ..whole
            };
            child.allocate(place, typesetter);
        }
    }

    fn snapshot_and_reset_giving(&mut self) -> Vec<bool> {
        let mut snapshot = Vec::new();
        self.collect_left_out(&mut snapshot);
        let mut rows = Vec::new();
        self.giving_rows(&mut rows);
        let mut changed = false;
        for row in rows {
            changed |= row.leave_out(&[], false);
        }
        changed |= self.collapse_emptied();
        if changed {
            self.forget_measures();
        }
        snapshot
    }

    fn measure_lanes(&mut self, height: f32, typesetter: &mut Typesetter) -> Vec<(f32, f32)> {
        self.children
            .iter_mut()
            .map(|child| child.measure(Axis::Across, Some(height), typesetter))
            .collect()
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
        let mut row_counts = Vec::with_capacity(self.children.len());
        for (lane, child) in self.children.iter().enumerate() {
            let mut rows = 0;
            child.collect_giving(lane, &mut rows, &mut giving);
            row_counts.push(rows);
        }
        giving.sort_unstable();
        let mut left: Vec<Vec<Vec<usize>>> = row_counts
            .into_iter()
            .map(|rows| vec![Vec::new(); rows])
            .collect();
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
        let mut saved = Vec::new();
        child.save_giving_state(&mut saved);
        child.drop_all_giving();
        child.collapse_emptied();
        child.forget_measures();
        let min_after = child.measure(Axis::Across, Some(height), typesetter).0;
        let mut cursor = 0;
        child.restore_giving_state(&saved, &mut cursor);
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
        let mut rows = Vec::new();
        self.giving_rows(&mut rows);
        for (row, dropped) in rows.into_iter().zip(left) {
            row.leave_out(dropped, more);
        }
        self.collapse_emptied();
        self.forget_measures();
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

    fn save_giving_state(&self, out: &mut Vec<bool>) {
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

    fn collect_left_out(&self, out: &mut Vec<bool>) {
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

    fn giving_rows<'a>(&'a mut self, rows: &mut Vec<&'a mut Self>) {
        if self.holds_giving() {
            rows.push(self);
            return;
        }
        for child in &mut self.children {
            child.giving_rows(rows);
        }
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

    fn emptied(&mut self) -> bool {
        let mut rows = Vec::new();
        self.giving_rows(&mut rows);
        !rows.is_empty()
            && rows
                .iter()
                .all(|row| row.children.iter().all(|child| child.left_out))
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
fn centred(room: f32, measures: &[(f32, f32)], middle_min_pill: f32) -> (Vec<(f32, f32)>, bool) {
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
    let spans = vec![
        (0.0, middle_at),
        (middle_at, middle_end),
        (middle_end, room),
    ]
    .into_iter()
    .take(measures.len())
    .collect();
    (spans, hide_middle)
}
