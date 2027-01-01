//! A window opened by a program run from a terminal takes the terminal's
//! place while the setting is on: its tile, or where it lies, the terminal
//! hidden until the window closes and gives the place back.

use std::{
    cell::RefCell,
    collections::HashMap,
    path::PathBuf,
    time::{Duration, Instant},
};

use crate::{
    geometry::{Logical, Rectangle},
    layers::zones_leave,
    outputs::Output,
    state::State,
    window::{Window, WindowId},
    workspaces::{SCRATCHPAD, WorkspaceId},
};

const ANCESTORS: usize = 32;
// Caps cached `.desktop` terminal lookups so clients rotating `app_id` cannot
// grow memory unboundedly while covering every installed app in a session.
const MAX_TERMINAL_CACHE: usize = 256;
// Refreshes cached `.desktop` terminal classifications after this interval so
// newly installed or edited desktop files take effect without restarting.
const TERMINAL_CACHE_TTL: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy)]
struct TerminalEntry {
    is_terminal: bool,
    checked_at: Instant,
    last_used: u64,
}

#[derive(Debug, Default)]
struct TerminalCacheInner {
    directories: Vec<PathBuf>,
    entries: HashMap<String, TerminalEntry>,
    clock: u64,
}

impl TerminalCacheInner {
    fn get_fresh(&mut self, directories: &[PathBuf], app_id: &str, now: Instant) -> Option<bool> {
        if self.directories != directories {
            self.entries.clear();
            self.directories.clear();
            self.directories.extend_from_slice(directories);
            return None;
        }
        let is_terminal = self
            .entries
            .get(app_id)
            .filter(|entry| now.saturating_duration_since(entry.checked_at) < TERMINAL_CACHE_TTL)?
            .is_terminal;
        self.clock = self.clock.saturating_add(1);
        let used = self.clock;
        if let Some(entry) = self.entries.get_mut(app_id) {
            entry.last_used = used;
        }
        Some(is_terminal)
    }

    fn record(&mut self, directories: &[PathBuf], app_id: &str, is_terminal: bool, now: Instant) {
        if self.directories != directories {
            return;
        }
        self.clock = self.clock.saturating_add(1);
        let last_used = self.clock;
        if !self.entries.contains_key(app_id)
            && self.entries.len() >= MAX_TERMINAL_CACHE
            && let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(name, entry)| (entry.last_used, name.as_str()))
                .map(|(name, _)| name.clone())
        {
            self.entries.remove(&oldest);
        }
        self.entries.insert(
            app_id.to_owned(),
            TerminalEntry {
                is_terminal,
                checked_at: now,
                last_used,
            },
        );
    }
}

/// Bounded cache of `app_id` -> `TerminalEmulator` desktop-entry checks so
/// window mapping avoids repeated synchronous filesystem scans and reads.
#[derive(Debug, Default)]
pub(crate) struct TerminalCache {
    inner: RefCell<TerminalCacheInner>,
}

impl TerminalCache {
    fn lookup(
        &self,
        directories: &[PathBuf],
        app_id: &str,
        now: Instant,
        resolve: impl FnOnce() -> bool,
    ) -> bool {
        if app_id.is_empty() || app_id.contains('/') {
            return false;
        }
        if let Some(is_terminal) = self.inner.borrow_mut().get_fresh(directories, app_id, now) {
            return is_terminal;
        }
        let is_terminal = resolve();
        self.inner
            .borrow_mut()
            .record(directories, app_id, is_terminal, now);
        is_terminal
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.inner.borrow().entries.len()
    }
}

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
        self.is_terminal_at(app_id, Instant::now())
    }

    pub(crate) fn is_terminal_at(&self, app_id: &str, now: Instant) -> bool {
        let directories = self.data_directories();
        self.shell
            .terminal_apps
            .lookup(&directories, app_id, now, || {
                desktop_entry_in(&directories, app_id)
                    .as_ref()
                    .is_some_and(has_terminal_category)
            })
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

fn desktop_entry_in(directories: &[PathBuf], app_id: &str) -> Option<meridian_desktop::KeyFile> {
    if app_id.is_empty() || app_id.contains('/') {
        return None;
    }
    let name = format!("applications/{app_id}.desktop");
    let path = directories
        .iter()
        .map(|directory| directory.join(&name))
        .find(|path| path.is_file())?;
    meridian_desktop::KeyFile::load(&path).ok()
}

fn has_terminal_category(entry: &meridian_desktop::KeyFile) -> bool {
    entry
        .strings("Desktop Entry", "Categories")
        .is_some_and(|categories| {
            categories
                .iter()
                .any(|category| category == "TerminalEmulator")
        })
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
