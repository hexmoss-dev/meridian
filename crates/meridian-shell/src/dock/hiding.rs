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
                let Some(popup) = self.shell.wayland.popup() else {
                    return false;
                };
                let plate = self.plate_on_display(display);
                let resting = Rect {
                    x: display.x + plate.x,
                    y: display.y + plate.y,
                    ..plate
                };
                popup.intersects(&resting)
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
        let resting = Rect {
            x: display.x + plate.x,
            y: display.y + plate.y,
            ..plate
        };
        // The window in use, and the tiled ones, which share the room
        // between them: a window floating beside the one in use, under the
        // dock, is not what the user is looking at. One whose place is not
        // told yet, as a window just opened, is taken to be in the way, or
        // the dock would come out between one app and the next.
        self.shell.wayland.windows().iter().any(|window| {
            (window.activated || window.tiled)
                && !window.minimized
                && window.frame.is_none_or(|frame| frame.intersects(&resting))
        })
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
mod tests {
    use super::*;

    #[test]
    fn plate_footprint_covers_plate_and_edge_gap_across_edges_and_fractional_height() {
        // Fractional height 92.5 -> surface_deep 93.0; plate 60.0 + edge gap 8.0.
        let bottom = plate_footprint(
            Edge::Bottom,
            (1440.0, 900.0),
            1440.0,
            92.5,
            (500.0, 940.0),
            60.0,
            8.0,
        );
        assert_eq!(
            bottom,
            Rect {
                x: 500,
                y: 831,
                width: 440,
                height: 69,
            }
        );
        assert_eq!(bottom.y + bottom.height, 900);

        // Edge::Right must align to display_width - height.ceil() with zero 1 px mismatch.
        let right = plate_footprint(
            Edge::Right,
            (1440.0, 900.0),
            868.0,
            92.5,
            (200.0, 668.0),
            60.0,
            8.0,
        );
        assert_eq!(
            right,
            Rect {
                x: 1371,
                y: 232,
                width: 69,
                height: 468,
            }
        );
        assert_eq!(right.x + right.width, 1440);

        // Edge::Left starts flush at x = 0 covering the edge gap and plate.
        let left = plate_footprint(
            Edge::Left,
            (1440.0, 900.0),
            868.0,
            92.5,
            (200.0, 668.0),
            60.0,
            8.0,
        );
        assert_eq!(
            left,
            Rect {
                x: 0,
                y: 232,
                width: 68,
                height: 468,
            }
        );
    }

    #[test]
    fn restore_after_popup_matches_visibility_and_cover_state() {
        // Always restores even if covered; Dodge restores only when uncovered; Autohide stays hidden.
        assert!(should_restore_after_popup(
            Visibility::Always,
            false,
            false,
            true
        ));
        assert!(should_restore_after_popup(
            Visibility::Dodge,
            false,
            false,
            false
        ));
        assert!(!should_restore_after_popup(
            Visibility::Dodge,
            false,
            false,
            true
        ));
        assert!(!should_restore_after_popup(
            Visibility::Autohide,
            false,
            false,
            false
        ));
        assert!(should_restore_after_popup(
            Visibility::Autohide,
            true,
            false,
            true
        ));
        assert!(should_restore_after_popup(
            Visibility::Autohide,
            false,
            true,
            true
        ));
    }
}
