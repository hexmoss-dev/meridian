//! Scroll views laid out, their pages, and the cells of lazy grids in them.

use std::collections::{HashMap, VecDeque};
use std::time::Instant;

use meridian_motion::Spring;
use meridian_text::Typesetter;

use super::largest;
use crate::{
    tree::{Lazy, LazyRows, MAX_SCROLL_ANCHORS, Node, Place, ScrollAnchor, Scrolled, Shown},
    view::{Axis, Key, ScrollOffsetTarget, ScrollTo},
};

/// Minimum item count before a lazy view laid out without a scroll viewport
/// emits a one-time debug warning.
#[cfg(debug_assertions)]
const UNBOUNDED_LAZY_WARN_COUNT: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RevealMode {
    Start,
    Sight,
    Center,
}

impl<M> Node<M> {
    pub(super) fn measure_scrolled(
        &mut self,
        axis: Axis,
        (along, grows, paged): (Axis, Option<f32>, bool),
        for_size: Option<f32>,
        typesetter: &mut Typesetter,
    ) -> (f32, f32) {
        if axis == along {
            let Some(most) = grows else {
                return (0.0, 0.0);
            };
            let natural = self
                .children
                .iter_mut()
                .map(|child| child.measure(axis, for_size, typesetter).1)
                .fold(0.0, f32::max);
            return (0.0, natural.min(most));
        }
        self.children
            .iter_mut()
            .map(|child| {
                let count = child.children.len().max(1) as f32;
                let length = for_size.filter(|_| paged).map(|shown| shown * count);
                child.measure(axis, length, typesetter)
            })
            .fold((0.0, 0.0), largest)
    }

    fn scroll_target(&mut self, axis: Axis) -> Option<(f32, f32, RevealMode)> {
        if !self.holds.seeks {
            return None;
        }
        let target = self.sought(axis);
        self.sum();
        target
    }

    fn consume_initial_lazy_scroll_targets(&mut self, axis: Axis) {
        if !self.holds.seeks {
            return;
        }
        match &mut self.shown {
            Shown::LazyGrid(lazy) => {
                if let Some((generation, _)) = lazy.scroll_to
                    && lazy.scrolled.is_none()
                {
                    lazy.scrolled = Some(generation);
                }
            }
            Shown::LazyList(lazy) => {
                if axis == Axis::Down
                    && let Some((generation, _)) = lazy.scroll_to
                    && lazy.scrolled.is_none()
                {
                    lazy.scrolled = Some(generation);
                }
            }
            Shown::Scroll(_) => return,
            _ => {
                for child in &mut self.children {
                    child.consume_initial_lazy_scroll_targets(axis);
                }
            }
        }
        self.sum();
    }

    fn sought(&mut self, axis: Axis) -> Option<(f32, f32, RevealMode)> {
        let centered = std::mem::take(&mut self.revealed_centered);
        let revealed = std::mem::take(&mut self.revealed);
        if std::mem::take(&mut self.reveal) || revealed || centered {
            let length = match axis {
                Axis::Across => self.place.width,
                Axis::Down => self.place.height,
            };
            let mode = if centered {
                RevealMode::Center
            } else if revealed {
                RevealMode::Start
            } else {
                RevealMode::Sight
            };
            return Some((0.0, length, mode));
        }
        match &mut self.shown {
            Shown::LazyGrid(lazy) => {
                let (generation, to) = lazy.scroll_to?;
                if lazy.scrolled == Some(generation) {
                    return None;
                }
                lazy.scrolled = Some(generation);
                let columns = lazy.laid_columns.max(1);
                let at = match axis {
                    Axis::Across => 0,
                    Axis::Down => 1,
                };
                let line = |index: usize| match axis {
                    Axis::Across => index % columns,
                    Axis::Down => index / columns,
                };
                let step = lazy.cell[at] + lazy.spacing[at];
                let (first, last, sight) = match to {
                    ScrollTo::Start(index) => (index, index, false),
                    ScrollTo::Sight(first, last) => (first, last, true),
                };
                // The first and last lines come into sight with the room
                // around them in the scroll view, kept around a list.
                let start = if sight && line(first) == 0 {
                    f32::NEG_INFINITY
                } else {
                    line(first) as f32 * step
                };
                let end = if sight && line(last) >= line(lazy.count.saturating_sub(1)) {
                    f32::INFINITY
                } else {
                    line(last) as f32 * step + lazy.cell[at]
                };
                Some((
                    start,
                    end,
                    if sight {
                        RevealMode::Sight
                    } else {
                        RevealMode::Start
                    },
                ))
            }
            Shown::LazyList(lazy) => {
                let (generation, to) = lazy.scroll_to?;
                if lazy.scrolled == Some(generation) || axis != Axis::Down {
                    return None;
                }
                lazy.scrolled = Some(generation);
                let (first, last, sight) = match to {
                    ScrollTo::Start(index) => (index, index, false),
                    ScrollTo::Sight(first, last) => (first, last, true),
                };
                let start = if sight && first == 0 {
                    f32::NEG_INFINITY
                } else {
                    lazy.offset_of(first)
                };
                let end = if sight && last >= lazy.count.saturating_sub(1) {
                    f32::INFINITY
                } else {
                    lazy.offset_of(last) + lazy.row_height(last)
                };
                Some((
                    start,
                    end,
                    if sight {
                        RevealMode::Sight
                    } else {
                        RevealMode::Start
                    },
                ))
            }
            // One in a scroll view of its own moves that one.
            Shown::Scroll(_) => None,
            _ => self.children.iter_mut().find_map(|child| {
                let start = match axis {
                    Axis::Across => child.place.x,
                    Axis::Down => child.place.y,
                };
                child
                    .scroll_target(axis)
                    .map(|(first, last, mode)| (start + first, start + last, mode))
            }),
        }
    }
}

