use std::time::Instant;

use wayland_protocols::xdg::shell::server::xdg_toplevel::State as XdgState;

use crate::{
    geometry::{Logical, Point, Rectangle},
    grabs::{Edges, Following, MoveGrab, ResizeGrab},
    outputs::Output,
    seat::pointer::PointerGrab,
    serial::Serial,
    shell::output_area,
    state::State,
    tiling::{self, Fit, Snap, Snapping, Tile, along_edges},
    titlebar::Titlebar,
    window::{Window, WindowId},
};

pub(crate) const FINGER_BORDER: i32 = 24;
const CORNER: i32 = 24;
/// How far a window filling its output is dragged before it lets go.
const UNFILL_DISTANCE: f64 = 8.0;
const MIN_VISIBLE_STRIP: i32 = 48;

impl State {
    pub(crate) fn resize_target_at(
        &self,
        point: Point<f64, Logical>,
        reach: i32,
    ) -> Option<(WindowId, Edges)> {
        let border = self.shell.desktop.look.border;
        let carried = self.carried_window();
        let glass = self.scratchpad_glass_at(point);
        let visible = |window: &&Window| {
            self.shell.shows(window)
                && Some(window.id) != carried
                && (!glass || window.workspace == crate::workspaces::SCRATCHPAD)
        };
        let tiles: Vec<(WindowId, Option<&Output>, Rectangle<f64, Logical>)> = self
            .shell
            .windows
            .iter()
            .filter(|window| window.tile().is_some() && visible(window))
            .map(|window| {
                let frame = window.bordered_frame(border).to_f64();
                (window.id, window.filling(), frame)
            })
            .collect();
        for window in self.shell.windows.iter().rev().filter(visible) {
            let is_tile = window.tile().is_some();
            if is_tile {
                let edges = self.seam_edges(window, &tiles, point, reach);
                if edges != Edges::default() {
                    return self
                        .resized_edges(window.id, edges)
                        .map(|(edges, _)| (window.id, edges));
                }
            }
            let frame = window.frame();
            // From outside its border, which resizes it too.
            let reach = reach + window.border_width(border);
            let outer = Rectangle::new(
                frame.loc - Point::from((reach, reach)),
                frame.size + (2 * reach, 2 * reach).into(),
            );
            if !outer.to_f64().contains(point) {
                continue;
            }
            if window.holds(point)
                || window.fills()
                || !window.can_resize()
                || self.shell.modal_child(window.id).is_some()
            {
                return None;
            }
            // Over a tile beside it, only the strip along the room between
            // them resizes them, which is not here.
            let over_tile = tiles
                .iter()
                .any(|&(other, _, frame)| other != window.id && frame.contains(point));
            if is_tile && over_tile {
                continue;
            }
            let (x, y) = (point.x, point.y);
            let (left, top) = (f64::from(frame.loc.x), f64::from(frame.loc.y));
            let (right, bottom) = (
                left + f64::from(frame.size.w),
                top + f64::from(frame.size.h),
            );
            let corner = f64::from(CORNER);
            let (resize_w, resize_h) = window.resizable_axes();
            let horizontal_corner = resize_h || (y >= top && y < bottom);
            let vertical_corner = resize_w || (x >= left && x < right);
            let edges = Edges {
                left: resize_w && (x < left || (horizontal_corner && x < left + corner)),
                right: resize_w && (x >= right || (horizontal_corner && x >= right - corner)),
                top: resize_h && (y < top || (vertical_corner && y < top + corner)),
                bottom: resize_h && (y >= bottom || (vertical_corner && y >= bottom - corner)),
                centred: false,
            };
            // Where it resizes by none of them, the press goes to what
            // lies behind.
            return self
                .resized_edges(window.id, edges)
                .map(|(edges, _)| (window.id, edges));
        }
        None
    }

