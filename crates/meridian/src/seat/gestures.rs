//! pointer-gestures: swipes, pinches and holds on a touchpad, for the app
//! the pointer is over, as it zooms and goes back and forth.

use wayland_protocols::wp::pointer_gestures::zv1::server::{
    zwp_pointer_gesture_hold_v1::{self, ZwpPointerGestureHoldV1},
    zwp_pointer_gesture_pinch_v1::{self, ZwpPointerGesturePinchV1},
    zwp_pointer_gesture_swipe_v1::{self, ZwpPointerGestureSwipeV1},
    zwp_pointer_gestures_v1::{self, ZwpPointerGesturesV1},
};
use wayland_server::{
    Client, DataInit, DisplayHandle, New, Resource, backend::ClientId,
    protocol::wl_surface::WlSurface,
};

use super::{events::InputTime, pointer::PointerGrab};
use crate::{
    dispatch::{Binds, Requests},
    gestures::Gesture,
    serial::Serial,
    state::State,
};

const VERSION: u32 = 3;

pub fn create_global(display: &DisplayHandle) {
    display.create_global::<State, ZwpPointerGesturesV1, _>(VERSION, ManagerGlobal);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveGesture {
    Swipe,
    Pinch,
    Hold,
}

#[derive(Debug, Default)]
pub struct Gestures {
    swipes: Vec<ZwpPointerGestureSwipeV1>,
    pinches: Vec<ZwpPointerGesturePinchV1>,
    holds: Vec<ZwpPointerGestureHoldV1>,
    over: Option<WlSurface>,
    active: Option<ActiveGesture>,
}

#[cfg(test)]
impl Gestures {
    pub(crate) fn has_active_gesture(&self) -> bool {
        self.over.is_some() || self.active.is_some()
    }
}

fn of<'a, R: Resource>(objects: &'a [R], surface: &'a WlSurface) -> impl Iterator<Item = &'a R> {
    objects
        .iter()
        .filter(move |object| object.id().same_client_as(&surface.id()))
}

impl State {
    pub(crate) fn cancel_pointer_gestures(&mut self, time: InputTime) {
        let active = self.seat.gestures.active.take();
        let over = self.seat.gestures.over.take();
        let (Some(active), Some(surface)) = (active, over.filter(WlSurface::is_alive)) else {
            return;
        };
        let serial: u32 = Serial::next().into();
        let millis = time.millis();
        let gestures = &self.seat.gestures;
        match active {
            ActiveGesture::Swipe => {
                for swipe in of(&gestures.swipes, &surface) {
                    swipe.end(serial, millis, 1);
                }
            }
            ActiveGesture::Pinch => {
                for pinch in of(&gestures.pinches, &surface) {
                    pinch.end(serial, millis, 1);
                }
            }
            ActiveGesture::Hold => {
                for hold in of(&gestures.holds, &surface) {
                    hold.end(serial, millis, 1);
                }
            }
        }
    }

    pub(crate) fn send_gesture(&mut self, gesture: Gesture, time: InputTime) {
        let picking = matches!(self.seat.pointer.grab(), Some(PointerGrab::Pick(_)));
        let begins = matches!(
            gesture,
            Gesture::SwipeBegin { .. } | Gesture::PinchBegin { .. } | Gesture::HoldBegin { .. }
        );
        if begins {
            self.seat.gestures.over = (!picking)
                .then(|| self.seat.pointer.current_focus().cloned())
                .flatten();
            self.seat.gestures.active = self.seat.gestures.over.as_ref().map(|_| match gesture {
                Gesture::SwipeBegin { .. } => ActiveGesture::Swipe,
                Gesture::PinchBegin { .. } => ActiveGesture::Pinch,
                Gesture::HoldBegin { .. } => ActiveGesture::Hold,
                _ => unreachable!("checked begins above"),
            });
        }
        let Some(surface) = self.seat.gestures.over.clone().filter(WlSurface::is_alive) else {
            self.seat.gestures.over = None;
            self.seat.gestures.active = None;
            return;
        };
        if self.locked()
            && self
                .shell
                .locked
                .as_ref()
                .is_none_or(|locked| !locked.surfaces().any(|shown| shown == &surface))
        {
            self.cancel_pointer_gestures(time);
            return;
        }
        let scale = crate::compositor::client_scale_of(&surface);
        let gestures = &self.seat.gestures;
        let serial = || -> u32 { Serial::next().into() };
        let millis = time.millis();
        match gesture {
            Gesture::SwipeBegin { fingers } => {
                let serial = serial();
                for swipe in of(&gestures.swipes, &surface) {
                    swipe.begin(serial, millis, &surface, fingers);
                }
            }
            Gesture::SwipeUpdate { delta } => {
                for swipe in of(&gestures.swipes, &surface) {
                    swipe.update(millis, delta.x * scale, delta.y * scale);
                }
            }
            Gesture::SwipeEnd { cancelled } => {
                let serial = serial();
                for swipe in of(&gestures.swipes, &surface) {
                    swipe.end(serial, millis, i32::from(cancelled));
                }
            }
            Gesture::PinchBegin { fingers } => {
                let serial = serial();
                for pinch in of(&gestures.pinches, &surface) {
                    pinch.begin(serial, millis, &surface, fingers);
                }
            }
            Gesture::PinchUpdate {
                delta,
                scale: spread,
                rotation,
            } => {
                for pinch in of(&gestures.pinches, &surface) {
                    pinch.update(millis, delta.x * scale, delta.y * scale, spread, rotation);
                }
            }
            Gesture::PinchEnd { cancelled } => {
                let serial = serial();
                for pinch in of(&gestures.pinches, &surface) {
                    pinch.end(serial, millis, i32::from(cancelled));
                }
            }
            Gesture::HoldBegin { fingers } => {
                let serial = serial();
                for hold in of(&gestures.holds, &surface) {
                    hold.begin(serial, millis, &surface, fingers);
                }
            }
            Gesture::HoldEnd { cancelled } => {
                let serial = serial();
                for hold in of(&gestures.holds, &surface) {
                    hold.end(serial, millis, i32::from(cancelled));
                }
            }
        }
        if matches!(
            gesture,
            Gesture::SwipeEnd { .. } | Gesture::PinchEnd { .. } | Gesture::HoldEnd { .. }
        ) {
            self.seat.gestures.over = None;
            self.seat.gestures.active = None;
        }
    }
}

#[derive(Debug)]
struct ManagerGlobal;

impl Binds<ZwpPointerGesturesV1> for ManagerGlobal {
    fn bind(
        &self,
        _state: &mut State,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<ZwpPointerGesturesV1>,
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

// Matches selection device bounds to cap per-client and total gesture bindings.
const MAX_GESTURES_PER_CLIENT: usize = 16;
const MAX_GESTURES: usize = 256;

fn register_gesture<R: Resource>(gestures: &mut Vec<R>, gesture: R, client: &Client, kind: &str) {
    if crate::selection::within_resource_limits(
        gestures,
        client,
        MAX_GESTURES_PER_CLIENT,
        MAX_GESTURES,
    ) {
        gestures.push(gesture);
    } else {
        tracing::warn!(
            kind,
            per_client = MAX_GESTURES_PER_CLIENT,
            total = MAX_GESTURES,
            "pointer gesture limit reached"
        );
    }
}

impl Requests<ZwpPointerGesturesV1> for Manager {
    fn request(
        &self,
        state: &mut State,
        client: &Client,
        _resource: &ZwpPointerGesturesV1,
        request: zwp_pointer_gestures_v1::Request,
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        let gestures = &mut state.seat.gestures;
        match request {
            zwp_pointer_gestures_v1::Request::GetSwipeGesture { id, .. } => {
                register_gesture(
                    &mut gestures.swipes,
                    data_init.init(id, GestureData),
                    client,
                    "swipe",
                );
            }
            zwp_pointer_gestures_v1::Request::GetPinchGesture { id, .. } => {
                register_gesture(
                    &mut gestures.pinches,
                    data_init.init(id, GestureData),
                    client,
                    "pinch",
                );
            }
            zwp_pointer_gestures_v1::Request::GetHoldGesture { id, .. } => {
                register_gesture(
                    &mut gestures.holds,
                    data_init.init(id, GestureData),
                    client,
                    "hold",
                );
            }
            _ => {}
        }
    }
}

#[derive(Debug)]
struct GestureData;

impl Requests<ZwpPointerGestureSwipeV1> for GestureData {
    fn request(
        &self,
        _state: &mut State,
        _client: &Client,
        _resource: &ZwpPointerGestureSwipeV1,
        _request: zwp_pointer_gesture_swipe_v1::Request,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
    }

    fn destroyed(&self, state: &mut State, _client: ClientId, resource: &ZwpPointerGestureSwipeV1) {
        state.seat.gestures.swipes.retain(|swipe| swipe != resource);
    }
}

impl Requests<ZwpPointerGesturePinchV1> for GestureData {
    fn request(
        &self,
        _state: &mut State,
        _client: &Client,
        _resource: &ZwpPointerGesturePinchV1,
        _request: zwp_pointer_gesture_pinch_v1::Request,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
    }

    fn destroyed(&self, state: &mut State, _client: ClientId, resource: &ZwpPointerGesturePinchV1) {
        state
            .seat
            .gestures
            .pinches
            .retain(|pinch| pinch != resource);
    }
}

impl Requests<ZwpPointerGestureHoldV1> for GestureData {
    fn request(
        &self,
        _state: &mut State,
        _client: &Client,
        _resource: &ZwpPointerGestureHoldV1,
        _request: zwp_pointer_gesture_hold_v1::Request,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
    }

    fn destroyed(&self, state: &mut State, _client: ClientId, resource: &ZwpPointerGestureHoldV1) {
        state.seat.gestures.holds.retain(|hold| hold != resource);
    }
}

#[cfg(test)]
mod tests;
