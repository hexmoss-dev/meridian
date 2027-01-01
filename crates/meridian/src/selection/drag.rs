//! Drags: what a client drags, offered to the client it is over, and let
//! go of there. A drag let go where no window is, of data that says the
//! desktop may take it, counts as accepted instead of canceled: apps
//! read that as a tab or a toolbar dragged out of their window, and make
//! it a window of its own. Drags between X11 and Wayland apps go through
//! the X11 window manager, which speaks XDND to X11 clients.

mod offer;
mod x11;

use std::{
    os::fd::{AsFd, OwnedFd},
    rc::Rc,
    sync::{Arc, atomic::AtomicBool},
};

use wayland_server::{
    Resource,
    backend::ClientId,
    protocol::{
        wl_data_device::{self, WlDataDevice},
        wl_data_device_manager::DndAction,
        wl_data_offer::WlDataOffer,
        wl_data_source::{self, WlDataSource},
        wl_surface::WlSurface,
    },
};
use x11rb::protocol::xproto::Window as XWindow;

pub use self::offer::{DragGrab, DragOffer};
use super::{Offered, data_device::source_actions};
use crate::{
    compositor::{self, Role},
    geometry::{Logical, Point},
    render::SurfaceHit,
    seat::{events::InputTime, keyboard::ModifiersState, pointer::PointerGrab},
    serial::Serial,
    state::{DragIcon, State},
    xwayland::{
        Shared,
        wm::{Asked, DragAction},
    },
};

const ROOT_WINDOW_DROP: &str = "application/x-rootwindow-drop";

pub enum DragSource {
    Data(WlDataSource),
    /// A drag kept within the client it began in, which hands its data
    /// over itself.
    Local(ClientId),
    /// An X11 client's drag, read through the window manager.
    X11(Rc<Shared>),
}

struct X11Target {
    window: XWindow,
    shared: Rc<Shared>,
    accepted: bool,
    action: DndAction,
}

fn held_action(modifiers: &ModifiersState) -> DndAction {
    match (modifiers.ctrl, modifiers.shift) {
        (true, true) => DndAction::Ask,
        (true, false) => DndAction::Copy,
        (false, true) => DndAction::Move,
        (false, false) => DndAction::empty(),
    }
}

fn chosen(available: DndAction, held: DndAction, preferred: DndAction) -> DndAction {
    [held, preferred]
        .into_iter()
        .find(|action| !action.is_empty() && available.contains(*action))
        .or_else(|| {
            [DndAction::Copy, DndAction::Move, DndAction::Ask]
                .into_iter()
                .find(|action| available.contains(*action))
        })
        .unwrap_or(DndAction::empty())
}

fn drag_action(action: DndAction) -> Option<DragAction> {
    match action {
        DndAction::Copy => Some(DragAction::Copy),
        DndAction::Move => Some(DragAction::Move),
        DndAction::Ask => Some(DragAction::Ask),
        _ => None,
    }
}

fn dnd_action(action: Option<DragAction>) -> DndAction {
    match action {
        Some(DragAction::Copy) => DndAction::Copy,
        Some(DragAction::Move) => DndAction::Move,
        Some(DragAction::Ask) => DndAction::Ask,
        None => DndAction::empty(),
    }
}

struct Session {
    id: u64,
    source: DragSource,
    mime_types: Arc<[String]>,
    source_actions: DndAction,
    offers: Vec<WlDataOffer>,
    x11_target: Option<X11Target>,
    told_x11: Option<DndAction>,
    accepted: Option<String>,
    offer_actions: DndAction,
    preferred: DndAction,
    held: DndAction,
    chosen: DndAction,
    dropped: bool,
}

impl Session {
    fn source(&self) -> Option<&WlDataSource> {
        match &self.source {
            DragSource::Data(source) => Some(source),
            DragSource::Local(_) | DragSource::X11(_) => None,
        }
    }

    fn send(&self, mime_type: String, fd: OwnedFd) {
        if !self.mime_types.contains(&mime_type) {
            return;
        }
        match &self.source {
            DragSource::Data(source) => source.send(mime_type, fd.as_fd()),
            DragSource::X11(shared) => shared.ask(Asked::ReadDrag { mime_type, fd }),
            DragSource::Local(_) => {}
        }
    }

