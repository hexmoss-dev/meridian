use std::sync::atomic::{AtomicBool, Ordering};

use wayland_server::{
    Client, DataInit, DisplayHandle, Resource, WEnum,
    backend::ClientId,
    protocol::{
        wl_data_device_manager::DndAction,
        wl_data_offer::{self, WlDataOffer},
        wl_surface::WlSurface,
    },
};

use crate::{dispatch::Requests, render::SurfaceHit, state::State};

const ACTIONS: DndAction = DndAction::Copy.union(DndAction::Move).union(DndAction::Ask);

/// A drag offer, which works while its drag is over its client, and once
/// let go there until finished.
#[derive(Debug)]
pub struct DragOffer {
    pub(super) session: u64,
    pub(super) finished: AtomicBool,
}

impl Requests<WlDataOffer> for DragOffer {
    fn request(
        &self,
        state: &mut State,
        _client: &Client,
        resource: &WlDataOffer,
        request: wl_data_offer::Request,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        if self.finished.load(Ordering::Relaxed)
            && !matches!(request, wl_data_offer::Request::Destroy)
        {
            resource.post_error(wl_data_offer::Error::InvalidFinish, "the offer is finished");
            return;
        }
        match request {
            wl_data_offer::Request::Accept {
                serial: _,
                mime_type,
            } => {
                let Some(session) = state.selections.drags.of_offer(self, resource) else {
                    return;
                };
                let accepted = mime_type.filter(|mime_type| session.mime_types.contains(mime_type));
                if accepted != session.accepted {
                    if let Some(source) = session.source() {
                        source.target(accepted.clone());
                    }
                    session.accepted = accepted;
                    session.renegotiate();
                }
            }
            wl_data_offer::Request::Receive { mime_type, fd } => {
                let Some(session) = state.selections.drags.of_offer(self, resource) else {
                    return;
                };
                session.send(mime_type, fd);
            }
            wl_data_offer::Request::SetActions {
                dnd_actions,
                preferred_action,
            } => {
                let WEnum::Value(actions) = dnd_actions else {
                    resource.post_error(
                        wl_data_offer::Error::InvalidActionMask,
                        "unknown drag actions",
                    );
                    return;
                };
                let preferred = match preferred_action {
                    WEnum::Value(preferred)
                        if preferred.bits().count_ones() <= 1
                            && ACTIONS.contains(preferred)
                            && actions.contains(preferred) =>
                    {
                        preferred
                    }
                    _ => {
                        resource.post_error(
                            wl_data_offer::Error::InvalidAction,
                            "the preferred action is not one of the actions",
                        );
                        return;
                    }
                };
                let Some(session) = state.selections.drags.of_offer(self, resource) else {
                    return;
                };
                // Once dropped, only an asked action is still chosen.
                if session.dropped {
                    if session.chosen != DndAction::Ask {
                        return;
                    }
                    if preferred.is_empty() || !session.source_actions.contains(preferred) {
                        resource.post_error(
                            wl_data_offer::Error::InvalidAction,
                            "the preferred action is not one the source has",
                        );
                        return;
                    }
                }
                session.offer_actions = actions;
                session.preferred = preferred;
                session.renegotiate();
            }
            wl_data_offer::Request::Finish => {
                let drags = &mut state.selections.drags;
                let Some(session) = drags.session(self.session) else {
                    return;
                };
                if !session.offers.contains(resource)
                    || !session.dropped
                    || session.accepted.is_none()
                    || session.chosen.is_empty()
                    || session.chosen == DndAction::Ask
                {
                    resource.post_error(
                        wl_data_offer::Error::InvalidFinish,
                        "only a drop taken with a type and an action is finished",
                    );
                    return;
                }
                self.finished.store(true, Ordering::Relaxed);
                session.finished();
                drags.end(self.session);
            }
            _ => {}
        }
    }

    fn destroyed(&self, state: &mut State, _client: ClientId, resource: &WlDataOffer) {
        if self.finished.load(Ordering::Relaxed) {
            return;
        }
        let drags = &mut state.selections.drags;
        let Some(session) = drags.of_offer(self, resource) else {
            return;
        };
        session.offers.retain(|offer| offer != resource);
        if !session.dropped || !session.offers.is_empty() {
            return;
        }
        if resource.version() < 3 {
            session.finished();
        } else {
            session.cancelled();
        }
        drags.end(self.session);
    }
}

/// The pointer or finger holding a drag, until it is let go of.
pub struct DragGrab {
    pub session: u64,
    pressed: WlSurface,
    /// The surface an X11 drag began on, which goes on hearing the pointer
    /// or finger: its client drags in X11, after where they go.
    pub keep: Option<SurfaceHit>,
    pub dropping: bool,
    /// The finger holding it; none for the pointer.
    pub finger: Option<u32>,
}

impl DragGrab {
    pub(crate) fn new(
        session: u64,
        pressed: WlSurface,
        keep: Option<SurfaceHit>,
        finger: Option<u32>,
    ) -> Self {
        Self {
            session,
            pressed,
            keep,
            dropping: false,
            finger,
        }
    }

    pub fn origin(&self) -> &WlSurface {
        &self.pressed
    }
}
