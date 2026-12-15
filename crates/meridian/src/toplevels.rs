//! Windows as other clients see them: listed by ext-foreign-toplevel-list,
//! and listed and controlled by wlr-foreign-toplevel-management. Both are
//! told on every frame of what changed since the last.

mod dock;
pub(crate) mod icon;
mod list;
mod management;

use std::time::Instant;

use wayland_protocols::ext::foreign_toplevel_list::v1::server::ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1;
use wayland_server::DisplayHandle;

pub use self::{dock::Dock, management::Request};
use self::{
    list::ToplevelList,
    management::{Toplevel, ToplevelManagement},
};
use crate::{
    animation::{Kind, Spring},
    outputs::wl_output_generation,
    shell::output_area,
    state::State,
    window::{Window, WindowId},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PublishedKey {
    window: WindowId,
    metadata_generation: u64,
    activated: bool,
    maximized: bool,
    minimized: bool,
    fullscreen: bool,
    parent: Option<WindowId>,
    outputs_mask: u64,
}

#[derive(Debug, Default)]
struct PublishGate {
    published_once: bool,
    subscribers_generation: u64,
    last_subscribers: u64,
    last_output_bindings: u64,
    last_keys: Vec<PublishedKey>,
}

impl PublishGate {
    fn mark_subscribers_changed(&mut self) {
        self.subscribers_generation += 1;
    }

    fn matches(&self, output_bindings: u64, keys: impl Iterator<Item = PublishedKey>) -> bool {
        if !self.published_once
            || self.last_subscribers != self.subscribers_generation
            || self.last_output_bindings != output_bindings
        {
            return false;
        }
        let mut iter = self.last_keys.iter();
        for key in keys {
            if iter.next() != Some(&key) {
                return false;
            }
        }
        iter.next().is_none()
    }

    fn record(&mut self, output_bindings: u64, keys: impl Iterator<Item = PublishedKey>) {
        self.published_once = true;
        self.last_subscribers = self.subscribers_generation;
        self.last_output_bindings = output_bindings;
        self.last_keys.clear();
        self.last_keys.extend(keys);
    }
}

#[derive(Debug)]
pub struct Toplevels {
    list: ToplevelList,
    management: ToplevelManagement,
    gate: PublishGate,
}

impl Toplevels {
    pub fn new(display: &DisplayHandle) -> Self {
        icon::create_global(display);
        Self {
            list: ToplevelList::new(display),
            management: ToplevelManagement::new(display),
            gate: PublishGate::default(),
        }
    }

    pub(super) fn mark_subscribers_changed(&mut self) {
        self.gate.mark_subscribers_changed();
    }

    /// The window a client's handle from the list stands for, until it is
    /// closed.
    pub fn window_of(&self, handle: &ExtForeignToplevelHandleV1) -> Option<WindowId> {
        self.list.window_of(handle)
    }

    /// The identifier a window is listed under in ext-foreign-toplevel-list.
    pub fn identifier_of(&self, id: WindowId) -> Option<String> {
        self.list.identifier_of(id)
    }

    /// The window listed under an ext-foreign-toplevel-list identifier.
    pub fn window_by_identifier(&self, identifier: &str) -> Option<WindowId> {
        self.list.window_by_identifier(identifier)
    }

    fn publish(&mut self, toplevels: &[(WindowId, Toplevel)]) {
        self.list.publish(toplevels);
        self.management.publish(toplevels);
    }
}

impl State {
    pub(crate) fn publish_toplevels(&mut self) {
        let output_bindings = wl_output_generation();
        let can_gate = self.shell.outputs.len() <= u64::BITS as usize;
        if can_gate
            && self
                .toplevels
                .gate
                .matches(output_bindings, self.published_keys())
        {
            return;
        }
        if can_gate {
            let keys: Vec<PublishedKey> = self.published_keys().collect();
            self.toplevels
                .gate
                .record(output_bindings, keys.into_iter());
        } else {
            self.toplevels.gate.published_once = false;
        }
        // A stream's window represents another machine's display, so docks
        // and window pickers omit it from app lists.
        let toplevels: Vec<(WindowId, Toplevel)> = self
            .listed_windows()
            .map(|window| (window.id, self.toplevel(window)))
            .collect();
        self.toplevels.publish(&toplevels);
    }

    fn listed_windows(&self) -> impl Iterator<Item = &Window> {
        self.shell
            .windows
            .iter()
            .filter(|window| window.mapped && !window.swallowed && !window.tray_hidden)
            .filter(|window| self.shell.streams.of_surface(window.wl_surface()).is_none())
    }

    fn published_keys(&self) -> impl Iterator<Item = PublishedKey> + '_ {
        self.listed_windows().map(|window| {
            let frame = window.frame();
            let mut outputs_mask = 0_u64;
            for (index, output) in self.shell.outputs.iter().enumerate() {
                if output_area(output).overlaps(frame) {
                    outputs_mask |= 1_u64 << index;
                }
            }
            PublishedKey {
                window: window.id,
                metadata_generation: window.metadata_generation(),
                activated: window.activated,
                maximized: window.maximized(),
                minimized: window.minimized,
                fullscreen: window.fullscreen(),
                parent: window
                    .parent()
                    .and_then(|parent| self.shell.window_by_surface(&parent))
                    .map(|parent| parent.id),
                outputs_mask,
            }
        })
    }

    fn toplevel(&self, window: &Window) -> Toplevel {
        let frame = window.frame();
        Toplevel {
            title: window.title(),
            app_id: window.app_id(),
            activated: window.activated,
            maximized: window.maximized(),
            minimized: window.minimized,
            fullscreen: window.fullscreen(),
            parent: window
                .parent()
                .and_then(|parent| self.shell.window_by_surface(&parent))
                .map(|parent| parent.id),
            outputs: self
                .shell
                .outputs
                .iter()
                .filter(|output| output_area(output).overlaps(frame))
                .cloned()
                .collect(),
        }
    }

    pub(crate) fn toplevel_requested(&mut self, id: WindowId, request: Request) {
        if !self.shell.window(id).is_some_and(|window| window.mapped) {
            return;
        }
        match request {
            // A window asked for over the overview is gone back to, as one
            // chosen there is.
            Request::Activate | Request::Minimize(false) if self.overview_active() => {
                self.close_overview(Some(id));
            }
            Request::Activate | Request::Minimize(false) => self.focus(Some(id)),
            Request::Minimize(true) => self.set_minimized(id, true),
            Request::Maximize(maximized) => self.set_maximized(id, maximized),
            Request::Fullscreen(fullscreen) => self.set_fullscreen(id, fullscreen),
            Request::Close => self.close(id),
            Request::Icon(surface, rect) => {
                // A surface taking its icon away leaves one another put
                // elsewhere, as home and the dock each do for their own
                // apps.
                if let Some(window) = self.shell.window_mut(id) {
                    match rect {
                        Some(rect) => window.icon = Some((surface, rect)),
                        None => {
                            window.icon.take_if(|(on, _)| *on == surface);
                        }
                    }
                }
                // Going into its place as the dock makes room for it, it
                // follows the place.
                let to = self.docked(id);
                let spring = self.shell.desktop.animations.spring(Spring::QUICK);
                if let Some(window) = self.shell.window_mut(id)
                    && window.minimized
                    && let (Some(motion), Some(to)) = (&mut window.motion, to)
                    && matches!(motion.kind, Kind::Minimize | Kind::Bend)
                {
                    let now = Instant::now();
                    motion.retarget(to, spring, now);
                    if let Some(lamp) = &mut window.lamp {
                        lamp.retarget(to.frame, spring, now);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(id: u32) -> PublishedKey {
        PublishedKey {
            window: WindowId(id),
            metadata_generation: 0,
            activated: false,
            maximized: false,
            minimized: false,
            fullscreen: false,
            parent: None,
            outputs_mask: 1,
        }
    }

    #[test]
    fn publish_gate_skips_unchanged_frames_and_triggers_on_mutations() {
        let mut gate = PublishGate::default();
        let initial = [key(1), key(2)];
        assert!(!gate.matches(1, initial.iter().copied()));
        gate.record(1, initial.iter().copied());
        assert!(gate.matches(1, initial.iter().copied()));

        // Metadata generation bump (title/app_id/parent change) triggers republish.
        let mut retitled = initial;
        retitled[0].metadata_generation = 1;
        assert!(!gate.matches(1, retitled.iter().copied()));

        // Output overlap change triggers republish.
        let mut moved = initial;
        moved[1].outputs_mask = 0b10;
        assert!(!gate.matches(1, moved.iter().copied()));

        // Late wl_output binding triggers republish.
        assert!(!gate.matches(2, initial.iter().copied()));

        // New subscriber binding triggers republish.
        gate.mark_subscribers_changed();
        assert!(!gate.matches(1, initial.iter().copied()));
    }
}
