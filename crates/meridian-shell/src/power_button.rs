//! Hardware power, sleep, and lid-close actions reported by the compositor.
//! While the shell runs, logind leaves those keys and switches alone and the
//! shell acts according to the power settings. Should logind refuse, the
//! displays go dark, locked as sleep would have left them. On a phone or a
//! tablet the power button locks and turns the screen off; the device then
//! sleeps on its own, and meridian lights the screen for a press on a dark one
//! without telling the shell.

use meridian_locale::tr;
use std::{cell::RefCell, os::fd::OwnedFd, rc::Rc};

use meridian_config::groups;

use crate::{config, session};

const POWER_BUTTON_ACTION: &str = "power-button";
const SUSPEND_KEY_ACTION: &str = "suspend-key";
const LID_CLOSE_ACTION: &str = "lid-close";
const INHIBIT_WHAT: &str = "handle-power-key:handle-suspend-key:handle-lid-switch";

pub struct PowerButton {
    held: RefCell<Option<OwnedFd>>,
}

impl PowerButton {
    pub fn start(application: &crate::actions::Actions) -> Rc<Self> {
        let button = Rc::new(Self {
            held: RefCell::default(),
        });
        application.add(POWER_BUTTON_ACTION, None, |_| Self::pressed());
        application.add(SUSPEND_KEY_ACTION, None, |_| Self::suspend_key());
        application.add(LID_CLOSE_ACTION, None, |_| Self::lid_closed());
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

    fn pressed() {
        // As the lock does before the machine sleeps.
        let lock = config::get::<groups::Privacy>().automatic_screen_lock;
        if meridian_device::current().handheld() {
            Self::lock_and_darken(lock);
            return;
        }
        let method = match config::get::<groups::Power>().power_button {
            groups::PowerButton::PowerOff => "PowerOff",
            groups::PowerButton::Suspend => "Suspend",
        };
        Self::call_logind_or_darken(method, lock);
    }

    fn suspend_key() {
        let lock = config::get::<groups::Privacy>().automatic_screen_lock;
        Self::call_logind_or_darken("Suspend", lock);
    }

    fn lid_closed() {
        let lock = config::get::<groups::Privacy>().automatic_screen_lock;
        match config::get::<groups::Power>().lid_close {
            groups::LidClose::Suspend => Self::call_logind_or_darken("Suspend", lock),
            groups::LidClose::Lock => Self::lock_and_darken(true),
            groups::LidClose::Nothing => {}
        }
    }

    fn call_logind_or_darken(method: &'static str, lock: bool) {
        meridian_loop::spawn(async move {
            if let Err(error) = session::logind(method).await {
                tracing::warn!("{method} failed, so the displays only go dark: {error}");
                Self::lock_and_darken(lock);
            }
        });
    }

    fn lock_and_darken(lock: bool) {
        meridian_loop::spawn(async move {
            if lock {
                session::lock_and_wait().await;
            }
            meridian_control::tell("output power off");
        });
    }
}