    fn seam_edges(
        &self,
        window: &Window,
        tiles: &[(WindowId, Option<&Output>, Rectangle<f64, Logical>)],
        point: Point<f64, Logical>,
        reach: i32,
    ) -> Edges {
        let mut edges = Edges::default();
        let Some(&(_, on, frame)) = tiles.iter().find(|&&(id, ..)| id == window.id) else {
            return edges;
        };
        let gap = f64::from(self.shell.desktop.behaviour.tile_gaps.inner);
        let half = gap.max(f64::from(reach)) / 2.0;
        let apart = gap + f64::from(tiling::SLACK);
        // From `end` of one to `start` of the other, along `along` from
        // `from` to `to`.
        let in_room = |end: f64, start: f64, at: f64, (from, to): (f64, f64), along: f64| {
            (0.0..=apart).contains(&(start - end))
                && (at - f64::midpoint(end, start)).abs() <= half
                && (from - half..=to + half).contains(&along)
        };
        let (left, top) = (frame.loc.x, frame.loc.y);
        let (right, bottom) = (left + frame.size.w, top + frame.size.h);
        for &(other, other_on, beside) in tiles {
            if other == window.id || other_on != on {
                continue;
            }
            let (other_left, other_top) = (beside.loc.x, beside.loc.y);
            let (other_right, other_bottom) =
                (other_left + beside.size.w, other_top + beside.size.h);
            let level = top < other_bottom && other_top < bottom;
            let above = left < other_right && other_left < right;
            let (x, y) = (point.x, point.y);
            if level {
                edges.right |= in_room(right, other_left, x, (top, bottom), y);
                edges.left |= in_room(other_right, left, x, (top, bottom), y);
            }
            if above {
                edges.bottom |= in_room(bottom, other_top, y, (left, right), x);
                edges.top |= in_room(other_bottom, top, y, (left, right), x);
            }
        }
        // Near its end, a corner, as along any window's border.
        let corner = f64::from(CORNER);
        if edges.left || edges.right {
            edges.top |= point.y < top + corner;
            edges.bottom |= point.y >= bottom - corner;
        }
        if edges.top || edges.bottom {
            edges.left |= point.x < left + corner;
            edges.right |= point.x >= right - corner;
        }
        edges
    }

    pub(crate) fn start_move(
        &mut self,
        id: WindowId,
        serial: Serial,
        start: Point<f64, Logical>,
        by_touch: bool,
    ) {
        if let Some(grab) = self.move_grab(id, start, by_touch) {
            self.set_pointer_grab(PointerGrab::Move(grab), serial, true);
            self.update_hot_corner(self.shell.pointer);
        }
    }

    pub(crate) fn move_grab(
        &self,
        id: WindowId,
        start: Point<f64, Logical>,
        by_touch: bool,
    ) -> Option<MoveGrab> {
        let id = self.attached_to(id).unwrap_or(id);
        let window = self
            .shell
            .window(id)
            .filter(|window| !window.fullscreen())?;
        Some(MoveGrab {
            start,
            window: id,
            origin: window.location,
            unfill: window.fitted(),
            by_touch,
        })
    }

    pub(crate) fn start_resize(
        &mut self,
        id: WindowId,
        edges: Edges,
        serial: Serial,
        start: Point<f64, Logical>,
    ) {
        if let Some(grab) = self.resize_grab(id, edges, start) {
            self.shell.cursor.hold(Some(grab.edges.cursor()));
            self.set_pointer_grab(PointerGrab::Resize(grab), serial, true);
            self.update_hot_corner(self.shell.pointer);
        }
    }

    pub(crate) fn resize_grab(
        &mut self,
        id: WindowId,
        edges: Edges,
        start: Point<f64, Logical>,
    ) -> Option<ResizeGrab> {
        self.shell
            .window(id)
            .filter(|window| !window.fills() && window.can_resize())?;
        let (mut edges, neighbours) = self.resized_edges(id, edges)?;
        for &(neighbour, edges, grabbed) in &neighbours {
            if let Some(window) = self.shell.window_mut(neighbour) {
                window.resize_anchor = Some((edges, grabbed));
                window.resize_ended = None;
                window.ask_state(XdgState::Resizing, true);
            }
        }
        let window = self.shell.window_mut(id)?;
        if window.motion.is_some_and(|motion| motion.is_resize()) {
            window.set_out(None);
        }
        edges.centred = neighbours.is_empty() && window.tile().is_none() && window.modal();
        // Resized by hand, it floats at the size it is given from then on.
        if !window.fitted() {
            window.floating = None;
        }
        // Moved since it was placed, it is no longer kept there.
        window.opened.take_if(|opened| opened.at != window.location);
        let grabbed = window.frame();
        window.resize_anchor = Some((edges, grabbed));
        window.resize_ended = None;
        window.ask_state(XdgState::Resizing, true);
        Some(ResizeGrab {
            start,
            window: id,
            edges,
            grabbed,
            neighbours,
        })
    }

