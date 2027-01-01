//! Where windows and workspaces go in the overview: rows of windows spread
//! over an area, and the strip of workspaces.

use crate::{
    animation::Pose,
    geometry::{Logical, Point, Rectangle, Size},
    window::{WindowId, center},
};

use super::HIGHLIGHT;

pub(super) const MARGIN: i32 = 48;
pub(super) const GAP: f64 = 32.0;
/// Room kept beneath bottom-row overview cards for hover lift, highlight halo,
/// and the selected window's title pill above the dock or bottom screen edge.
pub(super) const BOTTOM_CLEARANCE: f64 = 64.0;
const ROW_GAP: f64 = 56.0;
/// The most of itself a window is shown at, so that even one alone is seen
/// to be in the overview.
const MAX_SCALE: f64 = 0.95;
const SHORT_BOOST: f64 = 0.5;
const SPACE_WEIGHT: f64 = 0.1;
const LEVEL: f64 = 64.0;
const LIFT: f64 = 1.04;
/// The strip of workspaces along the top of each output: how far down, how
/// tall each workspace is at most and how far apart, and how far above the
/// windows.
pub(super) const STRIP_TOP: i32 = 24;
pub(super) const WORKSPACE_HEIGHT: i32 = 72;
pub(super) const WORKSPACE_GAP: i32 = 16;
pub(super) const STREAM_GAP: i32 = 16;
pub(super) const STRIP_BELOW: i32 = 32;

const PEEK: f64 = 0.06;
pub(super) const CARD_RADIUS: f64 = 24.0;
const FAN_GAP: f64 = 30.0;
const FAN_ROW_GAP: f64 = 46.0;

/// Edge of an output where a visible dock plate sits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DockEdge {
    Bottom,
    Left,
    Right,
}

/// Output area clear of exclusive zones and any visible dock plate on
/// `Bottom`, `Left`, or `Right`, without double-counting an already excluded
/// dock zone.
pub(super) fn dock_clear_area(
    area: Rectangle<i32, Logical>,
    usable: Rectangle<i32, Logical>,
    dock: Option<(DockEdge, i32)>,
) -> Rectangle<i32, Logical> {
    let mut clear = usable;
    let Some((edge, depth)) = dock.filter(|&(_, depth)| depth > 0) else {
        return clear;
    };
    match edge {
        DockEdge::Bottom => {
            let dock_top = area.loc.y + area.size.h - depth;
            let bottom = (clear.loc.y + clear.size.h).min(dock_top);
            clear.size.h = (bottom - clear.loc.y).max(1);
        }
        DockEdge::Left => {
            let dock_right = area.loc.x + depth;
            let right = clear.loc.x + clear.size.w;
            clear.loc.x = clear.loc.x.max(dock_right);
            clear.size.w = (right - clear.loc.x).max(1);
        }
        DockEdge::Right => {
            let dock_left = area.loc.x + area.size.w - depth;
            let right = (clear.loc.x + clear.size.w).min(dock_left);
            clear.size.w = (right - clear.loc.x).max(1);
        }
    }
    clear
}

/// Spacious anchored stage area where overview windows spread out: below the
/// workspace strip (when shown) and above the dock or bottom margin.
pub(super) fn stage(
    usable: Rectangle<i32, Logical>,
    strip: bool,
    bottom: f64,
) -> Rectangle<f64, Logical> {
    let usable = usable.to_f64();
    let top = if strip {
        f64::from(STRIP_TOP + WORKSPACE_HEIGHT + STRIP_BELOW)
    } else {
        f64::from(MARGIN)
    };
    let margin = f64::from(MARGIN);
    let width = (usable.size.w - 2.0 * margin).max(1.0);
    let height = (usable.size.h - top - bottom).max(1.0);
    Rectangle::new(
        (usable.loc.x + margin, usable.loc.y + top).into(),
        (width, height).into(),
    )
}

