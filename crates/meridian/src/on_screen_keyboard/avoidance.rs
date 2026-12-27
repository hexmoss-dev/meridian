//! Floating on-screen keyboard cursor avoidance: expose surface-local
//! occlusion rectangles to supporting canvases so scroll views can scroll
//! focused fields clear, and temporarily nudge the floating plate above or
//! below the active text cursor for non-scrolling or external clients without
//! overwriting the user's saved position.

use std::time::Instant;

use meridian_motion::Animated;
use wayland_server::{Resource, protocol::wl_surface::WlSurface};

use super::{ABOVE_CURSOR, PullPhase, docked};
use crate::{
    animation::Spring,
    geometry::{Logical, Rectangle},
    layers::{layer_geometry, usable_area},
    outputs::Output,
    state::State,
};

/// Vertical delta in logical pixels to nudge a floating keyboard `plate` clear
/// of `cursor` (with `ABOVE_CURSOR` margin) inside `usable`, or `0` when
/// already clear.
pub(crate) fn floating_nudge_y(
    plate: Rectangle<i32, Logical>,
    cursor: Rectangle<i32, Logical>,
    usable: Rectangle<i32, Logical>,
) -> i32 {
    if plate.size.w <= 0 || plate.size.h <= 0 || usable.size.h <= 0 {
        return 0;
    }
    let clear_top = cursor.loc.y - ABOVE_CURSOR;
    let clear_bottom = cursor.loc.y + cursor.size.h.max(1) + ABOVE_CURSOR;
    let overlaps_x = plate.loc.x < cursor.loc.x + cursor.size.w.max(1)
        && plate.loc.x + plate.size.w > cursor.loc.x;
    let overlaps_y = plate.loc.y < clear_bottom && plate.loc.y + plate.size.h > clear_top;
    if !overlaps_x || !overlaps_y {
        return 0;
    }

    let usable_top = usable.loc.y;
    let usable_bottom = usable.loc.y + usable.size.h;
    let above_top = clear_top - plate.size.h;
    let below_top = clear_bottom;
    let fits_above = above_top >= usable_top;
    let fits_below = below_top + plate.size.h <= usable_bottom;

    let target_top = match (fits_above, fits_below) {
        (true, true) => {
            let above_dist = (above_top - plate.loc.y).abs();
            let below_dist = (below_top - plate.loc.y).abs();
            match above_dist.cmp(&below_dist) {
                std::cmp::Ordering::Less => above_top,
                std::cmp::Ordering::Greater => below_top,
                std::cmp::Ordering::Equal => {
                    let cursor_mid = cursor.loc.y + cursor.size.h / 2;
                    let usable_mid = usable_top + usable.size.h / 2;
                    if cursor_mid >= usable_mid {
                        above_top
                    } else {
                        below_top
                    }
                }
            }
        }
        (true, false) => above_top,
        (false, true) => below_top,
        (false, false) => {
            let max_top = (usable_bottom - plate.size.h).max(usable_top);
            let cursor_mid = cursor.loc.y + cursor.size.h / 2;
            let top_gap = (cursor_mid - (usable_top + plate.size.h)).abs();
            let bottom_gap = (max_top - cursor_mid).abs();
            if bottom_gap >= top_gap {
                max_top
            } else {
                usable_top
            }
        }
    };
    target_top - plate.loc.y
}

fn surface_local_overlap(
    plate_global: Rectangle<i32, Logical>,
    surface_global: Rectangle<i32, Logical>,
) -> Option<Rectangle<i32, Logical>> {
    let overlap = plate_global.intersection(surface_global)?;
    if overlap.size.w <= 0 || overlap.size.h <= 0 {
        return None;
    }
    Some(Rectangle::new(
        overlap.loc - surface_global.loc,
        overlap.size,
    ))
}

impl State {
    fn floating_keyboard_rect(&self) -> Option<(Output, Rectangle<i32, Logical>)> {
        let keyboard = &self.shell.on_screen_keyboard;
        if !keyboard.up() {
            return None;
        }
        if keyboard
            .pull
            .as_ref()
            .is_some_and(|pull| !matches!(pull.phase, PullPhase::Placed))
        {
            return None;
        }
        let (output, layer) = self.keyboard_output()?;
        if docked(&layer) {
            return None;
        }
        let place = layer_geometry(&layer)?;
        let global = Rectangle::new(output.current_location() + place.loc, place.size);
        Some((output, global))
    }

