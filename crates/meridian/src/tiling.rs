//! What of an output a window lies over: tiled over part of it, maximized
//! over all of it, or floating. Windows dragged against an output's edges
//! cover half of what the output leaves windows, a quarter at its corners,
//! or all of it at the top, with the room set kept around tiles. Snap
//! layouts lay them in thirds too.

use std::time::Instant;

use wayland_protocols::xdg::shell::server::xdg_toplevel::State as XdgState;

use crate::{
    animation::{Animated, AnimatedRect, Spring},
    geometry::{Logical, Point, Rectangle, Size},
    grabs::Edges,
    layers::usable_area,
    outputs::Output,
    render::shadow::SliceIds,
    scene::Id,
    settings::{Animations, Side, TileGaps},
    window::WindowId,
};

const EDGE: f64 = 2.0;
const TOUCH_EDGE: f64 = 24.0;
const CORNER: f64 = 0.2;

/// The states telling a client it is tiled, one for each edge.
pub const TILED: [XdgState; 4] = [
    XdgState::TiledLeft,
    XdgState::TiledRight,
    XdgState::TiledTop,
    XdgState::TiledBottom,
];

/// The states telling a v7 client its edges are constrained by compositor layout.
pub const CONSTRAINED: [XdgState; 4] = [
    XdgState::ConstrainedLeft,
    XdgState::ConstrainedRight,
    XdgState::ConstrainedTop,
    XdgState::ConstrainedBottom,
];
const PREVIEW_INSET: f64 = 8.0;

/// Where one of a tile's edges cuts across what the output leaves windows
/// inside the room kept at its edges: `at` of `of` of the way along.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cut {
    at: i32,
    of: i32,
}

impl Cut {
    const START: Self = Self { at: 0, of: 1 };
    const END: Self = Self { at: 1, of: 1 };

    const fn of(at: i32, of: i32) -> Self {
        Self { at, of }
    }

    fn share(self) -> f64 {
        f64::from(self.at) / f64::from(self.of.max(1))
    }

    fn along(self, length: i32) -> i32 {
        let along = i64::from(length) * i64::from(self.at) / i64::from(self.of.max(1));
        i32::try_from(along).unwrap_or(length)
    }
}

/// The part of an output a window covers, by where its edges cut across.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tile {
    left: Cut,
    right: Cut,
    top: Cut,
    bottom: Cut,
}

impl Tile {
    /// All of it, as a window maximized, the room kept around it.
    pub const FULL: Self = Self::across(Cut::START, Cut::END);
    pub const LEFT: Self = Self::across(Cut::START, Cut::of(1, 2));
    pub const RIGHT: Self = Self::across(Cut::of(1, 2), Cut::END);
    pub const TOP_LEFT: Self = Self::LEFT.down(Cut::START, Cut::of(1, 2));
    pub const TOP_RIGHT: Self = Self::RIGHT.down(Cut::START, Cut::of(1, 2));
    pub const BOTTOM_LEFT: Self = Self::LEFT.down(Cut::of(1, 2), Cut::END);
    pub const BOTTOM_RIGHT: Self = Self::RIGHT.down(Cut::of(1, 2), Cut::END);
    pub const LEFT_THIRD: Self = Self::across(Cut::START, Cut::of(1, 3));
    pub const MIDDLE_THIRD: Self = Self::across(Cut::of(1, 3), Cut::of(2, 3));
    pub const RIGHT_THIRD: Self = Self::across(Cut::of(2, 3), Cut::END);
    pub const LEFT_TWO_THIRDS: Self = Self::across(Cut::START, Cut::of(2, 3));
    pub const RIGHT_TWO_THIRDS: Self = Self::across(Cut::of(1, 3), Cut::END);

    const fn across(left: Cut, right: Cut) -> Self {
        Self {
            left,
            right,
            top: Cut::START,
            bottom: Cut::END,
        }
    }

    const fn down(self, top: Cut, bottom: Cut) -> Self {
        Self {
            top,
            bottom,
            ..self
        }
    }

    fn inside(area: Rectangle<i32, Logical>, gaps: TileGaps) -> Rectangle<i32, Logical> {
        let outer = gaps
            .outer
            .min((area.size.w - 1) / 2)
            .min((area.size.h - 1) / 2)
            .max(0);
        Rectangle::new(
            (area.loc.x + outer, area.loc.y + outer).into(),
            (area.size.w - 2 * outer, area.size.h - 2 * outer).into(),
        )
    }

