//! `meridian-app-menu-v1`: bounded global menu relay between applications and
//! the unsandboxed desktop panel host.

use meridian_protocols::app_menu::snapshot::{
    MAX_SNAPSHOT_BYTES, SnapshotIds, decode, wire_chunks,
};
use wayland_server::{Client, DataInit, DisplayHandle, New, Resource, backend::ClientId};

use crate::{
    dispatch::{Binds, Requests},
    outputs::Output,
    protocols::app_menu::{
        meridian_app_menu_host_v1::{self, MeridianAppMenuHostV1},
        meridian_app_menu_manager_v1::{self, MeridianAppMenuManagerV1},
        meridian_app_menu_output_v1::{self, MeridianAppMenuOutputV1},
        meridian_app_menu_v1::{self, MeridianAppMenuV1},
        meridian_app_menu_window_v1::{self, MeridianAppMenuWindowV1},
    },
    security::unsandboxed,
    shell::output_area,
    state::State,
    toplevels::foreign_window_of,
    window::WindowId,
    xdg::Toplevel,
};

const VERSION: u32 = 1;

#[derive(Debug, Default)]
pub struct AppMenus {
    menus: Vec<AppMenuEntry>,
    output_hosts: Vec<OutputHost>,
    window_hosts: Vec<WindowHost>,
}

#[derive(Debug)]
struct AppMenuEntry {
    resource: MeridianAppMenuV1,
    window: WindowId,
    pending: Vec<u8>,
    snapshot: Option<StoredSnapshot>,
    generation: u64,
    told_active: Option<bool>,
}

#[derive(Debug)]
struct StoredSnapshot {
    revision: u32,
    bytes: Vec<u8>,
    ids: SnapshotIds,
}

#[derive(Debug)]
struct OutputHost {
    resource: MeridianAppMenuOutputV1,
    output: Output,
    client: ClientId,
}

#[derive(Debug)]
struct WindowHost {
    resource: MeridianAppMenuWindowV1,
    window: WindowId,
    client: ClientId,
    told_generation: u64,
}

impl AppMenus {
    pub fn new(display: &DisplayHandle) -> Self {
        display.create_global::<State, MeridianAppMenuManagerV1, _>(VERSION, ManagerGlobal);
        display.create_global::<State, MeridianAppMenuHostV1, _>(VERSION, HostGlobal);
        Self::default()
    }

    fn entry_mut(&mut self, resource: &MeridianAppMenuV1) -> Option<&mut AppMenuEntry> {
        self.menus
            .iter_mut()
            .find(|entry| entry.resource == *resource)
    }

    fn by_window(&self, window: WindowId) -> Option<&AppMenuEntry> {
        self.menus.iter().find(|entry| entry.window == window)
    }

    fn has_output_host(&self, output: &Output) -> bool {
        self.output_hosts
            .iter()
            .any(|host| host.resource.is_alive() && host.output == *output)
    }
}

impl State {
    pub(crate) fn publish_app_menus(&mut self) {
        if self.protocols.app_menus.menus.is_empty()
            && self.protocols.app_menus.output_hosts.is_empty()
            && self.protocols.app_menus.window_hosts.is_empty()
        {
            return;
        }
        let outputs = &self.shell.outputs;
        self.protocols
            .app_menus
            .output_hosts
            .retain(|host| host.resource.is_alive() && outputs.contains(&host.output));
        self.protocols
            .app_menus
            .window_hosts
            .retain(|host| host.resource.is_alive() && self.shell.window(host.window).is_some());
        self.protocols
            .app_menus
            .menus
            .retain(|entry| entry.resource.is_alive() && self.shell.window(entry.window).is_some());

        let active_states: Vec<bool> = self
            .protocols
            .app_menus
            .menus
            .iter()
            .map(|entry| self.app_menu_active_for(entry.window))
            .collect();
        for (entry, active) in self.protocols.app_menus.menus.iter_mut().zip(active_states) {
            if entry.told_active != Some(active) {
                entry.told_active = Some(active);
                entry.resource.active(u32::from(active));
            }
        }
    }

