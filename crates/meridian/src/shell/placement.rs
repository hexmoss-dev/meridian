use std::time::Instant;

use super::output_area;
use crate::{
    geometry::{Logical, Point, Rectangle, Size},
    layers::{usable_area, zones_leave},
    outputs::Output,
    state::State,
    window::{Anchor, Opened, Window, WindowId, center},
};

pub(super) const CASCADE: i32 = crate::titlebar::HEIGHT;

struct CascadeGrid {
    area: Rectangle<i32, Logical>,
    max_x: i32,
    max_y: i32,
    step_x: i32,
    step_y: i32,
    base_lane_x: i32,
    lane_count: i32,
    steps_per_lane: i32,
}

impl CascadeGrid {
    fn fits(&self, pt: Point<i32, Logical>) -> bool {
        pt.x >= self.area.loc.x
            && pt.x <= self.max_x
            && pt.y >= self.area.loc.y
            && pt.y <= self.max_y
    }

    fn lane_origin(&self, lane: i32, (ox, oy): (i32, i32)) -> Point<i32, Logical> {
        let span_x = (self.max_x - self.area.loc.x).max(0);
        let span_y = (self.max_y - self.area.loc.y).max(0);
        let x = if self.step_x > 0 {
            let raw = self.base_lane_x + lane * self.step_x + ox;
            self.area.loc.x + raw.rem_euclid(span_x + 1)
        } else {
            self.area.loc.x
        };
        let y = if self.step_y > 0 {
            self.area.loc.y + oy.min(span_y)
        } else {
            self.area.loc.y
        };
        Point::from((x, y))
    }

    fn find_free(
        &self,
        offset: (i32, i32),
        occupied: &[Point<i32, Logical>],
    ) -> Option<Point<i32, Logical>> {
        for lane in 1..=self.lane_count {
            let origin = self.lane_origin(lane, offset);
            for step in 0..self.steps_per_lane {
                let candidate = origin + Point::from((step * self.step_x, step * self.step_y));
                if !self.fits(candidate) {
                    break;
                }
                if !occupied.contains(&candidate) {
                    return Some(candidate);
                }
            }
        }
        None
    }
}

pub(super) fn cascade_position(
    size: Size<i32, Logical>,
    area: Rectangle<i32, Logical>,
    front: Option<Point<i32, Logical>>,
    occupied: &[Point<i32, Logical>],
) -> Option<Point<i32, Logical>> {
    let front = front?;
    let avail_x = area.size.w - size.w;
    let avail_y = area.size.h - size.h;
    if avail_x <= 0 && avail_y <= 0 {
        return None;
    }
    let step_x = if avail_x > 0 { CASCADE.min(avail_x) } else { 0 };
    let step_y = if avail_y > 0 { CASCADE.min(avail_y) } else { 0 };
    let diag_steps = if step_y > 0 {
        (front.y - area.loc.y).div_euclid(step_y)
    } else {
        0
    };
    let grid = CascadeGrid {
        area,
        max_x: area.loc.x + avail_x.max(0),
        max_y: area.loc.y + avail_y.max(0),
        step_x,
        step_y,
        base_lane_x: (front.x - area.loc.x) - diag_steps * step_x,
        lane_count: if step_x > 0 {
            (avail_x / step_x + 1).max(1)
        } else {
            1
        },
        steps_per_lane: if step_y > 0 {
            (avail_y / step_y + 1).max(1)
        } else {
            1
        },
    };
    let direct = front + Point::from((step_x, step_y));
    if grid.fits(direct) && !occupied.contains(&direct) {
        return Some(direct);
    }
    let offsets = [
        (0, 0),
        (step_x / 2, 0),
        (0, step_y / 2),
        (step_x / 2, step_y / 2),
        (step_x / 4, step_y / 4),
        ((3 * step_x) / 4, (3 * step_y) / 4),
    ];
    offsets
        .into_iter()
        .find_map(|offset| grid.find_free(offset, occupied))
}

pub(super) fn centered_on(
    size: Size<i32, Logical>,
    area: Rectangle<i32, Logical>,
) -> Point<i32, Logical> {
    Point::from((
        area.loc.x + ((area.size.w - size.w) / 2).max(0),
        area.loc.y + ((area.size.h - size.h) / 2).max(0),
    ))
}

pub(super) fn room_for(window: &Window, output: &Output) -> Rectangle<i32, Logical> {
    let whole = output_area(output);
    if window.bare() && window.frame().size == whole.size {
        whole
    } else {
        zones_leave(output)
    }
}

pub(super) fn fitted_in(
    window: &Window,
    area: Option<Rectangle<i32, Logical>>,
) -> Size<i32, Logical> {
    let drawn = window.frame().size;
    area.filter(|_| !window.fitted()).map_or(drawn, |area| {
        Size::from((drawn.w.min(area.size.w), drawn.h.min(area.size.h)))
    })
}