    /// Its part of `area`, split on whole pixels, `gaps` kept around it.
    pub fn area(self, area: Rectangle<i32, Logical>, gaps: TileGaps) -> Rectangle<i32, Logical> {
        let area = Self::inside(area, gaps);
        let (width, height) = (area.size.w, area.size.h);
        let (left, right) = (self.left.along(width), self.right.along(width));
        let (top, bottom) = (self.top.along(height), self.bottom.along(height));
        // Split between the two sides of an edge shared with another tile.
        let (before, after) = (gaps.inner - gaps.inner / 2, gaps.inner / 2);
        let inset = |start: i32, end: i32, length: i32| {
            (
                if start == 0 { 0 } else { start + before },
                if end == length { length } else { end - after },
            )
        };
        let ((left, right), (top, bottom)) =
            (inset(left, right, width), inset(top, bottom, height));
        let (right, bottom) = (right.max(left + 1), bottom.max(top + 1));
        Rectangle::new(
            (area.loc.x + left, area.loc.y + top).into(),
            (right - left, bottom - top).into(),
        )
    }

    /// The tile [`Tile::area`] gives `frame` in `area`: where a tile went
    /// resized along with those beside it.
    pub fn at(
        frame: Rectangle<i32, Logical>,
        area: Rectangle<i32, Logical>,
        gaps: TileGaps,
    ) -> Self {
        let area = Self::inside(area, gaps);
        let (before, after) = (gaps.inner - gaps.inner / 2, gaps.inner / 2);
        let cut = |start: i32, end: i32, from: i32, length: i32| {
            if length <= 0 {
                return (Cut::START, Cut::END);
            }
            let (start, end) = (start - from, end - from);
            let left = if start <= before {
                Cut::START
            } else if start - before >= length {
                Cut::END
            } else {
                Cut::of(start - before, length)
            };
            let right = if end + after >= length {
                Cut::END
            } else if end + after <= 0 {
                Cut::START
            } else {
                Cut::of(end + after, length)
            };
            (left, right)
        };
        let (left, right) = cut(
            frame.loc.x,
            frame.loc.x + frame.size.w,
            area.loc.x,
            area.size.w,
        );
        let (top, bottom) = cut(
            frame.loc.y,
            frame.loc.y + frame.size.h,
            area.loc.y,
            area.size.h,
        );
        Self {
            left,
            right,
            top,
            bottom,
        }
    }

    /// Cut back so as not to cover those of `others` it would share an
    /// edge with: from the side of one reaching across all of it, as far as
    /// that one's edge, never off an edge of the output it was put against.
    /// One covering all of it, it covers as it is. Then grown to meet those
    /// facing it across the room they leave.
    #[must_use]
    pub fn beside(mut self, others: impl IntoIterator<Item = Self>) -> Self {
        let others: Vec<Self> = others.into_iter().collect();
        for &other in &others {
            let overlaps = self.left.share() < other.right.share()
                && other.left.share() < self.right.share()
                && self.top.share() < other.bottom.share()
                && other.top.share() < self.bottom.share();
            if !overlaps {
                continue;
            }
            let across = other.left.share() <= self.left.share()
                && other.right.share() >= self.right.share();
            let down = other.top.share() <= self.top.share()
                && other.bottom.share() >= self.bottom.share();
            let mut cut = self;
            if across && !down {
                (cut.top, cut.bottom) =
                    cut_along((self.top, self.bottom), (other.top, other.bottom));
            } else if down && !across {
                (cut.left, cut.right) =
                    cut_along((self.left, self.right), (other.left, other.right));
            }
            if cut.left.share() < cut.right.share() && cut.top.share() < cut.bottom.share() {
                self = cut;
            }
        }
        self.grown(&others)
    }

    fn grown(mut self, others: &[Self]) -> Self {
        let level = |tile: Self, other: &Self| {
            tile.top.share() < other.bottom.share() && other.top.share() < tile.bottom.share()
        };
        let above = |tile: Self, other: &Self| {
            tile.left.share() < other.right.share() && other.left.share() < tile.right.share()
        };
        if self.right.share() < 1.0 {
            let facing = others.iter().filter(|other| level(self, other));
            let edges = facing.map(|other| other.left);
            self.right = nearest(
                edges.filter(|edge| edge.share() >= self.right.share()),
                false,
            )
            .unwrap_or(self.right);
        }
        if self.left.share() > 0.0 {
            let facing = others.iter().filter(|other| level(self, other));
            let edges = facing.map(|other| other.right);
            self.left = nearest(edges.filter(|edge| edge.share() <= self.left.share()), true)
                .unwrap_or(self.left);
        }
        if self.bottom.share() < 1.0 {
            let facing = others.iter().filter(|other| above(self, other));
            let edges = facing.map(|other| other.top);
            self.bottom = nearest(
                edges.filter(|edge| edge.share() >= self.bottom.share()),
                false,
            )
            .unwrap_or(self.bottom);
        }
        if self.top.share() > 0.0 {
            let facing = others.iter().filter(|other| above(self, other));
            let edges = facing.map(|other| other.bottom);
            self.top = nearest(edges.filter(|edge| edge.share() <= self.top.share()), true)
                .unwrap_or(self.top);
        }
        self
    }