    fn negotiated(&self) -> DndAction {
        if let Some(target) = &self.x11_target {
            let taken = target.accepted && self.source_actions.contains(target.action);
            return if taken {
                target.action
            } else {
                DndAction::empty()
            };
        }
        if self.offers.is_empty() {
            return DndAction::empty();
        }
        let (actions, preferred) = if self.offers.iter().any(|offer| offer.version() >= 3) {
            (self.offer_actions, self.preferred)
        } else {
            (DndAction::Copy, DndAction::Copy)
        };
        chosen(self.source_actions & actions, self.held, preferred)
    }

    fn renegotiate(&mut self) {
        let chosen = self.negotiated();
        if chosen != self.chosen {
            self.chosen = chosen;
            for offer in self.offers.iter().filter(|offer| offer.version() >= 3) {
                offer.action(chosen);
            }
            if let Some(source) = self.source().filter(|source| source.version() >= 3) {
                source.action(chosen);
            }
        }
        if let DragSource::X11(shared) = &self.source {
            let status = self.takes().then_some(self.chosen);
            if status != self.told_x11 {
                self.told_x11 = status;
                shared.ask(Asked::DropStatus(status.and_then(drag_action)));
            }
        }
    }

    fn proposed(&self) -> Option<DragAction> {
        [DndAction::Copy, DndAction::Move, DndAction::Ask]
            .into_iter()
            .find(|action| self.source_actions.contains(*action))
            .and_then(drag_action)
    }

    fn takes(&self) -> bool {
        if let Some(target) = &self.x11_target {
            return target.accepted && !self.chosen.is_empty();
        }
        !self.offers.is_empty()
            && !self.chosen.is_empty()
            && (self.accepted.is_some() || self.offers.iter().all(|offer| offer.version() < 3))
    }

    fn drop_performed(&self) {
        if let Some(source) = self.source().filter(|source| source.version() >= 3) {
            source.dnd_drop_performed();
        }
    }

    fn finished(&self) {
        match &self.source {
            DragSource::Data(source) if source.version() >= 3 => source.dnd_finished(),
            DragSource::X11(shared) => shared.ask(Asked::DropDone(drag_action(self.chosen))),
            _ => {}
        }
    }

    fn cancelled(&self) {
        match &self.source {
            DragSource::Data(source) => source.cancelled(),
            DragSource::X11(shared) => shared.ask(Asked::DropDone(None)),
            DragSource::Local(_) => {}
        }
    }
}

struct Held {
    source: DragSource,
    mime_types: Arc<[String]>,
    source_actions: DndAction,
    from: Point<f64, Logical>,
    pressed: WlSurface,
}

struct Holding {
    session: u64,
    location: Point<f64, Logical>,
    over: Option<Over>,
}

struct Over {
    surface: WlSurface,
    devices: Vec<WlDataDevice>,
}

#[derive(Default)]
pub struct Drags {
    next: u64,
    holding: Option<Holding>,
    sessions: Vec<Session>,
    x11_target: Option<u64>,
}

impl Drags {
    fn session(&mut self, id: u64) -> Option<&mut Session> {
        self.sessions.iter_mut().find(|session| session.id == id)
    }

    fn end(&mut self, id: u64) {
        self.sessions.retain(|session| session.id != id);
        if self.x11_target == Some(id) {
            self.x11_target = None;
        }
    }

    fn of_x11_target(&mut self) -> Option<&mut Session> {
        let id = self.x11_target?;
        self.session(id)
    }

    fn held_from_x11(&mut self) -> Option<&mut Session> {
        let id = self.holding.as_ref()?.session;
        self.session(id)
            .filter(|session| matches!(session.source, DragSource::X11(_)))
    }

    fn of_offer(&mut self, data: &DragOffer, offer: &WlDataOffer) -> Option<&mut Session> {
        self.session(data.session)
            .filter(|session| session.offers.contains(offer))
    }
}

