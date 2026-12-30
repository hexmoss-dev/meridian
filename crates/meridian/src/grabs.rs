//! The pointer held by the compositor while it moves or resizes a window.

use wayland_protocols::xdg::shell::server::xdg_toplevel::ResizeEdge;

use crate::{
    cursor::CursorIcon,
    geometry::{Logical, Point, Rectangle, Size},
    outputs::Output,
    shell::output_area,
    state::State,
    window::WindowId,
};

/// The edges of a frame being dragged.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Edges {
    pub left: bool,
    pub right: bool,
    pub top: bool,
    pub bottom: bool,
    /// The edges across move too, as far the other way, so that the frame
    /// keeps its middle: a modal dialog stays where it was put.
    pub centred: bool,
}

impl Edges {
    /// The edges nearest a point in a frame: the corner of its quarter.
    pub fn nearest(frame: Rectangle<i32, Logical>, point: Point<f64, Logical>) -> Self {
        let middle = crate::window::center(frame);
        Self {
            left: point.x < middle.x,
            right: point.x >= middle.x,
            top: point.y < middle.y,
            bottom: point.y >= middle.y,
            centred: false,
        }
    }

    /// The cursor shape that shows these edges being dragged.
    pub fn cursor(self) -> CursorIcon {
        match (self.left, self.right, self.top, self.bottom) {
            (true, _, true, _) => CursorIcon::NwResize,
            (_, true, true, _) => CursorIcon::NeResize,
            (true, _, _, true) => CursorIcon::SwResize,
            (_, true, _, true) => CursorIcon::SeResize,
            (true, ..) => CursorIcon::WResize,
            (_, true, ..) => CursorIcon::EResize,
            (_, _, true, _) => CursorIcon::NResize,
            (_, _, _, true) => CursorIcon::SResize,
            _ => CursorIcon::Default,
        }
    }

    /// A frame of `grabbed`'s size dragged by `delta` at these edges, never
    /// less than a pixel across.
    pub fn resized(
        self,
        grabbed: Size<i32, Logical>,
        delta: Point<i32, Logical>,
    ) -> Size<i32, Logical> {
        let delta = if self.centred { delta + delta } else { delta };
        let width = if self.left {
            grabbed.w - delta.x
        } else if self.right {
            grabbed.w + delta.x
        } else {
            grabbed.w
        };
        let height = if self.top {
            grabbed.h - delta.y
        } else if self.bottom {
            grabbed.h + delta.y
        } else {
            grabbed.h
        };
        (width.max(1), height.max(1)).into()
    }

    /// Whether resizing along these edges moves the frame's top edge.
    pub const fn moves_top(self) -> bool {
        self.top || (self.centred && self.bottom)
    }

    /// Where a frame of `size` goes, the edges opposite the dragged ones
    /// staying where they were in `grabbed`.
    pub fn anchored(
        self,
        grabbed: Rectangle<i32, Logical>,
        size: Size<i32, Logical>,
    ) -> Point<i32, Logical> {
        let x = if self.centred && (self.left || self.right) {
            grabbed.loc.x + (grabbed.size.w - size.w) / 2
        } else if self.left {
            grabbed.loc.x + grabbed.size.w - size.w
        } else {
            grabbed.loc.x
        };
        let y = if self.centred && (self.top || self.bottom) {
            grabbed.loc.y + (grabbed.size.h - size.h) / 2
        } else if self.top {
            grabbed.loc.y + grabbed.size.h - size.h
        } else {
            grabbed.loc.y
        };
        (x, y).into()
    }
}

impl From<ResizeEdge> for Edges {
    fn from(edge: ResizeEdge) -> Self {
        let (left, right, top, bottom) = match edge {
            ResizeEdge::Top => (false, false, true, false),
            ResizeEdge::Bottom => (false, false, false, true),
            ResizeEdge::Left => (true, false, false, false),
            ResizeEdge::Right => (false, true, false, false),
            ResizeEdge::TopLeft => (true, false, true, false),
            ResizeEdge::TopRight => (false, true, true, false),
            ResizeEdge::BottomLeft => (true, false, false, true),
            ResizeEdge::BottomRight => (false, true, false, true),
            _ => (false, false, false, false),
        };
        Self {
            left,
            right,
            top,
            bottom,
            centred: false,
        }
    }
}

/// A window following the pointer.
pub struct MoveGrab {
    /// Where the pointer was when the grab began.
    pub start: Point<f64, Logical>,
    pub window: WindowId,
    /// Where the frame was when the grab began.
    pub origin: Point<i32, Logical>,
    /// Grabbed filling its output: dragged far enough, it goes back to its
    /// floating size.
    pub unfill: bool,
    /// Dragged by a finger rather than a pointer device.
    pub by_touch: bool,
}

/// A window a finger holds, as its client asked, moving or resizing it as
/// the finger goes.
pub enum FingerGrab {
    Move(MoveGrab),
    Resize(ResizeGrab),
}

/// A window whose edges follow those of another being dragged, with its
/// frame when the drag began.
pub type Following = (WindowId, Edges, Rectangle<i32, Logical>);

/// A window's frame following the pointer at some of its edges.
pub struct ResizeGrab {
    /// Where the pointer was when the grab began.
    pub start: Point<f64, Logical>,
    pub window: WindowId,
    pub edges: Edges,
    /// The frame when the grab began.
    pub grabbed: Rectangle<i32, Logical>,
    /// Tiled windows beside it, with their edges that follow the dragged
    /// ones and their frames when the grab began.
    pub neighbours: Vec<Following>,
}

