use std::sync::{Arc, Mutex, PoisonError, Weak};

use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle,
    protocol::{wl_pointer::WlPointer, wl_surface::WlSurface},
};
use wayland_protocols::wp::{
    pointer_constraints::zv1::client::{
        zwp_locked_pointer_v1::{self, ZwpLockedPointerV1},
        zwp_pointer_constraints_v1::{Lifetime, ZwpPointerConstraintsV1},
    },
    relative_pointer::zv1::client::{
        zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1,
        zwp_relative_pointer_v1::{self, ZwpRelativePointerV1},
    },
};

use super::{Devices, Input, Pointing, queue};
use crate::{
    display::{Display, Heard},
    surface::Shared,
    view::RelativePointerEvent,
};

pub(super) struct LockInner {
    surface: WlSurface,
    locked_pointer: Option<ZwpLockedPointerV1>,
    relative_pointer: Option<ZwpRelativePointerV1>,
    active: bool,
    released: bool,
}

impl LockInner {
    fn destroy_objects(&mut self) -> bool {
        if let Some(relative) = self.relative_pointer.take() {
            relative.destroy();
        }
        if let Some(locked) = self.locked_pointer.take() {
            locked.destroy();
        }
        self.released = true;
        std::mem::replace(&mut self.active, false)
    }
}

/// Active or pending Wayland pointer lock and relative pointer pair bound to a
/// window surface. Dropping destroys both protocol objects cleanly.
pub(crate) struct PointerLock(Arc<Mutex<LockInner>>);

impl Drop for PointerLock {
    fn drop(&mut self) {
        let mut inner = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        inner.destroy_objects();
    }
}

impl PointerLock {
    pub(crate) fn request(display: &Display, surface: &WlSurface) -> Option<Self> {
        if !surface.is_alive() {
            return None;
        }
        let shared = display.shared();
        let (constraints, relative_manager, pointer) = {
            let heard = shared.heard.borrow();
            let constraints = heard.pointer_constraints.clone()?;
            let relative_manager = heard.relative_pointer.clone();
            let pointer = find_pointer_for_surface(&heard, surface)?;
            (constraints, relative_manager, pointer)
        };
        let lock = Self::request_with(
            &constraints,
            relative_manager.as_ref(),
            surface,
            &pointer,
            &shared.handle,
        );
        display.flush();
        Some(lock)
    }

    pub(super) fn request_with(
        constraints: &ZwpPointerConstraintsV1,
        relative_manager: Option<&ZwpRelativePointerManagerV1>,
        surface: &WlSurface,
        pointer: &WlPointer,
        handle: &QueueHandle<Heard>,
    ) -> Self {
        let inner = Arc::new(Mutex::new(LockInner {
            surface: surface.clone(),
            locked_pointer: None,
            relative_pointer: None,
            active: false,
            released: false,
        }));
        let locked_pointer = constraints.lock_pointer(
            surface,
            pointer,
            None,
            Lifetime::Oneshot,
            handle,
            Arc::clone(&inner),
        );
        let relative_pointer = relative_manager
            .map(|manager| manager.get_relative_pointer(pointer, handle, Arc::clone(&inner)));
        {
            let mut state = inner.lock().unwrap_or_else(PoisonError::into_inner);
            state.locked_pointer = Some(locked_pointer);
            state.relative_pointer = relative_pointer;
        }
        if let Some(pointing) = pointer.data::<Mutex<Pointing>>() {
            let mut pointing = pointing.lock().unwrap_or_else(PoisonError::into_inner);
            pointing.locks.retain(|weak| weak.strong_count() > 0);
            pointing.locks.push(Arc::downgrade(&inner));
        }
        Self(inner)
    }

    pub(crate) fn is_released(&self) -> bool {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .released
    }

    pub(crate) fn unlock(&self, display: &Display) -> bool {
        let (was_active, surface) = {
            let mut inner = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            let was_active = inner.destroy_objects();
            (was_active, inner.surface.clone())
        };
        if was_active {
            if let Some(told) = surface.data::<Shared>() {
                told.lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .input
                    .push((Input::PointerLock(false), std::time::Instant::now()));
            }
            display.shared().heard.borrow_mut().changed = true;
        }
        display.flush();
        was_active
    }
}

pub(super) fn release_locks_for_pointer(
    heard: &mut Heard,
    locks: &mut Vec<Weak<Mutex<LockInner>>>,
) {
    for weak in locks.drain(..) {
        let Some(inner) = weak.upgrade() else {
            continue;
        };
        let (was_active, surface) = {
            let mut state = inner.lock().unwrap_or_else(PoisonError::into_inner);
            (state.destroy_objects(), state.surface.clone())
        };
        if was_active {
            queue(heard, &surface, Input::PointerLock(false));
        }
    }
}

fn find_pointer_for_surface(heard: &Heard, surface: &WlSurface) -> Option<WlPointer> {
    let mut fallback = None;
    for seat in &heard.seats {
        let Some(pointer) = seat.data::<Mutex<Devices>>().and_then(|devices| {
            devices
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .pointer
                .clone()
        }) else {
            continue;
        };
        let over_this = pointer.data::<Mutex<Pointing>>().is_some_and(|pointing| {
            pointing
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_over(surface)
        });
        if over_this {
            return Some(pointer);
        }
        if fallback.is_none() {
            fallback = Some(pointer);
        }
    }
    fallback
}

impl Dispatch<ZwpLockedPointerV1, Arc<Mutex<LockInner>>> for Heard {
    fn event(
        heard: &mut Self,
        _: &ZwpLockedPointerV1,
        event: zwp_locked_pointer_v1::Event,
        inner: &Arc<Mutex<LockInner>>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwp_locked_pointer_v1::Event::Locked => {
                let surface = {
                    let mut state = inner.lock().unwrap_or_else(PoisonError::into_inner);
                    if state.released {
                        return;
                    }
                    state.active = true;
                    state.surface.clone()
                };
                queue(heard, &surface, Input::PointerLock(true));
            }
            zwp_locked_pointer_v1::Event::Unlocked => {
                let (was_active, surface) = {
                    let mut state = inner.lock().unwrap_or_else(PoisonError::into_inner);
                    (state.destroy_objects(), state.surface.clone())
                };
                if was_active {
                    queue(heard, &surface, Input::PointerLock(false));
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwpRelativePointerV1, Arc<Mutex<LockInner>>> for Heard {
    fn event(
        heard: &mut Self,
        _: &ZwpRelativePointerV1,
        event: zwp_relative_pointer_v1::Event,
        inner: &Arc<Mutex<LockInner>>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let zwp_relative_pointer_v1::Event::RelativeMotion {
            utime_hi,
            utime_lo,
            dx,
            dy,
            dx_unaccel,
            dy_unaccel,
        } = event
        else {
            return;
        };
        let surface = {
            let state = inner.lock().unwrap_or_else(PoisonError::into_inner);
            if state.released || !state.active {
                return;
            }
            state.surface.clone()
        };
        let time_us = (u64::from(utime_hi) << 32) | u64::from(utime_lo);
        queue(
            heard,
            &surface,
            Input::RelativePointer(RelativePointerEvent {
                dx,
                dy,
                dx_unaccel,
                dy_unaccel,
                time_us,
            }),
        );
    }
}
