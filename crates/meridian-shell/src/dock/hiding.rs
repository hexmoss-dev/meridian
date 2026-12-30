//! A dock that hides: always out, out of the way with a row of pixels left
//! at its edge for the pointer to find, or out of the way only while a
//! window is where it would be.

use std::time::Duration;

use meridian_config::groups;
use meridian_toolkit::surface::Output;

use super::{Message, Row, layout::PLATE_PADDING};
use crate::{edge::Edge, wayland::Rect};

const HIDE_DELAY: Duration = Duration::from_millis(400);
const REVEALED: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Visibility {
    Always,
    Autohide,
    Dodge,
}

impl Row {
    pub(super) fn apply_visibility(&mut self) {
        let wanted = self.visibility_set();
        if std::mem::replace(&mut self.visibility, wanted) == wanted {
            return;
        }
        if wanted == Visibility::Always {
            self.reveal(true);
        } else {
            self.keep_clear();
        }
    }

    fn visibility_set(&self) -> Visibility {
        match self.settings().visibility {
            groups::DockVisibility::Autohide => Visibility::Autohide,
            groups::DockVisibility::Dodge => Visibility::Dodge,
            groups::DockVisibility::Always => Visibility::Always,
        }
    }

    /// Out as two fingers rising from the bottom of the touchscreen ask,
    /// then hidden again as it hides otherwise, unless held.
    pub(super) fn reveal_a_while(&mut self) {
        self.reveal(true);
        self.hide_timer = Some(self.sender.after(REVEALED, Message::HideNow));
    }

    pub(super) fn follow_finger(&mut self, rise: f32) {
        if self.revealed || self.under_card || self.under_popup {
            return;
        }
        self.hide_timer = None;
        let laid = self.laid();
        let height = self.height(&laid);
        let reach = self.row_below() + laid.rest_height + 2.0 * PLATE_PADDING;
        self.sunk = (reach - rise).clamp(0.0, height);
        self.following = true;
    }

    pub(super) fn dismiss_rise(&mut self) {
        if self.following {
            self.reveal(false);
        }
    }

    pub(super) fn keep_clear(&mut self) {
        self.give_way_to_card();
        self.give_way_to_popup();
        match self.visibility {
            Visibility::Dodge if !self.covered() && !self.under_popup => self.reveal(true),
            Visibility::Always => {}
            _ if self.revealed => self.hide_soon(),
            _ => {}
        }
    }

    pub(super) fn give_way_to_popup(&mut self) {
        let under_popup = self.menu.is_none()
            && !self.in_overview
            && !self.over_apps
            && self.display().is_some_and(|display| {
                let plate = self.plate_on_display(display);
                let resting = Rect {
                    x: display.x + plate.x,
                    y: display.y + plate.y,
                    ..plate
                };
                let popup = self.shell.wayland.popup();
                popup_covers_dock(
                    self.shell.open_card.defers_popup_on(&display.name, popup),
                    popup,
                    resting,
                )
            });
        if std::mem::replace(&mut self.under_popup, under_popup) == under_popup {
            return;
        }
        if under_popup {
            self.reveal(false);
        } else if should_restore_after_popup(
            self.visibility,
            self.in_overview,
            self.over_apps,
            self.covered(),
        ) {
            self.reveal(true);
        }
    }

    /// Goes while the Control Center's card reaches where the plate is when
    /// the dock is out, for nothing on the card to be under it, and comes
    /// back as it hides otherwise once the card no longer does. Its room is
    /// kept, so that no window moves for a card that comes and goes.
    pub(super) fn give_way_to_card(&mut self) {
        let under_card = self.display().is_some_and(|display| {
            self.shell
                .open_card
                .over(&display.name, &self.plate_on_display(display))
        });
        if std::mem::replace(&mut self.under_card, under_card) == under_card {
            return;
        }
        if under_card {
            self.reveal(false);
        } else if self.visibility == Visibility::Always || self.in_overview || self.over_apps {
            self.reveal(true);
        } else {
            self.keep_clear();
        }
    }

