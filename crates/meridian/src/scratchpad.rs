//! The scratchpad: a workspace in no row, called up on a shortcut over the
//! one the display with the pointer shows, its windows floating over glass,
//! and sent away the same way.

use std::time::Instant;

use crate::{
    animation::{Kind, Pose, Spring},
    geometry::{Logical, Point},
    layers::usable_area,
    outputs::{Output, carried},
    scene::Id,
    shell::output_area,
    state::State,
    window::{Window, WindowId, center},
    workspaces::{Going, Row, SCRATCHPAD, apply_scratchpad_pose},
};

/// What the scratchpad keeps besides its windows.
#[derive(Debug, Default)]
pub struct Scratchpad {
    /// The glass under its windows.
    pub pane: Id,
    before: Option<WindowId>,
}

impl Scratchpad {
    pub(crate) fn clear_before(&mut self) {
        self.before = None;
    }
}

impl State {
    fn scratchpad_going(&self, now: Instant) -> Option<Going> {
        let animations = self.shell.desktop.animations;
        if !animations.enabled {
            return None;
        }
        let style = animations.effective_style();
        let spring = if animations.reduced {
            animations.spring_calm(Spring::SWIFT)
        } else {
            Spring::SWIFT.for_style(style).at_speed(animations.pace())
        };
        Some(Going {
            spring,
            style,
            speed: animations.pace(),
            reduced: animations.reduced,
            now,
        })
    }

    pub(crate) fn toggle_scratchpad(&mut self) {
        let empty = !self
            .shell
            .windows
            .iter()
            .any(|window| window.workspace == SCRATCHPAD && window.mapped);
        if self.shell.workspaces.scratchpad().is_some() {
            self.hide_scratchpad(true);
        } else if !empty && let Some(output) = self.current_output() {
            self.show_scratchpad(&output);
        }
    }

    pub(crate) fn show_scratchpad(&mut self, output: &Output) {
        self.close_overview(None);
        self.shell.scratchpad.before = self.focused();
        let going = self.scratchpad_going(Instant::now());
        self.shell
            .workspaces
            .call_scratchpad_up(output.name(), going);
        let area = usable_area(output);
        let held: Vec<WindowId> = self
            .shell
            .windows
            .iter()
            .filter(|window| window.workspace == SCRATCHPAD && window.mapped)
            .map(|window| window.id)
            .collect();
        self.shell
            .closing
            .retain(|closing| !closing.window.is_some_and(|win| held.contains(&win)));
        for &id in &held {
            let from = self
                .shell
                .window(id)
                .and_then(|window| self.output_at(center(window.frame())))
                .map_or(area, |on| output_area(&on));
            if let Some(window) = self.shell.window_mut(id) {
                let frame = window.frame();
                window.location = carried(frame.loc, frame.size, from, area);
            }
            self.raise(id);
        }
        let last = self
            .shell
            .focus_order
            .iter()
            .copied()
            .find(|id| held.contains(id));
        if last.is_some() {
            self.focus(last);
        }
        self.queue_frame();
    }

    pub(crate) fn hide_scratchpad(&mut self, give_back: bool) {
        let Some(output) = self.shell.workspaces.scratchpad().map(str::to_owned) else {
            return;
        };
        let going = self.scratchpad_going(Instant::now());
        self.shell.workspaces.send_scratchpad_away(going);
        let before = self.shell.scratchpad.before.take();
        if give_back {
            let back = before
                .filter(|&id| {
                    self.shell
                        .window(id)
                        .is_some_and(|window| self.shell.shows(window))
                })
                .or_else(|| self.front_on(&output));
            self.focus(back);
        }
        self.queue_frame();
    }

    pub(crate) fn hide_empty_scratchpad(&mut self) {
        if self.shell.workspaces.scratchpad().is_none() {
            return;
        }
        let has_mapped = self
            .shell
            .windows
            .iter()
            .any(|window| window.workspace == SCRATCHPAD && window.mapped);
        if !has_mapped {
            self.hide_scratchpad(true);
        }
    }

    pub(crate) fn scratchpad_glass_at(&self, point: Point<f64, Logical>) -> bool {
        self.output_at(point)
            .is_some_and(|output| self.shell.scratchpad_over(&output))
    }

    fn capture_leaving_scratchpad_poses(
        &self,
        family: &[WindowId],
        now: Instant,
    ) -> Vec<(WindowId, Pose)> {
        let scratchpad_pose = self.shell.workspaces.scratchpad_pose(now);
        family
            .iter()
            .filter_map(|&member| {
                let window = self.shell.window(member).filter(|w| w.drawn())?;
                let mut pose = window.pose(now);
                pose.alpha *= self.shell.workspaces.window_opacity(window, now);
                if let Some(sp) = scratchpad_pose {
                    let output_top = self
                        .output_at(center(window.frame()))
                        .map_or(0.0, |on| f64::from(output_area(&on).loc.y));
                    apply_scratchpad_pose(&mut pose, sp, output_top);
                }
                Some((member, pose))
            })
            .collect()
    }

    fn tuck_family_into_hidden_scratchpad(&mut self, family: &[WindowId], now: Instant) {
        let style = self.shell.desktop.animations.effective_style();
        for &member in family {
            self.play_exit_snapshot(
                member,
                family,
                Kind::ScratchpadHide,
                |from| from.scratchpad_hidden(style),
                now,
            );
        }
    }

    pub(crate) fn move_to_scratchpad(&mut self) {
        let Some(focused) = self.focused() else {
            return;
        };
        let id = self.attached_root(focused);
        if self.is_stream_window(id) {
            return;
        }
        let Some(window) = self.shell.window(id) else {
            return;
        };
        let leaving = window.workspace == SCRATCHPAD;
        let output = self.output_at(center(window.frame()));
        let target = if leaving {
            output
                .as_ref()
                .and_then(|output| self.shell.workspaces.row(&output.name()))
                .map_or_else(|| self.ordinary_workspace(), Row::ordinary_active)
        } else {
            SCRATCHPAD
        };
        let now = Instant::now();
        let family = self.family(id);
        let hiding = !leaving && self.shell.workspaces.scratchpad().is_none();
        let leaving_poses = if leaving {
            self.capture_leaving_scratchpad_poses(&family, now)
        } else {
            Vec::new()
        };
        if hiding {
            self.tuck_family_into_hidden_scratchpad(&family, now);
        }
        if !leaving {
            for &member in &family {
                if self.shell.window(member).is_some_and(Window::fitted) {
                    self.float(member);
                }
            }
        }
        if leaving {
            self.shell
                .closing
                .retain(|closing| !closing.window.is_some_and(|win| family.contains(&win)));
        }
        for &member in &family {
            if let Some(window) = self.shell.window_mut(member) {
                window.workspace = target;
                if hiding {
                    window.motion = None;
                    window.reshape_from = None;
                    window.pending_reshape = None;
                    window.reshaped = None;
                }
            }
            if hiding {
                self.shell.set_reshape_rate(member, None);
            }
        }
        for (member, from) in leaving_poses {
            let motion = self.shell.motion_at(Kind::ScratchpadPop, from, None, now);
            if let Some(window) = self.shell.window_mut(member) {
                window.motion = motion;
            }
        }
        self.shell.find_covering();
        if leaving || self.shell.workspaces.scratchpad().is_some() {
            self.focus(Some(id));
        } else {
            let front = output.and_then(|output| self.front_on(&output.name()));
            self.focus(front);
        }
        self.tidy_workspaces();
        self.queue_frame();
    }
}

#[cfg(test)]
mod tests;
