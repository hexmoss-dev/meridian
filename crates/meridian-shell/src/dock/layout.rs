//! Where the dock's icons and lines go across it: side by side at rest,
//! room opening before one where an icon dragged in would go, and those
//! near the pointer grown as it moves along them, keeping the spot under
//! it there.

use std::ops::Range;

use meridian_applets::Lane;

pub(super) const SPACING: f32 = 2.0;
pub(super) const PLATE_PADDING: f32 = 4.0;
const REACH: f32 = 2.5;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Piece {
    pub width: f32,
    pub height: f32,
    /// A line between groups, or a Space, which keeps its size as icons
    /// shrink and does not grow under the pointer.
    pub fixed: bool,
    /// How much of its room it has, from 0 to 1.
    pub room: f32,
    /// How much of an icon's room is open before it, for one dragged in.
    pub gap: f32,
    /// How much of an icon's room is open after it, keeping trailing app
    /// drops inside the same lane and island.
    pub after: f32,
    pub lane: Lane,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Slot {
    pub x: f32,
    pub scale: f32,
    pub gap: f32,
    pub after: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Sizing {
    /// How large an icon is at rest, and how large it is drawn whole.
    pub icon: f32,
    pub image: f32,
    /// How far everything is shrunk to fit across, 1 where it fits.
    pub fit: f32,
    /// How large an icon near the pointer grows, of its size drawn whole:
    /// `fit`, or less where the row is short of room for that.
    pub grown: f32,
    /// Where the pointer is across the surface, while the icons grow near
    /// it.
    pub pointer: Option<f32>,
    /// How far an icon leaps.
    pub bounce: f32,
    /// How much of an icon's room is open after the last.
    pub trailing: f32,
}

impl Sizing {
    /// How large icons are drawn at rest, of their size drawn whole.
    pub fn rest(&self) -> f32 {
        self.icon / self.image * self.fit
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Laid {
    pub slots: Vec<Slot>,
    /// How wide all of it is at rest, and how tall the icons are then.
    pub rest_width: f32,
    pub rest_height: f32,
    /// Room above the plate that grown icons, and leaps, go into.
    pub headroom: f32,
    pub trailing_gap: f32,
    /// The widest piece, drawn whole.
    pub widest: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Span {
    pub start: f32,
    pub end: f32,
    pub whole: bool,
}

pub(super) fn lay_out(pieces: &[Piece], sizing: &Sizing, span: Span) -> Laid {
    let rest = sizing.rest();
    // A gap is as wide as the first icon at rest.
    let gap_width = first_gap_width(pieces, rest);
    if !span.whole {
        return lay_out_centered(pieces, sizing, span, rest, gap_width);
    }
    lay_out_whole(pieces, sizing, span, rest, gap_width)
}

fn lay_out_centered(
    pieces: &[Piece],
    sizing: &Sizing,
    span: Span,
    rest: f32,
    gap_width: f32,
) -> Laid {
    let mut laid = Laid {
        slots: Vec::with_capacity(pieces.len()),
        rest_width: 0.0,
        rest_height: 0.0,
        headroom: 0.0,
        trailing_gap: gap_width * sizing.trailing,
        widest: 0.0,
    };
    let mut tallest: f32 = 0.0;
    let width = measure_run(
        pieces,
        rest,
        gap_width,
        &mut laid.slots,
        &mut tallest,
        &mut laid.widest,
    ) + laid.trailing_gap;
    laid.rest_width = width.max(sizing.icon);
    laid.rest_height = (tallest * rest).ceil();
    // Room for an icon grown under the pointer to leap too.
    laid.headroom = tallest - laid.rest_height + sizing.bounce;
    if laid.slots.is_empty() {
        laid.rest_height = sizing.icon;
    }
    let left = f32::midpoint(span.start, span.end) - laid.rest_width / 2.0;
    if let Some(pointer) = sizing.pointer
        && rest < sizing.grown
    {
        magnify(
            &mut laid.slots,
            pieces,
            sizing,
            pointer - left,
            laid.rest_width,
        );
    }
    for slot in &mut laid.slots {
        slot.x += left;
    }
    laid
}

fn lay_out_whole(pieces: &[Piece], sizing: &Sizing, span: Span, rest: f32, gap_width: f32) -> Laid {
    let mut laid = Laid {
        slots: Vec::with_capacity(pieces.len()),
        rest_width: 0.0,
        rest_height: 0.0,
        headroom: 0.0,
        trailing_gap: gap_width * sizing.trailing,
        widest: 0.0,
    };
    let mut tallest: f32 = 0.0;
    let runs = LaneRuns::of(pieces);
    let mut widths = LaneValues::default();
    for run in runs.as_slice() {
        let width = measure_run(
            &pieces[run.clone()],
            rest,
            gap_width,
            &mut laid.slots,
            &mut tallest,
            &mut laid.widest,
        );
        widths.push(width);
    }
    if let Some(last) = widths.as_mut_slice().last_mut() {
        *last += laid.trailing_gap;
    }
    let between = SPACING * runs.len().saturating_sub(1) as f32;
    laid.rest_width = (widths.as_slice().iter().sum::<f32>() + between).max(sizing.icon);
    laid.rest_height = (tallest * rest).ceil();
    laid.headroom = tallest - laid.rest_height + sizing.bounce;
    if laid.slots.is_empty() {
        laid.rest_height = sizing.icon;
    }
    let lefts = place_lanes(pieces, runs.as_slice(), widths.as_slice(), span);
    let reach_margin = REACH * laid.widest * rest;
    for ((run, &left), &width) in runs
        .as_slice()
        .iter()
        .zip(lefts.as_slice())
        .zip(widths.as_slice())
    {
        let (slots, pieces) = (&mut laid.slots[run.clone()], &pieces[run.clone()]);
        if let Some(pointer) = sizing.pointer
            && rest < sizing.grown
            && (left - reach_margin..=left + width + reach_margin).contains(&pointer)
        {
            magnify(slots, pieces, sizing, pointer - left, width);
        }
        for slot in slots.iter_mut() {
            slot.x += left;
        }
        keep_within(slots, pieces, span);
    }
    laid
}

/// Whether a pointer at `pointer` falls within magnification reach of any
/// lane run when spanning the whole edge.
pub(super) fn pointer_in_reach(
    pieces: &[Piece],
    sizing: &Sizing,
    span: Span,
    pointer: f32,
) -> bool {
    let rest = sizing.rest();
    if rest >= sizing.grown || pieces.is_empty() {
        return false;
    }
    if !span.whole {
        return true;
    }
    let gap_width = first_gap_width(pieces, rest);
    let runs = LaneRuns::of(pieces);
    let mut widths = LaneValues::default();
    let mut widest: f32 = 0.0;
    for run in runs.as_slice() {
        let width = measure_run_width(&pieces[run.clone()], rest, gap_width, &mut widest);
        widths.push(width);
    }
    if let Some(last) = widths.as_mut_slice().last_mut() {
        *last += gap_width * sizing.trailing;
    }
    let lefts = place_lanes(pieces, runs.as_slice(), widths.as_slice(), span);
    let reach_margin = REACH * widest * rest;
    lefts
        .as_slice()
        .iter()
        .zip(widths.as_slice())
        .any(|(&left, &width)| {
            (left - reach_margin..=left + width + reach_margin).contains(&pointer)
        })
}

fn first_gap_width(pieces: &[Piece], rest: f32) -> f32 {
    pieces
        .iter()
        .find(|piece| !piece.fixed)
        .map_or(0.0, |piece| piece.width * rest + SPACING)
}

fn measure_run(
    pieces: &[Piece],
    rest: f32,
    gap_width: f32,
    slots: &mut Vec<Slot>,
    tallest: &mut f32,
    widest: &mut f32,
) -> f32 {
    let mut width = 0.0;
    for (at, piece) in pieces.iter().enumerate() {
        let scale = if piece.fixed {
            piece.room
        } else {
            *tallest = tallest.max(piece.height);
            *widest = widest.max(piece.width);
            rest * piece.room
        };
        if at > 0 {
            width += SPACING * piece.room;
        }
        let gap = gap_width * piece.gap;
        let after = gap_width * piece.after;
        width += gap;
        slots.push(Slot {
            x: width,
            scale,
            gap,
            after,
        });
        width += piece.width * scale + after;
    }
    width
}

fn measure_run_width(pieces: &[Piece], rest: f32, gap_width: f32, widest: &mut f32) -> f32 {
    let mut width = 0.0;
    for (at, piece) in pieces.iter().enumerate() {
        let scale = if piece.fixed {
            piece.room
        } else {
            *widest = widest.max(piece.width);
            rest * piece.room
        };
        if at > 0 {
            width += SPACING * piece.room;
        }
        width += gap_width * piece.gap + piece.width * scale + gap_width * piece.after;
    }
    width
}

/// Inline storage for the usual 1-3 dock lanes (`Start`, `Center`, `End`),
/// spilling to the heap only when lanes interleave more than 3 runs.
enum LaneRuns {
    Inline {
        items: [Range<usize>; 3],
        len: usize,
    },
    Heap(Vec<Range<usize>>),
}

impl LaneRuns {
    fn of(pieces: &[Piece]) -> Self {
        let mut runs = Self::Inline {
            items: [0..0, 0..0, 0..0],
            len: 0,
        };
        for (at, piece) in pieces.iter().enumerate() {
            let matches_last = runs
                .last_mut()
                .is_some_and(|run| pieces[run.start].lane == piece.lane);
            if matches_last {
                if let Some(run) = runs.last_mut() {
                    run.end = at + 1;
                }
            } else {
                runs.push(at..at + 1);
            }
        }
        runs
    }

    fn len(&self) -> usize {
        match self {
            Self::Inline { len, .. } => *len,
            Self::Heap(vec) => vec.len(),
        }
    }

    fn as_slice(&self) -> &[Range<usize>] {
        match self {
            Self::Inline { items, len } => &items[..*len],
            Self::Heap(vec) => vec.as_slice(),
        }
    }

    fn last_mut(&mut self) -> Option<&mut Range<usize>> {
        match self {
            Self::Inline { items, len } => (*len > 0).then(|| &mut items[*len - 1]),
            Self::Heap(vec) => vec.last_mut(),
        }
    }

    fn push(&mut self, run: Range<usize>) {
        match self {
            Self::Inline { items, len } if *len < items.len() => {
                items[*len] = run;
                *len += 1;
            }
            Self::Inline { items, len } => {
                let mut vec = Vec::with_capacity(*len + 1);
                vec.extend(items[..*len].iter().cloned());
                vec.push(run);
                *self = Self::Heap(vec);
            }
            Self::Heap(vec) => vec.push(run),
        }
    }
}

enum LaneValues {
    Inline { items: [f32; 3], len: usize },
    Heap(Vec<f32>),
}

impl Default for LaneValues {
    fn default() -> Self {
        Self::Inline {
            items: [0.0; 3],
            len: 0,
        }
    }
}

impl LaneValues {
    fn as_slice(&self) -> &[f32] {
        match self {
            Self::Inline { items, len } => &items[..*len],
            Self::Heap(vec) => vec.as_slice(),
        }
    }

    fn as_mut_slice(&mut self) -> &mut [f32] {
        match self {
            Self::Inline { items, len } => &mut items[..*len],
            Self::Heap(vec) => vec.as_mut_slice(),
        }
    }

    fn push(&mut self, value: f32) {
        match self {
            Self::Inline { items, len } if *len < items.len() => {
                items[*len] = value;
                *len += 1;
            }
            Self::Inline { items, len } => {
                let mut vec = Vec::with_capacity(*len + 1);
                vec.extend_from_slice(&items[..*len]);
                vec.push(value);
                *self = Self::Heap(vec);
            }
            Self::Heap(vec) => vec.push(value),
        }
    }
}

fn place_lanes(pieces: &[Piece], runs: &[Range<usize>], widths: &[f32], span: Span) -> LaneValues {
    let width_of = |lane: Lane| {
        runs.iter()
            .zip(widths)
            .find(|(run, _)| pieces[run.start].lane == lane)
            .map(|(_, width)| *width)
    };
    let after_start =
        width_of(Lane::Start).map_or(span.start, |width| span.start + width + SPACING);
    let before_end = width_of(Lane::End).map_or(span.end, |width| span.end - width - SPACING);
    let mut lefts = LaneValues::default();
    for (run, width) in runs.iter().zip(widths) {
        let left = match pieces[run.start].lane {
            Lane::Start => span.start,
            Lane::End => span.end - width,
            Lane::Center => (f32::midpoint(span.start, span.end) - width / 2.0)
                .min(before_end - width)
                .max(after_start),
        };
        lefts.push(left);
    }
    lefts
}

fn keep_within(slots: &mut [Slot], pieces: &[Piece], span: Span) {
    let (Some(first), Some(last), Some(piece)) = (slots.first(), slots.last(), pieces.last())
    else {
        return;
    };
    let (left, right) = (
        first.x - first.gap,
        last.x + piece.width * last.scale + last.after,
    );
    let by = if left < span.start {
        span.start - left
    } else if right > span.end {
        (span.end - right).max(span.start - left)
    } else {
        return;
    };
    for slot in slots {
        slot.x += by;
    }
}

fn magnify(slots: &mut [Slot], pieces: &[Piece], sizing: &Sizing, pointer: f32, width: f32) {
    let rest = sizing.rest();
    let anchor_pointer = pointer.clamp(0.0, width);
    let mut x = 0.0;
    let mut offset = None;
    let mut prev_rest_right = 0.0;
    let mut prev_shown_right = 0.0;
    for (at, (slot, piece)) in slots.iter_mut().zip(pieces).enumerate() {
        let rest_x = slot.x;
        let rest_width = piece.width * slot.scale;
        if at > 0 {
            x += SPACING * piece.room;
        }
        x += slot.gap;
        if !piece.fixed {
            let reach = REACH * rest_width;
            let distance = (pointer - (rest_x + rest_width / 2.0)).abs();
            if distance < reach {
                slot.scale += (sizing.grown - rest)
                    * piece.room
                    * ((std::f32::consts::PI * distance / reach).cos() + 1.0)
                    / 2.0;
            }
        }
        let shown = piece.width * slot.scale;
        if offset.is_none() {
            if anchor_pointer < rest_x {
                let span = (rest_x - prev_rest_right).max(f32::EPSILON);
                let along = ((anchor_pointer - prev_rest_right) / span).clamp(0.0, 1.0);
                let anchor = prev_shown_right + along * (x - prev_shown_right);
                offset = Some(anchor_pointer - anchor);
            } else if anchor_pointer <= rest_x + rest_width {
                let along =
                    ((anchor_pointer - rest_x) / rest_width.max(f32::EPSILON)).clamp(0.0, 1.0);
                offset = Some(anchor_pointer - (x + along * shown));
            }
        }
        slot.x = x;
        prev_rest_right = rest_x + rest_width;
        x += shown;
        prev_shown_right = x;
        x += slot.after;
    }
    let offset = offset.unwrap_or_else(|| {
        let rest_tail = (width - prev_rest_right).max(0.0);
        let anchor = if rest_tail > f32::EPSILON {
            let along = ((anchor_pointer - prev_rest_right) / rest_tail).clamp(0.0, 1.0);
            prev_shown_right + along * rest_tail
        } else {
            prev_shown_right
        };
        anchor_pointer - anchor
    });
    for slot in slots {
        slot.x += offset;
    }
}

/// Maximum plate width from an already laid-out single-run dock.
pub(super) fn wanted_width_of(laid: &Laid, sizing: &Sizing) -> f32 {
    let spread = (REACH + 1.0) * (sizing.grown - sizing.rest()) * laid.widest;
    (laid.rest_width + 2.0 * spread).ceil() + 2.0 * PLATE_PADDING
}

/// How wide the plate gets at most, whichever end the pointer is at, so
/// that growing icons never resizes the row.
pub(super) fn wanted_width(pieces: &[Piece], sizing: &Sizing) -> f32 {
    let rest = sizing.rest();
    let gap_width = first_gap_width(pieces, rest);
    let mut widest: f32 = 0.0;
    let width =
        measure_run_width(pieces, rest, gap_width, &mut widest) + gap_width * sizing.trailing;
    let rest_width = width.max(sizing.icon);
    let spread = (REACH + 1.0) * (sizing.grown - rest) * widest;
    (rest_width + 2.0 * spread).ceil() + 2.0 * PLATE_PADDING
}

pub(super) fn fit_into(pieces: &[Piece], sizing: &Sizing, width: f32) -> (f32, f32) {
    let fits = |fit: f32, grown: f32| {
        wanted_width(
            pieces,
            &Sizing {
                fit,
                grown,
                ..*sizing
            },
        ) <= width
    };
    let at_rest = |fit: f32| Sizing { fit, ..*sizing }.rest();
    let whole = largest(|fit| fits(fit, fit));
    let bare = largest(|fit| fits(fit, at_rest(fit)));
    if whole >= bare {
        return (whole, whole);
    }
    let fit = f32::midpoint(whole, bare);
    let rest = at_rest(fit);
    let share = largest(|share| fits(fit, rest + (fit - rest) * share));
    (fit, rest + (fit - rest) * share)
}

/// The largest share, up to 1, that `fits`, which every smaller share
/// does. The plate is not quite in proportion to its icons, its spacing
/// and padding staying as they are: found by halving.
fn largest(fits: impl Fn(f32) -> bool) -> f32 {
    if fits(1.0) {
        return 1.0;
    }
    let (mut below, mut over) = (0.0, 1.0);
    for _ in 0..12 {
        let middle = f32::midpoint(below, over);
        if fits(middle) {
            below = middle;
        } else {
            over = middle;
        }
    }
    below
}

#[cfg(test)]
mod tests;
