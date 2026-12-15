//! The login session as systemd-logind keeps it: requests to lock and
//! unlock it, and a say in when the machine goes to sleep. Nothing waits
//! for logind's answers: the lock is drawn by the same loop, and logind is
//! slowest just as the machine wakes.

use meridian_locale::tr;
use std::{cell::RefCell, os::fd::OwnedFd, pin::pin, rc::Rc};

use futures_util::{Stream, StreamExt};
use meridian_loop::bus::{self, Properties};
use zbus::{
    Connection, Message,
    zvariant::{self, OwnedObjectPath, OwnedValue},
};

const SERVICE: &str = "org.freedesktop.login1";
const MANAGER_PATH: &str = "/org/freedesktop/login1";
const MANAGER: &str = "org.freedesktop.login1.Manager";
const SESSION: &str = "org.freedesktop.login1.Session";

pub struct Handlers {
    pub lock: Box<dyn Fn()>,
    pub unlock: Box<dyn Fn()>,
    /// The session went to the background, the login screen or another
    /// terminal in front.
    pub left: Box<dyn Fn()>,
    /// The machine is about to sleep, and waits until
    /// [`Logind::allow_sleep`], or until logind runs out of patience.
    pub sleeping: Box<dyn Fn()>,
    /// The machine woke from sleep.
    pub woke: Box<dyn Fn()>,
    /// logind's `BlockInhibited` set changed.
    pub inhibited_changed: Box<dyn Fn()>,
}

#[derive(Default)]
struct DelaySlot {
    fd: Option<OwnedFd>,
    delaying: bool,
    generation: u64,
}

impl DelaySlot {
    fn begin(&mut self) -> Option<u64> {
        if self.fd.is_some() || self.delaying {
            return None;
        }
        self.delaying = true;
        Some(self.generation)
    }

    fn finish(&mut self, started: u64, fd: Option<OwnedFd>) -> bool {
        self.delaying = false;
        if started != self.generation {
            return false;
        }
        if let Some(fd) = fd {
            self.fd = Some(fd);
            return true;
        }
        false
    }

    fn allow(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.fd = None;
    }
}

pub struct Logind {
    bus: Connection,
    session: Option<String>,
    sleep_delay: RefCell<DelaySlot>,
    listening: RefCell<Option<meridian_loop::Task>>,
}

impl Logind {
    /// None without a system bus, which is warned about.
    pub async fn start(handlers: Handlers) -> Option<Rc<Self>> {
        let bus = bus::system()
            .await
            .inspect_err(|error| {
                tracing::warn!("no system bus to hear about sleep or lock requests on: {error}");
            })
            .ok()?;
        // Only logind itself is heard: a request to unlock from anyone
        // else is not one.
        let signals = bus::signals_of(&bus, SERVICE)
            .await
            .inspect_err(|error| {
                tracing::warn!("cannot hear about sleep or lock requests: {error}");
            })
            .ok()?;
        // "auto" is the caller's own session, or the user's graphical one
        // for a process started outside any.
        let session =
            call::<OwnedObjectPath>(&bus, MANAGER_PATH, MANAGER, "GetSession", &("auto",))
                .await
                .inspect_err(|error| {
                    tracing::warn!("no login session to lock on request: {error}");
                })
                .ok()
                .map(|session| session.as_str().to_owned());
        let logind = Rc::new(Self {
            bus,
            session,
            sleep_delay: RefCell::default(),
            listening: RefCell::default(),
        });
        let listening = meridian_loop::Task::start(listen(
            Rc::downgrade(&logind),
            logind.session.clone(),
            signals,
            handlers,
        ));
        logind.listening.replace(Some(listening));
        logind.delay_sleep();
        Some(logind)
    }

    fn delay_sleep(self: &Rc<Self>) {
        let Some(generation) = self.sleep_delay.borrow_mut().begin() else {
            return;
        };
        let (bus, logind) = (self.bus.clone(), Rc::downgrade(self));
        meridian_loop::spawn(async move {
            let why = tr!("lock-the-screen-before-the-system");
            let taken = call::<zvariant::OwnedFd>(
                &bus,
                MANAGER_PATH,
                MANAGER,
                "Inhibit",
                &("sleep", "Meridian", why.as_str(), "delay"),
            )
            .await;
            let Some(logind) = logind.upgrade() else {
                return;
            };
            let fd = match taken {
                Ok(fd) => Some(fd.into()),
                Err(error) => {
                    tracing::warn!("cannot hold sleep off until the screen is locked: {error}");
                    None
                }
            };
            logind.sleep_delay.borrow_mut().finish(generation, fd);
        });
    }

    pub fn allow_sleep(&self) {
        self.sleep_delay.borrow_mut().allow();
    }

    /// Whether the session is left locked: set by a lock that ended without
    /// unlocking it, as one that crashed does.
    pub async fn locked_hint(&self) -> bool {
        let Some(session) = &self.session else {
            return false;
        };
        self.property::<bool>(session, SESSION, "LockedHint")
            .await
            .unwrap_or(false)
    }

