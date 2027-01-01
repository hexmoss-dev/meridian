//! Virtual EIS device creation, output and window region mapping, and layout
//! synchronization when outputs or shared windows change.

use std::collections::{HashMap, HashSet};

use reis::{
    eis::{self, device::DeviceType, keyboard::KeymapType},
    enumflags2::BitFlags,
    request::DeviceCapability,
};

use super::{ConnectionId, Device, Kind, Region, Session, SessionId, Shared, keymap};
use crate::{
    geometry::{Logical, Point, Rectangle},
    shell::output_area,
    state::State,
    window::WindowId,
};

impl State {
    pub(super) fn eis_bind(&mut self, session: SessionId, id: ConnectionId) {
        let Some(connected) = self.eis_connected_mut(session, id) else {
            return;
        };
        let mut old = std::mem::take(&mut connected.devices);
        let bound = connected.bound;
        for device in &mut old {
            self.eis_release(device);
            device.device.remove();
        }
        let Some(held) = self.protocols.eis.sessions.get(&session) else {
            return;
        };
        let windows: Vec<(String, String)> = held
            .targets
            .iter()
            .filter_map(|target| match &target.shared {
                Shared::Toplevel(identifier) => {
                    Some((identifier.clone(), target.mapping_id.clone()))
                }
                Shared::Output(_) => None,
            })
            .collect();
        let windows_only = !held.targets.is_empty() && windows.len() == held.targets.len();
        let mut kinds = Vec::new();
        if bound.contains(DeviceCapability::Pointer) {
            kinds.push((Kind::Relative, None));
        }
        // Positions on the screen, by pointer or by finger.
        if bound.intersects(DeviceCapability::PointerAbsolute | DeviceCapability::Touch) {
            if !windows_only {
                kinds.push((Kind::Outputs, None));
            }
            kinds.extend(
                windows
                    .into_iter()
                    .map(|window| (Kind::Window, Some(window))),
            );
        }
        if bound.contains(DeviceCapability::Keyboard) {
            kinds.push((Kind::Keyboard, None));
        }
        if bound.contains(DeviceCapability::Text) {
            kinds.push((Kind::Text, None));
        }
        let devices: Vec<Device> = kinds
            .into_iter()
            .filter_map(|(kind, window)| self.eis_device(session, id, kind, window))
            .collect();
        if let Some(connected) = self.eis_connected_mut(session, id) {
            connected.devices = devices;
            if let Some(connection) = &connected.connection {
                let _ = connection.flush();
            }
        }
    }

    fn eis_device(
        &self,
        session: SessionId,
        id: ConnectionId,
        kind: Kind,
        window: Option<(String, String)>,
    ) -> Option<Device> {
        let held = self.protocols.eis.sessions.get(&session)?;
        let connected = held.connections.iter().find(|held| held.id == id)?;
        let seat = connected.seat.as_ref()?;
        let bound = connected.bound;
        let pointer_extras = bound & (DeviceCapability::Button | DeviceCapability::Scroll);
        let absolute = if bound.contains(DeviceCapability::PointerAbsolute) {
            pointer_extras | DeviceCapability::PointerAbsolute
        } else {
            BitFlags::empty()
        } | (bound & DeviceCapability::Touch);
        let mut origin = Point::default();
        let mut size = (0, 0);
        let (name, capabilities, regions) = match kind {
            Kind::Relative => (
                "meridian pointer",
                pointer_extras | DeviceCapability::Pointer,
                Vec::new(),
            ),
            Kind::Outputs => {
                let (left_top, regions) = self.eis_output_regions(held)?;
                origin = left_top;
                ("meridian monitors", absolute, regions)
            }
            Kind::Window => {
                let (identifier, mapping) = window.as_ref()?;
                let window = self
                    .shell
                    .window(self.protocols.toplevels.window_by_identifier(identifier)?)
                    .filter(|window| window.mapped)?;
                let geometry = window.geometry().size;
                size = (geometry.w, geometry.h);
                let area = Rectangle::from_size((geometry.w.max(1), geometry.h.max(1)).into());
                let scale = self
                    .home_of(window)
                    .map_or(1.0, |output| output.current_scale());
                (
                    "meridian window",
                    absolute,
                    vec![Region {
                        area,
                        scale,
                        mapping: mapping.clone(),
                    }],
                )
            }
            Kind::Keyboard => (
                "meridian keyboard",
                DeviceCapability::Keyboard.into(),
                Vec::new(),
            ),
            Kind::Text => ("meridian text", DeviceCapability::Text.into(), Vec::new()),
        };
        let keymap = (kind == Kind::Keyboard).then(|| keymap(self)).flatten();
        let device = seat.add_device(Some(name), DeviceType::Virtual, capabilities, |device| {
            for Region {
                area,
                scale,
                mapping,
            } in &regions
            {
                // A mapping ID goes with the region that follows it.
                if !mapping.is_empty() {
                    device.device().region_mapping_id(mapping);
                }
                device.device().region(
                    area.loc.x.unsigned_abs(),
                    area.loc.y.unsigned_abs(),
                    area.size.w.unsigned_abs(),
                    area.size.h.unsigned_abs(),
                    *scale as f32,
                );
            }
            if let (Some(keyboard), Some(keymap)) = (device.interface::<eis::Keyboard>(), &keymap) {
                keyboard.keymap(KeymapType::Xkb, keymap.size(), keymap.fd());
            }
        });
        device.resumed();
        Some(Device {
            device,
            kind,
            window: window.map(|(identifier, _)| identifier),
            size,
            origin,
            regions,
            keys: HashSet::new(),
            keysyms: HashSet::new(),
            buttons: HashSet::new(),
            fingers: HashMap::new(),
            touched: false,
        })
    }