fn lay_out_pinned<M>(
    scrolled: &Scrolled,
    rest_children: &mut [Node<M>],
    whole: Place,
    typesetter: &mut Typesetter,
) -> f32 {
    if scrolled.axis != Axis::Down {
        return 0.0;
    }
    let Some(pinned) = rest_children.first_mut() else {
        return 0.0;
    };
    let top = scrolled.base_covered;
    let max_h = (whole.height - top).max(0.0);
    pinned.window = None;
    pinned.take_shape();
    let natural_h = pinned
        .measure(Axis::Down, Some(whole.width), typesetter)
        .1
        .min(max_h);
    pinned.allocate(
        Place {
            x: 0.0,
            y: top,
            width: whole.width,
            height: natural_h,
        },
        typesetter,
    );
    pinned.place.height + pinned.layout.margin.along(Axis::Down)
}

#[derive(Clone, Copy)]
enum LazyGoal {
    Keep,
    PinEnd,
    Target(ScrollOffsetTarget, bool),
}

fn stays_at_end(scrolled: &Scrolled, shown: f32) -> bool {
    let room_changed = (shown - scrolled.shown).abs() > 0.5
        || (scrolled.axis == Axis::Down
            && (scrolled.covered_bottom - scrolled.laid_covered_bottom).abs() > 0.5);
    // One at its end stays there as its room changes, showing what it
    // leads to, as a path does.
    scrolled.paged.is_none()
        && scrolled.glide.is_none()
        && scrolled.most > 0.0
        && scrolled.offset >= scrolled.most - 0.5
        && room_changed
}

fn settle_scroll_offset(
    scrolled: &mut Scrolled,
    shown: f32,
    was_laid: bool,
    was_offset: f32,
    ended: bool,
) -> LazyGoal {
    let pending_target = (shown > 0.0)
        .then_some(scrolled.scroll_to)
        .flatten()
        .filter(|target| scrolled.applied_target != Some(target.generation));
    if let Some(target) = pending_target {
        apply_offset_target(scrolled, target, was_laid);
        return LazyGoal::Target(target, was_laid);
    }
    scrolled.offset = if ended {
        scrolled.most
    } else {
        scrolled.offset.clamp(0.0, scrolled.most)
    };
    if scrolled
        .glide
        .is_some_and(|glide| (glide.to - scrolled.offset).abs() > 0.5)
    {
        scrolled.cancel_glide();
    }
    rest(scrolled, shown, was_offset);
    if ended {
        LazyGoal::PinEnd
    } else {
        LazyGoal::Keep
    }
}

