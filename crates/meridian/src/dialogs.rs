//! Dialogs over their parent. A dialog opens centered on what shows of its
//! parent, inside the display's usable area when it fits there. A modal one
//! is attached: it stays there as either window moves or changes size, it
//! goes with its parent to other workspaces, and dragging it drags the
//! parent. A dialog another app made the parent of through xdg-foreign, as
//! a portal's is, counts as modal.

use crate::{
    WindowId,
    geometry::{Logical, Point, Rectangle, Size},
    layers::usable_area,
    state::State,
    window::Window,
};

/// Where a dialog of `size` goes over a parent framed by `parent`: centered
/// on what shows of the parent in `area`, and inside `area` along each way
/// it fits.
pub fn over_parent(
    size: Size<i32, Logical>,
    parent: Rectangle<i32, Logical>,
    area: Option<Rectangle<i32, Logical>>,
) -> Point<i32, Logical> {
    let shown = area
        .and_then(|area| area.intersection(parent))
        .unwrap_or(parent);
    let centred = Point::from((
        shown.loc.x + (shown.size.w - size.w) / 2,
        shown.loc.y + (shown.size.h - size.h) / 2,
    ));
    let Some(area) = area else {
        return centred;
    };
    let within = |at: i32, length: i32, start: i32, room: i32| {
        if length <= room {
            at.clamp(start, start + room - length)
        } else {
            at
        }
    };
    Point::from((
        within(centred.x, size.w, area.loc.x, area.size.w),
        within(centred.y, size.h, area.loc.y, area.size.h),
    ))
}

impl State {
    pub(crate) fn is_attached_modal(&self, window: &Window) -> bool {
        window.modal()
            && window
                .parent()
                .and_then(|surface| self.shell.window_by_surface(&surface))
                .is_some_and(|parent| parent.mapped)
    }

    pub(crate) fn attached_to(&self, id: WindowId) -> Option<WindowId> {
        let dialog = self
            .shell
            .window(id)
            .filter(|window| window.mapped && window.modal())?;
        let parent = self.shell.window_by_surface(&dialog.parent()?)?;
        parent.mapped.then_some(parent.id)
    }

    pub(crate) fn place_over(&self, dialog: &Window, parent: &Window) -> Point<i32, Logical> {
        let frame = parent.frame();
        let area = self
            .output_at((frame.loc + frame.size.downscale(2)).to_f64())
            .map(|output| usable_area(&output));
        over_parent(dialog.frame().size, frame, area)
    }

    pub(crate) fn move_as_asked(&mut self, id: WindowId, to: Point<i32, Logical>) {
        let (id, to) = match self.attached_to(id) {
            Some(parent) => {
                let location = |id| self.shell.window(id).map(|window| window.location);
                let (Some(dialog), Some(from)) = (location(id), location(parent)) else {
                    return;
                };
                (parent, from + (to - dialog))
            }
            None => (id, to),
        };
        self.move_to(id, to);
        self.follow_display(id);
    }

    pub(crate) fn attach_dialogs(&mut self) {
        /// Caps nested modal propagation passes per frame while covering multi-level chains.
        const MAX_NESTING: usize = 4;

        if !self
            .shell
            .windows
            .iter()
            .any(|window| window.mapped && window.modal())
        {
            return;
        }
        let ids: Vec<WindowId> = self
            .shell
            .windows
            .iter()
            .filter(|window| window.mapped && window.modal())
            .map(|window| window.id)
            .collect();
        for _ in 0..MAX_NESTING {
            let mut moved = false;
            for &id in &ids {
                let Some(parent) = self.attached_to(id) else {
                    continue;
                };
                let (Some(dialog), Some(parent)) =
                    (self.shell.window(id), self.shell.window(parent))
                else {
                    continue;
                };
                let location = self.place_over(dialog, parent);
                let workspace = parent.workspace;
                if let Some(dialog) = self.shell.window_mut(id)
                    && (dialog.location != location || dialog.workspace != workspace)
                {
                    dialog.location = location;
                    dialog.workspace = workspace;
                    moved = true;
                }
            }
            if !moved {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests;