    fn resized_edges(&self, id: WindowId, edges: Edges) -> Option<(Edges, Vec<Following>)> {
        let window = self.shell.window(id)?;
        let (resize_w, resize_h) = window.resizable_axes();
        let edges = Edges {
            left: edges.left && resize_w,
            right: edges.right && resize_w,
            top: edges.top && resize_h,
            bottom: edges.bottom && resize_h,
            centred: false,
        };
        if edges == Edges::default() {
            return None;
        }
        let Some(following) = self.tiles_following(id, edges) else {
            return Some((edges, Vec::new()));
        };
        // A tile keeps its edges against the output's there; the others
        // follow the pointer, with the tiles across them or free.
        let tile = window.tile()?;
        let free = tile.inner(edges);
        let neighbours: Vec<Following> = following
            .into_iter()
            .filter(|&(other, ..)| other != id)
            .collect();
        (free != Edges::default()).then_some((free, neighbours))
    }

    fn tiles_following(&self, id: WindowId, edges: Edges) -> Option<Vec<Following>> {
        let is_tiled = |window: &&Window| window.tile().is_some();
        let output = self.shell.window(id).filter(is_tiled)?.filling().cloned();
        let tiles: Vec<(WindowId, Rectangle<i32, Logical>)> = self
            .shell
            .windows
            .iter()
            .filter(|other| {
                is_tiled(other) && other.filling() == output.as_ref() && self.shell.shows(other)
            })
            .map(|other| (other.id, other.frame()))
            .collect();
        let gap = self.shell.desktop.behaviour.tile_gaps.inner;
        let border = self.shell.desktop.look.border;
        // Their borders meet across the room between them.
        let bordered: Vec<(WindowId, Rectangle<i32, Logical>)> = tiles
            .iter()
            .filter_map(|&(tile, _)| {
                let window = self.shell.window(tile)?;
                Some((tile, window.bordered_frame(border)))
            })
            .collect();
        Some(
            along_edges(id, edges, &bordered, gap)
                .into_iter()
                .filter_map(|(other, edges)| {
                    let &(_, frame) = tiles.iter().find(|&&(tile, _)| tile == other)?;
                    Some((other, edges, frame))
                })
                .collect(),
        )
    }

    /// `delta` held so that none of the windows resized together at their
    /// edges from their frames when grabbed goes past the smallest or
    /// largest size its client allows, for their edges to keep meeting.
    pub(crate) fn held_delta(
        &self,
        resized: impl IntoIterator<Item = Following>,
        delta: Point<i32, Logical>,
    ) -> Point<i32, Logical> {
        let narrowest = Titlebar::minimum_width(&self.shell.desktop.look);
        let (mut low, mut high) = ([i32::MIN; 2], [i32::MAX; 2]);
        for (id, edges, grabbed) in resized {
            let Some(window) = self.shell.window(id) else {
                continue;
            };
            let (min, max) = window.frame_bounds(narrowest);
            let axes = [
                (edges.left, edges.right, grabbed.size.w, min.w, max.w),
                (edges.top, edges.bottom, grabbed.size.h, min.h, max.h),
            ];
            for (axis, (start, end, size, min, max)) in axes.into_iter().enumerate() {
                let (from, to) = match (start, end) {
                    (true, _) => (size - max, size - min),
                    (_, true) => (min - size, max - size),
                    _ => continue,
                };
                low[axis] = low[axis].max(from);
                high[axis] = high[axis].min(to);
            }
        }
        // Grabbed past what one allows already, they go as the pointer does.
        let hold = |delta: i32, axis: usize| {
            if low[axis] <= high[axis] {
                delta.clamp(low[axis], high[axis])
            } else {
                delta
            }
        };
        (hold(delta.x, 0), hold(delta.y, 1)).into()
    }

    pub(crate) fn end_resize(&mut self, id: WindowId, neighbours: &[WindowId]) {
        self.shell.cursor.hold(None);
        let ended = Instant::now();
        let kept: Vec<WindowId> = std::iter::once(id)
            .chain(neighbours.iter().copied())
            .filter(|&id| self.finish_resized_window(id, ended))
            .collect();
        self.keep_tiles(&kept);
    }

