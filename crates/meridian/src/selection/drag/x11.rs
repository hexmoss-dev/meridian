use std::{os::fd::OwnedFd, sync::Arc};

use wayland_server::{
    Resource,
    protocol::{wl_data_device_manager::DndAction, wl_surface::WlSurface},
};
use x11rb::protocol::xproto::Window as XWindow;

use super::{DragSource, Held, Start, dnd_action};
use crate::{
    seat::{events::InputTime, pointer::PointerGrab},
    serial::Serial,
    state::{ClientState, State},
    xwayland::wm::DragAction,
};

impl State {
    pub(crate) fn x11_drag_started(&mut self) {
        let Some(shared) = self.x11_shared() else {
            return;
        };
        if self.protocols.selections.drags.holding.is_some() {
            return;
        }
        let of_x11 = |surface: &WlSurface| {
            surface
                .client()
                .and_then(|client| client.get_data::<ClientState>().map(|data| data.xwayland))
                .unwrap_or(false)
        };
        let seat = &self.seat;
        let pointer = match (seat.pointer.grab(), seat.pointer.press()) {
            (Some(PointerGrab::Click(Some(held))), Some(press)) if of_x11(&held.0) => {
                Some((press.location, Start::Pointer, held.clone()))
            }
            _ => None,
        };
        let touch = seat
            .touch
            .press()
            .filter(|press| seat.touch.grab().is_none() && of_x11(&press.focus.0))
            .map(|press| {
                (
                    press.location,
                    Start::Touch(press.slot),
                    press.focus.clone(),
                )
            });
        let Some((from, start, keep)) = pointer.or(touch) else {
            return;
        };
        let (from, drag_finger) = match start {
            Start::Touch(slot) => {
                let at = self.touch.finger_places.get(&slot).copied().unwrap_or(from);
                (at, Some((slot, at)))
            }
            Start::Pointer => (from, None),
        };
        self.shell.drag_finger = drag_finger;
        let held = Held {
            source: DragSource::X11(shared),
            mime_types: Arc::from([]),
            source_actions: DndAction::Copy,
            from,
            pressed: keep.0.clone(),
        };
        self.hold_drag(held, start, Some(keep), Serial::next());
    }

    pub(crate) fn x11_drag_offered(&mut self, mime_types: Vec<String>, actions: &[DragAction]) {
        let Some(session) = self.protocols.selections.drags.held_from_x11() else {
            return;
        };
        session.mime_types = mime_types.into();
        session.source_actions = actions.iter().fold(DndAction::empty(), |all, action| {
            all | dnd_action(Some(*action))
        });
        let Some(holding) = self.protocols.selections.drags.holding.as_ref() else {
            return;
        };
        let (id, location) = (holding.session, holding.location);
        if holding.over.is_none() {
            let focus = self.surface_under(location);
            self.drag_motion(id, focus, location, InputTime::now().millis());
        }
    }

    pub(crate) fn x11_drag_actions(&mut self, actions: &[DragAction]) {
        let Some(session) = self.protocols.selections.drags.held_from_x11() else {
            return;
        };
        session.source_actions = actions.iter().fold(DndAction::empty(), |all, action| {
            all | dnd_action(Some(*action))
        });
        for offer in session.offers.iter().filter(|offer| offer.version() >= 3) {
            offer.source_actions(session.source_actions);
        }
        session.renegotiate();
    }

    pub(crate) fn x11_drag_status(&mut self, accepted: bool, action: Option<DragAction>) {
        let Some(session) = self.protocols.selections.drags.of_x11_target() else {
            return;
        };
        let Some(target) = &mut session.x11_target else {
            return;
        };
        target.accepted = accepted;
        target.action = dnd_action(action);
        // XDND says no more than that it takes some type.
        let accepted = accepted
            .then(|| session.mime_types.first().cloned())
            .flatten();
        if accepted != session.accepted {
            if let Some(source) = session.source() {
                source.target(accepted.clone());
            }
            session.accepted = accepted;
        }
        session.renegotiate();
    }

    pub(crate) fn x11_drag_finished(&mut self, accepted: bool, action: Option<DragAction>) {
        let drags = &mut self.protocols.selections.drags;
        let Some(session) = drags.of_x11_target() else {
            return;
        };
        if !session.dropped {
            return;
        }
        let id = session.id;
        let action = dnd_action(action);
        if accepted && !action.is_empty() && action != session.chosen {
            session.chosen = action;
            if let Some(source) = session.source().filter(|source| source.version() >= 3) {
                source.action(action);
            }
        }
        if accepted {
            session.finished();
        } else {
            session.cancelled();
        }
        drags.end(id);
    }

    pub(crate) fn x11_drag_wanted(&mut self, mime_type: String, fd: OwnedFd) {
        if let Some(session) = self.protocols.selections.drags.of_x11_target() {
            session.send(mime_type, fd);
        }
    }

    pub(crate) fn x11_drag_target_window_gone(&mut self, window: XWindow) {
        if self
            .protocols
            .selections
            .drags
            .of_x11_target()
            .is_some_and(|session| {
                session
                    .x11_target
                    .as_ref()
                    .is_some_and(|target| target.window == window)
            })
        {
            self.x11_drag_target_gone();
        }
    }

    pub(crate) fn x11_drag_target_gone(&mut self) {
        let drags = &mut self.protocols.selections.drags;
        let Some(session) = drags.of_x11_target() else {
            return;
        };
        let id = session.id;
        session.x11_target = None;
        if session.dropped {
            session.cancelled();
            drags.end(id);
            return;
        }
        if session.accepted.take().is_some()
            && let Some(source) = session.source()
        {
            source.target(None);
        }
        session.renegotiate();
        drags.x11_target = None;
    }

    pub(crate) fn x11_drag_gone(&mut self) {
        if self.protocols.selections.drags.held_from_x11().is_some() {
            self.cancel_drag();
        }
    }
}