impl State {
    pub(super) fn start_drag(
        &mut self,
        device: &WlDataDevice,
        source: Option<WlDataSource>,
        origin: &WlSurface,
        icon: Option<WlSurface>,
        serial: Serial,
    ) {
        let own = |surface: &WlSurface| surface.id().same_client_as(&origin.id());
        let pointer = self
            .seat
            .pointer
            .held_press(serial)
            .and_then(|press| {
                press
                    .focus
                    .clone()
                    .map(|(focus, _)| (press.location, focus))
            })
            .filter(|(_, focus)| own(focus))
            .map(|(from, focus)| (from, Start::Pointer, focus));
        let touch = self
            .seat
            .touch
            .held_press(serial)
            .filter(|press| pointer.is_none() && own(&press.focus.0))
            .map(|press| {
                (
                    press.location,
                    Start::Touch(press.slot),
                    press.focus.0.clone(),
                )
            });
        let Some((from, start, pressed)) = pointer
            .or(touch)
            .filter(|_| self.protocols.selections.drags.holding.is_none())
        else {
            if let Some(source) = source {
                source.cancelled();
            }
            return;
        };
        if let Some(icon) = &icon
            && compositor::give_role(icon, Role::DragIcon).is_err()
        {
            device.post_error(wl_data_device::Error::Role, "the icon has another role");
            return;
        }
        let (source, mime_types, source_actions) = if let Some(source) = source {
            if self.protocols.selections.holds_data_source(&source) {
                source.post_error(
                    wl_data_source::Error::InvalidSource,
                    "the clipboard's source cannot start a drag",
                );
                return;
            }
            // Used before, against the protocol: clients do it, so it is let
            // be.
            let (mime_types, _) = source
                .data::<Offered>()
                .expect("a data source's types")
                .use_up();
            let actions = source_actions(&source);
            (DragSource::Data(source), mime_types, actions)
        } else {
            let Some(client) = origin.client() else {
                return;
            };
            (
                DragSource::Local(client.id()),
                Arc::from([]),
                DndAction::empty(),
            )
        };
        let thrown_away = mime_types
            .iter()
            .any(|mime_type| mime_type == meridian_motion::THROWN_AWAY);
        let touch_at = match start {
            Start::Touch(slot) => {
                let at = self.touch.finger_places.get(&slot).copied().unwrap_or(from);
                Some((slot, at))
            }
            Start::Pointer => None,
        };
        self.shell.drag_icon = icon.map(|surface| DragIcon {
            surface,
            offset: Point::default(),
            home: (!thrown_away).then_some(from),
        });
        self.shell.drag_finger = touch_at;
        if let DragSource::Data(source) = &source {
            self.carry_with(source);
        }
        let held = Held {
            source,
            mime_types,
            source_actions,
            from,
            pressed,
        };
        self.hold_drag(held, start, None, serial);
        // Over what is under it from the start, which may take it before it
        // moves at all.
        let (location, focus) = match touch_at {
            Some((_, at)) => (at, self.surface_under(at)),
            None => (self.seat.pointer.current_location(), self.pointer_under()),
        };
        let id = self.protocols.selections.drags.next;
        self.drag_motion(id, focus, location, InputTime::now().millis());
    }

    fn hold_drag(&mut self, held: Held, start: Start, keep: Option<SurfaceHit>, serial: Serial) {
        self.release_menus(InputTime::now());
        let drags = &mut self.protocols.selections.drags;
        drags.next += 1;
        let id = drags.next;
        drags.sessions.push(Session {
            id,
            source: held.source,
            mime_types: held.mime_types,
            source_actions: held.source_actions,
            offers: Vec::new(),
            x11_target: None,
            told_x11: None,
            accepted: None,
            offer_actions: DndAction::empty(),
            preferred: DndAction::empty(),
            held: held_action(&self.seat.keyboard.modifier_state()),
            chosen: DndAction::empty(),
            dropped: false,
        });
        drags.holding = Some(Holding {
            session: id,
            location: held.from,
            over: None,
        });
        let clear = keep.is_none();
        let grab = DragGrab::new(
            id,
            held.pressed,
            keep,
            match start {
                Start::Touch(slot) => Some(slot),
                Start::Pointer => None,
            },
        );
        match start {
            Start::Pointer => self.set_pointer_grab(PointerGrab::Drag(grab), serial, clear),
            Start::Touch(_) => self.set_touch_grab(grab),
        }
    }

    pub(crate) fn drag_modifiers(&mut self, modifiers: &ModifiersState) {
        let held = held_action(modifiers);
        let drags = &mut self.protocols.selections.drags;
        let Some(id) = drags.holding.as_ref().map(|holding| holding.session) else {
            return;
        };
        if let Some(session) = drags.session(id).filter(|session| session.held != held) {
            session.held = held;
            session.renegotiate();
        }
    }