    pub fn set_locked_hint(&self, locked: bool) {
        let Some(session) = self.session.clone() else {
            return;
        };
        let bus = self.bus.clone();
        meridian_loop::spawn(async move {
            if let Err(error) =
                call::<()>(&bus, &session, SESSION, "SetLockedHint", &(locked,)).await
            {
                tracing::debug!("logind kept no locked hint: {error}");
            }
        });
    }

    /// Whether the machine may be suspended: not while something holds
    /// idleness or sleep off through logind, nor while the session is in
    /// the background, another one in front in use. The session is taken as
    /// in front when logind cannot say.
    pub async fn may_suspend(&self) -> bool {
        if let Some(session) = &self.session
            && !self
                .property::<bool>(session, SESSION, "Active")
                .await
                .unwrap_or(true)
        {
            return false;
        }
        !self
            .property::<String>(MANAGER_PATH, MANAGER, "BlockInhibited")
            .await
            .is_some_and(|what| blocks_suspend(&what))
    }

    async fn property<T: TryFrom<OwnedValue>>(
        &self,
        path: &str,
        interface: &str,
        name: &str,
    ) -> Option<T> {
        let value: OwnedValue = call(&self.bus, path, bus::PROPERTIES, "Get", &(interface, name))
            .await
            .ok()?;
        T::try_from(value).ok()
    }

    pub async fn try_suspend(&self) -> bool {
        match call::<()>(&self.bus, MANAGER_PATH, MANAGER, "Suspend", &(false,)).await {
            Ok(()) => true,
            Err(error) => {
                tracing::warn!("the machine did not suspend when idle: {error}");
                false
            }
        }
    }
}

fn blocks_suspend(block_inhibited: &str) -> bool {
    block_inhibited
        .split(':')
        .any(|what| matches!(what, "idle" | "sleep"))
}

async fn listen(
    logind: std::rc::Weak<Logind>,
    session: Option<String>,
    signals: impl Stream<Item = Message>,
    handlers: Handlers,
) {
    let mut signals = pin!(signals);
    while let Some(signal) = signals.next().await {
        let header = signal.header();
        let (Some(path), Some(interface), Some(member)) =
            (header.path(), header.interface(), header.member())
        else {
            continue;
        };
        let ours = session.as_deref() == Some(path.as_str());
        match (interface.as_str(), member.as_str()) {
            (MANAGER, "PrepareForSleep") if path.as_str() == MANAGER_PATH => {
                let Some((starting,)) = bus::body::<(bool,)>(&signal) else {
                    continue;
                };
                if starting {
                    (handlers.sleeping)();
                } else {
                    if let Some(logind) = logind.upgrade() {
                        logind.delay_sleep();
                    }
                    (handlers.woke)();
                }
            }
            (bus::PROPERTIES, "PropertiesChanged") if path.as_str() == MANAGER_PATH => {
                let changed = bus::body::<(String, Properties, Vec<String>)>(&signal).is_some_and(
                    |(of, changed, invalidated)| {
                        of == MANAGER
                            && (changed.contains_key("BlockInhibited")
                                || invalidated.iter().any(|name| name == "BlockInhibited"))
                    },
                );
                if changed {
                    (handlers.inhibited_changed)();
                }
            }
            (bus::PROPERTIES, "PropertiesChanged") if ours => {
                let active = bus::body::<(String, Properties, Vec<String>)>(&signal)
                    .filter(|(of, _, _)| of == SESSION)
                    .and_then(|(_, changed, _)| bus::get::<bool>(&changed, "Active"));
                if active == Some(false) {
                    (handlers.left)();
                }
            }
            (SESSION, "Lock") if ours => (handlers.lock)(),
            (SESSION, "Unlock") if ours => (handlers.unlock)(),
            _ => {}
        }
    }
}

async fn call<R: serde::de::DeserializeOwned + zvariant::Type>(
    bus: &Connection,
    path: &str,
    interface: &str,
    method: &str,
    body: &(impl serde::Serialize + zvariant::DynamicType),
) -> zbus::Result<R> {
    bus.call_method(Some(SERVICE), path, Some(interface), method, body)
        .await?
        .body()
        .deserialize()
}

#[cfg(test)]
mod tests {
    use std::os::unix::net::UnixStream;

    use super::*;

    #[test]
    fn delay_slot_drops_late_fd_after_allow_sleep() {
        let mut slot = DelaySlot::default();
        let started = slot.begin().expect("starts delay request");
        assert!(slot.begin().is_none(), "concurrent request skipped");

        slot.allow();

        let fd = OwnedFd::from(UnixStream::pair().expect("socket pair").0);
        assert!(!slot.finish(started, Some(fd)));
        assert!(slot.fd.is_none());

        let next = slot.begin().expect("re-acquires after wake");
        let fd = OwnedFd::from(UnixStream::pair().expect("socket pair").0);
        assert!(slot.finish(next, Some(fd)));
        assert!(slot.fd.is_some());
    }

    #[test]
    fn blocks_suspend_checks_idle_and_sleep_inhibitors() {
        assert!(!blocks_suspend(""));
        assert!(!blocks_suspend("handle-power-key:handle-lid-switch"));
        assert!(blocks_suspend("idle"));
        assert!(blocks_suspend("sleep"));
        assert!(blocks_suspend("handle-power-key:sleep:shutdown"));
    }
}