/// Centered aspect-fitted rectangle inside `stage` for a remote stream
/// workspace card and its disconnect prompt.
pub(super) fn stream_frame(
    stage: Rectangle<f64, Logical>,
    size: Size<i32, Logical>,
) -> Rectangle<f64, Logical> {
    let (width, height) = (f64::from(size.w.max(1)), f64::from(size.h.max(1)));
    let room_w = (stage.size.w - 2.0 * width * PEEK)
        .max(stage.size.w * 0.7)
        .max(1.0);
    let scale = (room_w / width).min(stage.size.h / height).min(MAX_SCALE);
    let (w, h) = ((width * scale).round(), (height * scale).round());
    Rectangle::new(
        (
            (stage.loc.x + (stage.size.w - w) * 0.5).round(),
            (stage.loc.y + (stage.size.h - h) * 0.5).round(),
        )
            .into(),
        (w.max(1.0), h.max(1.0)).into(),
    )
}

pub(super) fn strip(
    usable: Rectangle<i32, Logical>,
    size: Size<i32, Logical>,
    count: usize,
    ordinary: usize,
) -> Vec<Rectangle<f64, Logical>> {
    let usable = usable.to_f64();
    let shape = f64::from(size.w) / f64::from(size.h.max(1));
    let number = count as f64;
    let has_stream_gap = ordinary > 0 && ordinary < count;
    let (height, gap, stream_gap) = (
        f64::from(WORKSPACE_HEIGHT),
        f64::from(WORKSPACE_GAP),
        if has_stream_gap {
            f64::from(STREAM_GAP)
        } else {
            0.0
        },
    );
    let wanted = number * height * shape + (number - 1.0).max(0.0) * gap + stream_gap;
    let room = usable.size.w - 2.0 * f64::from(MARGIN);
    let fit = (room / wanted.max(1.0)).min(1.0);
    let (width, height, gap, stream_gap) = (
        (height * shape * fit).round(),
        (height * fit).round(),
        (gap * fit).round(),
        (stream_gap * fit).round(),
    );
    let row = number * width + (number - 1.0).max(0.0) * gap + stream_gap;
    let left = (usable.loc.x + (usable.size.w - row) / 2.0).round();
    (0..count)
        .map(|index| {
            let extra = if has_stream_gap && index >= ordinary {
                stream_gap
            } else {
                0.0
            };
            Rectangle::new(
                Point::from((
                    left + index as f64 * (width + gap) + extra,
                    usable.loc.y + f64::from(STRIP_TOP),
                )),
                (width, height).into(),
            )
        })
        .collect()
}

pub(super) fn placed_pose(frame: Rectangle<f64, Logical>) -> Pose {
    Pose {
        frame,
        alpha: 1.0,
        round: 1.0,
        rotation: 0.0,
    }
}

pub(super) fn lift(frame: Rectangle<f64, Logical>) -> Rectangle<f64, Logical> {
    let reach = GAP / 2.0 - HIGHLIGHT - 1.0;
    let longest = frame.size.w.max(frame.size.h).max(1.0);
    grown(frame, LIFT.min(1.0 + 2.0 * reach / longest))
}

fn grown(frame: Rectangle<f64, Logical>, scale: f64) -> Rectangle<f64, Logical> {
    let size = frame.size.to_point().upscale(scale).to_size();
    Rectangle::new(
        frame.loc + (frame.size.to_point() - size.to_point()).downscale(2.0),
        size,
    )
}

type Row = Vec<(WindowId, Rectangle<i32, Logical>)>;

struct Sizing {
    area: Rectangle<f64, Logical>,
}

impl Sizing {
    fn boost(&self, frame: Rectangle<i32, Logical>) -> f64 {
        let short = 1.0 - (f64::from(frame.size.h) / self.area.size.h.max(1.0)).min(1.0);
        1.0 + SHORT_BOOST * short
    }

