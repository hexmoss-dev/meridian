//! Retained lazy grid and lazy list virtualization state.

use std::rc::Rc;

use meridian_canvas::Rect;

use crate::view::{Axis, Key, ScrollTo, View};

pub(crate) type Build<M> = Rc<dyn Fn(usize) -> View<M>>;

pub(crate) struct Lazy<M> {
    pub(crate) columns: usize,
    pub(crate) fit: Option<(usize, usize)>,
    pub(crate) kept_width: bool,
    pub(crate) laid_columns: usize,
    pub(crate) scroll_to: Option<(Key, ScrollTo)>,
    pub(crate) scrolled: Option<Key>,
    pub(crate) count: usize,
    pub(crate) cell: [f32; 2],
    pub(crate) spacing: [f32; 2],
    pub(crate) build: Build<M>,
    pub(crate) built: Vec<usize>,
    pub(crate) rebuild: bool,
    pub(crate) band: Option<Rect>,
    pub(crate) raised: Option<usize>,
    pub(crate) laid_window: Option<(Axis, u32, u32)>,
    pub(crate) laid_raised: Option<usize>,
    #[cfg(debug_assertions)]
    pub(crate) warned_unbounded: bool,
}

pub(crate) struct LazyRows<M> {
    pub(crate) count: usize,
    pub(crate) estimated: f32,
    pub(crate) spacing: f32,
    pub(crate) scroll_to: Option<(Key, ScrollTo)>,
    pub(crate) scrolled: Option<Key>,
    pub(crate) build: Build<M>,
    pub(crate) built: Vec<usize>,
    pub(crate) rebuild: bool,
    pub(crate) heights: Vec<Option<f32>>,
    pub(crate) known_sum: f32,
    pub(crate) known_count: usize,
    pub(crate) laid_width: Option<u32>,
    pub(crate) laid_window: Option<(Axis, u32, u32)>,
    pub(crate) heights_changed: bool,
    #[cfg(debug_assertions)]
    pub(crate) warned_unbounded: bool,
    #[cfg(test)]
    pub(crate) recompute_calls: u64,
}

impl<M> LazyRows<M> {
    pub(crate) fn lays_out_as(&self, other: &Self) -> bool {
        self.count == other.count
            && self.estimated.to_bits() == other.estimated.to_bits()
            && self.spacing.to_bits() == other.spacing.to_bits()
    }

    pub(crate) fn row_height(&self, index: usize) -> f32 {
        self.heights
            .get(index)
            .and_then(|height| *height)
            .unwrap_or(self.estimated)
    }

    pub(crate) fn set_height(&mut self, index: usize, height: f32) -> bool {
        let Some(slot) = self.heights.get_mut(index) else {
            return false;
        };
        if slot.map(f32::to_bits) == Some(height.to_bits()) {
            return false;
        }
        let prev_effective = slot.unwrap_or(self.estimated);
        if let Some(prev) = *slot {
            self.known_sum += height - prev;
        } else {
            self.known_sum += height;
            self.known_count += 1;
        }
        *slot = Some(height);
        if prev_effective.to_bits() != height.to_bits() {
            self.heights_changed = true;
            return true;
        }
        false
    }

    pub(crate) fn clear_heights_outside(&mut self, keep: &std::ops::Range<usize>) {
        let len = self.heights.len();
        let start = keep.start.min(len);
        let end = keep.end.min(len).max(start);
        let (before, rest) = self.heights.split_at_mut(start);
        let (kept, after) = rest.split_at_mut(end - start);
        let mut cleared_any = false;
        let mut effective_changed = false;
        for slot in before.iter_mut().chain(after.iter_mut()) {
            if let Some(prev) = slot.take() {
                cleared_any = true;
                effective_changed |= prev.to_bits() != self.estimated.to_bits();
            }
        }
        if cleared_any {
            let mut sum = 0.0_f32;
            let mut known = 0_usize;
            for height in kept.iter().flatten() {
                sum += *height;
                known += 1;
            }
            self.known_sum = sum;
            self.known_count = known;
            if effective_changed {
                self.heights_changed = true;
            }
        }
    }

    pub(crate) fn clear_collapsed_heights(&mut self) {
        let mut cleared = false;
        let mut effective_changed = false;
        for slot in &mut self.heights {
            if let Some(prev) = *slot
                && prev <= 0.0
            {
                *slot = None;
                cleared = true;
                effective_changed |= prev.to_bits() != self.estimated.to_bits();
            }
        }
        if cleared {
            self.recompute_known();
            if effective_changed {
                self.heights_changed = true;
            }
        }
    }

    pub(crate) fn recompute_known(&mut self) {
        #[cfg(test)]
        {
            self.recompute_calls += 1;
        }
        let mut sum = 0.0_f32;
        let mut known = 0_usize;
        for height in self.heights.iter().flatten() {
            sum += *height;
            known += 1;
        }
        self.known_sum = sum;
        self.known_count = known;
    }

    pub(crate) fn total_height(&self) -> f32 {
        if self.count == 0 {
            return 0.0;
        }
        let unknown = self.count.saturating_sub(self.known_count);
        let rows = self.known_sum + self.estimated * unknown as f32;
        rows + self.spacing * self.count.saturating_sub(1) as f32
    }

    pub(crate) fn offset_of(&self, index: usize) -> f32 {
        let end = index.min(self.count);
        let rows: f32 = (0..end).map(|at| self.row_height(at)).sum();
        rows + self.spacing * end as f32
    }

    pub(crate) fn visible_range(&self, start: f32, end: f32) -> std::ops::Range<usize> {
        if self.count == 0 {
            return 0..0;
        }
        let mut y = 0.0_f32;
        let mut first = self.count;
        let mut last = self.count;
        for index in 0..self.count {
            let h = self.row_height(index);
            if first == self.count && (y + h > start || (h == 0.0 && y >= start)) {
                first = index;
            }
            if y >= end {
                last = index;
                break;
            }
            y += h + self.spacing;
        }
        let overscan = 2;
        first.saturating_sub(overscan)..last.saturating_add(overscan).min(self.count)
    }
}
