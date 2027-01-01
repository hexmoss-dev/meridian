use std::{hash::Hash, time::Instant};

use super::Driver;
use crate::{
    app::Component,
    seat::Input,
    view::{Key, RelativePointerEvent},
};

impl<C: Component + 'static> Driver<C> {
    /// Whether any window currently holds a simulated pointer lock.
    #[must_use]
    pub fn pointer_locked(&self) -> bool {
        self.pointer_locked_surface.is_some()
    }

    /// Whether the window keyed `key` currently holds a simulated pointer lock.
    #[must_use]
    pub fn pointer_locked_on(&self, key: impl Hash) -> bool {
        self.pointer_locked_surface == Some(Key::of(key))
    }

    /// Controls whether simulated pointer lock requests succeed (`true`,
    /// default) or are ignored (`false`, simulating a compositor without
    /// `zwp_pointer_constraints_v1`). Revokes any active lock when set to
    /// `false`.
    pub fn set_pointer_lock_supported(&mut self, supported: bool) {
        self.pointer_lock_supported = supported;
        if !supported {
            self.revoke_pointer_lock();
        }
    }

    /// Revokes an active simulated pointer lock (simulating a compositor
    /// `unlocked` event on focus loss or workspace switch) and settles.
    pub fn revoke_pointer_lock(&mut self) {
        let Some(locked_key) = self.pointer_locked_surface.take() else {
            return;
        };
        self.deliver_pointer_lock_state(locked_key, false);
        self.settle();
    }

    /// Delivers relative pointer motion `(dx, dy)` (with matching unaccelerated
    /// deltas) to the locked window (or primary surface) and settles.
    ///
    /// # Panics
    ///
    /// Panics if no surface is open.
    pub fn relative_pointer_move(&mut self, dx: f64, dy: f64) {
        self.relative_time_us = self.relative_time_us.saturating_add(1_000);
        self.relative_pointer_motion(RelativePointerEvent::new(
            dx,
            dy,
            dx,
            dy,
            self.relative_time_us,
        ));
    }

    /// Delivers a full [`RelativePointerEvent`] to the locked window (or
    /// primary surface) and settles.
    ///
    /// # Panics
    ///
    /// Panics if no surface is open.
    pub fn relative_pointer_motion(&mut self, event: RelativePointerEvent) {
        assert!(
            !self.surfaces.is_empty(),
            "relative_pointer_motion: no open surface"
        );
        let at = self
            .pointer_locked_surface
            .and_then(|key| self.surfaces.iter().position(|laid| laid.key == key))
            .unwrap_or(0);
        let now = Instant::now();
        let mut told = Vec::new();
        let mut lifts = Vec::new();
        let laid = &mut self.surfaces[at];
        let _ = laid.fingers.take(
            &mut laid.root,
            &Input::RelativePointer(event),
            now,
            now,
            &mut told,
            &mut lifts,
        );
        self.inbox.borrow_mut().extend(told);
        self.settle();
    }

    fn window_key_for(&self, target: Option<Key>) -> Option<Key> {
        self.surfaces
            .iter()
            .find(|laid| {
                laid.window_options.is_some() && target.is_none_or(|want| laid.key == want)
            })
            .map(|laid| laid.key)
    }

    pub(super) fn apply_driver_pointer_lock(&mut self, target: Option<Key>) {
        if !self.pointer_lock_supported {
            return;
        }
        let Some(key) = self.window_key_for(target) else {
            return;
        };
        if self.pointer_locked_surface == Some(key) {
            return;
        }
        if let Some(prev) = self.pointer_locked_surface.replace(key) {
            self.deliver_pointer_lock_state(prev, false);
        }
        self.deliver_pointer_lock_state(key, true);
    }

    pub(super) fn apply_driver_pointer_unlock(&mut self, target: Option<Key>) {
        let Some(key) = self.window_key_for(target) else {
            return;
        };
        if self.pointer_locked_surface != Some(key) {
            return;
        }
        self.pointer_locked_surface = None;
        self.deliver_pointer_lock_state(key, false);
    }

    fn deliver_pointer_lock_state(&mut self, key: Key, locked: bool) {
        let Some(at) = self.surfaces.iter().position(|laid| laid.key == key) else {
            return;
        };
        let now = Instant::now();
        let mut told = Vec::new();
        let mut lifts = Vec::new();
        let laid = &mut self.surfaces[at];
        let _ = laid.fingers.take(
            &mut laid.root,
            &Input::PointerLock(locked),
            now,
            now,
            &mut told,
            &mut lifts,
        );
        self.inbox.borrow_mut().extend(told);
    }
}
