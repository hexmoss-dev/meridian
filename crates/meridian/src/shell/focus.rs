use std::time::Instant;

use wayland_protocols::xdg::shell::server::xdg_toplevel::State as XdgState;
use wayland_server::Resource;

use crate::{
    animation::{Animated, Spring},
    control::WindowChange,
    layers::{self, KeyboardInteractivity},
    state::State,
    window::{Window, WindowId},
    workspaces::{Row, SCRATCHPAD, WorkspaceId},
};

pub(super) fn signal_kill(pid: i32, avoid_pid: Option<i32>) {
    if pid <= 0 || pid.cast_unsigned() == std::process::id() || Some(pid) == avoid_pid {
        return;
    }
    let Some(target) = rustix::process::Pid::from_raw(pid) else {
        return;
    };
    if let Err(error) = rustix::process::kill_process(target, rustix::process::Signal::KILL)
        && error != rustix::io::Errno::SRCH
    {
        tracing::warn!(pid, "cannot force-kill client process: {error}");
    }
}

impl State {
    /// The window in use: it has the keyboard, unless a layer surface took
    /// it for a while.
    pub fn focused(&self) -> Option<WindowId> {
        self.shell
            .windows
            .iter()
            .find(|window| window.mapped && window.activated)
            .map(|window| window.id)
    }

    pub(crate) fn update_keyboard_focus(&mut self) {
        self.update_keyboard_focus_with(true);
    }

    pub(crate) fn update_keyboard_focus_after_menu(&mut self) {
        self.update_keyboard_focus_with(false);
    }

    fn update_keyboard_focus_with(&mut self, record_focus_change: bool) {
        self.count_screen_time();
        self.release_hold();
        if self.locked() {
            let target = self.lock_focus();
            self.set_keyboard_focus_with(target, record_focus_change);
            return;
        }
        if let Some(menu) = self.menu_keyboard_focus() {
            self.set_keyboard_focus_with(Some(menu), record_focus_change);
            return;
        }
        let pressed = self.keys.layer_focus.clone().filter(|layer| {
            layer.alive()
                && layers::has_buffer(layer.wl_surface())
                && layer.asked().keyboard_interactivity != KeyboardInteractivity::None
        });
        self.keys.layer_focus.clone_from(&pressed);
        let target = self
            .exclusive_layer()
            .or(pressed)
            .map(|layer| layer.wl_surface().clone())
            .or_else(|| {
                self.focused()
                    .and_then(|id| self.shell.window(id))
                    .map(|window| window.wl_surface().clone())
            });
        self.set_keyboard_focus_with(target, record_focus_change);
    }

    /// The first in the focus order that is shown, on whichever display.
    pub fn front(&self) -> Option<WindowId> {
        self.shell.focus_order.iter().copied().find(|&id| {
            self.shell
                .window(id)
                .is_some_and(|window| self.shell.shows(window))
        })
    }

    pub(crate) fn focus_front(&mut self) {
        let front = self.front();
        self.focus(front);
        if front.is_none() {
            self.focus_desktop_layer();
        }
    }

    pub(super) fn focus_back(&mut self, terminal: Option<WindowId>) {
        if terminal.is_some() {
            self.focus(terminal);
        } else {
            self.focus_front();
        }
    }

    /// The window used last of those shown on the display named `output`.
    pub fn front_on(&self, output: &str) -> Option<WindowId> {
        self.shell.focus_order.iter().copied().find(|&id| {
            self.shell.window(id).is_some_and(|window| {
                self.shell.shows(window)
                    && self.shell.workspaces.output_of(window.workspace) == Some(output)
            })
        })
    }

    /// Gives a window the keyboard and raises it, with the windows it is the
    /// parent of above it, showing its workspace, or bringing it to the one
    /// shown when it comes back from minimized; none takes the keyboard
    /// from every window. A modal dialog takes the focus meant for the
    /// window it blocks, which comes back from minimized along with it.
    pub fn focus(&mut self, id: Option<WindowId>) {
        let target = match id {
            Some(id) => {
                let target = self.in_terminal_place(id);
                if !self
                    .shell
                    .window(target)
                    .is_some_and(|window| window.mapped)
                {
                    return;
                }
                Some(target)
            }
            None => None,
        };
        if target.is_some() {
            self.end_show_desktop();
        }
        // Turning to a window outside the scratchpad sends it away.
        let outside = target
            .and_then(|id| self.shell.window(id))
            .is_none_or(|window| window.workspace != SCRATCHPAD);
        if outside {
            self.hide_scratchpad(false);
        }
        let previous = self.focused();
        self.keys.layer_focus = None;
        let Some(mut id) = target else {
            if let Some(previous) = previous {
                self.set_activated(previous, false);
            }
            self.update_keyboard_focus();
            self.prioritize(None);
            self.tty_refresh_policy();
            return;
        };
        self.forget_hidden_window(id);
        self.fetch_minimized(id);
        self.show_workspace_of(id);
        self.heed(id);
        let restoring = self.shell.window(id).is_some_and(|window| window.minimized);
        // Bounded, should parents ever be set in a loop.
        for _ in 0..self.shell.windows.len() {
            let dialog = if restoring {
                self.shell.modal_child_any(id)
            } else {
                self.shell.modal_child(id)
            };
            let Some(dialog) = dialog else {
                break;
            };
            id = dialog;
            self.heed(id);
        }
        if previous != Some(id)
            && let Some(previous) = previous
        {
            self.set_activated(previous, false);
        }
        // In use before it comes back, so that the picture it comes back
        // out of the dock as has the shadow it ends with.
        self.set_activated(id, true);
        self.unminimize(id);
        self.raise(id);
        self.shell.focus_order.retain(|&other| other != id);
        self.shell.focus_order.insert(0, id);
        self.update_keyboard_focus();
        self.prioritize(Some(id));
        if previous != Some(id) {
            self.notify(WindowChange::Focus, id);
            self.tty_refresh_policy();
        }
    }