    fn eis_output_regions(&self, session: &Session) -> Option<(Point<i32, Logical>, Vec<Region>)> {
        let outputs: Vec<Region> = self
            .shell
            .outputs
            .iter()
            .filter_map(|output| {
                let shared = session
                    .targets
                    .iter()
                    .find(|target| target.shared == Shared::Output(output.name()));
                (session.targets.is_empty() || shared.is_some()).then(|| Region {
                    area: output_area(output),
                    scale: output.current_scale(),
                    mapping: shared
                        .map(|target| target.mapping_id.clone())
                        .unwrap_or_default(),
                })
            })
            .filter(|region| !region.area.is_empty())
            .collect();
        let left = outputs.iter().map(|region| region.area.loc.x).min()?;
        let top = outputs.iter().map(|region| region.area.loc.y).min()?;
        let origin = Point::from((left, top));
        let regions = outputs
            .into_iter()
            .map(|region| Region {
                area: Rectangle::new(region.area.loc - origin, region.area.size),
                ..region
            })
            .collect();
        Some((origin, regions))
    }

    pub(super) fn eis_window_accepts_point(&self, id: WindowId, at: Point<f64, Logical>) -> bool {
        if self.locked() || self.overview_active() || self.switcher_open() {
            return false;
        }
        let Some(window) = self.shell.window(id) else {
            return false;
        };
        if !self.shell.shows(window) {
            return false;
        }
        if self.shell.x11_menu_under(at).is_some()
            || self.snap_layouts_under(at)
            || self.layer_above_over_popups(at).is_some()
            || self.layer_above(at).is_some()
        {
            return false;
        }
        if let Some((popup_window, _)) = self.window_popup_under(at) {
            return popup_window == id;
        }
        self.window_under(at)
            .is_some_and(|(hit_id, _)| hit_id == id)
    }

    pub(super) fn eis_pointer_on_window(&self, device: &Device) -> bool {
        if device.kind != Kind::Window {
            return true;
        }
        let Some(id) = device
            .window
            .as_deref()
            .and_then(|identifier| self.protocols.toplevels.window_by_identifier(identifier))
        else {
            return false;
        };
        self.eis_window_accepts_point(id, self.shell.pointer)
    }