    /// Top to bottom against the output's edge on `side` and not the other,
    /// however wide.
    pub fn against(self, side: Side) -> bool {
        let tall = self.top.share() <= 0.0 && self.bottom.share() >= 1.0;
        let (left, right) = (self.left.share() <= 0.0, self.right.share() >= 1.0);
        tall && match side {
            Side::Left => left && !right,
            Side::Right => right && !left,
        }
    }

    /// Of `edges`, those not against the output's, which it is resized by.
    pub fn inner(self, edges: Edges) -> Edges {
        Edges {
            left: edges.left && self.left.share() > 0.0,
            right: edges.right && self.right.share() < 1.0,
            top: edges.top && self.top.share() > 0.0,
            bottom: edges.bottom && self.bottom.share() < 1.0,
            centred: false,
        }
    }
}

fn cut_along((from, to): (Cut, Cut), (start, end): (Cut, Cut)) -> (Cut, Cut) {
    let (at_start, at_end) = (from.share() <= 0.0, to.share() >= 1.0);
    if at_start && !at_end {
        if start.share() > from.share() {
            (from, start)
        } else {
            (from, end)
        }
    } else if at_end && !at_start {
        if end.share() < to.share() {
            (end, to)
        } else {
            (start, to)
        }
    } else if start.share() > from.share() {
        (from, start)
    } else {
        (end, to)
    }
}

fn nearest(cuts: impl Iterator<Item = Cut>, last: bool) -> Option<Cut> {
    let along = |a: &Cut, b: &Cut| a.share().total_cmp(&b.share());
    if last {
        cuts.max_by(along)
    } else {
        cuts.min_by(along)
    }
}

/// What of an output a window lies over, whether or not it is fullscreen
/// over that.
#[derive(Debug, Clone, PartialEq)]
pub enum Fit {
    Floating,
    Tiled {
        output: Output,
        tile: Tile,
    },
    /// Over all the room the output leaves windows, that kept around tiles
    /// aside; the tile it was maximized from, which it goes back to.
    Maximized {
        output: Output,
        from: Option<Tile>,
    },
}

impl Fit {
    pub fn output(&self) -> Option<&Output> {
        match self {
            Self::Floating => None,
            Self::Tiled { output, .. } | Self::Maximized { output, .. } => Some(output),
        }
    }

    /// The same, on another output.
    pub fn on(&self, to: &Output) -> Self {
        match self.clone() {
            Self::Floating => Self::Floating,
            Self::Tiled { tile, .. } => Self::Tiled {
                output: to.clone(),
                tile,
            },
            Self::Maximized { from, .. } => Self::Maximized {
                output: to.clone(),
                from,
            },
        }
    }

    /// Where a window so goes, `gaps` kept around it; none when floating.
    pub fn area(&self, gaps: TileGaps) -> Option<Rectangle<i32, Logical>> {
        match self {
            Self::Floating => None,
            Self::Tiled { output, tile } => Some(tile.area(usable_area(output), gaps)),
            Self::Maximized { output, .. } => Some(Tile::FULL.area(usable_area(output), gaps)),
        }
    }
}

/// What a window dropped where the pointer is does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Snap {
    Maximize,
    Tile(Tile),
}

impl Snap {
    /// Where a window goes on `output`.
    pub fn area(self, output: &Output, gaps: TileGaps) -> Rectangle<i32, Logical> {
        let usable = usable_area(output);
        match self {
            Self::Maximize => Tile::FULL.area(usable, gaps),
            Self::Tile(tile) => tile.area(usable, gaps),
        }
    }
}

/// A window held against an output's edge: where it goes dropped, and a
/// preview of that growing out of the window.
#[derive(Debug)]
pub struct Snapping {
    pub window: WindowId,
    pub output: Output,
    pub snap: Snap,
    gaps: TileGaps,
    /// The preview's, from frame to frame.
    pub id: Id,
    /// Its shadow's, on glass.
    pub shadow_ids: SliceIds,
    bounds: Rectangle<f64, Logical>,
    frame: AnimatedRect,
    opacity: Animated,
    travel_spring: Spring,
    fade_spring: Spring,
}

