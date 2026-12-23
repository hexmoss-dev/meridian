//! Hardware power, sleep, and lid-close actions reported by the compositor.
//! While the shell runs, logind leaves those keys and switches alone and the
//! shell acts according to the power settings. Should logind refuse, the
//! displays go dark, locked as sleep would have left them. On a phone or a
//! tablet the power button turns the screen off and locks behind the dark
//! screen; the device then sleeps on its own, and meridian lights the screen
//! for a press on a dark one without telling the shell.

use meridian_locale::tr;
use std::{
    cell::{Cell, RefCell},
    future::Future,
    os::fd::OwnedFd,
    rc::Rc,
};

use meridian_config::groups;

use crate::{config, session};

const POWER_BUTTON_ACTION: &str = "power-button";
const SUSPEND_KEY_ACTION: &str = "suspend-key";
const LID_CLOSE_ACTION: &str = "lid-close";
const LID_OPEN_ACTION: &str = "lid-open";
const INHIBIT_WHAT: &str = "handle-power-key:handle-suspend-key:handle-lid-switch";

#[derive(Clone, Default)]
struct DarkenGate {
    generation: Rc<Cell<u64>>,
    pending: Rc<Cell<bool>>,
}

impl DarkenGate {
    fn begin(&self) -> u64 {
        let next = self.generation.get().wrapping_add(1);
        self.generation.set(next);
        self.pending.set(true);
        next
    }

    fn cancel(&self) {
        let next = self.generation.get().wrapping_add(1);
        self.generation.set(next);
        self.pending.set(false);
    }

    fn finish(&self, token: u64) -> bool {
        if self.generation.get() != token || !self.pending.get() {
            return false;
        }
        self.pending.set(false);
        true
    }

    fn clear_if(&self, token: u64) {
        if self.generation.get() == token {
            self.pending.set(false);
        }
    }
}

pub struct PowerButton {
    held: RefCell<Option<OwnedFd>>,
    gate: DarkenGate,
}

impl PowerButton {
    pub fn start(application: &crate::actions::Actions) -> Rc<Self> {
        let button = Rc::new(Self {
            held: RefCell::default(),
            gate: DarkenGate::default(),
        });
        let for_power = Rc::clone(&button);
        application.add(POWER_BUTTON_ACTION, None, move |_| for_power.pressed());
        let for_suspend = Rc::clone(&button);
        application.add(SUSPEND_KEY_ACTION, None, move |_| for_suspend.suspend_key());
        let for_lid_close = Rc::clone(&button);
        application.add(LID_CLOSE_ACTION, None, move |_| for_lid_close.lid_closed());
        let for_lid_open = Rc::clone(&button);
        application.add(LID_OPEN_ACTION, None, move |_| {
            for_lid_open.gate.cancel();
        });
        let weak = Rc::downgrade(&button);
        meridian_loop::spawn(async move {
            let held =
                session::inhibit(INHIBIT_WHAT, &tr!("the-power-button-does-what-settings")).await;
            match (held, weak.upgrade()) {
                (Ok(fd), Some(button)) => {
                    button.held.replace(Some(fd));
                }
                (Err(error), _) => {
                    tracing::warn!("hardware power keys and lid switch left to logind: {error}");
                }
                (Ok(_), None) => {}
            }
        });
        button
    }

    fn pressed(&self) {
        // As the lock does before the machine sleeps.
        let lock = config::get::<groups::Privacy>().automatic_screen_lock;
        if meridian_device::current().handheld() {
            self.darken_and_lock(lock);
            return;
        }
        let method = match config::get::<groups::Power>().power_button {
            groups::PowerButton::PowerOff => "PowerOff",
            groups::PowerButton::Suspend => "Suspend",
        };
        self.call_logind_or_darken(method, lock);
    }

    fn suspend_key(&self) {
        let lock = config::get::<groups::Privacy>().automatic_screen_lock;
        self.call_logind_or_darken("Suspend", lock);
    }

    fn lid_closed(&self) {
        let lock = config::get::<groups::Privacy>().automatic_screen_lock;
        match config::get::<groups::Power>().lid_close {
            groups::LidClose::Suspend => self.call_logind_or_darken("Suspend", lock),
            groups::LidClose::Lock => self.darken_and_lock(true),
            groups::LidClose::Nothing => {}
        }
    }

    fn call_logind_or_darken(&self, method: &'static str, lock: bool) {
        let gate = self.gate.clone();
        let token = gate.begin();
        meridian_loop::spawn(async move {
            match session::logind(method).await {
                Ok(()) => gate.clear_if(token),
                Err(error) => {
                    tracing::warn!("{method} failed, so the displays only go dark: {error}");
                    run_darken_and_lock(gate, token, blank_outputs, move || {
                        if lock {
                            session::lock();
                        }
                    })
                    .await;
                }
            }
        });
    }

    fn darken_and_lock(&self, lock: bool) {
        let gate = self.gate.clone();
        let token = gate.begin();
        meridian_loop::spawn(run_darken_and_lock(gate, token, blank_outputs, move || {
            if lock {
                session::lock();
            }
        }));
    }
}

async fn blank_outputs() {
    if let Err(error) = meridian_control::ask(&["output", "power", "off"]).await {
        tracing::warn!("meridian was not told output power off: {error}");
    }
}

async fn run_darken_and_lock<D>(
    gate: DarkenGate,
    token: u64,
    darken: impl FnOnce() -> D,
    lock: impl FnOnce(),
) where
    D: Future<Output = ()>,
{
    if !gate.finish(token) {
        return;
    }
    darken().await;
    lock();
}

#[cfg(test)]
mod tests;