    fn shown(&self, frame: Rectangle<i32, Logical>, scale: f64) -> f64 {
        (scale * self.boost(frame)).min(MAX_SCALE)
    }

    fn row_width(&self, row: &Row, scale: f64) -> f64 {
        GAP * (row.len() as f64 - 1.0)
            + row
                .iter()
                .map(|&(_, frame)| f64::from(frame.size.w) * self.shown(frame, scale))
                .sum::<f64>()
    }

    fn row_height(&self, row: &Row, scale: f64) -> f64 {
        row.iter()
            .map(|&(_, frame)| f64::from(frame.size.h) * self.shown(frame, scale))
            .fold(0.0, f64::max)
    }

    fn height(&self, rows: &[Row], scale: f64) -> f64 {
        ROW_GAP * rows.len() as f64
            + rows
                .iter()
                .map(|row| self.row_height(row, scale))
                .sum::<f64>()
    }

    fn fits(&self, rows: &[Row], scale: f64) -> bool {
        self.height(rows, scale) <= self.area.size.h
            && rows
                .iter()
                .all(|row| self.row_width(row, scale) <= self.area.size.w)
    }

    /// The largest scale the rows fit at. As windows reach the most they
    /// are shown at, the rest keep growing, so it is searched for.
    fn largest(&self, rows: &[Row]) -> f64 {
        if self.fits(rows, MAX_SCALE) {
            return MAX_SCALE;
        }
        let (mut fitting, mut over) = (0.0, MAX_SCALE);
        for _ in 0..32 {
            let middle = f64::midpoint(fitting, over);
            if self.fits(rows, middle) {
                fitting = middle;
            } else {
                over = middle;
            }
        }
        fitting
    }

    fn worth(&self, rows: &[Row], scale: f64) -> f64 {
        let covered: f64 = rows
            .iter()
            .flatten()
            .map(|&(_, frame)| {
                let shown = self.shown(frame, scale);
                f64::from(frame.size.w) * shown * f64::from(frame.size.h) * shown
            })
            .sum();
        scale + SPACE_WEIGHT * covered / (self.area.size.w * self.area.size.h).max(1.0)
    }

    fn split(&self, sorted: &[(WindowId, Rectangle<i32, Logical>)], wanted: usize) -> Vec<Row> {
        let width = |frame: Rectangle<i32, Logical>| f64::from(frame.size.w) * self.boost(frame);
        let total: f64 = sorted.iter().map(|&(_, frame)| width(frame)).sum();
        let mut rows: Vec<Row> = vec![Vec::new(); wanted];
        let mut before = 0.0;
        for &(id, frame) in sorted {
            let row = ((before + width(frame) / 2.0) / (total / wanted as f64)) as usize;
            rows[row.min(wanted - 1)].push((id, frame));
            before += width(frame);
        }
        rows.retain(|row| !row.is_empty());
        rows
    }
}

