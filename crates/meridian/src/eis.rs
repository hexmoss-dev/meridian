//! Input emulation for the clients the remote desktop portal lets in. The
//! `meridian_eis_v1` global hands out EIS connections from sessions, so what a
//! connection may do is what its session was granted, and it all ends with
//! the session.

mod devices;
mod input;

use std::{
    collections::{HashMap, HashSet},
    os::{fd::AsFd, unix::net::UnixStream},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use calloop::{PostAction, RegistrationToken};
use reis::{
    calloop::{EisRequestSource, EisRequestSourceEvent},
    eis,
    enumflags2::BitFlags,
    request::{Connection, Device as EisDevice, DeviceCapability, EisRequest, Seat},
};
use wayland_server::{Client, DataInit, DisplayHandle, New, WEnum};

use crate::{
    dispatch::{Binds, Requests},
    geometry::{Logical, Point, Rectangle},
    protocols::eis::{
        meridian_eis_session_v1::{self, MeridianEisSessionV1},
        meridian_eis_v1::{self, Capability, MeridianEisV1},
    },
    seat::keyboard::KeymapFile,
    security::unsandboxed,
    state::State,
};

const VERSION: u32 = 1;
// 64 covers concurrent remote desktop sessions while bounding output and window layout scans.
const MAX_SESSIONS: usize = 64;
// 64 covers multi-monitor setups and shared windows per session while bounding virtual devices.
const MAX_TARGETS: usize = 64;
// 256 bytes covers connector names, foreign toplevel identifiers, and mapping IDs.
const MAX_TARGET_BYTES: usize = 256;
// 8 covers concurrent EIS sender connections per session while bounding socket FDs.
const MAX_CONNECTIONS_PER_SESSION: usize = 8;
// 64 bounds total EIS sender socket FDs and calloop sources across all sessions.
const MAX_CONNECTIONS: usize = 64;

#[derive(Debug, Default)]
pub struct Eis {
    sessions: HashMap<SessionId, Session>,
    next: u64,
    next_finger: u32,
}

impl Eis {
    pub fn new(display: &DisplayHandle) -> Self {
        display.create_global::<State, MeridianEisV1, _>(VERSION, ManagerGlobal);
        Self {
            next_finger: 0x1_0000,
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct SessionId(u64);

#[derive(Debug, Clone, Copy)]
struct SessionSlot(Option<SessionId>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ConnectionId(u64);

#[derive(Debug)]
struct Session {
    capabilities: Capability,
    targets: Vec<Target>,
    targets_overflowed: bool,
    connections: Vec<Connected>,
}

#[derive(Debug)]
struct Target {
    shared: Shared,
    mapping_id: String,
}

#[derive(Debug, PartialEq, Eq)]
enum Shared {
    Output(String),
    Toplevel(String),
}

#[derive(Debug)]
struct Connected {
    id: ConnectionId,
    token: RegistrationToken,
    alive: Arc<AtomicBool>,
    connection: Option<Connection>,
    seat: Option<Seat>,
    bound: BitFlags<DeviceCapability>,
    devices: Vec<Device>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Relative,
    Outputs,
    Window,
    Keyboard,
    Text,
}

#[derive(Debug)]
struct Region {
    area: Rectangle<i32, Logical>,
    scale: f64,
    mapping: String,
}

impl Region {
    fn same_as(&self, other: &Self) -> bool {
        self.area == other.area
            && self.scale.to_bits() == other.scale.to_bits()
            && self.mapping == other.mapping
    }
}

#[derive(Debug)]
struct Device {
    device: EisDevice,
    kind: Kind,
    window: Option<String>,
    size: (i32, i32),
    origin: Point<i32, Logical>,
    regions: Vec<Region>,
    keys: HashSet<u32>,
    keysyms: HashSet<u32>,
    buttons: HashSet<u32>,
    fingers: HashMap<u32, u32>,
    /// A finger changed since the last frame.
    touched: bool,
}

impl Device {
    fn holds_nothing(&self) -> bool {
        self.keys.is_empty()
            && self.keysyms.is_empty()
            && self.buttons.is_empty()
            && self.fingers.is_empty()
    }
}

#[derive(Debug)]
struct ManagerGlobal;

impl Binds<MeridianEisV1> for ManagerGlobal {
    fn bind(
        &self,
        _state: &mut State,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<MeridianEisV1>,
        data_init: &mut DataInit<'_, State>,
    ) {
        data_init.init(resource, Manager);
    }

    fn can_view(&self, client: &Client) -> bool {
        unsandboxed(client)
    }
}

#[derive(Debug)]
struct Manager;

impl Requests<MeridianEisV1> for Manager {
    fn request(
        &self,
        state: &mut State,
        _client: &Client,
        _resource: &MeridianEisV1,
        request: meridian_eis_v1::Request,
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        if let meridian_eis_v1::Request::CreateSession { id, capabilities } = request {
            if state.protocols.eis.sessions.len() >= MAX_SESSIONS {
                tracing::warn!(limit = MAX_SESSIONS, "EIS session limit reached");
                data_init.init(id, SessionSlot(None));
                return;
            }
            let capabilities = match capabilities {
                WEnum::Value(capabilities) => capabilities,
                WEnum::Unknown(bits) => Capability::from_bits_truncate(bits),
            };
            state.protocols.eis.next += 1;
            let session = SessionId(state.protocols.eis.next);
            data_init.init(id, SessionSlot(Some(session)));
            state.protocols.eis.sessions.insert(
                session,
                Session {
                    capabilities,
                    targets: Vec::new(),
                    targets_overflowed: false,
                    connections: Vec::new(),
                },
            );
            // From the start, not from the first device: a client only
            // gets touch once it has seen the seat offer it, and the first
            // finger would come before that.
            if capabilities.contains(Capability::Pointer) {
                state.add_pointer();
            }
            if capabilities.contains(Capability::Touchscreen) {
                state.add_touchscreen();
            }
        }
    }
}

fn add_target(session: &mut Session, shared: Shared, mapping_id: String) {
    let target_len = match &shared {
        Shared::Output(name) | Shared::Toplevel(name) => name.len(),
    };
    if target_len > MAX_TARGET_BYTES || mapping_id.len() > MAX_TARGET_BYTES {
        tracing::warn!(
            limit = MAX_TARGET_BYTES,
            "EIS target string length limit exceeded"
        );
        return;
    }
    if session.targets.len() >= MAX_TARGETS {
        if !session.targets_overflowed {
            session.targets_overflowed = true;
            tracing::warn!(limit = MAX_TARGETS, "EIS target limit reached");
        }
        return;
    }
    session.targets.push(Target { shared, mapping_id });
}

impl Requests<MeridianEisSessionV1> for SessionSlot {
    fn request(
        &self,
        state: &mut State,
        _client: &Client,
        resource: &MeridianEisSessionV1,
        request: meridian_eis_session_v1::Request,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        if matches!(request, meridian_eis_session_v1::Request::Connect) {
            state.eis_connect(self.0, resource);
            return;
        }
        let Some(session) = self
            .0
            .and_then(|id| state.protocols.eis.sessions.get_mut(&id))
        else {
            return;
        };
        match request {
            meridian_eis_session_v1::Request::AddOutput { name, mapping_id } => {
                add_target(session, Shared::Output(name), mapping_id);
            }
            meridian_eis_session_v1::Request::AddToplevel {
                identifier,
                mapping_id,
            } => {
                add_target(session, Shared::Toplevel(identifier), mapping_id);
            }
            _ => {}
        }
    }

    fn destroyed(
        &self,
        state: &mut State,
        _client: wayland_server::backend::ClientId,
        _resource: &MeridianEisSessionV1,
    ) {
        if let Some(id) = self.0
            && let Some(session) = state.protocols.eis.sessions.remove(&id)
        {
            for connected in session.connections {
                state.eis_drop(connected);
            }
            if session.capabilities.contains(Capability::Pointer) {
                state.remove_pointer();
            }
            if session.capabilities.contains(Capability::Touchscreen) {
                state.remove_touchscreen();
            }
        }
    }
}

/// The keymap keys are pressed through, so a client can tell which keys
/// make the symbols it wants.
pub(crate) fn keymap(state: &State) -> Option<KeymapFile> {
    KeymapFile::new(state.seat.keyboard.keymap())
        .inspect_err(|error| tracing::warn!("no keymap for remote control: {error}"))
        .ok()
}

pub(crate) struct OpenedConnection {
    pub(crate) token: RegistrationToken,
    pub(crate) alive: Arc<AtomicBool>,
    pub(crate) peer: UnixStream,
}

struct AliveGuard(Arc<AtomicBool>);

impl Drop for AliveGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Relaxed);
    }
}

pub(crate) fn open_connection(
    loop_handle: &calloop::LoopHandle<'static, State>,
    mut on_event: impl FnMut(
        Result<EisRequestSourceEvent, reis::Error>,
        &mut Connection,
        &mut State,
    ) -> PostAction
    + 'static,
) -> Option<OpenedConnection> {
    let (ours, peer) = UnixStream::pair().ok()?;
    let context = eis::Context::new(ours).ok()?;
    let alive = Arc::new(AtomicBool::new(true));
    let guard = AliveGuard(Arc::clone(&alive));
    // reis drops pre-handshake EOF sources without calling the callback;
    // dropping this guard marks the slot dead for pruning.
    let token = loop_handle
        .insert_source(
            EisRequestSource::new(context, 1),
            move |event, connection, state| {
                let _keep_alive = &guard;
                Ok(on_event(event, connection, state))
            },
        )
        .ok()?;
    Some(OpenedConnection { token, alive, peer })
}

impl State {
    fn prune_dead_eis_connections(&mut self) {
        let mut dead = Vec::new();
        for held in self.protocols.eis.sessions.values_mut() {
            let mut index = 0;
            while index < held.connections.len() {
                if held.connections[index].alive.load(Ordering::Relaxed) {
                    index += 1;
                } else {
                    dead.push(held.connections.swap_remove(index));
                }
            }
        }
        for mut connected in dead {
            self.eis_release_devices(&mut connected);
        }
    }

    fn eis_connect(&mut self, session: Option<SessionId>, resource: &MeridianEisSessionV1) {
        self.prune_dead_eis_connections();
        let Some(session) = session else {
            resource.failed();
            return;
        };
        let total_connections: usize = self
            .protocols
            .eis
            .sessions
            .values()
            .map(|held| held.connections.len())
            .sum();
        let Some(held) = self.protocols.eis.sessions.get(&session) else {
            resource.failed();
            return;
        };
        if held.connections.len() >= MAX_CONNECTIONS_PER_SESSION
            || total_connections >= MAX_CONNECTIONS
        {
            tracing::warn!(
                per_session = MAX_CONNECTIONS_PER_SESSION,
                total = MAX_CONNECTIONS,
                "EIS connection limit reached"
            );
            resource.failed();
            return;
        }
        self.protocols.eis.next += 1;
        let id = ConnectionId(self.protocols.eis.next);
        let Some(opened) = open_connection(&self.loop_handle, move |event, connection, state| {
            state.eis_event(session, id, connection, event)
        }) else {
            resource.failed();
            return;
        };
        if let Some(held) = self.protocols.eis.sessions.get_mut(&session) {
            held.connections.push(Connected {
                id,
                token: opened.token,
                alive: opened.alive,
                connection: None,
                seat: None,
                bound: BitFlags::empty(),
                devices: Vec::new(),
            });
        }
        resource.connection(opened.peer.as_fd());
    }

    fn eis_event(
        &mut self,
        session: SessionId,
        id: ConnectionId,
        connection: &mut Connection,
        event: Result<EisRequestSourceEvent, reis::Error>,
    ) -> PostAction {
        let keep = match event {
            Ok(EisRequestSourceEvent::Connected) => self.eis_connected(session, id, connection),
            Ok(EisRequestSourceEvent::Request(EisRequest::Disconnect)) => false,
            Ok(EisRequestSourceEvent::Request(request)) => {
                self.eis_request(session, id, request);
                true
            }
            Err(error) => {
                tracing::debug!("an EIS client was dropped: {error}");
                false
            }
        };
        if keep {
            let _ = connection.flush();
            return PostAction::Continue;
        }
        if let Some(held) = self.protocols.eis.sessions.get_mut(&session)
            && let Some(index) = held.connections.iter().position(|held| held.id == id)
        {
            let mut connected = held.connections.remove(index);
            self.eis_release_devices(&mut connected);
        }
        PostAction::Remove
    }

    fn eis_connected(
        &mut self,
        session: SessionId,
        id: ConnectionId,
        connection: &Connection,
    ) -> bool {
        if connection.context_type() != eis::handshake::ContextType::Sender {
            connection.disconnected(
                eis::connection::DisconnectReason::Mode,
                Some("only senders are let in"),
            );
            return false;
        }
        let Some(held) = self.protocols.eis.sessions.get_mut(&session) else {
            return false;
        };
        let mut offered = BitFlags::empty();
        if held.capabilities.contains(Capability::Pointer) {
            offered |= DeviceCapability::Pointer
                | DeviceCapability::PointerAbsolute
                | DeviceCapability::Button
                | DeviceCapability::Scroll;
        }
        if held.capabilities.contains(Capability::Keyboard) {
            offered |= DeviceCapability::Keyboard | DeviceCapability::Text;
        }
        if held.capabilities.contains(Capability::Touchscreen) {
            offered |= DeviceCapability::Touch;
        }
        let Some(connected) = held.connections.iter_mut().find(|held| held.id == id) else {
            return false;
        };
        connected.seat = Some(connection.add_seat(Some("default"), offered));
        connected.connection = Some(connection.clone());
        true
    }

    fn eis_request(&mut self, session: SessionId, id: ConnectionId, request: EisRequest) {
        if let EisRequest::Bind(bind) = request {
            if let Some(connected) = self.eis_connected_mut(session, id) {
                connected.bound = bind.capabilities;
            }
            self.eis_bind(session, id);
            return;
        }
        let Some(device) = request.device().cloned() else {
            return;
        };
        let Some(connected) = self.eis_connected_mut(session, id) else {
            return;
        };
        let Some(index) = connected
            .devices
            .iter()
            .position(|held| held.device == device)
        else {
            return;
        };
        // Out of its connection while its input is handled, which may
        // reach back into the sessions.
        let mut held = connected.devices.remove(index);
        let was_holding = !held.holds_nothing();
        let is_window = held.kind == Kind::Window;
        match request {
            EisRequest::DeviceClosed(_) => {
                self.eis_release(&mut held);
                held.device.remove();
                return;
            }
            EisRequest::DeviceStopEmulating(_) => self.eis_release(&mut held),
            request => self.eis_input(session, &mut held, request),
        }
        let released_all = was_holding && held.holds_nothing();
        if let Some(connected) = self.eis_connected_mut(session, id) {
            connected
                .devices
                .insert(index.min(connected.devices.len()), held);
        }
        if is_window && released_all {
            self.eis_windows_changed();
        }
    }

    fn eis_connected_mut(
        &mut self,
        session: SessionId,
        id: ConnectionId,
    ) -> Option<&mut Connected> {
        self.protocols
            .eis
            .sessions
            .get_mut(&session)?
            .connections
            .iter_mut()
            .find(|held| held.id == id)
    }

    fn eis_drop(&mut self, mut connected: Connected) {
        self.eis_release_devices(&mut connected);
        if let Some(connection) = &connected.connection {
            connection.disconnected(eis::connection::DisconnectReason::Disconnected, None);
            let _ = connection.flush();
        }
        if connected.alive.load(Ordering::Relaxed) {
            self.loop_handle.remove(connected.token);
        }
    }
}

#[cfg(test)]
mod tests;