impl State {
    pub(super) fn forget_floating(&mut self, id: WindowId) {
        if let Some(window) = self
            .shell
            .window_mut(id)
            .filter(|window| !window.fitted() && window.caught_up())
        {
            window.floating = None;
        }
    }

    pub(super) fn keep_resize_anchor(&mut self, id: WindowId) {
        let Some((edges, grabbed, size, fitted, settled, expired)) =
            self.shell.window(id).and_then(|window| {
                let (edges, grabbed) = window.resize_anchor?;
                Some((
                    edges,
                    grabbed,
                    window.frame().size,
                    window.fitted(),
                    window.resize_settled(),
                    window.resize_expired(Instant::now()),
                ))
            })
        else {
            return;
        };
        if !settled && expired {
            if let Some(window) = self.shell.window_mut(id) {
                window.resize_anchor = None;
                window.resize_ended = None;
            }
            return;
        }
        let mut location = edges.anchored(grabbed, size);
        if !fitted && edges.moves_top() {
            location.y = self.clamp_floating_top(grabbed, location.y);
        }
        if let Some(window) = self.shell.window_mut(id) {
            window.location = location;
            if settled {
                window.resize_anchor = None;
                window.resize_ended = None;
            }
        }
    }

    pub(super) fn keep_opened(&mut self, id: WindowId) {
        let Some(window) = self.shell.window(id) else {
            return;
        };
        let Some(opened) = window.opened else {
            return;
        };
        // Resized from its edges as a dialog is, it keeps its middle.
        if window.resize_anchor.is_some_and(|(edges, _)| edges.centred) {
            let at = window.location;
            if let Some(window) = self.shell.window_mut(id) {
                window.opened = Some(Opened { at, ..opened });
            }
            return;
        }
        let placed_elsewhere =
            window.location != opened.at || window.fitted() || window.resize_anchor.is_some();
        if placed_elsewhere || !window.mapped {
            if placed_elsewhere && let Some(window) = self.shell.window_mut(id) {
                window.opened = None;
            }
            return;
        }
        let size = window.frame().size;
        let (anchor, wanted) = match opened.anchor {
            Anchor::Middle(middle) => (middle, middle - Point::from((size.w / 2, size.h / 2))),
            Anchor::TopLeft(top_left) => (top_left, top_left),
        };
        let Some(area) = self
            .output_at(anchor.to_f64())
            .map(|output| room_for(window, &output))
        else {
            return;
        };
        let at = Point::from((
            wanted.x.clamp(
                area.loc.x,
                area.loc.x.max(area.loc.x + area.size.w - size.w),
            ),
            wanted.y.clamp(
                area.loc.y,
                area.loc.y.max(area.loc.y + area.size.h - size.h),
            ),
        ));
        if let Some(window) = self.shell.window_mut(id) {
            window.location = at;
            window.opened = Some(Opened { at, ..opened });
        }
    }

    pub(super) fn ask_size(&self, id: WindowId, size: Size<i32, Logical>) {
        if let Some(window) = self.shell.window(id) {
            window.ask_size(Some(size));
            window.configure();
        }
    }

    pub(super) fn float_as_opened(&mut self, id: WindowId) {
        let Some(window) = self
            .shell
            .window(id)
            .filter(|window| window.fitted() && window.floating.is_none())
        else {
            return;
        };
        let Some(area) = window.filling().map(usable_area) else {
            return;
        };
        let titlebar = window.framed_titlebar_height();
        let Some(size) = self.opening_size(id) else {
            return;
        };
        let size = Size::from((
            size.w.min(area.size.w),
            (size.h + titlebar).min(area.size.h),
        ));
        if let Some(window) = self.shell.window_mut(id) {
            window.floating = Some(Rectangle::new(centered_on(size, area), size));
        }
    }

    pub(super) fn cascaded(
        &self,
        id: WindowId,
        area: Rectangle<i32, Logical>,
    ) -> Option<Point<i32, Logical>> {
        let window = self.shell.window(id)?;
        if window.fitted() || window.parent().is_some() || window.modal() {
            return None;
        }
        let size = fitted_in(window, Some(area));
        let mut front = None;
        let mut occupied = Vec::new();
        for &other in &self.shell.focus_order {
            let Some(other) = self.shell.window(other) else {
                continue;
            };
            if other.id != id
                && self.shell.shows(other)
                && other.parent().is_none()
                && !other.fitted()
                && area.to_f64().contains(center(other.frame()))
            {
                if front.is_none() {
                    front = Some(other.location);
                }
                occupied.push(other.location);
            }
        }
        cascade_position(size, area, front, &occupied)
    }
}
