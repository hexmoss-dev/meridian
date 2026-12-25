use std::time::Instant;

use wayland_protocols::xdg::shell::server::xdg_toplevel::State as XdgState;

use super::State;
use crate::{shell::output_area, window::Window};

// `xdg_toplevel::State::Suspended` was introduced in xdg_wm_base version 6.
const SUSPENDED_SINCE: u32 = 6;

impl State {
    pub(crate) fn sync_suspended(&self, now: Instant) {
        let global_suspended = !self.backend.showing() || self.locked_and_covered(now);
        let any_lit = self.shell.outputs.iter().any(|output| self.lit(output));
        for window in &self.shell.windows {
            if !window.mapped
                || !window.configured()
                || window
                    .toplevel()
                    .is_none_or(|toplevel| toplevel.version() < SUSPENDED_SINCE)
            {
                continue;
            }
            let suspended = global_suspended || !self.window_awake(window, now, any_lit);
            if window.ask_state(XdgState::Suspended, suspended) {
                window.configure();
            }
        }
    }

    fn locked_and_covered(&self, now: Instant) -> bool {
        self.shell.locked.as_ref().is_some_and(|locked| {
            !locked.monitors_only()
                && (locked.covers(&self.shell.outputs, now)
                    || (locked.abandoned() && !locked.coming(now)))
        })
    }

    fn window_awake(&self, window: &Window, now: Instant, any_lit: bool) -> bool {
        if self.captured(window.id) {
            return true;
        }
        if !any_lit {
            return false;
        }
        if self.window_pictured(window, now) {
            return true;
        }
        let visible_role = window.drawn() || window.lamp_warping(now);
        if !visible_role || !self.on_lit_workspace(window, now) {
            return false;
        }
        window.motion.is_some() || window.lamp_warping(now) || !self.shell.covered(window)
    }

    fn window_pictured(&self, window: &Window, now: Instant) -> bool {
        let in_overview = self.shell.overview.as_ref().is_some_and(|overview| {
            (overview.active && window.shown())
                || overview.pose(window.id, now, window.pose(now)).is_some()
        });
        if in_overview {
            return true;
        }
        [&self.shell.switcher, &self.shell.switcher_leaving]
            .into_iter()
            .flatten()
            .any(|switcher| {
                self.lit(&switcher.output)
                    && switcher
                        .thumbnails
                        .iter()
                        .any(|thumbnail| thumbnail.window == window.id)
            })
    }

    fn on_lit_workspace(&self, window: &Window, now: Instant) -> bool {
        self.shell.outputs.iter().any(|output| {
            self.lit(output)
                && self
                    .shell
                    .workspaces
                    .window_offset(window, output, now)
                    .is_some_and(|offset| {
                        offset != 0.0
                            || self.shell.unlit.is_empty()
                            || window.frame().overlaps(output_area(output))
                    })
        })
    }
}