pub(super) fn lay_out_scrolled<M>(
    scrolled: &mut Scrolled,
    children: &mut [Node<M>],
    whole: Place,
    typesetter: &mut Typesetter,
) {
    let Some((content, rest_children)) = children.split_first_mut() else {
        return;
    };
    let Place { width, height, .. } = whole;
    let pinned_h = lay_out_pinned(scrolled, rest_children, whole, typesetter);
    scrolled.pinned_height = pinned_h;
    scrolled.covered = scrolled.base_covered + pinned_h;
    scrolled.bar_ends.0 = scrolled.base_bar_start + pinned_h;

    let (shown, across) = match scrolled.axis {
        Axis::Across => (width, height),
        Axis::Down => (height, width),
    };
    let mut length = match scrolled.paged {
        Some(_) => shown * content.children.len().max(1) as f32,
        None => (content.measure(scrolled.axis, Some(across), typesetter).1 + pinned_h).max(shown),
    };
    let ended = stays_at_end(scrolled, shown);
    let was_laid = scrolled.shown > 0.0;
    let was_offset = scrolled.offset;
    scrolled.shown = shown;
    scrolled.laid_covered_bottom = scrolled.covered_bottom;
    let overflow = length - shown;
    scrolled.most = if overflow.is_finite() && overflow >= 0.5 {
        overflow
    } else {
        0.0
    };
    let goal = settle_scroll_offset(scrolled, shown, was_laid, was_offset, ended);
    let has_target = matches!(goal, LazyGoal::Target(_, _));
    place_scrolled(scrolled, content, whole, length, typesetter);
    length = converge_lazy(
        scrolled,
        content,
        whole,
        (across, pinned_h, shown, length),
        goal,
        typesetter,
    );
    if scrolled.preserve_anchor && was_laid && !ended && !has_target && scrolled.paged.is_none() {
        length = adjust_for_anchor(
            scrolled,
            content,
            whole,
            (across, pinned_h, shown, length),
            was_offset,
            typesetter,
        );
    }
    scrolled.record_laid();
    if has_target {
        content.consume_initial_lazy_scroll_targets(scrolled.axis);
    }
    // A lazy grid or list in it asking for cells is laid out first to find them.
    if let Some(target) = content.scroll_target(scrolled.axis) {
        apply_sought_target(
            scrolled,
            content,
            whole,
            (across, pinned_h, shown, length),
            was_laid,
            target,
            typesetter,
        );
        scrolled.record_laid();
    }
    if scrolled.preserve_anchor && scrolled.paged.is_none() {
        refresh_anchors(scrolled, content, shown);
    } else {
        scrolled.anchors.clear();
    }
}

fn adjust_for_anchor<M>(
    scrolled: &mut Scrolled,
    content: &mut Node<M>,
    whole: Place,
    (across, pinned_h, shown, length): (f32, f32, f32, f32),
    was_offset: f32,
    typesetter: &mut Typesetter,
) -> f32 {
    let Some(delta) = find_anchor_delta(content, scrolled.axis, &scrolled.anchors) else {
        return length;
    };
    if delta.abs() <= 0.5 {
        return length;
    }
    let adjusted = (was_offset + delta).clamp(0.0, scrolled.most);
    if (adjusted - scrolled.offset).abs() <= 0.5 {
        return length;
    }
    scrolled.offset = adjusted;
    scrolled.cancel_glide();
    place_scrolled(scrolled, content, whole, length, typesetter);
    converge_lazy(
        scrolled,
        content,
        whole,
        (across, pinned_h, shown, length),
        LazyGoal::Keep,
        typesetter,
    )
}