    fn plate_on_display(&self, display: &Output) -> Rect {
        let laid = self.resting_laid();
        let height = self.height(&laid);
        let (left, right) = self.resting_plate_ends(&laid);
        let plate_height = laid.rest_height + 2.0 * PLATE_PADDING;
        plate_footprint(
            self.edge(),
            (display.width as f32, display.height as f32),
            self.length(),
            height,
            (left, right),
            plate_height,
            self.row_below(),
        )
    }

    fn covered(&self) -> bool {
        let Some(display) = self.display() else {
            return false;
        };
        let plate = self.plate_on_display(display);
        let display_rect = Rect {
            x: display.x,
            y: display.y,
            width: display.width,
            height: display.height,
        };
        let resting = Rect {
            x: display.x + plate.x,
            y: display.y + plate.y,
            ..plate
        };
        dock_covered(&self.shell.wayland.windows(), display_rect, resting)
    }

    pub(super) fn hide_soon(&mut self) {
        // Windows moving over the dock ask again every frame.
        if self.hide_timer.is_some() {
            return;
        }
        self.hide_timer = Some(self.sender.after(HIDE_DELAY, Message::HideNow));
    }

    pub(super) fn hide_now(&mut self) {
        self.hide_timer = None;
        let hide = match self.visibility {
            Visibility::Autohide => true,
            Visibility::Dodge => self.covered(),
            Visibility::Always => false,
        };
        let held = self.pointer_inside
            || self.drag_inside
            || self.menu.is_some()
            || self.in_overview
            || self.over_apps
            || self.dragging();
        if hide && !held {
            self.reveal(false);
        }
    }

    pub(super) fn reveal(&mut self, shown: bool) {
        let shown = shown && !self.under_card && !self.under_popup;
        self.hide_timer = None;
        let following = std::mem::take(&mut self.following);
        if self.revealed == shown && !following {
            return;
        }
        self.revealed = shown;
        self.sunk = if shown {
            0.0
        } else {
            let laid = self.laid();
            self.height(&laid)
        };
    }
}

fn dock_covered(windows: &[crate::wayland::Window], display: Rect, resting: Rect) -> bool {
    let touches =
        |frame: Rect, area: Rect| frame.width > 0 && frame.height > 0 && frame.intersects(&area);
    let active_tiled = windows.iter().any(|window| {
        window.activated
            && window.tiled
            && !window.minimized
            && window.frame.is_none_or(|frame| touches(frame, display))
    });
    // A newly opened active window without a reported frame yet counts as
    // covering so the dock does not flash out between apps.
    windows.iter().any(|window| {
        (window.activated || (active_tiled && window.tiled))
            && !window.minimized
            && window.frame.is_none_or(|frame| touches(frame, resting))
    })
}

fn popup_covers_dock(owned_by_center: bool, popup: Option<Rect>, resting: Rect) -> bool {
    !owned_by_center && popup.is_some_and(|popup| popup.intersects(&resting))
}

fn should_restore_after_popup(
    visibility: Visibility,
    in_overview: bool,
    over_apps: bool,
    covered: bool,
) -> bool {
    visibility == Visibility::Always
        || in_overview
        || over_apps
        || (visibility == Visibility::Dodge && !covered)
}

fn plate_footprint(
    edge: Edge,
    (display_width, display_height): (f32, f32),
    length: f32,
    height: f32,
    (left, right): (f32, f32),
    plate_height: f32,
    edge_gap: f32,
) -> Rect {
    let surface_deep = height.ceil();
    let top = height - edge_gap - plate_height;
    let footprint = (surface_deep - top).max(0.0);
    let (x, y, width, tall) = match edge {
        Edge::Left => (
            0.0,
            display_height - length + left,
            plate_height + edge_gap,
            right - left,
        ),
        Edge::Right => (
            display_width - surface_deep + top,
            display_height - length + left,
            footprint,
            right - left,
        ),
        Edge::Top | Edge::Bottom => (
            left,
            display_height - surface_deep + top,
            right - left,
            footprint,
        ),
    };
    let x0 = x.floor() as i32;
    let y0 = y.floor() as i32;
    let x1 = (x + width).ceil() as i32;
    let y1 = (y + tall).ceil() as i32;
    Rect {
        x: x0,
        y: y0,
        width: (x1 - x0).max(0),
        height: (y1 - y0).max(0),
    }
}

#[cfg(test)]
mod tests;