impl Snapping {
    /// Grows out of `frame`, the window's, honoring `animations` (fading in
    /// place at the target when reduced motion is enabled).
    pub fn new(
        window: WindowId,
        output: Output,
        snap: Snap,
        gaps: TileGaps,
        frame: Rectangle<i32, Logical>,
        now: Instant,
        animations: Animations,
    ) -> Self {
        let travel_spring = animations.travel(Spring::QUICK).critically_damped();
        let fade_spring = animations.spring_calm(Spring::QUICK);
        let target = grown_area(&output, snap, gaps);
        let start = if animations.reduced {
            target
        } else {
            frame.to_f64()
        };
        Self {
            window,
            output,
            snap,
            gaps,
            id: Id::new(),
            shadow_ids: std::array::from_fn(|_| Id::new()),
            bounds: start.merge(target),
            frame: AnimatedRect::at(start).toward(target, travel_spring, now),
            opacity: Animated::at(0.0).toward(1.0, fade_spring, now),
            travel_spring,
            fade_spring,
        }
    }

    /// Goes over to another place from where it shows at `now`, carrying its
    /// current velocity.
    pub fn retarget(&mut self, output: Output, snap: Snap, now: Instant) {
        self.output = output;
        self.snap = snap;
        let target = self.grown();
        self.bounds = self.frame.value(now).merge(target);
        self.frame = self.frame.toward(target, self.travel_spring, now);
        self.opacity = self.opacity.toward(1.0, self.fade_spring, now);
    }

    fn grown(&self) -> Rectangle<f64, Logical> {
        grown_area(&self.output, self.snap, self.gaps)
    }

    /// All the preview covers on its way to where it goes.
    pub fn room(&self) -> Rectangle<f64, Logical> {
        self.bounds
    }

    /// Where the preview shows at `now`.
    pub fn preview(&self, now: Instant) -> Rectangle<f64, Logical> {
        self.frame.value(now)
    }

    pub fn opacity(&self, now: Instant) -> f64 {
        self.opacity.value(now).clamp(0.0, 1.0)
    }

    pub fn settled(&self, now: Instant) -> bool {
        self.frame.done(now) && self.opacity.done(now)
    }
}

fn grown_area(output: &Output, snap: Snap, gaps: TileGaps) -> Rectangle<f64, Logical> {
    let area = snap.area(output, gaps).to_f64();
    Rectangle::new(
        area.loc + Point::from((PREVIEW_INSET, PREVIEW_INSET)),
        area.size - Size::from((2.0 * PREVIEW_INSET, 2.0 * PREVIEW_INSET)),
    )
}

pub(crate) const SLACK: i32 = 4;

/// The tiles among `tiles` that follow `edges` of the one `dragged` being
/// dragged, `gap` apart: those across each edge, and those along it on
/// either side as far as it runs on, lined up with them. Each with its
/// own edges that follow; `dragged` among them with those of its edges
/// that have tiles across.
pub fn along_edges(
    dragged: WindowId,
    edges: Edges,
    tiles: &[(WindowId, Rectangle<i32, Logical>)],
    gap: i32,
) -> Vec<(WindowId, Edges)> {
    let Some(from) = tiles.iter().position(|&(id, _)| id == dragged) else {
        return Vec::new();
    };
    let frame = tiles[from].1;
    let mut follows = vec![Edges::default(); tiles.len()];
    let sides = [
        (edges.left, Axis::Across, false),
        (edges.right, Axis::Across, true),
        (edges.top, Axis::Down, false),
        (edges.bottom, Axis::Down, true),
    ];
    for (dragged_side, axis, at_end) in sides {
        if !dragged_side {
            continue;
        }
        // The ends of the tiles before the edge meet it, the starts of
        // those after it meet it `gap` further on.
        let line = if at_end {
            axis.end(frame)
        } else {
            axis.start(frame) - gap
        };
        let (ends, starts) = on_line(tiles, from, at_end, line, gap, axis);
        if ends.is_empty() || starts.is_empty() {
            continue;
        }
        for (indices, at_end) in [(ends, true), (starts, false)] {
            for index in indices {
                let edges = &mut follows[index];
                match (axis, at_end) {
                    (Axis::Across, true) => edges.right = true,
                    (Axis::Across, false) => edges.left = true,
                    (Axis::Down, true) => edges.bottom = true,
                    (Axis::Down, false) => edges.top = true,
                }
            }
        }
    }
    tiles
        .iter()
        .zip(follows)
        .filter(|(_, edges)| *edges != Edges::default())
        .map(|(&(id, _), edges)| (id, edges))
        .collect()
}