fn apply_sought_target<M>(
    scrolled: &mut Scrolled,
    content: &mut Node<M>,
    whole: Place,
    (across, pinned_h, shown, length): (f32, f32, f32, f32),
    was_laid: bool,
    (start, end, mode): (f32, f32, RevealMode),
    typesetter: &mut Typesetter,
) {
    let (covered_top, covered_bottom, content_margin) = match scrolled.axis {
        Axis::Across => (0.0, 0.0, content.layout.margin.left),
        Axis::Down => (
            scrolled.covered,
            scrolled.covered_bottom,
            content.layout.margin.top,
        ),
    };
    let deficit = (covered_top - pinned_h - content_margin).max(0.0);
    let target = match mode {
        RevealMode::Start => start - deficit,
        RevealMode::Center => {
            let visible_center =
                covered_top + (shown - covered_top - covered_bottom).max(0.0) / 2.0;
            pinned_h + content_margin + f32::midpoint(start, end) - visible_center
        }
        RevealMode::Sight => {
            if start - deficit < scrolled.offset {
                start - deficit
            } else if end + pinned_h + content_margin > scrolled.offset + shown - covered_bottom {
                end + pinned_h + content_margin - (shown - covered_bottom)
            } else {
                scrolled.offset
            }
        }
    };
    let clamped = target.clamp(0.0, scrolled.most);
    if was_laid && (clamped - scrolled.offset).abs() > 0.5 {
        let spring = if mode == RevealMode::Sight {
            Spring::QUICK
        } else {
            Spring::SMOOTH
        };
        scrolled.glide_to_spring(clamped, None, spring, Instant::now());
    } else {
        scrolled.offset = clamped;
        if !was_laid
            || scrolled
                .glide
                .is_some_and(|glide| (glide.to - clamped).abs() > 0.5)
        {
            scrolled.cancel_glide();
        }
    }
    place_scrolled(scrolled, content, whole, length, typesetter);
    let _ = converge_lazy(
        scrolled,
        content,
        whole,
        (across, pinned_h, shown, length),
        LazyGoal::Keep,
        typesetter,
    );
}

fn sanitize_offset(offset: f32) -> f32 {
    if offset.is_nan() { 0.0 } else { offset }
}

fn apply_offset_target(scrolled: &mut Scrolled, target: ScrollOffsetTarget, was_laid: bool) {
    scrolled.applied_target = Some(target.generation);
    let clamped = sanitize_offset(target.offset).clamp(0.0, scrolled.most);
    if target.animate && was_laid && (clamped - scrolled.offset).abs() > 0.5 {
        scrolled.glide_to(clamped, None, Instant::now());
    } else {
        scrolled.offset = clamped;
        if !target.animate
            || !was_laid
            || scrolled
                .glide
                .is_some_and(|glide| (glide.to - clamped).abs() > 0.5)
        {
            scrolled.cancel_glide();
        }
    }
}

fn converge_lazy<M>(
    scrolled: &mut Scrolled,
    content: &mut Node<M>,
    whole: Place,
    (across, pinned_h, shown, mut length): (f32, f32, f32, f32),
    goal: LazyGoal,
    typesetter: &mut Typesetter,
) -> f32 {
    for _ in 0..8 {
        if !content.take_lazy_resized() {
            break;
        }
        length = (content.measure(scrolled.axis, Some(across), typesetter).1 + pinned_h).max(shown);
        let overflow = length - shown;
        scrolled.most = if overflow.is_finite() && overflow >= 0.5 {
            overflow
        } else {
            0.0
        };
        let next = match goal {
            LazyGoal::Target(target, _) => sanitize_offset(target.offset).clamp(0.0, scrolled.most),
            LazyGoal::PinEnd => scrolled.most,
            LazyGoal::Keep => scrolled.offset.clamp(0.0, scrolled.most),
        };
        if let LazyGoal::Target(target, was_laid) = goal
            && target.animate
            && was_laid
            && scrolled.glide.is_none()
            && (next - scrolled.offset).abs() > 0.5
        {
            scrolled.glide_to(next, None, Instant::now());
        } else {
            scrolled.offset = next;
            if let Some(glide) = &mut scrolled.glide {
                glide.to = scrolled.offset;
            }
        }
        place_scrolled(scrolled, content, whole, length, typesetter);
    }
    length
}

fn refresh_anchors<M>(scrolled: &mut Scrolled, content: &Node<M>, shown: f32) {
    let (content_origin, covered) = match scrolled.axis {
        Axis::Across => (content.place.x, 0.0),
        Axis::Down => (content.place.y, scrolled.covered),
    };
    let visible = (covered - content_origin, shown - content_origin);
    scrolled.anchors.clear();
    for child in &content.children {
        if scrolled.anchors.len() >= MAX_SCROLL_ANCHORS {
            break;
        }
        if !content.shown.shows(child) {
            continue;
        }
        collect_anchors_in(child, scrolled.axis, 0.0, visible, &mut scrolled.anchors);
    }
}