    pub(crate) fn finish_resize_window(&mut self, id: WindowId) {
        if self.finish_resized_window(id, Instant::now()) {
            self.keep_tiles(&[id]);
        }
    }

    fn finish_resized_window(&mut self, id: WindowId, ended: Instant) -> bool {
        let Some(window) = self.shell.window_mut(id) else {
            return false;
        };
        window.resize_configure = false;
        window.ask_state(XdgState::Resizing, false);
        if !window.mapped {
            window.resize_anchor = None;
            window.resize_ended = None;
            return false;
        }
        window.resize_ended = Some(ended);
        if window.configured() {
            window.configure();
        }
        true
    }

    fn unfill_for_drag(&mut self, grab: &mut MoveGrab, location: Point<f64, Logical>) -> bool {
        let start = grab.start;
        let delta = location - start;
        if delta.x.hypot(delta.y) < UNFILL_DISTANCE {
            return false;
        }
        grab.unfill = false;
        // Dragged far enough, a maximized window goes back to its
        // floating size under the pointer, held at the same share of its
        // width.
        let Some(window) = self.shell.window(grab.window) else {
            return false;
        };
        let filled = window.frame();
        let share = if filled.size.w > 0 {
            (start.x - f64::from(filled.loc.x)) / f64::from(filled.size.w)
        } else {
            0.5
        };
        self.float(grab.window);
        let Some(size) = self
            .shell
            .window(grab.window)
            .map(|window| window.target_frame().size)
        else {
            return false;
        };
        let down = (start.y - f64::from(filled.loc.y)).min(f64::from(size.h) / 2.0);
        grab.origin =
            Point::from((start.x - share * f64::from(size.w), start.y - down)).to_i32_round();
        // Where it would be with the pointer still at the start, as it
        // shows filling the output, for its shrinking to follow the
        // pointer from there.
        self.move_to(grab.window, grab.origin);
        true
    }

    fn clamp_move(
        &self,
        id: WindowId,
        to: Point<i32, Logical>,
        location: Point<f64, Logical>,
        by_touch: bool,
    ) -> Point<i32, Logical> {
        let Some(frame) = self.shell.window(id).map(Window::target_frame) else {
            return to;
        };
        let on = |point: Point<f64, Logical>| {
            self.shell
                .outputs
                .iter()
                .find(|output| output_area(output).to_f64().contains(point))
        };
        let output = on(location)
            .cloned()
            .or_else(|| self.output_at(crate::window::center(frame)));
        let Some(output) = output else {
            return to;
        };
        clamp_drag(
            to,
            frame.size.w,
            location,
            output_area(&output),
            crate::layers::usable_area(&output),
            by_touch,
            |beyond| on(beyond).is_some(),
        )
    }

    pub(crate) fn drag_window(&mut self, grab: &mut MoveGrab, location: Point<f64, Logical>) {
        if grab.unfill && !self.unfill_for_drag(grab, location) {
            return;
        }
        let raw_to = grab.origin + (location - grab.start).to_i32_round();
        let to = self.clamp_move(grab.window, raw_to, location, grab.by_touch);
        // A press that drags the window is no click, nor the first of two.
        if raw_to != grab.origin {
            self.last_titlebar_click = None;
        }
        if let Some(window) = self.shell.window_mut(grab.window) {
            let by = (to - window.location).to_f64();
            if let Some(motion) = &mut window.motion {
                motion.shift(by);
            }
            if let Some((shown, _)) = &mut window.reshape_from {
                shown.frame.loc += by;
            }
            if let Some(lamp) = &mut window.lamp {
                lamp.shift(by);
            }
        }
        self.move_to(grab.window, to);
        self.hold_against_edges(grab.window, location, grab.by_touch);
    }

    fn hold_against_edges(&mut self, id: WindowId, point: Point<f64, Logical>, by_touch: bool) {
        let tiles = self.shell.desktop.behaviour.edge_tiling
            && self
                .shell
                .window(id)
                .is_some_and(|window| !window.picture_in_picture && !window.is_fixed_size());
        let snap = tiles.then(|| self.snap_at(id, point, by_touch)).flatten();
        let Some((output, snap)) = snap else {
            self.shell.snapping = None;
            return;
        };
        let now = Instant::now();
        match &mut self.shell.snapping {
            Some(snapping) if snapping.window == id => {
                if snapping.snap != snap || snapping.output != output {
                    snapping.retarget(output, snap, now);
                }
            }
            _ => {
                let Some(frame) = self.shell.window(id).map(Window::frame) else {
                    return;
                };
                let animations = self.shell.desktop.animations;
                let gaps = self.shell.desktop.behaviour.tile_gaps;
                self.shell.snapping = Some(Snapping::new(
                    id, output, snap, gaps, frame, now, animations,
                ));
            }
        }
    }