    pub(crate) fn want_attention(&mut self, id: WindowId) {
        if self.focused() == Some(id) {
            return;
        }
        if let Some(window) = self.shell.window_mut(id).filter(|window| !window.attention) {
            window.attention = true;
            self.queue_frame();
        }
    }

    fn heed(&mut self, id: WindowId) {
        if let Some(window) = self.shell.window_mut(id).filter(|window| window.attention) {
            window.attention = false;
            self.queue_frame();
        }
    }

    pub(super) fn set_activated(&mut self, id: WindowId, activated: bool) {
        let animations = self.shell.desktop.animations;
        if let Some(window) = self.shell.window_mut(id) {
            let in_use = f64::from(u8::from(activated));
            window.in_use = if window.drawn() && animations.enabled {
                let spring = animations.spring_calm(Spring::QUICK);
                window.in_use.toward(in_use, spring, Instant::now())
            } else {
                Animated::at(in_use)
            };
            window.activated = activated;
            window.ask_state(XdgState::Activated, activated);
            window.configure();
        }
    }

    pub(crate) fn family(&self, id: WindowId) -> Vec<WindowId> {
        let mut family = vec![id];
        while let Some(child) = self.shell.windows.iter().find(|window| {
            !family.contains(&window.id)
                && window
                    .parent()
                    .and_then(|parent| self.shell.window_by_surface(&parent))
                    .is_some_and(|parent| family.contains(&parent.id))
        }) {
            family.push(child.id);
        }
        family
    }

    pub(crate) fn raise(&mut self, id: WindowId) {
        let Some(workspace) = self.raise_workspace(id) else {
            return;
        };
        let chain = self.ancestor_chain(id, workspace);
        let Some(&root) = chain.first() else {
            return;
        };
        let mut raised = Vec::new();
        self.stack_family(root, workspace, &chain, &mut raised);
        let windows = std::mem::take(&mut self.shell.windows);
        let (mut family, rest): (Vec<_>, Vec<_>) = windows
            .into_iter()
            .partition(|window| raised.contains(&window.id));
        family.sort_by_key(|window| raised.iter().position(|&member| member == window.id));
        self.shell.windows = rest;
        self.shell.windows.extend(family);
        self.keep_above_on_top();
    }

    fn raise_workspace(&self, id: WindowId) -> Option<WorkspaceId> {
        let window = self.shell.window(id)?;
        if window.sticky {
            return self
                .row_of_window(id)
                .map(Row::active)
                .filter(|&ws| !self.shell.workspaces.is_stream(ws))
                .or(Some(window.workspace));
        }
        Some(window.workspace)
    }

    fn ancestor_chain(&self, id: WindowId, workspace: WorkspaceId) -> Vec<WindowId> {
        let mut chain = vec![id];
        let mut current = id;
        // Bounded, should parents ever be set in a loop.
        for _ in 0..self.shell.windows.len() {
            let Some(parent) = self
                .shell
                .window(current)
                .and_then(Window::parent)
                .and_then(|surface| self.shell.window_by_surface(&surface))
                .filter(|parent| {
                    parent.mapped
                        && !chain.contains(&parent.id)
                        && self.shell.workspaces.holds(parent, workspace)
                })
                .map(|parent| parent.id)
            else {
                break;
            };
            chain.push(parent);
            current = parent;
        }
        chain.reverse();
        chain
    }

    fn stack_family(
        &self,
        id: WindowId,
        workspace: WorkspaceId,
        branch: &[WindowId],
        stacked: &mut Vec<WindowId>,
    ) {
        let Some(window) = self.shell.window(id).filter(|_| !stacked.contains(&id)) else {
            return;
        };
        stacked.push(id);
        let surface = window.wl_surface();
        let (focused_branch, other_children): (Vec<WindowId>, Vec<WindowId>) = self
            .shell
            .windows
            .iter()
            .filter(|child| {
                child.mapped
                    && child.parent().as_ref() == Some(surface)
                    && self.shell.workspaces.holds(child, workspace)
            })
            .map(|child| child.id)
            .partition(|child| branch.contains(child));
        for child in other_children.into_iter().chain(focused_branch) {
            self.stack_family(child, workspace, branch, stacked);
        }
    }

    /// Asks the client to close a window; one showing another machine's
    /// display is asked to end the stream, which it has the user confirm.
    pub fn close(&self, id: WindowId) {
        if let Some(stream) = self.stream_of_window(id) {
            stream.ask_to_disconnect();
        } else if let Some(window) = self.shell.window(id) {
            window.close();
        }
    }

    /// Forcefully terminates the client owning `id`.
    pub fn kill(&mut self, id: WindowId) {
        let Some(window) = self.shell.window(id) else {
            return;
        };
        if let Some(x11) = window.x11().cloned() {
            let xwayland_pid = self.xwayland_pid();
            if let Some(pid) = x11.pid() {
                signal_kill(pid, xwayland_pid);
            }
            // Terminate only the X11 client connection, never Xwayland itself.
            x11.kill();
            return;
        }
        let Some(client) = window.wl_surface().client() else {
            return;
        };
        if let Ok(credentials) = client.get_credentials(&self.display) {
            signal_kill(credentials.pid, None);
        }
        self.display.backend_handle().kill_client(
            client.id(),
            wayland_server::backend::DisconnectReason::ConnectionClosed,
        );
        let _ = self.killed_clients.send(client.id());
    }
}
