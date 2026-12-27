//! A window opened by a program run from a terminal takes the terminal's
//! place while the setting is on: its tile, or where it lies, the terminal
//! hidden until the window closes and gives the place back.

use std::path::PathBuf;

use crate::{
    geometry::{Logical, Rectangle},
    layers::zones_leave,
    outputs::Output,
    state::State,
    window::{Window, WindowId},
    workspaces::{SCRATCHPAD, WorkspaceId},
};

const ANCESTORS: usize = 32;

impl State {
    pub(crate) fn terminal_to_swallow(&self, id: WindowId) -> Option<WindowId> {
        let window = self.shell.window(id)?;
        if !self.shell.desktop.behaviour.swallow_terminals || window.parent().is_some() {
            return None;
        }
        let mut pid = parent_pid(self.app_pid(window)?)?;
        for _ in 0..ANCESTORS {
            if pid <= 1 {
                return None;
            }
            let theirs: Vec<&Window> = self
                .shell
                .windows
                .iter()
                .filter(|other| {
                    other.id != id && other.parent().is_none() && self.app_pid(other) == Some(pid)
                })
                .collect();
            if !theirs.is_empty() {
                let terminals: Vec<WindowId> = theirs
                    .into_iter()
                    .filter(|other| {
                        self.shell.shows(other)
                            && !other.fullscreen()
                            && self.is_terminal(&other.app_id())
                    })
                    .map(|other| other.id)
                    .collect();
                return match terminals[..] {
                    [only] => Some(only),
                    _ => self.focused().filter(|focused| terminals.contains(focused)),
                };
            }
            pid = parent_pid(pid)?;
        }
        None
    }

    pub(crate) fn swallow_terminal(&mut self, id: WindowId) {
        let Some(terminal) = self
            .shell
            .window_mut(id)
            .and_then(|window| window.in_place_of)
        else {
            return;
        };
        let place = self
            .shell
            .window(terminal)
            .filter(|terminal| terminal.mapped && !terminal.swallowed && self.shell.shows(terminal))
            .map(|terminal| (terminal.workspace, terminal.location, terminal.fit.clone()));
        let Some((workspace, location, fit)) = place else {
            if let Some(window) = self.shell.window_mut(id) {
                window.in_place_of = None;
            }
            return;
        };
        self.cancel_window_grabs(terminal);
        if let Some(surface) = self
            .shell
            .window(terminal)
            .map(|window| window.wl_surface().clone())
        {
            self.dismiss_popups_of(&surface);
        }
        if let Some(window) = self.shell.window_mut(terminal) {
            window.swallowed = true;
        }
        let Some(window) = self.shell.window_mut(id) else {
            return;
        };
        window.workspace = workspace;
        window.location = location;
        window.opened = None;
        self.arrange(id, fit, None);
    }

    pub(crate) fn give_terminal_back(&mut self, id: WindowId) -> Option<WindowId> {
        let window = self.shell.window_mut(id)?;
        let terminal = window.in_place_of.take()?;
        let (workspace, frame, fitted) = (window.workspace, window.frame(), window.fitted());
        let (prev_workspace, back_fitted, prev_filling) = self
            .shell
            .window(terminal)
            .filter(|terminal| terminal.swallowed)
            .map(|terminal| {
                (
                    terminal.workspace,
                    terminal.fitted(),
                    terminal.filling().cloned(),
                )
            })?;
        let target_workspace = self.restored_terminal_workspace(workspace, prev_workspace);
        let from = prev_filling.or_else(|| {
            self.shell
                .workspaces
                .output_of(prev_workspace)
                .and_then(|name| self.output_named(name))
        });
        let to = self
            .shell
            .workspaces
            .output_of(target_workspace)
            .and_then(|name| self.output_named(name));
        let back = self.shell.window_mut(terminal)?;
        back.swallowed = false;
        back.workspace = target_workspace;
        self.reposition_restored_terminal(
            terminal,
            target_workspace == workspace && !fitted && !back_fitted,
            frame,
            from.as_ref(),
            to.as_ref(),
        );
        // In the window's place among the others too.
        let windows = &mut self.shell.windows;
        if let Some(from) = windows.iter().position(|window| window.id == terminal) {
            let back = windows.remove(from);
            let to = windows
                .iter()
                .position(|window| window.id == id)
                .unwrap_or(windows.len());
            windows.insert(to, back);
        }
        self.keep_above_on_top();
        self.queue_frame();
        Some(terminal)
    }