/// Lays windows out in rows over an area, in the order they are on their
/// output: rows top to bottom as the windows were, each left to right, the
/// windows of a row standing on one line with room for a title under it.
/// Windows keep their sizes to each other, but a short one is shown larger
/// against the rest, so a small window beside a large one can still be made
/// out; none is shown larger than [`MAX_SCALE`] of itself. Every window
/// with its frame there and its row.
pub(super) fn lay_out(
    windows: &[(WindowId, Rectangle<i32, Logical>)],
    area: Rectangle<i32, Logical>,
) -> Vec<(WindowId, Rectangle<i32, Logical>, usize)> {
    if windows.is_empty() {
        return Vec::new();
    }
    let sizing = Sizing {
        area: area.to_f64(),
    };
    let mut sorted = windows.to_vec();
    order_along(&mut sorted, |middle| middle.y);
    let (rows, scale, _) = (1..=sorted.len())
        .map(|wanted| {
            let rows = sizing.split(&sorted, wanted);
            let scale = sizing.largest(&rows);
            let worth = sizing.worth(&rows, scale);
            (rows, scale, worth)
        })
        .fold((Vec::new(), 0.0, f64::MIN), |best, tried| {
            if tried.2 > best.2 { tried } else { best }
        });

    let area = sizing.area;
    let mut top = area.loc.y + (area.size.h - sizing.height(&rows, scale)) / 2.0;
    let mut placed = Vec::new();
    for (index, mut row) in rows.into_iter().enumerate() {
        order_along(&mut row, |middle| middle.x);
        let tallest = sizing.row_height(&row, scale);
        let mut left = area.loc.x + (area.size.w - sizing.row_width(&row, scale)) / 2.0;
        for (id, frame) in row {
            let shown = sizing.shown(frame, scale);
            let (w, h) = (
                f64::from(frame.size.w) * shown,
                f64::from(frame.size.h) * shown,
            );
            let at = Rectangle::new(
                (left.round() as i32, (top + tallest - h).round() as i32).into(),
                (w.round() as i32, h.round() as i32).into(),
            );
            placed.push((id, at, index));
            left += w + GAP;
        }
        top += tallest + ROW_GAP;
    }
    placed
}

/// Center-focused overview layout shared across all overview motion styles:
/// keeps a pair in spatial left-to-right order, places the active window at
/// center-front for three or more windows, and balances surrounding windows
/// around it within `area`, never scaling any window above [`MAX_SCALE`].
pub(super) fn spread_centered(
    windows: &[(WindowId, Rectangle<i32, Logical>)],
    focused: Option<WindowId>,
    area: Rectangle<i32, Logical>,
) -> Vec<(WindowId, Rectangle<i32, Logical>, usize)> {
    if windows.len() <= 1 {
        return lay_out(windows, area);
    }
    let area_f = area.to_f64();
    let focused_entry = focused
        .and_then(|id| windows.iter().copied().find(|&(win_id, _)| win_id == id))
        .or_else(|| windows.last().copied());
    let Some(focused_entry) = focused_entry else {
        return Vec::new();
    };
    if windows.len() == 2 {
        let mut pair = windows.to_vec();
        order_along(&mut pair, |middle| middle.x);
        return place_centered_rows(&[pair], focused_entry.0, area_f, true);
    }
    let mut others: Vec<_> = windows
        .iter()
        .copied()
        .filter(|&(id, _)| id != focused_entry.0)
        .collect();
    order_along(&mut others, |middle| middle.x);

    if let &[left, right] = others.as_slice() {
        let ordered = vec![left, focused_entry, right];
        return place_centered_rows(&[ordered], focused_entry.0, area_f, true);
    }
    let left = others[0];
    let right = *others.last().unwrap_or(&left);
    let front_row = vec![left, focused_entry, right];
    let back_rows = split_back_rows(&others[1..others.len() - 1]);
    let mut rows = back_rows;
    rows.push(front_row);
    place_centered_rows(&rows, focused_entry.0, area_f, false)
}

fn split_back_rows(others: &[(WindowId, Rectangle<i32, Logical>)]) -> Vec<Row> {
    if others.len() <= 4 {
        return vec![others.to_vec()];
    }
    let row_count = others.len().div_ceil(4);
    let base = others.len() / row_count;
    let extra = others.len() % row_count;
    let mut rows = Vec::with_capacity(row_count);
    let mut offset = 0;
    for row_idx in 0..row_count {
        let take = base + usize::from(row_idx < extra);
        rows.push(others[offset..offset + take].to_vec());
        offset += take;
    }
    rows
}

fn centered_row_heights(rows: usize, avail_h: f64, single_row: bool) -> Vec<f64> {
    if single_row {
        return vec![avail_h * 0.78];
    }
    if rows == 2 {
        return vec![avail_h * 0.44, avail_h * 0.56];
    }
    let front_weight = 1.15;
    let total_weight = (rows - 1) as f64 + front_weight;
    (0..rows)
        .map(|idx| {
            let weight = if idx + 1 == rows { front_weight } else { 1.0 };
            avail_h * (weight / total_weight)
        })
        .collect()
}

