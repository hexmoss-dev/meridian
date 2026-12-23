use std::{
    collections::HashMap,
    rc::Rc,
    time::{Duration, Instant},
};

use meridian_loop::Source;

use super::{Set, Shared};

const MAX_VOLUME: f64 = 1.5;
/// Caps rapid PipeWire volume writes to ~30 Hz while applying the first write immediately.
pub(super) const VOLUME_PACE: Duration = Duration::from_millis(33);
/// Persists PipeWire route state once a volume burst has been quiet for this long.
pub(super) const ROUTE_SAVE_DELAY: Duration = Duration::from_millis(300);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum VolumeTarget {
    Output,
    Input,
    Balance,
    Stream(u32),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum VolumeAction {
    ApplyNow { value: f64, save: bool },
    Defer(Duration),
}

struct PacedTarget {
    last_applied: Instant,
    pending: Option<f64>,
}

#[derive(Default)]
pub(super) struct VolumePacer {
    entries: HashMap<VolumeTarget, PacedTarget>,
    flush_timer: Option<Source>,
    save_output: bool,
    save_input: bool,
    save_timer: Option<Source>,
}

impl VolumePacer {
    pub(super) fn submit(
        &mut self,
        target: VolumeTarget,
        value: f64,
        now: Instant,
    ) -> VolumeAction {
        self.entries.retain(|key, entry| {
            !matches!(key, VolumeTarget::Stream(_))
                || *key == target
                || entry.pending.is_some()
                || now.saturating_duration_since(entry.last_applied) < ROUTE_SAVE_DELAY
        });
        match self.entries.get_mut(&target) {
            None => {
                self.entries.insert(
                    target,
                    PacedTarget {
                        last_applied: now,
                        pending: None,
                    },
                );
                VolumeAction::ApplyNow { value, save: true }
            }
            Some(entry) => {
                let elapsed = now.saturating_duration_since(entry.last_applied);
                if elapsed >= VOLUME_PACE {
                    let save = elapsed >= ROUTE_SAVE_DELAY;
                    entry.last_applied = now;
                    entry.pending = None;
                    VolumeAction::ApplyNow { value, save }
                } else {
                    entry.pending = Some(value);
                    VolumeAction::Defer(VOLUME_PACE.saturating_sub(elapsed))
                }
            }
        }
    }

    pub(super) fn flush_due(
        &mut self,
        now: Instant,
    ) -> (Vec<(VolumeTarget, f64)>, Option<Duration>) {
        let mut ready = Vec::new();
        let mut next_wait: Option<Duration> = None;
        for (&target, entry) in &mut self.entries {
            let Some(value) = entry.pending else {
                continue;
            };
            let wait =
                VOLUME_PACE.saturating_sub(now.saturating_duration_since(entry.last_applied));
            if wait.is_zero() {
                entry.pending = None;
                entry.last_applied = now;
                ready.push((target, value));
            } else {
                next_wait = Some(next_wait.map_or(wait, |prev| prev.min(wait)));
            }
        }
        (ready, next_wait)
    }

    fn take_pending(&mut self, target: VolumeTarget, now: Instant) -> Option<f64> {
        let entry = self.entries.get_mut(&target)?;
        let value = entry.pending.take()?;
        entry.last_applied = now;
        Some(value)
    }

    fn drop_target(&mut self, target: VolumeTarget) {
        self.entries.remove(&target);
    }

    pub(super) fn mark_unsaved(&mut self, target: VolumeTarget) -> bool {
        match target {
            VolumeTarget::Output | VolumeTarget::Balance => {
                self.save_output = true;
                true
            }
            VolumeTarget::Input => {
                self.save_input = true;
                true
            }
            VolumeTarget::Stream(_) => false,
        }
    }

    pub(super) fn drop_output_for_switch(&mut self) -> bool {
        self.drop_target(VolumeTarget::Output);
        self.drop_target(VolumeTarget::Balance);
        let save = std::mem::take(&mut self.save_output);
        if !self.save_input {
            self.save_timer = None;
        }
        save
    }

    pub(super) fn drop_input_for_switch(&mut self) -> bool {
        self.drop_target(VolumeTarget::Input);
        let save = std::mem::take(&mut self.save_input);
        if !self.save_output {
            self.save_timer = None;
        }
        save
    }

    pub(super) fn clear_all(&mut self) {
        self.entries.clear();
        self.flush_timer = None;
        self.save_output = false;
        self.save_input = false;
        self.save_timer = None;
    }
}

impl Shared {
    fn apply_volume(&self, target: VolumeTarget, value: f64, save: bool) {
        let mixer = self.mixer.borrow();
        let Some(mixer) = mixer.as_ref() else {
            return;
        };
        match target {
            VolumeTarget::Output => mixer.set_volume(value, save),
            VolumeTarget::Balance => mixer.set_balance(value, save),
            VolumeTarget::Input => mixer.set_input_volume(value, save),
            VolumeTarget::Stream(id) => mixer.set_stream_volume(id, value),
        }
    }

    fn arm_volume_flush(self: &Rc<Self>, delay: Duration) {
        let weak = Rc::downgrade(self);
        self.volumes.borrow_mut().flush_timer = Some(meridian_loop::after(delay, move || {
            if let Some(shared) = weak.upgrade() {
                shared.flush_volumes();
            }
        }));
    }

    fn arm_route_save(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.volumes.borrow_mut().save_timer =
            Some(meridian_loop::after(ROUTE_SAVE_DELAY, move || {
                if let Some(shared) = weak.upgrade() {
                    shared.save_routes();
                }
            }));
    }

    fn submit_volume(self: &Rc<Self>, target: VolumeTarget, value: f64) {
        let now = Instant::now();
        let action = self.volumes.borrow_mut().submit(target, value, now);
        match action {
            VolumeAction::ApplyNow { value, save } => {
                self.apply_volume(target, value, save);
                if !save && self.volumes.borrow_mut().mark_unsaved(target) {
                    self.arm_route_save();
                }
            }
            VolumeAction::Defer(delay) => {
                if self.volumes.borrow().flush_timer.is_none() {
                    self.arm_volume_flush(delay);
                }
            }
        }
    }

    fn flush_volumes(self: &Rc<Self>) {
        let (ready, next) = {
            let mut pacer = self.volumes.borrow_mut();
            pacer.flush_timer = None;
            pacer.flush_due(Instant::now())
        };
        let mut needs_save = false;
        for (target, value) in ready {
            self.apply_volume(target, value, false);
            needs_save |= self.volumes.borrow_mut().mark_unsaved(target);
        }
        if needs_save {
            self.arm_route_save();
        }
        if let Some(delay) = next {
            self.arm_volume_flush(delay);
        }
    }

    fn save_routes(&self) {
        let (output, input) = {
            let mut pacer = self.volumes.borrow_mut();
            pacer.save_timer = None;
            (
                std::mem::take(&mut pacer.save_output),
                std::mem::take(&mut pacer.save_input),
            )
        };
        let mixer = self.mixer.borrow();
        let Some(mixer) = mixer.as_ref() else {
            return;
        };
        if output {
            mixer.save_output_route();
        }
        if input {
            mixer.save_input_route();
        }
    }

    fn flush_pending_target(&self, target: VolumeTarget) {
        let pending = self
            .volumes
            .borrow_mut()
            .take_pending(target, Instant::now());
        if let Some(value) = pending {
            self.apply_volume(target, value, true);
        }
    }

    fn drop_output_pending(&self) {
        let save = self.volumes.borrow_mut().drop_output_for_switch();
        if save && let Some(mixer) = self.mixer.borrow().as_ref() {
            mixer.save_output_route();
        }
    }

    fn drop_input_pending(&self) {
        let save = self.volumes.borrow_mut().drop_input_for_switch();
        if save && let Some(mixer) = self.mixer.borrow().as_ref() {
            mixer.save_input_route();
        }
    }

    pub(super) fn call(self: &Rc<Self>, call: Set) {
        if self.mixer.borrow().is_none() {
            return;
        }
        match call {
            Set::Volume(volume) => {
                self.submit_volume(VolumeTarget::Output, volume.clamp(0.0, MAX_VOLUME));
            }
            Set::Balance(balance) => self.submit_volume(VolumeTarget::Balance, balance),
            Set::InputVolume(volume) => {
                self.submit_volume(VolumeTarget::Input, volume.clamp(0.0, MAX_VOLUME));
            }
            Set::StreamVolume(id, volume) => {
                self.submit_volume(VolumeTarget::Stream(id), volume.clamp(0.0, MAX_VOLUME));
            }
            Set::Muted(muted) => {
                self.flush_pending_target(VolumeTarget::Output);
                if let Some(mixer) = self.mixer.borrow().as_ref() {
                    mixer.set_muted(muted);
                }
            }
            Set::InputMuted(muted) => {
                self.flush_pending_target(VolumeTarget::Input);
                if let Some(mixer) = self.mixer.borrow().as_ref() {
                    mixer.set_input_muted(muted);
                }
            }
            Set::StreamMuted(id, muted) => {
                self.flush_pending_target(VolumeTarget::Stream(id));
                if let Some(mixer) = self.mixer.borrow().as_ref() {
                    mixer.set_stream_muted(id, muted);
                }
            }
            Set::OutputProfile(index) => {
                self.drop_output_pending();
                if let Some(mixer) = self.mixer.borrow().as_ref() {
                    mixer.set_output_profile(index);
                }
            }
            Set::InputProfile(index) => {
                self.drop_input_pending();
                if let Some(mixer) = self.mixer.borrow().as_ref() {
                    mixer.set_input_profile(index);
                }
            }
            Set::DefaultOutput(name) => {
                self.drop_output_pending();
                if let Some(mixer) = self.mixer.borrow().as_ref() {
                    mixer.set_default_output(&name);
                }
            }
            Set::DefaultInput(name) => {
                self.drop_input_pending();
                if let Some(mixer) = self.mixer.borrow().as_ref() {
                    mixer.set_default_input(&name);
                }
            }
            Set::StreamTarget(id, name) => {
                self.volumes
                    .borrow_mut()
                    .drop_target(VolumeTarget::Stream(id));
                if let Some(mixer) = self.mixer.borrow().as_ref() {
                    mixer.set_stream_target(id, &name);
                }
            }
        }
    }
}