    fn restored_terminal_workspace(
        &self,
        child_workspace: WorkspaceId,
        previous_workspace: WorkspaceId,
    ) -> WorkspaceId {
        let is_ordinary = |ws| {
            ws != SCRATCHPAD
                && self.shell.workspaces.row_of(ws).is_some()
                && !self.shell.workspaces.is_stream(ws)
        };
        if is_ordinary(child_workspace) {
            child_workspace
        } else if is_ordinary(previous_workspace) {
            previous_workspace
        } else {
            self.ordinary_workspace()
        }
    }

    fn reposition_restored_terminal(
        &mut self,
        terminal: WindowId,
        copy_floating_frame: bool,
        frame: Rectangle<i32, Logical>,
        from: Option<&Output>,
        to: Option<&Output>,
    ) {
        if copy_floating_frame {
            if let Some(back) = self.shell.window_mut(terminal) {
                back.location = frame.loc;
                if back.frame().size != frame.size {
                    self.resize(terminal, frame.size);
                }
            }
            if from != to {
                let bounds_changed = self.update_window_bounds(terminal);
                let caps_changed = self.sync_window_capabilities(terminal);
                if (bounds_changed || caps_changed)
                    && let Some(window) = self
                        .shell
                        .window(terminal)
                        .filter(|window| window.configured())
                {
                    window.configure();
                }
            }
            return;
        }
        let Some(to_output) = to else {
            return;
        };
        let needs_refit = self
            .shell
            .window(terminal)
            .is_some_and(|window| window.fitted() && window.filling() != Some(to_output));
        if from != Some(to_output) || needs_refit {
            self.relocate_window_to(terminal, from.map(zones_leave), to_output);
        }
    }

    pub(crate) fn in_terminal_place(&self, id: WindowId) -> WindowId {
        let mut id = id;
        for _ in 0..self.shell.windows.len() {
            let standing_in = self
                .shell
                .window(id)
                .filter(|window| window.swallowed)
                .and_then(|_| {
                    self.shell
                        .windows
                        .iter()
                        .find(|window| window.in_place_of == Some(id))
                });
            match standing_in {
                Some(window) => id = window.id,
                None => break,
            }
        }
        id
    }

    fn is_terminal(&self, app_id: &str) -> bool {
        self.desktop_entry(app_id).is_some_and(|entry| {
            entry
                .strings("Desktop Entry", "Categories")
                .is_some_and(|categories| {
                    categories
                        .iter()
                        .any(|category| category == "TerminalEmulator")
                })
        })
    }

    pub(crate) fn desktop_entry(&self, app_id: &str) -> Option<meridian_desktop::KeyFile> {
        if app_id.is_empty() || app_id.contains('/') {
            return None;
        }
        let name = format!("applications/{app_id}.desktop");
        let path = self
            .data_directories()
            .into_iter()
            .map(|directory| directory.join(&name))
            .find(|path| path.is_file())?;
        meridian_desktop::KeyFile::load(&path).ok()
    }

    fn data_directories(&self) -> Vec<PathBuf> {
        let variable = |name: &str| {
            self.environment
                .iter()
                .rev()
                .find(|(set, _)| set == name)
                .map(|(_, value)| value.clone())
                .or_else(|| std::env::var_os(name))
                .filter(|value| !value.is_empty())
        };
        meridian_dirs::data_folders_in(variable)
    }
}

fn parent_pid(pid: i32) -> Option<i32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The program's name, in brackets, can hold anything but ends at the
    // last one.
    let (_, rest) = stat.rsplit_once(')')?;
    rest.split_whitespace().nth(1)?.parse().ok()
}

#[cfg(test)]
mod tests;