    pub(crate) fn window_primary_output(&self, id: WindowId) -> Option<Output> {
        let window = self.shell.window(id)?;
        let frame = window.frame();
        if window.mapped && frame.size.w > 0 && frame.size.h > 0 {
            let center = crate::window::center(frame);
            if let Some(output) = self
                .shell
                .outputs
                .iter()
                .find(|output| output_area(output).to_f64().contains(center))
            {
                return Some(output.clone());
            }
            if let Some(output) = self
                .shell
                .outputs
                .iter()
                .filter_map(|output| {
                    let overlap = frame.intersection(output_area(output))?;
                    let area = i64::from(overlap.size.w) * i64::from(overlap.size.h);
                    (area > 0).then_some((area, output))
                })
                .max_by_key(|&(area, _)| area)
                .map(|(_, output)| output)
            {
                return Some(output.clone());
            }
        }
        if let Some(name) = self.shell.workspaces.output_of(window.workspace)
            && let Some(output) = self
                .shell
                .outputs
                .iter()
                .find(|output| output.has_name(name))
        {
            return Some(output.clone());
        }
        self.shell.outputs.first().cloned()
    }

    fn app_menu_active_for(&self, window: WindowId) -> bool {
        self.window_primary_output(window)
            .is_some_and(|output| self.protocols.app_menus.has_output_host(&output))
    }

    fn broadcast_snapshot(&mut self, window: WindowId) {
        let Some((generation, payload)) = self.protocols.app_menus.by_window(window).map(|entry| {
            let payload = entry
                .snapshot
                .as_ref()
                .map(|snap| (snap.revision, snap.bytes.clone()));
            (entry.generation, payload)
        }) else {
            return;
        };
        for host in &mut self.protocols.app_menus.window_hosts {
            if host.window != window || !host.resource.is_alive() {
                continue;
            }
            if host.told_generation == generation {
                continue;
            }
            host.told_generation = generation;
            match &payload {
                Some((revision, bytes)) => send_host_snapshot(&host.resource, *revision, bytes),
                None => send_host_snapshot(&host.resource, 0, &[]),
            }
        }
    }

    fn forward_open_menu(&self, window: WindowId, top_item_id: u32, serial: u32) {
        if self.locked() {
            return;
        }
        let Some(win) = self.shell.window(window) else {
            return;
        };
        if !win.mapped || !win.activated {
            return;
        }
        let Some(entry) = self.protocols.app_menus.by_window(window) else {
            return;
        };
        if top_item_id != 0
            && !entry
                .snapshot
                .as_ref()
                .is_some_and(|snap| snap.ids.top_menus.contains(&top_item_id))
        {
            return;
        }
        let Some(primary) = self.window_primary_output(window) else {
            return;
        };
        let output_name = primary.name();
        let clients: Vec<ClientId> = self
            .protocols
            .app_menus
            .output_hosts
            .iter()
            .filter(|host| host.resource.is_alive() && host.output == primary)
            .map(|host| host.client.clone())
            .collect();
        if clients.is_empty() {
            return;
        }
        for host in &self.protocols.app_menus.window_hosts {
            if host.window == window && host.resource.is_alive() && clients.contains(&host.client) {
                host.resource
                    .open_menu(top_item_id, serial, output_name.clone());
            }
        }
    }
}

fn send_host_snapshot(resource: &MeridianAppMenuWindowV1, revision: u32, bytes: &[u8]) {
    let (chunks, last) = wire_chunks(bytes);
    for chunk in chunks {
        resource.snapshot_chunk(chunk.to_vec());
    }
    resource.snapshot(revision, last.to_vec());
}

#[derive(Debug)]
struct ManagerGlobal;

impl Binds<MeridianAppMenuManagerV1> for ManagerGlobal {
    fn bind(
        &self,
        _state: &mut State,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<MeridianAppMenuManagerV1>,
        data_init: &mut DataInit<'_, State>,
    ) {
        data_init.init(resource, Manager);
    }

    fn can_view(&self, _client: &Client) -> bool {
        true
    }
}

#[derive(Debug)]
struct Manager;

impl Requests<MeridianAppMenuManagerV1> for Manager {
    fn request(
        &self,
        state: &mut State,
        _client: &Client,
        resource: &MeridianAppMenuManagerV1,
        request: meridian_app_menu_manager_v1::Request,
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        let meridian_app_menu_manager_v1::Request::GetMenu { id, toplevel } = request else {
            return;
        };
        let window_id = Toplevel::from_object(&toplevel)
            .and_then(|top| state.shell.window_by_surface(top.wl_surface()))
            .map(|win| win.id);
        let Some(window) = window_id else {
            data_init.init(id, MenuData);
            return;
        };
        if state
            .protocols
            .app_menus
            .menus
            .iter()
            .any(|entry| entry.window == window && entry.resource.is_alive())
        {
            data_init.init(id, MenuData);
            resource.post_error(
                meridian_app_menu_manager_v1::Error::MenuExists,
                "the toplevel already has an app menu",
            );
            return;
        }
        let menu = data_init.init(id, MenuData);
        let active = state.app_menu_active_for(window);
        menu.active(u32::from(active));
        state.protocols.app_menus.menus.push(AppMenuEntry {
            resource: menu,
            window,
            pending: Vec::new(),
            snapshot: None,
            generation: 0,
            told_active: Some(active),
        });
    }
}

