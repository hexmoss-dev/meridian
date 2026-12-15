//! Hardware power, sleep, and lid-close actions reported by the compositor.
//! While the shell runs, logind leaves those keys and switches alone and the
//! shell acts according to the power settings. Should logind refuse, the
//! displays go dark, locked as sleep would have left them. On a phone or a
//! tablet the power button locks and turns the screen off; the device then
//! sleeps on its own, and meridian lights the screen for a press on a dark one
//! without telling the shell.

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

    fn cancel(&self) -> bool {
        let next = self.generation.get().wrapping_add(1);
        self.generation.set(next);
        self.pending.replace(false)
    }

    fn is_current(&self, token: u64) -> bool {
        self.generation.get() == token && self.pending.get()
    }

    fn finish(&self, token: u64) -> bool {
        if !self.is_current(token) {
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
            let _ = for_lid_open.gate.cancel();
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
            if self.gate.cancel() {
                return;
            }
            self.lock_and_darken(lock);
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
            groups::LidClose::Lock => self.lock_and_darken(true),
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
                    if !gate.is_current(token) {
                        return;
                    }
                    Box::pin(run_lock_and_darken(
                        gate,
                        token,
                        async move {
                            if lock {
                                session::lock_and_wait().await;
                            }
                        },
                        || meridian_control::tell("output power off"),
                    ))
                    .await;
                }
            }
        });
    }

    fn lock_and_darken(&self, lock: bool) {
        let gate = self.gate.clone();
        let token = gate.begin();
        meridian_loop::spawn(run_lock_and_darken(
            gate,
            token,
            async move {
                if lock {
                    session::lock_and_wait().await;
                }
            },
            || meridian_control::tell("output power off"),
        ));
    }
}

async fn run_lock_and_darken<F>(gate: DarkenGate, token: u64, wait_lock: F, darken: impl FnOnce())
where
    F: Future<Output = ()>,
{
    wait_lock.await;
    if gate.finish(token) {
        darken();
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, rc::Rc};

    use super::{DarkenGate, run_lock_and_darken};

    #[test]
    fn lock_and_darken_skips_output_off_when_wake_arrives_mid_lock() {
        let mut running = meridian_loop::Loop::new().expect("event loop");
        let gate = DarkenGate::default();
        let (done_tx, done_rx) = async_channel::bounded::<()>(1);
        let darkened = Rc::new(Cell::new(false));
        let darkened_cb = Rc::clone(&darkened);

        let token = gate.begin();
        let task_gate = gate.clone();
        meridian_loop::spawn(async move {
            run_lock_and_darken(
                task_gate,
                token,
                async move {
                    let _ = done_rx.recv().await;
                },
                move || darkened_cb.set(true),
            )
            .await;
            meridian_loop::quit();
        });

        // Lid reopens / device wakes before lock completes.
        assert!(gate.cancel());
        done_tx.try_send(()).expect("release lock wait");

        running.run().expect("run loop");
        assert!(
            !darkened.get(),
            "output power off must not run after lid-open/wake canceled lock_and_darken"
        );
    }

    #[test]
    fn lock_and_darken_runs_when_uninterrupted_and_ignores_superseded_token() {
        let mut running = meridian_loop::Loop::new().expect("event loop");
        let gate = DarkenGate::default();
        let (first_tx, first_rx) = async_channel::bounded::<()>(1);
        let (second_tx, second_rx) = async_channel::bounded::<()>(1);
        let dark_count = Rc::new(Cell::new(0_u32));

        let first = gate.begin();
        let first_gate = gate.clone();
        let first_count = Rc::clone(&dark_count);
        meridian_loop::spawn(async move {
            run_lock_and_darken(
                first_gate,
                first,
                async move {
                    let _ = first_rx.recv().await;
                },
                move || first_count.set(first_count.get() + 1),
            )
            .await;
        });

        let second = gate.begin();
        let second_gate = gate.clone();
        let second_count = Rc::clone(&dark_count);
        meridian_loop::spawn(async move {
            run_lock_and_darken(
                second_gate,
                second,
                async move {
                    let _ = second_rx.recv().await;
                },
                move || second_count.set(second_count.get() + 1),
            )
            .await;
            meridian_loop::quit();
        });

        first_tx.try_send(()).expect("release first");
        second_tx.try_send(()).expect("release second");

        running.run().expect("run loop");
        assert_eq!(dark_count.get(), 1);
        assert!(!gate.cancel());
    }
}
