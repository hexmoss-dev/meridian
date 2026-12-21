//! First-line typographic baseline propagation and row baseline layout.

use meridian_text::Typesetter;

use super::{MEASURES, edges, offset, shown_by_width};
use crate::{
    tree::{Measured, Node, Shown},
    view::{Align, Axis},
};

#[cfg(test)]
std::thread_local! {
    static BASELINE_DISTRIBUTES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(super) fn take_baseline_distributes() -> usize {
    BASELINE_DISTRIBUTES.with(|count| count.replace(0))
}

#[cfg(test)]
fn note_baseline_distribute() {
    BASELINE_DISTRIBUTES.with(|count| count.set(count.get() + 1));
}

pub(super) struct RowBaselines {
    pub(super) max_ascent: f32,
    pub(super) max_descent: f32,
    pub(super) children: Vec<Option<f32>>,
}

impl RowBaselines {
    pub(super) fn group_height(&self) -> f32 {
        self.max_ascent + self.max_descent
    }

    pub(super) fn shared_baseline(&self, row_height: f32) -> f32 {
        ((row_height - self.group_height()).max(0.0) / 2.0).floor() + self.max_ascent
    }
}

enum CachedBaseline {
    Hit(Option<f32>),
    Miss,
}

impl<M> Node<M> {
    /// Distance from the top of this node's margin box to its first text
    /// baseline when laid out in `for_width`, or `None` when it has no text
    /// baseline.
    pub(super) fn baseline(
        &mut self,
        for_width: Option<f32>,
        typesetter: &mut Typesetter,
    ) -> Option<f32> {
        self.baseline_in(for_width, None, typesetter)
    }

    fn cached_baseline(
        &self,
        for_width: Option<f32>,
        given_height: Option<f32>,
        surface: u32,
    ) -> CachedBaseline {
        let asked_w = for_width.map(f32::to_bits);
        let asked_h = given_height.map(f32::to_bits);
        for entry in &self.measured {
            if let Measured::Baseline {
                for_width: width,
                given_height: height,
                surface: on,
                result,
            } = *entry
                && width.map(f32::to_bits) == asked_w
                && height.map(f32::to_bits) == asked_h
                && on == surface
            {
                return CachedBaseline::Hit(result);
            }
        }
        CachedBaseline::Miss
    }

    fn cache_baseline(
        &mut self,
        for_width: Option<f32>,
        given_height: Option<f32>,
        surface: u32,
        result: Option<f32>,
    ) {
        let count = self
            .measured
            .iter()
            .filter(|entry| matches!(entry, Measured::Baseline { .. }))
            .count();
        if count == MEASURES
            && let Some(pos) = self
                .measured
                .iter()
                .position(|entry| matches!(entry, Measured::Baseline { .. }))
        {
            self.measured.remove(pos);
        }
        self.measured.push_back(Measured::Baseline {
            for_width,
            given_height,
            surface,
            result,
        });
    }

    fn baseline_in(
        &mut self,
        for_width: Option<f32>,
        given_height: Option<f32>,
        typesetter: &mut Typesetter,
    ) -> Option<f32> {
        let for_width = self.holds.height_for_width.then_some(for_width).flatten();
        let surface = self.surface_laid_out();
        if let CachedBaseline::Hit(cached) = self.cached_baseline(for_width, given_height, surface)
        {
            return cached;
        }
        let margin = self.layout.margin;
        let border_w = match for_width {
            Some(width) => {
                let room_w = (width - margin.along(Axis::Across)).max(0.0);
                self.resolve_width(room_w, margin, self.layout.align[0], typesetter)
                    .0
            }
            None => (self.measure(Axis::Across, None, typesetter).1 - margin.along(Axis::Across))
                .max(0.0),
        };
        let (y_offset, border_h) = if let Some(room) = given_height {
            let avail_h = (room - margin.along(Axis::Down)).max(0.0);
            let border_h =
                self.resolve_height(avail_h, border_w, margin, self.layout.align[1], typesetter);
            let align_y = offset(self.layout.align[1], (avail_h - border_h).max(0.0));
            (margin.top + align_y, border_h)
        } else {
            let nat_h = self.measure(Axis::Down, for_width, typesetter).1;
            (margin.top, (nat_h - margin.along(Axis::Down)).max(0.0))
        };
        let baseline = self
            .content_baseline(border_w, border_h, for_width.is_some(), typesetter)
            .map(|baseline| y_offset + baseline);
        self.cache_baseline(for_width, given_height, surface, baseline);
        baseline
    }

    fn content_baseline(
        &mut self,
        width: f32,
        height: f32,
        constrained: bool,
        typesetter: &mut Typesetter,
    ) -> Option<f32> {
        match &mut self.shown {
            Shown::Label(text) => text.baseline(constrained.then_some(width), height, typesetter),
            Shown::RichText(rich) => rich.baseline(
                constrained.then_some(width),
                height,
                self.layout.align,
                typesetter,
            ),
            Shown::Entry(field) => {
                let top = field.top(height, typesetter);
                let baseline = field.line(typesetter).baseline()?;
                Some(top + baseline)
            }
            _ => self.container_baseline(width, height, constrained, typesetter),
        }
    }

    fn container_baseline(
        &mut self,
        width: f32,
        height: f32,
        constrained: bool,
        typesetter: &mut Typesetter,
    ) -> Option<f32> {
        let padding = self.layout.padding;
        let inner_w = (width - padding.along(Axis::Across)).max(0.0);
        let inner_h = (height - padding.along(Axis::Down)).max(0.0);
        let child_w = constrained.then_some(inner_w);
        let inner = match &mut self.shown {
            Shown::Marquee(_) => {
                let line = self.children.first_mut()?;
                let long = line.measure(Axis::Across, None, typesetter).1;
                line.baseline_in(Some(long.max(inner_w)), Some(inner_h), typesetter)
            }
            Shown::Overlay => self
                .children
                .iter_mut()
                .filter(|child| child.layout.corner.is_none())
                .find_map(|child| child.baseline_in(child_w, Some(inner_h), typesetter)),
            Shown::SidePanel(_) => self
                .children
                .first_mut()
                .and_then(|child| child.baseline_in(child_w, Some(inner_h), typesetter)),
            &mut Shown::Stack { shown, narrow, .. } => {
                let active = narrow.map_or(shown, shown_by_width);
                self.children
                    .iter_mut()
                    .find(|child| child.key == Some(active))
                    .and_then(|child| child.baseline_in(child_w, Some(inner_h), typesetter))
            }
            &mut Shown::Boxed {
                axis: Axis::Across,
                spacing,
                homogeneous,
            } => self.row_content_baseline(
                (spacing, homogeneous),
                (inner_w, inner_h),
                constrained,
                typesetter,
            ),
            &mut Shown::Boxed {
                axis: Axis::Down,
                spacing,
                homogeneous,
            } => self.column_content_baseline(
                (spacing, homogeneous),
                (inner_w, inner_h),
                constrained,
                typesetter,
            ),
            Shown::Centred(_) => self.centred_content_baseline(inner_h, typesetter),
            _ => None,
        };
        inner.map(|baseline| padding.top + baseline)
    }

    fn centred_content_baseline(
        &mut self,
        inner_h: f32,
        typesetter: &mut Typesetter,
    ) -> Option<f32> {
        if let Some(middle) = self.children.get_mut(1)
            && let Some(baseline) = middle.baseline_in(None, Some(inner_h), typesetter)
        {
            return Some(baseline);
        }
        self.children
            .iter_mut()
            .find_map(|child| child.baseline_in(None, Some(inner_h), typesetter))
    }

    pub(super) fn row_baselines(
        &mut self,
        widths: &[Option<f32>],
        typesetter: &mut Typesetter,
    ) -> Option<RowBaselines> {
        let mut max_ascent = 0.0_f32;
        let mut max_descent = 0.0_f32;
        let mut has_baseline = false;
        let mut children = Vec::with_capacity(widths.len());
        for (child, &width) in self
            .children
            .iter_mut()
            .filter(|child| !child.left_out)
            .zip(widths)
        {
            if child.layout.align[1] == Align::Baseline
                && let Some(baseline) = child.baseline(width, typesetter)
            {
                let child_h = child.measure(Axis::Down, width, typesetter).1;
                let ascent = baseline.max(0.0);
                let descent = (child_h - ascent).max(0.0);
                max_ascent = max_ascent.max(ascent);
                max_descent = max_descent.max(descent);
                has_baseline = true;
                children.push(Some(ascent));
            } else {
                children.push(None);
            }
        }
        has_baseline.then_some(RowBaselines {
            max_ascent,
            max_descent,
            children,
        })
    }

    fn row_content_baseline(
        &mut self,
        (spacing, homogeneous): (f32, bool),
        (inner_w, inner_h): (f32, f32),
        constrained: bool,
        typesetter: &mut Typesetter,
    ) -> Option<f32> {
        let count = self.children.iter().filter(|c| !c.left_out).count();
        if count == 0 {
            return None;
        }
        let widths: Vec<Option<f32>> = if constrained {
            #[cfg(test)]
            note_baseline_distribute();
            let sizes = self.distribute(
                Axis::Across,
                inner_w,
                Some(inner_h),
                (spacing, homogeneous),
                |child| !child.left_out,
                typesetter,
            );
            edges(&sizes, spacing)
                .into_iter()
                .map(|(start, end)| Some(end - start))
                .collect()
        } else {
            vec![None; count]
        };
        if let Some(row) = self.row_baselines(&widths, typesetter) {
            return Some(row.shared_baseline(inner_h));
        }
        self.children
            .iter_mut()
            .filter(|child| !child.left_out)
            .zip(widths)
            .find_map(|(child, width)| child.baseline_in(width, Some(inner_h), typesetter))
    }

    fn column_content_baseline(
        &mut self,
        (spacing, homogeneous): (f32, bool),
        (inner_w, inner_h): (f32, f32),
        constrained: bool,
        typesetter: &mut Typesetter,
    ) -> Option<f32> {
        let count = self.children.iter().filter(|c| !c.left_out).count();
        if count == 0 {
            return None;
        }
        #[cfg(test)]
        note_baseline_distribute();
        let sizes = self.distribute(
            Axis::Down,
            inner_h,
            Some(inner_w),
            (spacing, homogeneous),
            |child| !child.left_out,
            typesetter,
        );
        let first_h = sizes.first().map(|&size| size.round());
        let first = self.children.iter_mut().find(|child| !child.left_out)?;
        first.baseline_in(constrained.then_some(inner_w), first_h, typesetter)
    }
}