fn collect_anchors_in<M>(
    node: &Node<M>,
    axis: Axis,
    origin: f32,
    (visible_start, visible_end): (f32, f32),
    out: &mut Vec<ScrollAnchor>,
) {
    if out.len() >= MAX_SCROLL_ANCHORS || matches!(node.shown, Shown::Scroll(_)) {
        return;
    }
    let (pos, len) = match axis {
        Axis::Across => (node.place.x, node.place.width),
        Axis::Down => (node.place.y, node.place.height),
    };
    let start = origin + pos;
    let end = start + len;
    if end <= visible_start + 0.5 || start >= visible_end {
        return;
    }
    if let Some(key) = node.key {
        out.push(ScrollAnchor { key, start });
        return;
    }
    for child in &node.children {
        if !node.shown.shows(child) {
            continue;
        }
        collect_anchors_in(child, axis, start, (visible_start, visible_end), out);
        if out.len() >= MAX_SCROLL_ANCHORS {
            break;
        }
    }
}

fn find_anchor_delta<M>(content: &Node<M>, axis: Axis, anchors: &[ScrollAnchor]) -> Option<f32> {
    if anchors.is_empty() {
        return None;
    }
    let mut best: Option<(usize, f32)> = None;
    for child in &content.children {
        if !content.shown.shows(child) {
            continue;
        }
        find_anchor_in(child, axis, 0.0, anchors, &mut best);
        if matches!(best, Some((0, _))) {
            break;
        }
    }
    best.map(|(_, delta)| delta)
}

fn find_anchor_in<M>(
    node: &Node<M>,
    axis: Axis,
    origin: f32,
    anchors: &[ScrollAnchor],
    best: &mut Option<(usize, f32)>,
) {
    if matches!(node.shown, Shown::Scroll(_)) || matches!(best, Some((0, _))) {
        return;
    }
    let pos = match axis {
        Axis::Across => node.place.x,
        Axis::Down => node.place.y,
    };
    let start = origin + pos;
    if let Some(key) = node.key {
        let limit = best.map_or(anchors.len(), |(idx, _)| idx);
        if let Some(idx) = anchors[..limit].iter().position(|anchor| anchor.key == key) {
            *best = Some((idx, start - anchors[idx].start));
        }
        return;
    }
    for child in &node.children {
        if !node.shown.shows(child) {
            continue;
        }
        find_anchor_in(child, axis, start, anchors, best);
        if matches!(best, Some((0, _))) {
            return;
        }
    }
}

fn rest(scrolled: &mut Scrolled, shown: f32, was_offset: f32) {
    let last = (scrolled.most / shown.max(1.0)).round() as usize;
    let Some(paged) = &mut scrolled.paged else {
        return;
    };
    let laid = std::mem::replace(&mut paged.laid, true);
    if std::mem::take(&mut paged.turning) {
        paged.page = paged.asked.min(last);
        paged.told = paged.page;
        let to = paged.page as f32 * shown;
        if laid {
            if scrolled
                .glide
                .is_some_and(|glide| (glide.to - to).abs() < 0.5)
            {
                scrolled.offset = to;
            } else {
                if scrolled.glide.is_none() {
                    scrolled.offset = was_offset;
                }
                scrolled.glide_to(to, None, Instant::now());
            }
        } else {
            scrolled.offset = to;
            scrolled.glide = None;
        }
        return;
    }
    let prev = paged.page;
    paged.page = paged.page.min(last);
    // Where a finger left them is theirs until they are let go of.
    if !paged.held && scrolled.glide.is_none() {
        let to = paged.page as f32 * shown;
        if laid && paged.page != prev {
            scrolled.offset = was_offset;
            scrolled.glide_to(to, None, Instant::now());
        } else {
            scrolled.offset = to;
        }
    }
}

fn place_scrolled<M>(
    scrolled: &Scrolled,
    content: &mut Node<M>,
    whole: Place,
    length: f32,
    typesetter: &mut Typesetter,
) {
    let shown = match scrolled.axis {
        Axis::Across => whole.width,
        Axis::Down => whole.height,
    };
    let (start, end) = scrolled
        .glide
        .map_or((scrolled.offset, scrolled.offset), |glide| glide.span());
    let pinned_h = scrolled.pinned_height;
    content.window = Some((
        scrolled.axis,
        (start - pinned_h).max(0.0),
        (end + shown - pinned_h).max(0.0),
    ));
    // Moved by whole pixels, so that what is in it stays sharp.
    let moved = -(scrolled.offset + scrolled.overscroll).round();
    let place = match scrolled.axis {
        Axis::Across => Place {
            x: moved,
            width: length,
            ..whole
        },
        Axis::Down => Place {
            y: pinned_h + moved,
            height: (length - pinned_h).max(0.0),
            ..whole
        },
    };
    content.allocate(place, typesetter);
}