    fn snap_at(
        &self,
        dragged: WindowId,
        point: Point<f64, Logical>,
        by_touch: bool,
    ) -> Option<(Output, Snap)> {
        let on = |point: Point<f64, Logical>| {
            self.shell
                .outputs
                .iter()
                .find(|output| output_area(output).to_f64().contains(point))
        };
        let output = on(point)?;
        let window = self.shell.window(dragged)?;
        let snap = match tiling::snap_at(
            point,
            output_area(output),
            crate::layers::usable_area(output),
            by_touch,
            |beyond| on(beyond).is_some(),
        )? {
            Snap::Tile(tile) => {
                let tile = self.tile_beside(dragged, output, tile);
                if !self.can_tile_window(window, output, tile) {
                    return None;
                }
                Snap::Tile(tile)
            }
            Snap::Maximize => {
                if !self.can_maximize_window(window, Some(output)) {
                    return None;
                }
                Snap::Maximize
            }
        };
        Some((output.clone(), snap))
    }

    pub(crate) fn tile_beside(&self, id: WindowId, output: &Output, tile: Tile) -> Tile {
        tile.beside(
            self.shell
                .windows
                .iter()
                .filter(|other| {
                    other.id != id && other.filling() == Some(output) && self.shell.shows(other)
                })
                .filter_map(Window::tile),
        )
    }

    pub(crate) fn drop_window(&mut self, id: WindowId, origin: Point<i32, Logical>) {
        if self.corner_picture_in_picture(id) {
            return;
        }
        let Some(snapping) = self
            .shell
            .snapping
            .take()
            .filter(|snapping| snapping.window == id)
        else {
            return;
        };
        let output = snapping.output;
        let fit = match snapping.snap {
            Snap::Maximize => {
                if self
                    .shell
                    .window(id)
                    .is_none_or(|window| !self.can_maximize_window(window, Some(&output)))
                {
                    return;
                }
                Fit::Maximized { output, from: None }
            }
            Snap::Tile(tile) => {
                if self
                    .shell
                    .window(id)
                    .is_none_or(|window| !self.can_tile_window(window, &output, tile))
                {
                    return;
                }
                Fit::Tiled { output, tile }
            }
        };
        self.arrange(id, fit, None);
        if let Some(floating) = self
            .shell
            .window_mut(id)
            .and_then(|window| window.floating.as_mut())
        {
            floating.loc = origin;
        }
    }
}

pub(crate) fn clamp_drag(
    to: Point<i32, Logical>,
    width: i32,
    location: Point<f64, Logical>,
    area: Rectangle<i32, Logical>,
    usable: Rectangle<i32, Logical>,
    by_touch: bool,
    open: impl Fn(Point<f64, Logical>) -> bool,
) -> Point<i32, Logical> {
    let bounds = area.to_f64();
    let (left, top) = (bounds.loc.x, bounds.loc.y);
    let (right, bottom) = (left + bounds.size.w, top + bounds.size.h);
    let probe_x = location.x.clamp(left, (right - 1.0).max(left));
    let mut clamped = to;
    if !open((probe_x, top - 1.0).into()) {
        clamped.y = clamped.y.max(usable.loc.y);
    }
    if !by_touch {
        return clamped;
    }
    let probe_y = location.y.clamp(top, (bottom - 1.0).max(top));
    let strip = MIN_VISIBLE_STRIP.min(width.max(1)).min(area.size.w.max(1));
    if !open((left - 1.0, probe_y).into()) {
        clamped.x = clamped.x.max(area.loc.x + strip - width);
    }
    if !open((right, probe_y).into()) {
        clamped.x = clamped.x.min(area.loc.x + area.size.w - strip);
    }
    if !open((probe_x, bottom).into()) {
        clamped.y = clamped
            .y
            .min((usable.loc.y + usable.size.h - MIN_VISIBLE_STRIP).max(usable.loc.y));
    }
    clamped
}

#[cfg(test)]
mod tests;
