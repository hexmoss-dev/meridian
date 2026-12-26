use std::sync::{Arc, Mutex, PoisonError};

use meridian_loop::bus::Calls;
use zbus::{Connection, fdo, message::Header};

use super::{Shared, Target};
use crate::caller;

pub(super) const PATH: &str = "/org/hexmoss/meridian/Brightness";
pub(super) const INTERFACE: &str = "org.hexmoss.meridian.Brightness";

#[derive(Default)]
pub(super) struct ReportedState {
    pub(super) available: bool,
    pub(super) brightness: f64,
    pub(super) displays: Vec<(String, f64, bool)>,
    pub(super) set_by_hand: (u32, f64),
}

pub(super) struct Served {
    calls: Calls<Shared>,
    told: Arc<Mutex<ReportedState>>,
}

impl Served {
    pub(super) fn new(calls: Calls<Shared>, told: Arc<Mutex<ReportedState>>) -> Self {
        Self { calls, told }
    }

    fn told<T>(&self, read: impl FnOnce(&ReportedState) -> T) -> T {
        read(&self.told.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

#[zbus::interface(name = "org.hexmoss.meridian.Brightness")]
impl Served {
    async fn set_brightness(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
        brightness: f64,
    ) -> fdo::Result<()> {
        caller::require_unsandboxed(connection, &header).await?;
        let brightness = finite(brightness)?;
        self.calls
            .run(move |shared| {
                shared.set(Target::Main, brightness, true);
            })
            .await
    }

    /// A level by the light, and how many times the caller knew the
    /// brightness was set by hand.
    async fn set_automatic_brightness(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
        brightness: f64,
        times_set_by_hand: u32,
    ) -> fdo::Result<()> {
        caller::require_unsandboxed(connection, &header).await?;
        let brightness = finite(brightness)?;
        self.calls
            .run(move |shared| {
                // Set by hand since it went out, it comes too late.
                if times_set_by_hand == shared.set_by_hand.get().0 {
                    shared.set(Target::Main, brightness, false);
                }
            })
            .await
    }

    async fn set_display_brightness(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
        display: String,
        brightness: f64,
    ) -> fdo::Result<()> {
        caller::require_unsandboxed(connection, &header).await?;
        let brightness = finite(brightness)?;
        self.calls
            .ask(move |shared, answer| {
                let target = match display.as_str() {
                    "" | "*" | "all" => Target::All,
                    name => Target::Named(name),
                };
                answer.give(if shared.set(target, brightness, true) {
                    Ok(())
                } else {
                    Err(no_display(&display))
                });
            })
            .await?
    }

    /// By a step from where the main display is.
    async fn step_brightness(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
        step: f64,
    ) -> fdo::Result<f64> {
        caller::require_unsandboxed(connection, &header).await?;
        let step = finite(step)?;
        self.calls
            .ask(move |shared, answer| shared.step(None, step, answer))
            .await?
    }

    /// By a step from where that display is.
    async fn step_display_brightness(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
        display: String,
        step: f64,
    ) -> fdo::Result<f64> {
        caller::require_unsandboxed(connection, &header).await?;
        let step = finite(step)?;
        self.calls
            .ask(move |shared, answer| shared.step(Some(display), step, answer))
            .await?
    }

    #[zbus(property)]
    fn available(&self) -> bool {
        self.told(|told| told.available)
    }

    #[zbus(property)]
    fn brightness(&self) -> f64 {
        self.told(|told| told.brightness)
    }

    #[zbus(property)]
    fn displays(&self) -> Vec<(String, f64, bool)> {
        self.told(|told| told.displays.clone())
    }

    #[zbus(property)]
    fn set_by_hand(&self) -> (u32, f64) {
        self.told(|told| told.set_by_hand)
    }
}

pub(super) fn no_display(name: &str) -> fdo::Error {
    fdo::Error::InvalidArgs(format!("no display {name}"))
}

fn finite(value: f64) -> fdo::Result<f64> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(fdo::Error::InvalidArgs(format!("{value} is no level")))
    }
}