/// Makes the cells of `lazy` in `window`, or all of them without one, as
/// `children`, kept in the order of their indices but for the raised one,
/// last so that it is drawn over the rest; those it no longer shows go to
/// `dropped`, and those kept are made again from a new description.
pub(super) fn lay_out_cells<M>(
    lazy: &mut Lazy<M>,
    children: &mut Vec<Node<M>>,
    dropped: &mut Vec<Node<M>>,
    window: Option<(Axis, f32, f32)>,
) -> bool {
    #[cfg(debug_assertions)]
    if window.is_none() && lazy.count > UNBOUNDED_LAZY_WARN_COUNT && !lazy.warned_unbounded {
        lazy.warned_unbounded = true;
        tracing::warn!(
            "lazy_grid with {} items laid out without a scroll viewport; wrap it in scroll() to virtualize",
            lazy.count
        );
    }
    let rows = lazy.count.div_ceil(lazy.laid_columns);
    let (first, last) = match window {
        Some((Axis::Down, start, end)) => {
            let row = lazy.cell[1] + lazy.spacing[1];
            let first = (start / row).floor().max(0.0) as usize;
            let last = (end / row).ceil().max(0.0) as usize;
            (first.min(rows), last.min(rows))
        }
        _ => (0, rows),
    };
    let wanted = first * lazy.laid_columns..(last * lazy.laid_columns).min(lazy.count);
    let win_bits = window.map(|(axis, start, end)| (axis, start.to_bits(), end.to_bits()));
    if !lazy.rebuild
        && lazy.laid_raised == lazy.raised
        && lazy.built.len() == wanted.len()
        && lazy.built.iter().all(|at| wanted.contains(at))
    {
        lazy.laid_window = win_bits;
        return false;
    }
    let (mut kept, left): (Vec<_>, Vec<_>) = lazy
        .built
        .drain(..)
        .zip(children.drain(..))
        .partition(|(at, _)| wanted.contains(at));
    kept.sort_by_key(|(at, _)| *at);
    dropped.extend(left.into_iter().map(|(_, node)| node));
    let rebuild = std::mem::take(&mut lazy.rebuild);
    let mut kept = kept.into_iter().peekable();
    for at in wanted {
        let node = match kept.next_if(|(index, _)| *index == at) {
            Some((_, mut node)) => {
                if rebuild {
                    node.update((lazy.build)(at), dropped);
                }
                node
            }
            None => Node::new((lazy.build)(at)),
        };
        lazy.built.push(at);
        children.push(node);
    }
    if let Some(raised) = lazy.built.iter().position(|&at| Some(at) == lazy.raised) {
        let at = lazy.built.remove(raised);
        let node = children.remove(raised);
        lazy.built.push(at);
        children.push(node);
    }
    lazy.laid_window = win_bits;
    lazy.laid_raised = lazy.raised;
    true
}

/// Builds visible rows of a variable-height [`LazyRows`], caches their measured
/// heights at `width`, and allocates them at their cumulative y offsets.
pub(super) fn lay_out_rows<M>(
    lazy: &mut LazyRows<M>,
    children: &mut Vec<Node<M>>,
    dropped: &mut Vec<Node<M>>,
    window: Option<(Axis, f32, f32)>,
    width: f32,
    typesetter: &mut Typesetter,
) -> bool {
    #[cfg(debug_assertions)]
    if window.is_none() && lazy.count > UNBOUNDED_LAZY_WARN_COUNT && !lazy.warned_unbounded {
        lazy.warned_unbounded = true;
        tracing::warn!(
            "lazy_list with {} items laid out without a scroll viewport; wrap it in scroll() to virtualize",
            lazy.count
        );
    }
    let range_for = |lazy: &LazyRows<M>| match window {
        Some((Axis::Down, start, end)) => lazy.visible_range(start, end),
        _ => 0..lazy.count,
    };
    let mut wanted = range_for(lazy);
    if lazy.laid_width != Some(width.to_bits()) {
        // Keep visible slots so set_height only flags convergence when a measured height changes.
        lazy.clear_heights_outside(&wanted);
        lazy.laid_width = Some(width.to_bits());
        wanted = range_for(lazy);
    }
    let mut children_changed = false;
    for _ in 0..16 {
        children_changed |=
            realize_lazy_rows(lazy, children, dropped, wanted.clone(), width, typesetter);
        let next = range_for(lazy);
        if next == wanted {
            break;
        }
        wanted = next;
    }
    if let Some(&first) = lazy.built.first() {
        let mut y = lazy.offset_of(first);
        for (child, &at) in children.iter_mut().zip(&lazy.built) {
            let height = lazy.row_height(at);
            child.allocate(
                Place {
                    x: 0.0,
                    y,
                    width,
                    height,
                },
                typesetter,
            );
            y += height + lazy.spacing;
        }
    }
    lazy.laid_window = window.map(|(axis, start, end)| (axis, start.to_bits(), end.to_bits()));
    children_changed
}