fn place_centered_row(
    row: &Row,
    (row_idx, focused, single_row): (usize, WindowId, bool),
    (area, top, max_h): (Rectangle<f64, Logical>, f64, f64),
    placed: &mut Vec<(WindowId, Rectangle<i32, Logical>, usize)>,
) {
    let scales: Vec<f64> = row
        .iter()
        .map(|&(id, frame)| {
            let boost = if id == focused { 1.08 } else { 0.94 };
            ((max_h * boost) / f64::from(frame.size.h.max(1))).min(MAX_SCALE)
        })
        .collect();
    let gaps = FAN_GAP * row.len().saturating_sub(1) as f64;
    let sum_w: f64 = row
        .iter()
        .zip(&scales)
        .map(|(&(_, frame), &s)| f64::from(frame.size.w.max(1)) * s)
        .sum();
    let shrink = if sum_w + gaps > area.size.w {
        ((area.size.w - gaps).max(1.0) / sum_w.max(1.0)).min(1.0)
    } else {
        1.0
    };
    let mut left = area.loc.x + (area.size.w - (sum_w * shrink + gaps)) * 0.5;
    for (&(id, frame), &base_scale) in row.iter().zip(&scales) {
        let s = (base_scale * shrink).min(MAX_SCALE);
        let w = (f64::from(frame.size.w.max(1)) * s).min(area.size.w);
        let h = (f64::from(frame.size.h.max(1)) * s).min(max_h);
        let y_bias = if !single_row {
            0.0
        } else if id == focused {
            10.0
        } else {
            -10.0
        };
        let y = (top + (max_h - h) * 0.5 + y_bias)
            .clamp(area.loc.y, (area.loc.y + area.size.h - h).max(area.loc.y));
        let at = Rectangle::new(
            (left.round() as i32, y.round() as i32).into(),
            (w.round().max(1.0) as i32, h.round().max(1.0) as i32).into(),
        );
        placed.push((id, at, row_idx));
        left += w + FAN_GAP;
    }
}

fn place_centered_rows(
    rows: &[Row],
    focused: WindowId,
    area: Rectangle<f64, Logical>,
    single_row: bool,
) -> Vec<(WindowId, Rectangle<i32, Logical>, usize)> {
    let row_gap = if rows.len() > 1 { FAN_ROW_GAP } else { 0.0 };
    let avail_h = (area.size.h - row_gap * (rows.len().saturating_sub(1)) as f64).max(1.0);
    let row_heights = centered_row_heights(rows.len(), avail_h, single_row);
    let total_h: f64 =
        row_heights.iter().sum::<f64>() + row_gap * rows.len().saturating_sub(1) as f64;
    let mut top = area.loc.y + (area.size.h - total_h) * 0.5;
    let mut placed = Vec::new();
    for (row_idx, (row, &max_h)) in rows.iter().zip(&row_heights).enumerate() {
        place_centered_row(
            row,
            (row_idx, focused, single_row),
            (area, top, max_h),
            &mut placed,
        );
        top += max_h + row_gap;
    }
    placed
}

fn order_along(
    windows: &mut [(WindowId, Rectangle<i32, Logical>)],
    along: impl Fn(Point<f64, Logical>) -> f64,
) {
    let at = |window: &(WindowId, Rectangle<i32, Logical>)| along(center(window.1));
    windows.sort_by(|a, b| at(a).total_cmp(&at(b)));
    let mut start = 0;
    while start < windows.len() {
        let first = at(&windows[start]);
        let end = windows[start..]
            .iter()
            .position(|window| at(window) - first > LEVEL)
            .map_or(windows.len(), |run| start + run);
        windows[start..end].sort_by_key(|&(id, _)| id);
        start = end;
    }
}

#[cfg(test)]
mod tests;