#[derive(Debug)]
struct MenuData;

impl State {
    fn append_app_menu_chunk(&mut self, resource: &MeridianAppMenuV1, data: &[u8]) {
        let Some(entry) = self.protocols.app_menus.entry_mut(resource) else {
            return;
        };
        if entry
            .pending
            .len()
            .checked_add(data.len())
            .is_none_or(|total| total > MAX_SNAPSHOT_BYTES)
        {
            entry.pending.clear();
            resource.post_error(
                meridian_app_menu_v1::Error::InvalidSnapshot,
                "menu snapshot payload exceeds 256 KiB",
            );
            return;
        }
        entry.pending.extend_from_slice(data);
    }

    fn apply_app_menu_snapshot(
        &mut self,
        resource: &MeridianAppMenuV1,
        revision: u32,
        data: &[u8],
    ) {
        let Some(entry) = self.protocols.app_menus.entry_mut(resource) else {
            return;
        };
        let mut assembled = std::mem::take(&mut entry.pending);
        if assembled
            .len()
            .checked_add(data.len())
            .is_none_or(|total| total > MAX_SNAPSHOT_BYTES)
        {
            resource.post_error(
                meridian_app_menu_v1::Error::InvalidSnapshot,
                "menu snapshot payload exceeds 256 KiB",
            );
            return;
        }
        assembled.extend_from_slice(data);
        let window = entry.window;
        if assembled.is_empty() {
            entry.snapshot = None;
            entry.generation = entry.generation.wrapping_add(1);
        } else {
            let decoded = match decode(&assembled) {
                Ok(decoded) => decoded,
                Err(error) => {
                    resource.post_error(
                        meridian_app_menu_v1::Error::InvalidSnapshot,
                        error.to_string(),
                    );
                    return;
                }
            };
            entry.snapshot = Some(StoredSnapshot {
                revision,
                bytes: assembled,
                ids: decoded.collect_ids(),
            });
            entry.generation = entry.generation.wrapping_add(1);
        }
        self.broadcast_snapshot(window);
    }

    fn handle_app_menu_open(
        &mut self,
        resource: &MeridianAppMenuV1,
        top_item_id: u32,
        serial: u32,
    ) {
        let Some(window) = self
            .protocols
            .app_menus
            .menus
            .iter()
            .find(|entry| entry.resource == *resource)
            .map(|entry| entry.window)
        else {
            return;
        };
        self.forward_open_menu(window, top_item_id, serial);
    }
}

impl Requests<MeridianAppMenuV1> for MenuData {
    fn request(
        &self,
        state: &mut State,
        _client: &Client,
        resource: &MeridianAppMenuV1,
        request: meridian_app_menu_v1::Request,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        match request {
            meridian_app_menu_v1::Request::SnapshotChunk { data } => {
                state.append_app_menu_chunk(resource, &data);
            }
            meridian_app_menu_v1::Request::SetSnapshot { revision, data } => {
                state.apply_app_menu_snapshot(resource, revision, &data);
            }
            meridian_app_menu_v1::Request::OpenMenu {
                top_item_id,
                serial,
            } => {
                state.handle_app_menu_open(resource, top_item_id, serial);
            }
            _ => {}
        }
    }

    fn destroyed(&self, state: &mut State, _client: ClientId, resource: &MeridianAppMenuV1) {
        let Some(pos) = state
            .protocols
            .app_menus
            .menus
            .iter()
            .position(|entry| entry.resource == *resource)
        else {
            return;
        };
        let removed = state.protocols.app_menus.menus.remove(pos);
        if removed.snapshot.is_some() {
            let next_gen = removed.generation.wrapping_add(1);
            for host in &mut state.protocols.app_menus.window_hosts {
                if host.window == removed.window && host.resource.is_alive() {
                    host.told_generation = next_gen;
                    send_host_snapshot(&host.resource, 0, &[]);
                }
            }
        }
    }
}