    pub(crate) fn drag_motion(
        &mut self,
        id: u64,
        focus: Option<SurfaceHit>,
        location: Point<f64, Logical>,
        time: u32,
    ) {
        let Some(holding) = self
            .protocols
            .selections
            .drags
            .holding
            .as_mut()
            .filter(|holding| holding.session == id)
        else {
            return;
        };
        holding.location = location;
        let focus = focus.filter(|(surface, _)| surface.is_alive());
        if holding.over.as_ref().map(|over| &over.surface)
            != focus.as_ref().map(|(surface, _)| surface)
        {
            self.drag_leave(id);
        }
        let Some((surface, origin)) = focus else {
            // Nothing under an X11 drag: it finds the drop window there.
            if let Some(DragSource::X11(shared)) = self
                .protocols
                .selections
                .drags
                .session(id)
                .map(|session| &session.source)
            {
                shared.ask(Asked::ShowDrop(true));
            }
            return;
        };
        let local = (location - origin).upscale(compositor::client_scale_of(&surface));
        let x11_position = self.x11_root_point(location);
        let drags = &mut self.protocols.selections.drags;
        if drags
            .holding
            .as_ref()
            .is_some_and(|holding| holding.over.is_some())
        {
            let over = drags
                .holding
                .as_ref()
                .and_then(|holding| holding.over.as_ref());
            for device in over.into_iter().flat_map(|over| &over.devices) {
                device.motion(time, local.x, local.y);
            }
            if let Some(session) = drags.session(id)
                && let Some(target) = &session.x11_target
                && let Some(position) = x11_position
            {
                target.shared.ask(Asked::DragMotion {
                    position,
                    action: session.proposed(),
                });
            }
            return;
        }
        self.drag_enter(id, surface, local, x11_position);
    }

    fn drag_enter(
        &mut self,
        id: u64,
        surface: WlSurface,
        local: Point<f64, Logical>,
        x11_position: Option<(i16, i16)>,
    ) {
        let x11_window = self.x11_window_of_surface(&surface);
        let devices: Vec<WlDataDevice> = self
            .protocols
            .selections
            .data_devices
            .iter()
            .filter(|device| device.id().same_client_as(&surface.id()))
            .cloned()
            .collect();
        let drags = &mut self.protocols.selections.drags;
        let Some(session) = drags.session(id) else {
            return;
        };
        let serial = Serial::next();
        let devices = match (&session.source, x11_window) {
            // Between X11 windows, X11 clients drag among themselves.
            (DragSource::X11(shared), Some(_)) => {
                shared.ask(Asked::ShowDrop(false));
                Vec::new()
            }
            (DragSource::Local(_), Some(_)) => Vec::new(),
            (DragSource::Data(_), Some((window, shared))) => {
                if let Some(position) = x11_position {
                    shared.ask(Asked::DragEnter {
                        window,
                        mime_types: session.mime_types.to_vec(),
                        position,
                        action: session.proposed(),
                    });
                    session.x11_target = Some(X11Target {
                        window,
                        shared,
                        accepted: false,
                        action: DndAction::empty(),
                    });
                    if let Some(prev) = drags.x11_target.replace(id).filter(|&prev| prev != id) {
                        if let Some(stale) = drags.session(prev) {
                            stale.cancelled();
                        }
                        drags.end(prev);
                    }
                }
                Vec::new()
            }
            (DragSource::Local(client), None) => {
                let devices: Vec<_> = devices
                    .into_iter()
                    .filter(|device| device.client().is_some_and(|c| c.id() == *client))
                    .collect();
                for device in &devices {
                    device.enter(serial.into(), &surface, local.x, local.y, None);
                }
                devices
            }
            (DragSource::Data(_) | DragSource::X11(_), None) => {
                if let DragSource::X11(shared) = &session.source {
                    shared.ask(Asked::ShowDrop(true));
                    // Entered once the X11 client says what it drags.
                    if session.mime_types.is_empty() {
                        return;
                    }
                }
                for device in &devices {
                    let Some(offer) = device.client().and_then(|client| {
                        client
                            .create_resource::<WlDataOffer, _, State>(
                                &self.display,
                                device.version(),
                                DragOffer {
                                    session: id,
                                    finished: AtomicBool::new(false),
                                },
                            )
                            .ok()
                    }) else {
                        continue;
                    };
                    device.data_offer(&offer);
                    for mime_type in session.mime_types.iter() {
                        offer.offer(mime_type.clone());
                    }
                    if offer.version() >= 3 {
                        offer.source_actions(session.source_actions);
                    }
                    device.enter(serial.into(), &surface, local.x, local.y, Some(&offer));
                    session.offers.push(offer);
                }
                session.renegotiate();
                devices
            }
        };
        if let Some(holding) = self.protocols.selections.drags.holding.as_mut() {
            holding.over = Some(Over { surface, devices });
        }
    }