/// The point one logical pixel above `area`'s top edge at horizontal position
/// `x`, clamped into `area`'s horizontal span.
pub(crate) fn top_seam_probe(x: f64, area: Rectangle<i32, Logical>) -> Point<f64, Logical> {
    let bounds = area.to_f64();
    let (left, top) = (bounds.loc.x, bounds.loc.y);
    let right = left + bounds.size.w;
    let probe_x = x.clamp(left, (right - 1.0).max(left));
    (probe_x, top - 1.0).into()
}

/// The lowest `y` a floating window's top edge may reach on `area` at
/// horizontal position `x`, or `None` when another output sits directly
/// above that top edge.
pub(crate) fn outer_top_limit(
    x: f64,
    area: Rectangle<i32, Logical>,
    usable: Rectangle<i32, Logical>,
    open: impl Fn(Point<f64, Logical>) -> bool,
) -> Option<i32> {
    (!open(top_seam_probe(x, area))).then_some(usable.loc.y)
}

impl State {
    pub(crate) fn output_containing(&self, point: Point<f64, Logical>) -> Option<&Output> {
        self.shell
            .outputs
            .iter()
            .find(|output| output_area(output).to_f64().contains(point))
    }

    pub(crate) fn floating_top_limit(
        &self,
        probe: Point<f64, Logical>,
        fallback: Point<f64, Logical>,
    ) -> Option<i32> {
        let mut output = self
            .output_containing(probe)
            .cloned()
            .or_else(|| self.output_at(fallback))?;
        for _ in 0..self.shell.outputs.len() {
            let area = output_area(&output);
            let Some(above) = self.output_containing(top_seam_probe(probe.x, area)) else {
                return Some(crate::layers::usable_area(&output).loc.y);
            };
            if probe.y >= f64::from(area.loc.y) {
                return None;
            }
            output = above.clone();
        }
        None
    }

    pub(crate) fn clamp_floating_top(&self, grabbed: Rectangle<i32, Logical>, top: i32) -> i32 {
        let center = crate::window::center(grabbed);
        self.floating_top_limit((center.x, f64::from(top)).into(), center)
            .map_or(top, |min_top| top.max(min_top))
    }

    pub(crate) fn resize_held(&mut self, grab: &ResizeGrab, location: Point<f64, Logical>) {
        let mut delta = (location - grab.start).to_i32_round();
        if !grab.neighbours.is_empty() {
            let resized = (grab.window, grab.edges, grab.grabbed);
            delta = self.held_delta(
                std::iter::once(resized).chain(grab.neighbours.iter().copied()),
                delta,
            );
        }
        delta = self.clamp_tile_resize_delta(grab, delta);
        delta = self.clamp_floating_resize_delta(grab, delta);
        self.resize_later(grab.window, grab.edges.resized(grab.grabbed.size, delta));
        for &(neighbour, edges, grabbed) in &grab.neighbours {
            self.resize_later(neighbour, edges.resized(grabbed.size, delta));
        }
        self.queue_frame();
    }

    fn clamp_floating_resize_delta(
        &self,
        grab: &ResizeGrab,
        mut delta: Point<i32, Logical>,
    ) -> Point<i32, Logical> {
        if !grab.edges.moves_top() {
            return delta;
        }
        let Some(window) = self.shell.window(grab.window) else {
            return delta;
        };
        if window.fitted() {
            return delta;
        }
        let raw_size = grab.edges.resized(grab.grabbed.size, delta);
        let raw_top = grab.edges.anchored(grab.grabbed, raw_size).y;
        let clamped_top = self.clamp_floating_top(grab.grabbed, raw_top);
        if clamped_top == raw_top {
            return delta;
        }
        if grab.edges.top {
            delta.y = delta.y.max(clamped_top.saturating_sub(grab.grabbed.loc.y));
        } else if grab.edges.centred && grab.edges.bottom {
            delta.y = delta.y.min(grab.grabbed.loc.y.saturating_sub(clamped_top));
        }
        delta
    }

    fn clamp_tile_resize_delta(
        &self,
        grab: &ResizeGrab,
        mut delta: Point<i32, Logical>,
    ) -> Point<i32, Logical> {
        let Some(window) = self.shell.window(grab.window) else {
            return delta;
        };
        let crate::tiling::Fit::Tiled { output, .. } = &window.fit else {
            return delta;
        };
        let gaps = self.shell.desktop.behaviour.tile_gaps;
        let room = crate::tiling::Tile::FULL.area(crate::layers::usable_area(output), gaps);
        let border = window.border_width(self.shell.desktop.look.border);
        let left = room.loc.x + border;
        let right = (room.loc.x + room.size.w - border).max(left + 1);
        let top = room.loc.y + border;
        let bottom = (room.loc.y + room.size.h - border).max(top + 1);
        let grabbed = grab.grabbed;
        if grab.edges.left {
            delta.x = delta.x.max(left - grabbed.loc.x);
        } else if grab.edges.right {
            delta.x = delta.x.min(right - (grabbed.loc.x + grabbed.size.w));
        }
        if grab.edges.top {
            delta.y = delta.y.max(top - grabbed.loc.y);
        } else if grab.edges.bottom {
            delta.y = delta.y.min(bottom - (grabbed.loc.y + grabbed.size.h));
        }
        delta
    }
}

#[cfg(test)]
mod tests;