fn realize_lazy_rows<M>(
    lazy: &mut LazyRows<M>,
    children: &mut Vec<Node<M>>,
    dropped: &mut Vec<Node<M>>,
    wanted: std::ops::Range<usize>,
    width: f32,
    typesetter: &mut Typesetter,
) -> bool {
    let same_rows = !lazy.rebuild
        && lazy.built.len() == wanted.len()
        && lazy.built.iter().all(|at| wanted.contains(at));
    if same_rows {
        for (slot, child) in children.iter_mut().enumerate() {
            if let Some(&at) = lazy.built.get(slot) {
                let h = child.measure(Axis::Down, Some(width), typesetter).1;
                lazy.set_height(at, h);
            }
        }
        return false;
    }
    let rebuild = std::mem::take(&mut lazy.rebuild);
    if rebuild {
        reconcile_rebuilt_lazy_rows(lazy, children, dropped, wanted, width, typesetter);
        return true;
    }
    let (mut kept, left): (Vec<_>, Vec<_>) = lazy
        .built
        .drain(..)
        .zip(children.drain(..))
        .partition(|(at, _)| wanted.contains(at));
    kept.sort_by_key(|(at, _)| *at);
    dropped.extend(left.into_iter().map(|(_, node)| node));
    let mut kept = kept.into_iter().peekable();
    for at in wanted {
        let mut node = match kept.next_if(|(index, _)| *index == at) {
            Some((_, node)) => node,
            None => Node::new((lazy.build)(at)),
        };
        let h = node.measure(Axis::Down, Some(width), typesetter).1;
        lazy.set_height(at, h);
        lazy.built.push(at);
        children.push(node);
    }
    true
}

fn reconcile_rebuilt_lazy_rows<M>(
    lazy: &mut LazyRows<M>,
    children: &mut Vec<Node<M>>,
    dropped: &mut Vec<Node<M>>,
    wanted: std::ops::Range<usize>,
    width: f32,
    typesetter: &mut Typesetter,
) {
    let mut old_by_key: HashMap<Key, VecDeque<Node<M>>> = HashMap::new();
    let mut old_by_index: HashMap<usize, Node<M>> = HashMap::new();
    for (at, node) in lazy.built.drain(..).zip(children.drain(..)) {
        if let Some(key) = node.key {
            old_by_key.entry(key).or_default().push_back(node);
        } else {
            old_by_index.insert(at, node);
        }
    }
    for at in wanted {
        let view = (lazy.build)(at);
        let reused = match view.key {
            Some(key) => old_by_key.get_mut(&key).and_then(VecDeque::pop_front),
            None => old_by_index.remove(&at),
        };
        let mut node = match reused {
            Some(mut existing) => {
                existing.update(view, dropped);
                existing
            }
            None => Node::new(view),
        };
        let h = node.measure(Axis::Down, Some(width), typesetter).1;
        lazy.set_height(at, h);
        lazy.built.push(at);
        children.push(node);
    }
    for queue in old_by_key.into_values() {
        dropped.extend(queue);
    }
    dropped.extend(old_by_index.into_values());
}

impl<M> Node<M> {
    pub(super) fn take_lazy_resized(&mut self) -> bool {
        if !self.holds.lazy_list {
            return false;
        }
        let mut resized = match &mut self.shown {
            Shown::LazyList(lazy) => std::mem::take(&mut lazy.heights_changed),
            Shown::Scroll(_) => return false,
            _ => false,
        };
        for child in &mut self.children {
            resized |= child.take_lazy_resized();
        }
        if resized {
            self.measured.clear();
        }
        resized
    }
}

#[cfg(test)]
mod tests;