    fn drag_leave(&mut self, id: u64) {
        let drags = &mut self.protocols.selections.drags;
        let Some(over) = drags
            .holding
            .as_mut()
            .and_then(|holding| holding.over.take())
        else {
            return;
        };
        for device in &over.devices {
            device.leave();
        }
        let Some(session) = drags.session(id) else {
            return;
        };
        session.offers.clear();
        session.offer_actions = DndAction::empty();
        session.preferred = DndAction::empty();
        let left_x11 = session.x11_target.take();
        if let Some(target) = &left_x11 {
            target.shared.ask(Asked::DragLeave);
        }
        if session.accepted.take().is_some()
            && let Some(source) = session.source()
        {
            source.target(None);
        }
        session.renegotiate();
        if left_x11.is_some() {
            drags.x11_target = None;
        }
    }

    pub(crate) fn drag_let_go(&mut self, id: u64, dropping: bool) {
        let drags = &mut self.protocols.selections.drags;
        let Some(holding) = drags.holding.take_if(|holding| holding.session == id) else {
            return;
        };
        let over_nothing = self.surface_under(holding.location).is_none();
        let drags = &mut self.protocols.selections.drags;
        let Some(session) = drags.session(id) else {
            return;
        };
        let devices = holding.over.map(|over| over.devices).unwrap_or_default();
        let local = matches!(session.source, DragSource::Local(_));
        let dropped = dropping && (session.takes() || local && !devices.is_empty());
        let taken_by_the_desktop = dropping
            && !dropped
            && over_nothing
            && session
                .mime_types
                .iter()
                .any(|mime_type| mime_type == ROOT_WINDOW_DROP);
        if dropped {
            for device in &devices {
                device.drop();
            }
            if let Some(target) = &session.x11_target {
                target.shared.ask(Asked::DragDrop);
            }
            session.drop_performed();
            session.dropped = true;
            session.held = DndAction::empty();
        } else {
            if let Some(target) = &session.x11_target {
                target.shared.ask(Asked::DragLeave);
            }
            if taken_by_the_desktop {
                session.drop_performed();
                session.finished();
            } else {
                session.cancelled();
            }
        }
        for device in &devices {
            device.leave();
        }
        if let DragSource::X11(shared) = &session.source {
            shared.ask(Asked::ShowDrop(false));
        }
        if !dropped || local {
            drags.end(id);
        }
        self.drag_ended(dropped || taken_by_the_desktop);
    }

    fn drag_ended(&mut self, taken: bool) {
        if !taken {
            self.play_drag_icon_leaving();
        }
        self.shell.drag_icon = None;
        self.shell.drag_finger = None;
        self.pointer.carried = None;
    }

    pub(super) fn drag_source_gone(&mut self, source: &WlDataSource) {
        let of_source = |session: &Session| session.source() == Some(source);
        let held = self
            .protocols
            .selections
            .drags
            .holding
            .as_ref()
            .map(|holding| holding.session);
        if let Some(id) = held
            && self
                .protocols
                .selections
                .drags
                .sessions
                .iter()
                .any(|s| s.id == id && of_source(s))
        {
            self.cancel_drag();
        }
        self.protocols
            .selections
            .drags
            .sessions
            .retain(|session| !of_source(session));
    }

    fn cancel_drag(&mut self) {
        if matches!(self.seat.pointer.grab(), Some(PointerGrab::Drag(_))) {
            self.unset_pointer_grab(InputTime::now());
        }
        self.unset_touch_grab();
    }
}

#[derive(Debug, Clone, Copy)]
enum Start {
    Pointer,
    Touch(u32),
}

#[cfg(test)]
mod tests;