#[derive(Debug, Clone, Copy)]
enum Axis {
    Across,
    Down,
}

impl Axis {
    fn start(self, frame: Rectangle<i32, Logical>) -> i32 {
        match self {
            Self::Across => frame.loc.x,
            Self::Down => frame.loc.y,
        }
    }

    fn end(self, frame: Rectangle<i32, Logical>) -> i32 {
        match self {
            Self::Across => frame.loc.x + frame.size.w,
            Self::Down => frame.loc.y + frame.size.h,
        }
    }

    fn span(self, frame: Rectangle<i32, Logical>) -> (i32, i32) {
        match self {
            Self::Across => (frame.loc.y, frame.loc.y + frame.size.h),
            Self::Down => (frame.loc.x, frame.loc.x + frame.size.w),
        }
    }
}

fn on_line(
    tiles: &[(WindowId, Rectangle<i32, Logical>)],
    from: usize,
    at_end: bool,
    line: i32,
    gap: i32,
    axis: Axis,
) -> (Vec<usize>, Vec<usize>) {
    let (mut ends, mut starts) = if at_end {
        (vec![from], Vec::new())
    } else {
        (Vec::new(), vec![from])
    };
    // Across from one of `others`, or lined up along the edge with one,
    // `gap` or so apart.
    let joined = |index: usize, others: &[usize], reach: i32| {
        let (start, end) = axis.span(tiles[index].1);
        others.iter().any(|&other| {
            let (other_start, other_end) = axis.span(tiles[other].1);
            start < other_end + reach && other_start < end + reach
        })
    };
    let along = gap + SLACK;
    loop {
        let mut grown = false;
        for (index, &(_, frame)) in tiles.iter().enumerate() {
            if !ends.contains(&index)
                && (axis.end(frame) - line).abs() <= SLACK
                && (joined(index, &starts, 0) || joined(index, &ends, along))
            {
                ends.push(index);
                grown = true;
            }
            if !starts.contains(&index)
                && (axis.start(frame) - line - gap).abs() <= SLACK
                && (joined(index, &ends, 0) || joined(index, &starts, along))
            {
                starts.push(index);
                grown = true;
            }
        }
        if !grown {
            return (ends, starts);
        }
    }
}

/// Where a window dragged with the pointer or a finger at `point` goes when
/// dropped, on an output covering `output` with `usable` area: at its edges
/// only where the input cannot go on to another output, which `open` tells.
pub fn snap_at(
    point: Point<f64, Logical>,
    output: Rectangle<i32, Logical>,
    usable: Rectangle<i32, Logical>,
    by_touch: bool,
    open: impl Fn(Point<f64, Logical>) -> bool,
) -> Option<Snap> {
    let edge = if by_touch { TOUCH_EDGE } else { EDGE };
    let top_edge = if by_touch {
        f64::from(usable.loc.y - output.loc.y).max(TOUCH_EDGE)
    } else {
        EDGE
    };
    let output = output.to_f64();
    let (left, top) = (output.loc.x, output.loc.y);
    let (right, bottom) = (left + output.size.w, top + output.size.h);
    let wall = |at: bool, beyond: Point<f64, Logical>| at && !open(beyond);
    let at_left = wall(point.x < left + edge, (left - 1.0, point.y).into());
    let at_right = wall(point.x >= right - edge, (right, point.y).into());
    let at_top = wall(point.y < top + top_edge, (point.x, top - 1.0).into());
    let at_bottom = wall(point.y >= bottom - edge, (point.x, bottom).into());
    let near_left = point.x < left + output.size.w * CORNER;
    let near_right = point.x >= right - output.size.w * CORNER;
    let near_top = point.y < top + output.size.h * CORNER;
    let near_bottom = point.y >= bottom - output.size.h * CORNER;
    let corner = |side: bool, end: bool, near_side: bool, near_end: bool| {
        (side && near_end) || (end && near_side)
    };
    let tile = if corner(at_left, at_top, near_left, near_top) {
        Tile::TOP_LEFT
    } else if corner(at_right, at_top, near_right, near_top) {
        Tile::TOP_RIGHT
    } else if corner(at_left, at_bottom, near_left, near_bottom) {
        Tile::BOTTOM_LEFT
    } else if corner(at_right, at_bottom, near_right, near_bottom) {
        Tile::BOTTOM_RIGHT
    } else if at_left {
        Tile::LEFT
    } else if at_right {
        Tile::RIGHT
    } else if at_top {
        return Some(Snap::Maximize);
    } else {
        return None;
    };
    Some(Snap::Tile(tile))
}

#[cfg(test)]
mod tests;