    pub(super) fn eis_to_layout(
        &self,
        session: SessionId,
        device: &Device,
        at: Point<f64, Logical>,
    ) -> Option<Point<f64, Logical>> {
        match device.kind {
            Kind::Outputs => {
                let at = at + device.origin.to_f64();
                let held = self.protocols.eis.sessions.get(&session)?;
                self.shell
                    .outputs
                    .iter()
                    .filter(|output| {
                        held.targets.is_empty()
                            || held
                                .targets
                                .iter()
                                .any(|target| target.shared == Shared::Output(output.name()))
                    })
                    .any(|output| output_area(output).to_f64().contains(at))
                    .then_some(at)
            }
            Kind::Window => {
                let id = self
                    .protocols
                    .toplevels
                    .window_by_identifier(device.window.as_deref()?)?;
                let window = self.shell.window(id)?;
                let size = window.geometry().size;
                // A capture of the window shows its surface, under the
                // titlebar.
                let inside = Point::from((
                    at.x.clamp(0.0, f64::from((size.w - 1).max(0))),
                    at.y.clamp(0.0, f64::from((size.h - 1).max(0))),
                ));
                let global = window.content_origin().to_f64() + inside;
                self.eis_window_accepts_point(id, global).then_some(global)
            }
            _ => None,
        }
    }

    pub(crate) fn eis_outputs_changed(&mut self) {
        let stale: Vec<(SessionId, ConnectionId)> = self
            .protocols
            .eis
            .sessions
            .iter()
            .flat_map(|(&session, held)| {
                let wanted = self.eis_output_regions(held);
                held.connections
                    .iter()
                    .filter(move |connected| {
                        let current = connected
                            .devices
                            .iter()
                            .find(|device| device.kind == Kind::Outputs);
                        match (current, &wanted) {
                            (Some(device), Some((origin, regions))) => {
                                device.origin != *origin
                                    || device.regions.len() != regions.len()
                                    || !device
                                        .regions
                                        .iter()
                                        .zip(regions)
                                        .all(|(left, right)| left.same_as(right))
                            }
                            (Some(_), None) => true,
                            (None, Some(_)) => {
                                connected.bound.contains(DeviceCapability::PointerAbsolute)
                                    || connected.bound.contains(DeviceCapability::Touch)
                            }
                            (None, None) => false,
                        }
                    })
                    .map(move |connected| (session, connected.id))
            })
            .collect();
        for (session, id) in stale {
            self.eis_bind(session, id);
        }
    }

    pub(crate) fn eis_windows_changed(&mut self) {
        let mut stale = Vec::new();
        for (&session, held) in &self.protocols.eis.sessions {
            for connected in &held.connections {
                let changed = connected.devices.iter().any(|device| {
                    if device.kind != Kind::Window {
                        return false;
                    }
                    let window = device
                        .window
                        .as_deref()
                        .and_then(|identifier| {
                            self.protocols.toplevels.window_by_identifier(identifier)
                        })
                        .and_then(|window| self.shell.window(window))
                        .filter(|window| window.mapped);
                    match window {
                        None => true,
                        Some(window) => {
                            device.holds_nothing() && {
                                let size = window.geometry().size;
                                let output_scale = self
                                    .home_of(window)
                                    .map_or(1.0, |output| output.current_scale());
                                (size.w, size.h) != device.size
                                    || device.regions.first().is_some_and(|region| {
                                        (region.scale - output_scale).abs() > 1e-6
                                    })
                            }
                        }
                    }
                });
                if changed {
                    stale.push((session, connected.id));
                }
            }
        }
        for (session, id) in stale {
            self.eis_bind(session, id);
        }
    }

    pub(crate) fn eis_keymap_changed(&mut self) {
        let targets: Vec<(SessionId, ConnectionId)> = self
            .protocols
            .eis
            .sessions
            .iter()
            .flat_map(|(&session, held)| {
                held.connections
                    .iter()
                    .filter(|connected| {
                        connected
                            .devices
                            .iter()
                            .any(|device| device.kind == Kind::Keyboard)
                    })
                    .map(move |connected| (session, connected.id))
            })
            .collect();
        for (session, id) in targets {
            let mut removed = Vec::new();
            if let Some(connected) = self.eis_connected_mut(session, id) {
                let mut kept = Vec::with_capacity(connected.devices.len());
                for device in std::mem::take(&mut connected.devices) {
                    if device.kind == Kind::Keyboard {
                        removed.push(device);
                    } else {
                        kept.push(device);
                    }
                }
                connected.devices = kept;
            }
            for mut device in removed {
                self.eis_release(&mut device);
                device.device.remove();
            }
            if let Some(keyboard) = self.eis_device(session, id, Kind::Keyboard, None)
                && let Some(connected) = self.eis_connected_mut(session, id)
            {
                connected.devices.push(keyboard);
                if let Some(connection) = &connected.connection {
                    let _ = connection.flush();
                }
            }
        }
    }
}
