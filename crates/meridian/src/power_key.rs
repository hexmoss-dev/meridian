//! The power button where no shell takes it from logind, as on the login
//! screen: Meridian keeps logind from acting on it and suspends or powers
//! off as the power settings ask. Should logind refuse, the displays
//! go dark. On a phone or a tablet with the shell running, the button acts
//! as it is let go of, and held a second opens the shell's power menu.

use std::{os::fd::OwnedFd, sync::mpsc, time::Duration};

use crate::{seat::keyboard::Keycode, session, settings::ShellAction, state::State};
use calloop::{
    LoopHandle, RegistrationToken, channel,
    timer::{TimeoutAction, Timer},
};
use meridian_config::groups::{LidClose, PowerButton};
use zbus::Connection;

const HELD_FOR_MENU: Duration = Duration::from_secs(1);

/// The power button down on a phone or a tablet, waiting to be let go of
/// or held long enough for the power menu, which it no longer waits for
/// once it opened.
#[derive(Debug)]
pub struct PowerHeld {
    code: Keycode,
    waiting: Option<RegistrationToken>,
    menu_opened: bool,
}

const LOGIND: &str = "org.freedesktop.login1";
const LOGIND_PATH: &str = "/org/freedesktop/login1";
const LOGIND_MANAGER: &str = "org.freedesktop.login1.Manager";

/// The button, held from logind by a thread of its own that asks logind
/// for what each press does. Dropped, the thread ends and logind has the
/// button back.
#[derive(Debug)]
pub struct PowerKey {
    presses: mpsc::Sender<PowerButton>,
}

impl PowerKey {
    /// Takes the button from logind on the system bus at `address`, or the
    /// system's own with none.
    pub fn start(handle: &LoopHandle<'static, State>, address: Option<String>) -> Option<Self> {
        let (refused, told) = channel::channel();
        handle
            .insert_source(told, |event, (), state| {
                if let channel::Event::Msg(()) = event {
                    state.darken();
                }
            })
            .inspect_err(|error| tracing::warn!("cannot take the power button: {error}"))
            .ok()?;
        let (presses, heard) = mpsc::channel();
        std::thread::Builder::new()
            .name("power key".to_owned())
            .spawn(move || {
                let Some(bus) = session::system_bus(address.as_deref()) else {
                    return;
                };
                let _held = match inhibit(&bus) {
                    Ok(held) => held,
                    Err(error) => {
                        tracing::warn!("the power button is left to logind: {error}");
                        return;
                    }
                };
                for button in heard {
                    if !ask(&bus, button) {
                        let _ = refused.send(());
                    }
                }
            })
            .inspect_err(|error| tracing::warn!("cannot take the power button: {error}"))
            .ok()?;
        Some(Self { presses })
    }
}

fn inhibit(bus: &Connection) -> zbus::Result<OwnedFd> {
    let held: zbus::OwnedFd = zbus::block_on(bus.call_method(
        Some(LOGIND),
        LOGIND_PATH,
        Some(LOGIND_MANAGER),
        "Inhibit",
        &(
            "handle-power-key:handle-suspend-key:handle-lid-switch",
            "Meridian",
            "Power, sleep, and lid events follow Meridian's settings",
            "block",
        ),
    ))?
    .body()
    .deserialize()?;
    Ok(held.into())
}

fn ask(bus: &Connection, button: PowerButton) -> bool {
    let method = match button {
        PowerButton::Suspend => "Suspend",
        PowerButton::PowerOff => "PowerOff",
    };
    zbus::block_on(bus.call_method(
        Some(LOGIND),
        LOGIND_PATH,
        Some(LOGIND_MANAGER),
        method,
        &(true,),
    ))
    .inspect_err(|error| {
        tracing::warn!("{method} failed, so the displays only go dark: {error}");
    })
    .is_ok()
}

impl State {
    pub(crate) fn power_button(&mut self) {
        let handheld = self.shell.desktop.behaviour.handheld;
        if handheld && self.protocols.idle.pressed_in_the_dark {
            return;
        }
        match &self.keys.power_key {
            Some(_) if handheld => self.darken(),
            Some(power_key) => {
                let _ = power_key
                    .presses
                    .send(self.shell.desktop.behaviour.power_button);
            }
            None if handheld && self.locked() => self.darken(),
            None => self
                .runtime
                .shell_actions
                .activate(ShellAction::PowerButton.name()),
        }
    }

    pub(crate) fn power_waits(&self) -> bool {
        self.shell.desktop.behaviour.handheld
            && self.keys.power_key.is_none()
            && !self.protocols.idle.pressed_in_the_dark
    }

    pub(crate) fn power_pressed(&mut self, code: Keycode) {
        let waiting = if self.locked() {
            None
        } else {
            self.loop_handle
                .insert_source(Timer::from_duration(HELD_FOR_MENU), |_, (), state| {
                    state.power_held_long();
                    TimeoutAction::Drop
                })
                .inspect_err(|error| {
                    tracing::warn!("the power button's hold is not timed: {error}");
                })
                .ok()
        };
        let held = PowerHeld {
            code,
            waiting,
            menu_opened: false,
        };
        if let Some(waiting) = self
            .keys
            .power_held
            .replace(held)
            .and_then(|held| held.waiting)
        {
            self.loop_handle.remove(waiting);
        }
    }

    fn power_held_long(&mut self) {
        if let Some(held) = &mut self.keys.power_held {
            held.waiting = None;
            held.menu_opened = true;
            self.runtime
                .shell_actions
                .activate(ShellAction::PowerMenu.name());
        }
    }

    pub(crate) fn power_released(&mut self, code: Keycode) {
        let Some(held) = self.keys.power_held.take_if(|held| held.code == code) else {
            return;
        };
        if let Some(waiting) = held.waiting {
            self.loop_handle.remove(waiting);
        }
        if !held.menu_opened {
            self.power_button();
        }
    }

    pub(crate) fn suspend_key(&mut self) {
        match &self.keys.power_key {
            Some(power_key) => {
                let _ = power_key.presses.send(PowerButton::Suspend);
            }
            None => self
                .runtime
                .shell_actions
                .activate(ShellAction::SuspendKey.name()),
        }
    }

    pub(crate) fn lid_close_action(&mut self) {
        match self.shell.desktop.behaviour.lid_close {
            LidClose::Suspend => match &self.keys.power_key {
                Some(power_key) => {
                    let _ = power_key.presses.send(PowerButton::Suspend);
                }
                None => self
                    .runtime
                    .shell_actions
                    .activate(ShellAction::LidClose.name()),
            },
            LidClose::Lock => {
                if self.keys.power_key.is_some() {
                    self.darken();
                } else {
                    self.runtime
                        .shell_actions
                        .activate(ShellAction::LidClose.name());
                }
            }
            LidClose::Nothing => {}
        }
    }

    pub(crate) fn darken(&mut self) {
        for output in self.shell.outputs.clone() {
            self.set_lit(&output, false);
        }
        self.queue_frame();
    }
}