    pub(super) fn clear_floating_avoidance(&mut self, animate: bool) {
        let now = Instant::now();
        if let Some(surface) = self.shell.on_screen_keyboard.occluded_surface.take()
            && surface.is_alive()
        {
            crate::canvas::tell_occluded(&surface, None);
        }
        self.shell.on_screen_keyboard.pending_occlusion_ack = None;
        if animate {
            let spring = self.shell.desktop.animations.travel(Spring::QUICK);
            if let Some((_, anim)) = self.shell.on_screen_keyboard.nudge.as_mut()
                && anim.target().abs() > 0.5
            {
                *anim = anim.toward(0.0, spring, now);
            }
        } else {
            self.shell.on_screen_keyboard.nudge = None;
        }
    }

    pub(super) fn sync_floating_avoidance(&mut self, allow_nudge: bool) {
        let Some((output, plate_global)) = self.floating_keyboard_rect() else {
            self.clear_floating_avoidance(true);
            return;
        };
        let target_surface = self
            .shell
            .text_input
            .cursor()
            .map(|(surface, _)| surface)
            .or_else(|| {
                self.focused()
                    .and_then(|id| self.shell.window(id))
                    .map(|window| window.wl_surface().clone())
            });
        let Some(surface) = target_surface else {
            self.clear_floating_avoidance(true);
            return;
        };

        if let Some(prev) = self.shell.on_screen_keyboard.occluded_surface.as_ref()
            && *prev != surface
        {
            if prev.is_alive() {
                crate::canvas::tell_occluded(prev, None);
            }
            self.shell.on_screen_keyboard.occluded_surface = None;
            self.shell.on_screen_keyboard.pending_occlusion_ack = None;
        }

        if crate::canvas::has_occluded_support(&surface) {
            let local_overlap = self
                .shell
                .surface_origin(&surface)
                .zip(crate::scene::view(&surface).map(|view| view.dst))
                .and_then(|(origin, size)| {
                    surface_local_overlap(plate_global, Rectangle::new(origin, size))
                });
            crate::canvas::tell_occluded(&surface, local_overlap);
            if local_overlap.is_some() {
                self.shell.on_screen_keyboard.occluded_surface = Some(surface.clone());
                self.shell.on_screen_keyboard.pending_occlusion_ack = Some(surface);
                self.flush();
            } else {
                self.shell.on_screen_keyboard.occluded_surface = None;
                self.shell.on_screen_keyboard.pending_occlusion_ack = None;
                self.set_floating_nudge(&output, 0);
            }
            return;
        }

        if allow_nudge {
            self.apply_floating_nudge(&output, plate_global);
        }
    }

    pub(crate) fn keyboard_occlusion_acked(&mut self, surface: &WlSurface, handled: bool) {
        if self.shell.on_screen_keyboard.pending_occlusion_ack.as_ref() != Some(surface) {
            return;
        }
        self.shell.on_screen_keyboard.pending_occlusion_ack = None;
        let Some((output, plate_global)) = self.floating_keyboard_rect() else {
            self.clear_floating_avoidance(true);
            return;
        };
        if handled {
            self.set_floating_nudge(&output, 0);
        } else {
            self.apply_floating_nudge(&output, plate_global);
        }
    }

    fn apply_floating_nudge(&mut self, output: &Output, plate_global: Rectangle<i32, Logical>) {
        let cursor_global = self
            .shell
            .text_input
            .cursor()
            .and_then(|(surface, cursor)| {
                let origin = self.shell.surface_origin(&surface)?;
                Some(Rectangle::new(origin + cursor.loc, cursor.size))
            });
        let dy = cursor_global.map_or(0, |cursor| {
            floating_nudge_y(plate_global, cursor, usable_area(output))
        });
        self.set_floating_nudge(output, dy);
    }

    fn set_floating_nudge(&mut self, output: &Output, dy: i32) {
        let now = Instant::now();
        let target = f64::from(dy);
        let spring = self.shell.desktop.animations.travel(Spring::QUICK);
        let nudge = &mut self.shell.on_screen_keyboard.nudge;
        match nudge {
            Some((nudge_output, anim)) if *nudge_output == *output => {
                if (anim.target() - target).abs() > 0.5 {
                    *anim = anim.toward(target, spring, now);
                    self.queue_frame();
                }
            }
            _ if dy != 0 => {
                *nudge = Some((
                    output.clone(),
                    Animated::at(0.0).toward(target, spring, now),
                ));
                self.queue_frame();
            }
            _ => {
                if nudge.take().is_some() {
                    self.queue_frame();
                }
            }
        }
    }
}