#[derive(Debug)]
struct HostGlobal;

impl Binds<MeridianAppMenuHostV1> for HostGlobal {
    fn bind(
        &self,
        _state: &mut State,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<MeridianAppMenuHostV1>,
        data_init: &mut DataInit<'_, State>,
    ) {
        data_init.init(resource, Host);
    }

    fn can_view(&self, client: &Client) -> bool {
        unsandboxed(client)
    }
}

#[derive(Debug)]
struct Host;

impl Requests<MeridianAppMenuHostV1> for Host {
    fn request(
        &self,
        state: &mut State,
        client: &Client,
        _resource: &MeridianAppMenuHostV1,
        request: meridian_app_menu_host_v1::Request,
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        match request {
            meridian_app_menu_host_v1::Request::RegisterOutput { id, output } => {
                let host_output = data_init.init(id, OutputHostData);
                if !unsandboxed(client) {
                    return;
                }
                if let Some(resolved) = Output::from_resource(&output) {
                    state.protocols.app_menus.output_hosts.push(OutputHost {
                        resource: host_output,
                        output: resolved,
                        client: client.id(),
                    });
                    state.publish_app_menus();
                }
            }
            meridian_app_menu_host_v1::Request::GetWindowMenu { id, toplevel } => {
                if !unsandboxed(client) {
                    data_init.init(id, WindowHostData(None));
                    return;
                }
                let window = foreign_window_of(state, &toplevel);
                let host_window = data_init.init(id, WindowHostData(window));
                if let Some(window) = window {
                    let mut told_generation = 0;
                    if let Some(entry) = state.protocols.app_menus.by_window(window) {
                        told_generation = entry.generation;
                        if let Some(snap) = &entry.snapshot {
                            send_host_snapshot(&host_window, snap.revision, &snap.bytes);
                        }
                    }
                    state.protocols.app_menus.window_hosts.push(WindowHost {
                        resource: host_window,
                        window,
                        client: client.id(),
                        told_generation,
                    });
                }
            }
            _ => {}
        }
    }
}

#[derive(Debug)]
struct OutputHostData;

impl Requests<MeridianAppMenuOutputV1> for OutputHostData {
    fn request(
        &self,
        _state: &mut State,
        _client: &Client,
        _resource: &MeridianAppMenuOutputV1,
        _request: meridian_app_menu_output_v1::Request,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
    }

    fn destroyed(&self, state: &mut State, _client: ClientId, resource: &MeridianAppMenuOutputV1) {
        state
            .protocols
            .app_menus
            .output_hosts
            .retain(|host| host.resource != *resource);
        state.publish_app_menus();
    }
}

#[derive(Debug)]
struct WindowHostData(Option<WindowId>);

impl Requests<MeridianAppMenuWindowV1> for WindowHostData {
    fn request(
        &self,
        state: &mut State,
        client: &Client,
        _resource: &MeridianAppMenuWindowV1,
        request: meridian_app_menu_window_v1::Request,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        if !unsandboxed(client) || state.locked() {
            return;
        }
        let Some(window) = self.0 else {
            return;
        };
        if state.shell.window(window).is_none() {
            return;
        }
        let Some(entry) = state.protocols.app_menus.by_window(window) else {
            return;
        };
        match request {
            meridian_app_menu_window_v1::Request::AboutToShow { item_id, serial } => {
                if item_id != 0
                    && entry
                        .snapshot
                        .as_ref()
                        .is_some_and(|snap| snap.ids.submenus.contains(&item_id))
                {
                    entry.resource.about_to_show(item_id, serial);
                }
            }
            meridian_app_menu_window_v1::Request::Activate { item_id, serial } => {
                if item_id != 0
                    && entry
                        .snapshot
                        .as_ref()
                        .is_some_and(|snap| snap.ids.actions.contains(&item_id))
                {
                    entry.resource.activate(item_id, serial);
                }
            }
            meridian_app_menu_window_v1::Request::Opened { serial } => {
                entry.resource.opened(serial);
            }
            meridian_app_menu_window_v1::Request::Closed { serial } => {
                entry.resource.closed(serial);
            }
            _ => {}
        }
    }

    fn destroyed(&self, state: &mut State, _client: ClientId, resource: &MeridianAppMenuWindowV1) {
        state
            .protocols
            .app_menus
            .window_hosts
            .retain(|host| host.resource != *resource);
    }
}

#[cfg(test)]
mod tests;
