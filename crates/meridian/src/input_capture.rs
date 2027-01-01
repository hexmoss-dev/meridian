//! meridian-input-capture-v1: the keyboard and pointer taken from the
//! session for the input capture portal, once the pointer crosses a barrier
//! at the edge of the layout, and sent to its app over EIS until it gives
//! them back, as an app sharing them with another computer does.

use std::{
    collections::{HashMap, HashSet},
    os::fd::AsFd,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use calloop::{PostAction, RegistrationToken};
use reis::{
    calloop::EisRequestSourceEvent,
    eis::{self, device::DeviceType, keyboard::KeymapType},
    enumflags2::BitFlags,
    request::{Connection, Device, DeviceCapability, EisRequest, Seat},
};
use wayland_server::{Client, DataInit, DisplayHandle, New, Resource, WEnum, backend::ClientId};

use crate::{
    dispatch::{Binds, Requests},
    eis::{keymap, open_connection},
    geometry::{Logical, Point, Rectangle},
    protocols::input_capture::{
        meridian_input_capture_session_v1::{self, MeridianInputCaptureSessionV1},
        meridian_input_capture_v1::{self, Capability, MeridianInputCaptureV1},
    },
    seat::events::{AxisFrame, InputTime},
    security::unsandboxed,
    shell::output_area,
    state::State,
};

const VERSION: u32 = 2;
// 64 matches the portal session limit and bounds barrier scans on every pointer move.
const MAX_SESSIONS: usize = 64;
// 64 matches the portal barrier limit and bounds pending barrier queues per session.
const MAX_BARRIERS: usize = 64;
// 8 covers concurrent EIS receiver connections per session while bounding socket FDs.
const MAX_RECEIVERS_PER_SESSION: usize = 8;
// 64 bounds total EIS receiver socket FDs and calloop sources across all sessions.
const MAX_RECEIVERS: usize = 64;

#[derive(Debug, Default)]
pub struct InputCapture {
    sessions: HashMap<SessionId, Session>,
    next: u64,
    last_activation: u32,
    active: Option<(SessionId, u32)>,
    keys: HashSet<u32>,
    buttons: HashSet<u32>,
}

impl InputCapture {
    pub fn new(display: &DisplayHandle) -> Self {
        display.create_global::<State, MeridianInputCaptureV1, _>(VERSION, ManagerGlobal);
        Self::default()
    }

    /// Whether the input is taken for a session.
    pub fn taken(&self) -> bool {
        self.active.is_some()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct SessionId(u64);

#[derive(Debug, Clone, Copy)]
struct SessionSlot(Option<SessionId>);

#[derive(Debug)]
struct Session {
    resource: MeridianInputCaptureSessionV1,
    capabilities: Capability,
    /// Given since the barriers were last committed.
    pending: Vec<Asked>,
    pending_overflowed: bool,
    barriers: Vec<Barrier>,
    enabled: bool,
    receivers: Vec<Receiver>,
}

type Asked = (u32, Point<i32, Logical>, Point<i32, Logical>);

#[derive(Debug, Clone, Copy)]
struct Barrier {
    id: u32,
    at: i32,
    span: (i32, i32),
    vertical: bool,
}

impl Barrier {
    fn crossed(&self, from: Point<f64, Logical>, to: Point<f64, Logical>) -> bool {
        let along_across = |point: Point<f64, Logical>| {
            if self.vertical {
                (point.y, point.x)
            } else {
                (point.x, point.y)
            }
        };
        let ((from_along, from_across), (to_along, to_across)) =
            (along_across(from), along_across(to));
        let line = f64::from(self.at);
        if (from_across < line) == (to_across < line) {
            return false;
        }
        let share = (line - from_across) / (to_across - from_across);
        let met = from_along + (to_along - from_along) * share;
        met >= f64::from(self.span.0) && met < f64::from(self.span.1) + 1.0
    }
}

fn barrier(
    id: u32,
    a: Point<i32, Logical>,
    b: Point<i32, Logical>,
    outputs: &[Rectangle<i32, Logical>],
) -> Option<Barrier> {
    let free =
        |strip: Rectangle<i32, Logical>| !outputs.iter().any(|output| output.overlaps(strip));
    let on_edge = |vertical: bool| {
        let (at, span) = if vertical {
            (a.x, (a.y.min(b.y), a.y.max(b.y)))
        } else {
            (a.y, (a.x.min(b.x), a.x.max(b.x)))
        };
        let length = i32::try_from(i64::from(span.1) - i64::from(span.0) + 1).ok()?;
        span.0.checked_add(length)?;
        let strip = |at: i32| {
            if vertical {
                Rectangle::new((at, span.0).into(), (1, length).into())
            } else {
                Rectangle::new((span.0, at).into(), (length, 1).into())
            }
        };
        let fits = outputs.iter().any(|output| {
            let (start, size, from, extent) = if vertical {
                (output.loc.x, output.size.w, output.loc.y, output.size.h)
            } else {
                (output.loc.y, output.size.h, output.loc.x, output.size.w)
            };
            let within = i64::from(span.0) >= i64::from(from)
                && i64::from(span.1) < i64::from(from) + i64::from(extent);
            if !within {
                return false;
            }
            let outside = if at == start {
                at.checked_sub(1).map(strip)
            } else if i64::from(at) == i64::from(start) + i64::from(size) {
                at.checked_add(1).map(|_| strip(at))
            } else {
                None
            };
            outside.is_some_and(free)
        });
        fits.then_some(Barrier {
            id,
            at,
            span,
            vertical,
        })
    };
    let vertical = (a.x == b.x).then(|| on_edge(true)).flatten();
    vertical.or_else(|| (a.y == b.y).then(|| on_edge(false)).flatten())
}

#[derive(Debug)]
struct Receiver {
    id: u64,
    token: RegistrationToken,
    alive: Arc<AtomicBool>,
    connection: Option<Connection>,
    seat: Option<Seat>,
    devices: Vec<Device>,
}

impl State {
    pub(crate) fn cross_barriers(
        &mut self,
        from: Point<f64, Logical>,
        to: Point<f64, Logical>,
    ) -> bool {
        if self.protocols.input_capture.taken()
            || self.locked()
            || self.seat.pointer.is_grabbed()
            || !self.seat.pointer.pressed().is_empty()
            || self.pointer.pressed_button.is_some()
            || self.overview_pressed()
        {
            return false;
        }
        let crossed = self
            .protocols
            .input_capture
            .sessions
            .iter()
            .filter(|(_, session)| session.enabled)
            .find_map(|(id, session)| {
                let barrier = session
                    .barriers
                    .iter()
                    .find(|barrier| barrier.crossed(from, to))?;
                Some((*id, barrier.id))
            });
        let Some((session, barrier)) = crossed else {
            return false;
        };
        let capture = &mut self.protocols.input_capture;
        capture.last_activation = capture.last_activation.wrapping_add(1).max(1);
        let activation = capture.last_activation;
        capture.active = Some((session, activation));
        let at = self.shell.pointer;
        let modifiers = self.capture_modifier_state();
        if let Some(session) = self.protocols.input_capture.sessions.get(&session) {
            for receiver in &session.receivers {
                for device in &receiver.devices {
                    device.start_emulating(activation);
                }
                send_receiver_modifiers(receiver, modifiers);
                flush(receiver);
            }
            session.resource.activated(activation, barrier, at.x, at.y);
        }
        self.shell.cursor.set_away(true);
        self.repoint(InputTime::now());
        self.queue_frame();
        true
    }

    pub(crate) fn give_input_back(&mut self, at: Option<Point<f64, Logical>>) {
        let Some((session, activation)) = self.protocols.input_capture.active.take() else {
            return;
        };
        let keys = std::mem::take(&mut self.protocols.input_capture.keys);
        let buttons = std::mem::take(&mut self.protocols.input_capture.buttons);
        let now = InputTime::now().micros();
        if let Some(session) = self.protocols.input_capture.sessions.get(&session) {
            for receiver in &session.receivers {
                for device in &receiver.devices {
                    let mut sent = false;
                    if let Some(keyboard) = device.interface::<eis::Keyboard>() {
                        for &key in &keys {
                            keyboard.key(key, eis::keyboard::KeyState::Released);
                            sent = true;
                        }
                    }
                    if let Some(button) = device.interface::<eis::Button>() {
                        for &pressed in &buttons {
                            button.button(pressed, eis::button::ButtonState::Released);
                            sent = true;
                        }
                    }
                    if sent {
                        device.frame(now);
                    }
                    device.stop_emulating();
                }
                flush(receiver);
            }
        }
        if let Some(at) = at {
            self.shell.pointer = self.clamp_to_layout(at);
        }
        let pointer = self.shell.pointer;
        if let Some(session) = self.protocols.input_capture.sessions.get(&session) {
            session
                .resource
                .deactivated(activation, pointer.x, pointer.y);
        }
        self.shell.cursor.set_away(false);
        self.repoint(InputTime::now());
        self.queue_frame();
    }

    pub(crate) fn input_capture_outputs_changed(&mut self) {
        self.give_input_back(None);
        for session in self.protocols.input_capture.sessions.values_mut() {
            session.barriers.clear();
            if session.resource.version() >= 2 {
                session.resource.zones_changed();
            }
            if std::mem::take(&mut session.enabled) {
                session.resource.disabled();
            }
        }
    }

    fn capture_modifier_state(&self) -> (u32, u32, u32, u32) {
        let serialized = self.seat.keyboard.modifier_state().serialized;
        (
            serialized.depressed,
            serialized.latched,
            serialized.locked,
            serialized.layout,
        )
    }

    pub(crate) fn input_capture_send_modifiers(&self) {
        let Some((session, _)) = self.protocols.input_capture.active else {
            return;
        };
        let modifiers = self.capture_modifier_state();
        if let Some(session) = self.protocols.input_capture.sessions.get(&session) {
            for receiver in &session.receivers {
                send_receiver_modifiers(receiver, modifiers);
                flush(receiver);
            }
        }
    }

    pub(crate) fn input_capture_keymap_changed(&mut self) {
        let keymap = keymap(self);
        let active = self.protocols.input_capture.active;
        let modifiers = self.capture_modifier_state();
        for (&session_id, session) in &mut self.protocols.input_capture.sessions {
            let activation = active
                .filter(|(active_id, _)| *active_id == session_id)
                .map(|(_, activation)| activation);
            for receiver in &mut session.receivers {
                let mut had_keyboard = false;
                receiver.devices.retain(|device| {
                    if device.interface::<eis::Keyboard>().is_some() {
                        device.remove();
                        had_keyboard = true;
                        false
                    } else {
                        true
                    }
                });
                if !had_keyboard {
                    continue;
                }
                if let Some(seat) = &receiver.seat {
                    let device = seat.add_device(
                        Some("meridian keyboard"),
                        DeviceType::Virtual,
                        DeviceCapability::Keyboard.into(),
                        |device| {
                            if let (Some(keyboard), Some(keymap)) =
                                (device.interface::<eis::Keyboard>(), &keymap)
                            {
                                keyboard.keymap(KeymapType::Xkb, keymap.size(), keymap.fd());
                            }
                        },
                    );
                    device.resumed();
                    if let Some(activation) = activation {
                        device.start_emulating(activation);
                    }
                    receiver.devices.push(device);
                    if activation.is_some() {
                        send_receiver_modifiers(receiver, modifiers);
                    }
                }
                flush(receiver);
            }
        }
    }

    pub(crate) fn capture_motion(&mut self, delta: Point<f64, Logical>, time: InputTime) -> bool {
        self.send_captured(time, |device| {
            let pointer = device.interface::<eis::Pointer>()?;
            pointer.motion_relative(delta.x as f32, delta.y as f32);
            Some(())
        })
    }

    pub(crate) fn capture_button(&mut self, button: u32, pressed: bool, time: InputTime) -> bool {
        let capture = &mut self.protocols.input_capture;
        let ours = if pressed {
            capture.taken() && capture.buttons.insert(button)
        } else {
            capture.buttons.remove(&button)
        };
        if !ours {
            return pressed && capture.taken();
        }
        let state = if pressed {
            eis::button::ButtonState::Press
        } else {
            eis::button::ButtonState::Released
        };
        self.send_captured(time, |device| {
            device.interface::<eis::Button>()?.button(button, state);
            Some(())
        })
    }

    pub(crate) fn capture_scroll(&mut self, frame: &AxisFrame) -> bool {
        let frame = *frame;
        self.send_captured(frame.time, |device| {
            let scroll = device.interface::<eis::Scroll>()?;
            match frame.v120 {
                Some((x, y)) => scroll.scroll_discrete(x, y),
                None if frame.axis != (0.0, 0.0) => {
                    scroll.scroll(frame.axis.0 as f32, frame.axis.1 as f32);
                }
                None => {}
            }
            if frame.stop.0 || frame.stop.1 {
                scroll.scroll_stop(u32::from(frame.stop.0), u32::from(frame.stop.1), 0);
            }
            Some(())
        })
    }

    pub(crate) fn capture_key(&mut self, key: u32, pressed: bool, time: InputTime) {
        let capture = &mut self.protocols.input_capture;
        let ours = if pressed {
            capture.taken() && capture.keys.insert(key)
        } else {
            capture.keys.remove(&key)
        };
        if !ours {
            return;
        }
        let state = if pressed {
            eis::keyboard::KeyState::Press
        } else {
            eis::keyboard::KeyState::Released
        };
        self.send_captured(time, |device| {
            device.interface::<eis::Keyboard>()?.key(key, state);
            Some(())
        });
    }

    fn send_captured(&self, time: InputTime, send: impl Fn(&Device) -> Option<()>) -> bool {
        let Some((session, _)) = self.protocols.input_capture.active else {
            return false;
        };
        if let Some(session) = self.protocols.input_capture.sessions.get(&session) {
            for receiver in &session.receivers {
                for device in &receiver.devices {
                    if send(device).is_some() {
                        device.frame(time.micros());
                    }
                }
                flush(receiver);
            }
        }
        true
    }

    fn queue_barrier(
        &mut self,
        session: Option<SessionId>,
        resource: &MeridianInputCaptureSessionV1,
        asked: Asked,
    ) {
        let Some(session) =
            session.and_then(|id| self.protocols.input_capture.sessions.get_mut(&id))
        else {
            resource.barrier_refused(asked.0);
            return;
        };
        if session.pending.len() >= MAX_BARRIERS {
            if !session.pending_overflowed {
                session.pending_overflowed = true;
                tracing::warn!(
                    limit = MAX_BARRIERS,
                    "input capture pending barrier limit reached"
                );
            }
            resource.barrier_refused(asked.0);
            return;
        }
        session.pending.push(asked);
    }

    fn commit_barriers(&mut self, id: SessionId) {
        if self
            .protocols
            .input_capture
            .active
            .is_some_and(|(active, _)| active == id)
        {
            self.give_input_back(None);
        }
        let outputs: Vec<Rectangle<i32, Logical>> =
            self.shell.outputs.iter().map(output_area).collect();
        let Some(session) = self.protocols.input_capture.sessions.get_mut(&id) else {
            return;
        };
        session.enabled = false;
        session.barriers.clear();
        session.pending_overflowed = false;
        for (barrier_id, a, b) in std::mem::take(&mut session.pending) {
            match barrier(barrier_id, a, b, &outputs) {
                Some(barrier) => session.barriers.push(barrier),
                None => session.resource.barrier_refused(barrier_id),
            }
        }
        session.resource.barriers_done();
    }

    fn disable_capture(&mut self, id: SessionId) {
        if self
            .protocols
            .input_capture
            .active
            .is_some_and(|(active, _)| active == id)
        {
            self.give_input_back(None);
        }
        if let Some(session) = self.protocols.input_capture.sessions.get_mut(&id) {
            session.enabled = false;
        }
    }

    fn release_capture(&mut self, id: SessionId, activation: u32, at: Option<Point<f64, Logical>>) {
        if self.protocols.input_capture.active == Some((id, activation)) {
            self.give_input_back(at);
        }
    }

    fn prune_dead_receivers(&mut self) {
        for held in self.protocols.input_capture.sessions.values_mut() {
            held.receivers
                .retain(|receiver| receiver.alive.load(Ordering::Relaxed));
        }
    }

    fn capture_connect(
        &mut self,
        session: Option<SessionId>,
        resource: &MeridianInputCaptureSessionV1,
    ) {
        self.prune_dead_receivers();
        let Some(session) = session else {
            resource.failed();
            return;
        };
        let total_receivers: usize = self
            .protocols
            .input_capture
            .sessions
            .values()
            .map(|held| held.receivers.len())
            .sum();
        let Some(held) = self.protocols.input_capture.sessions.get(&session) else {
            resource.failed();
            return;
        };
        if held.receivers.len() >= MAX_RECEIVERS_PER_SESSION || total_receivers >= MAX_RECEIVERS {
            tracing::warn!(
                per_session = MAX_RECEIVERS_PER_SESSION,
                total = MAX_RECEIVERS,
                "input capture receiver limit reached"
            );
            resource.failed();
            return;
        }
        self.protocols.input_capture.next += 1;
        let id = self.protocols.input_capture.next;
        let Some(opened) = open_connection(&self.loop_handle, move |event, connection, state| {
            state.receiver_event(session, id, connection, event)
        }) else {
            resource.failed();
            return;
        };
        if let Some(held) = self.protocols.input_capture.sessions.get_mut(&session) {
            held.receivers.push(Receiver {
                id,
                token: opened.token,
                alive: opened.alive,
                connection: None,
                seat: None,
                devices: Vec::new(),
            });
        }
        resource.connection(opened.peer.as_fd());
    }

    fn receiver_event(
        &mut self,
        session: SessionId,
        id: u64,
        connection: &mut Connection,
        event: Result<EisRequestSourceEvent, reis::Error>,
    ) -> PostAction {
        let keep = match event {
            Ok(EisRequestSourceEvent::Connected) => {
                self.receiver_connected(session, id, connection)
            }
            Ok(EisRequestSourceEvent::Request(EisRequest::Disconnect)) => false,
            Ok(EisRequestSourceEvent::Request(EisRequest::Bind(bind))) => {
                self.receiver_bound(session, id, bind.capabilities);
                true
            }
            Ok(EisRequestSourceEvent::Request(_)) => true,
            Err(error) => {
                tracing::debug!("an input capture client was dropped: {error}");
                false
            }
        };
        if keep {
            let _ = connection.flush();
            return PostAction::Continue;
        }
        let empty = self
            .protocols
            .input_capture
            .sessions
            .get_mut(&session)
            .is_some_and(|held| {
                held.receivers
                    .retain(|receiver| receiver.id != id && receiver.alive.load(Ordering::Relaxed));
                held.receivers.is_empty()
            });
        if empty
            && self
                .protocols
                .input_capture
                .active
                .is_some_and(|(active, _)| active == session)
        {
            self.give_input_back(None);
        }
        PostAction::Remove
    }

    fn receiver_connected(&mut self, session: SessionId, id: u64, connection: &Connection) -> bool {
        if connection.context_type() != eis::handshake::ContextType::Receiver {
            connection.disconnected(
                eis::connection::DisconnectReason::Mode,
                Some("only receivers are let in"),
            );
            return false;
        }
        let Some(held) = self.protocols.input_capture.sessions.get_mut(&session) else {
            return false;
        };
        let mut offered = BitFlags::empty();
        if held.capabilities.contains(Capability::Pointer) {
            offered |=
                DeviceCapability::Pointer | DeviceCapability::Button | DeviceCapability::Scroll;
        }
        if held.capabilities.contains(Capability::Keyboard) {
            offered |= DeviceCapability::Keyboard;
        }
        let Some(receiver) = held.receivers.iter_mut().find(|receiver| receiver.id == id) else {
            return false;
        };
        receiver.seat = Some(connection.add_seat(Some("default"), offered));
        receiver.connection = Some(connection.clone());
        true
    }

    fn receiver_bound(&mut self, session: SessionId, id: u64, bound: BitFlags<DeviceCapability>) {
        let keymap = keymap(self);
        let active = self
            .protocols
            .input_capture
            .active
            .filter(|(active, _)| *active == session)
            .map(|(_, activation)| activation);
        let modifiers = self.capture_modifier_state();
        let Some(receiver) = self
            .protocols
            .input_capture
            .sessions
            .get_mut(&session)
            .and_then(|held| held.receivers.iter_mut().find(|receiver| receiver.id == id))
        else {
            return;
        };
        for device in receiver.devices.drain(..) {
            device.remove();
        }
        let Some(seat) = &receiver.seat else {
            return;
        };
        let pointer = bound
            & (DeviceCapability::Pointer | DeviceCapability::Button | DeviceCapability::Scroll);
        let mut kinds = Vec::new();
        if !pointer.is_empty() {
            kinds.push(("meridian pointer", pointer));
        }
        if bound.contains(DeviceCapability::Keyboard) {
            kinds.push(("meridian keyboard", DeviceCapability::Keyboard.into()));
        }
        for (name, capabilities) in kinds {
            let device = seat.add_device(Some(name), DeviceType::Virtual, capabilities, |device| {
                if let (Some(keyboard), Some(keymap)) =
                    (device.interface::<eis::Keyboard>(), &keymap)
                {
                    keyboard.keymap(KeymapType::Xkb, keymap.size(), keymap.fd());
                }
            });
            device.resumed();
            if let Some(activation) = active {
                device.start_emulating(activation);
            }
            receiver.devices.push(device);
        }
        if active.is_some() {
            send_receiver_modifiers(receiver, modifiers);
        }
        flush(receiver);
    }

    fn end_capture_session(&mut self, id: SessionId) {
        if self
            .protocols
            .input_capture
            .active
            .is_some_and(|(active, _)| active == id)
        {
            self.give_input_back(None);
        }
        if let Some(session) = self.protocols.input_capture.sessions.remove(&id) {
            for receiver in session.receivers {
                for device in &receiver.devices {
                    device.remove();
                }
                if let Some(connection) = &receiver.connection {
                    connection.disconnected(eis::connection::DisconnectReason::Disconnected, None);
                    let _ = connection.flush();
                }
                if receiver.alive.load(Ordering::Relaxed) {
                    self.loop_handle.remove(receiver.token);
                }
            }
        }
    }
}

fn send_receiver_modifiers(receiver: &Receiver, modifiers: (u32, u32, u32, u32)) {
    let Some(connection) = &receiver.connection else {
        return;
    };
    let (depressed, latched, locked, layout) = modifiers;
    for device in &receiver.devices {
        if let Some(keyboard) = device.interface::<eis::Keyboard>() {
            connection.with_next_serial(|serial| {
                keyboard.modifiers(serial, depressed, locked, latched, layout);
            });
        }
    }
}

fn flush(receiver: &Receiver) {
    if let Some(connection) = &receiver.connection {
        let _ = connection.flush();
    }
}

#[derive(Debug)]
struct ManagerGlobal;

impl Binds<MeridianInputCaptureV1> for ManagerGlobal {
    fn bind(
        &self,
        _state: &mut State,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<MeridianInputCaptureV1>,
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

impl Requests<MeridianInputCaptureV1> for Manager {
    fn request(
        &self,
        state: &mut State,
        _client: &Client,
        _resource: &MeridianInputCaptureV1,
        request: meridian_input_capture_v1::Request,
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        if let meridian_input_capture_v1::Request::CreateSession { id, capabilities } = request {
            if state.protocols.input_capture.sessions.len() >= MAX_SESSIONS {
                tracing::warn!(limit = MAX_SESSIONS, "input capture session limit reached");
                data_init.init(id, SessionSlot(None));
                return;
            }
            let capabilities = match capabilities {
                WEnum::Value(capabilities) => capabilities,
                WEnum::Unknown(bits) => Capability::from_bits_truncate(bits),
            };
            state.protocols.input_capture.next += 1;
            let session = SessionId(state.protocols.input_capture.next);
            let resource = data_init.init(id, SessionSlot(Some(session)));
            state.protocols.input_capture.sessions.insert(
                session,
                Session {
                    resource,
                    capabilities,
                    pending: Vec::new(),
                    pending_overflowed: false,
                    barriers: Vec::new(),
                    enabled: false,
                    receivers: Vec::new(),
                },
            );
        }
    }
}

impl Requests<MeridianInputCaptureSessionV1> for SessionSlot {
    fn request(
        &self,
        state: &mut State,
        _client: &Client,
        resource: &MeridianInputCaptureSessionV1,
        request: meridian_input_capture_session_v1::Request,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        use meridian_input_capture_session_v1::Request;
        match request {
            Request::Barrier {
                barrier_id,
                x1,
                y1,
                x2,
                y2,
            } => state.queue_barrier(
                self.0,
                resource,
                (barrier_id, (x1, y1).into(), (x2, y2).into()),
            ),
            Request::CommitBarriers => match self.0 {
                Some(id) => state.commit_barriers(id),
                None => resource.barriers_done(),
            },
            Request::Enable => {
                if let Some(id) = self.0
                    && let Some(session) = state.protocols.input_capture.sessions.get_mut(&id)
                {
                    session.enabled = true;
                }
            }
            Request::Disable => {
                if let Some(id) = self.0 {
                    state.disable_capture(id);
                }
            }
            Request::Release { activation_id } => {
                if let Some(id) = self.0 {
                    state.release_capture(id, activation_id, None);
                }
            }
            Request::ReleaseAt {
                activation_id,
                x,
                y,
            } => {
                if let Some(id) = self.0 {
                    state.release_capture(id, activation_id, Some((x, y).into()));
                }
            }
            Request::Connect => state.capture_connect(self.0, resource),
            _ => {}
        }
    }

    fn destroyed(
        &self,
        state: &mut State,
        _client: ClientId,
        _resource: &MeridianInputCaptureSessionV1,
    ) {
        if let Some(id) = self.0 {
            state.end_capture_session(id);
        }
    }
}

#[cfg(test)]
mod tests;
