//! A display plugged in by cable whose brightness is set over DDC/CI. The
//! bus is slow, so a level set while another is still being written waits
//! and only the last one is written; a display that keeps failing is left
//! in backoff instead of polling it repeatedly.

use std::{
    cell::{Cell, RefCell},
    io,
    rc::Rc,
    time::{Duration, Instant},
};

use std::path::PathBuf;

use meridian_daemon::ddc_protocol;

use crate::ddc::{self, Channel, Device, Found};

/// High-level luminance operations over either a direct I²C channel or
/// `meridian-ddc-helper`.
pub trait BrightnessIo: Send + 'static {
    fn brightness(&mut self) -> io::Result<(u16, u16)>;
    fn set_brightness(&mut self, value: u16) -> io::Result<()>;
}

impl<C: Channel + Send + 'static> BrightnessIo for C {
    fn brightness(&mut self) -> io::Result<(u16, u16)> {
        ddc::brightness(self)
    }

    fn set_brightness(&mut self, value: u16) -> io::Result<()> {
        ddc::set_brightness(self, value)
    }
}

/// Talks to `meridian-ddc-helper` over its Unix socket for one connector.
pub struct HelperClient {
    connector: String,
    socket: PathBuf,
}

impl HelperClient {
    fn new(connector: String) -> Self {
        Self::at(connector, ddc_protocol::socket_path())
    }

    fn at(connector: String, socket: PathBuf) -> Self {
        Self { connector, socket }
    }

    fn probe_brightness(&mut self) -> io::Result<Option<(u16, u16)>> {
        let response = match ddc_protocol::exchange(
            &self.socket,
            &ddc_protocol::Request::Get {
                connector: self.connector.clone(),
            },
        ) {
            Ok(response) => response,
            Err(error) if error.is_unavailable() => return Ok(None),
            Err(error) => return Err(error.into_io_error()),
        };
        if response.ok
            && let (Some(current), Some(max)) = (response.current, response.max)
        {
            if max == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "DDC helper reported zero max brightness",
                ));
            }
            Ok(Some((current, max)))
        } else {
            Err(response.into_io_error())
        }
    }
}

impl BrightnessIo for HelperClient {
    fn brightness(&mut self) -> io::Result<(u16, u16)> {
        let response = ddc_protocol::exchange(
            &self.socket,
            &ddc_protocol::Request::Get {
                connector: self.connector.clone(),
            },
        )
        .map_err(ddc_protocol::ExchangeError::into_io_error)?;
        if response.ok
            && let (Some(current), Some(max)) = (response.current, response.max)
        {
            if max == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "DDC helper reported zero max brightness",
                ));
            }
            Ok((current, max))
        } else {
            Err(response.into_io_error())
        }
    }

    fn set_brightness(&mut self, value: u16) -> io::Result<()> {
        let response = ddc_protocol::exchange(
            &self.socket,
            &ddc_protocol::Request::Set {
                connector: self.connector.clone(),
                value,
            },
        )
        .map_err(ddc_protocol::ExchangeError::into_io_error)?;
        if response.ok {
            Ok(())
        } else {
            Err(response.into_io_error())
        }
    }
}

/// Uses `meridian-ddc-helper` when its socket is present, falling back to
/// direct I²C access otherwise.
pub enum Transport {
    Helper(HelperClient),
    Direct(Device),
}

impl BrightnessIo for Transport {
    fn brightness(&mut self) -> io::Result<(u16, u16)> {
        match self {
            Self::Helper(client) => client.brightness(),
            Self::Direct(device) => ddc::brightness(device),
        }
    }

    fn set_brightness(&mut self, value: u16) -> io::Result<()> {
        match self {
            Self::Helper(client) => client.set_brightness(value),
            Self::Direct(device) => ddc::set_brightness(device, value),
        }
    }
}

/// Failures in a row after which a display rests.
const FAILURES: u32 = 3;
const REST: Duration = Duration::from_secs(30);
/// A level set within this long is taken as the display's own: a key held
/// down would ask between its steps, and a display still acting on a level
/// can answer with the one before.
const TAKEN_AS_SET: Duration = Duration::from_secs(1);

type Waiting = Vec<Box<dyn FnOnce(bool)>>;

pub struct External<C = Transport> {
    pub connector: String,
    max: Cell<u16>,
    value: Cell<u16>,
    written: Cell<Option<u16>>,
    device: RefCell<Option<C>>,
    wanted: Cell<Option<u16>>,
    failures: Cell<u32>,
    resting_until: Cell<Option<Instant>>,
    set_at: Cell<Option<Instant>>,
    waiting: RefCell<Option<Waiting>>,
}

impl External {
    /// Asks the display its brightness via `meridian-ddc-helper`, falling back
    /// to direct I²C access only when the helper socket is absent.
    pub async fn probe(found: Found) -> io::Result<Self> {
        let connector = found.connector.clone();
        let (device, value, max) = meridian_loop::off_thread(move || -> io::Result<_> {
            let mut helper = HelperClient::new(found.connector.clone());
            if let Some((value, max)) = helper.probe_brightness()? {
                return Ok((Transport::Helper(helper), value, max));
            }
            let opened = ddc::open_devices(&found.devices)?;
            let ((_, device), (value, max)) = ddc::try_channels(opened, |(path, device)| {
                ddc::brightness_once(device).map_err(|error| {
                    io::Error::new(error.kind(), format!("{}: {error}", path.display()))
                })
            })?;
            Ok((Transport::Direct(device), value, max))
        })
        .await
        .map_err(|_| io::Error::other("the probe panicked"))??;
        Ok(Self::new(connector, device, value, max))
    }
}

impl<C: BrightnessIo> External<C> {
    fn new(connector: String, device: C, value: u16, max: u16) -> Self {
        Self {
            connector,
            max: Cell::new(max),
            value: Cell::new(value.min(max)),
            written: Cell::default(),
            device: RefCell::new(Some(device)),
            wanted: Cell::default(),
            failures: Cell::default(),
            resting_until: Cell::default(),
            set_at: Cell::default(),
            waiting: RefCell::default(),
        }
    }

    pub fn level(&self) -> f64 {
        let max = self.max.get();
        if max == 0 {
            return 0.0;
        }
        (f64::from(self.value.get()) / f64::from(max)).clamp(0.0, 1.0)
    }

    fn just_set(&self) -> bool {
        self.set_at
            .get()
            .is_some_and(|at| at.elapsed() < TAKEN_AS_SET)
    }

    pub fn set(self: &Rc<Self>, level: f64) {
        let value = (level.clamp(0.0, 1.0) * f64::from(self.max.get())).round() as u16;
        let just_set = self.just_set();
        self.value.set(value);
        self.set_at.set(Some(Instant::now()));
        if just_set && self.written.get() == Some(value) && self.device.borrow().is_some() {
            return;
        }
        self.wanted.set(Some(value));
        self.write();
    }

    /// Runs `then` with the level the display has: asked first, unless it
    /// was set just now, as by the key before this one.
    pub fn before_step(self: &Rc<Self>, then: impl FnOnce() + 'static) {
        if self.just_set() {
            then();
        } else {
            self.ask(move |_| then());
        }
    }

    /// Its HDR was switched: the level last set says nothing of this mode's.
    pub fn switched(&self) {
        self.set_at.set(None);
        self.written.set(None);
    }

    /// Asks the display its brightness, then runs `then` with whether its
    /// answer was taken. A level being written or set meanwhile stands over
    /// any answer, as what the display is about to have.
    pub fn ask(self: &Rc<Self>, then: impl FnOnce(bool) + 'static) {
        if let Some(waiting) = self.waiting.borrow_mut().as_mut() {
            waiting.push(Box::new(then));
            return;
        }
        let device = if self.resting() {
            None
        } else {
            self.device.take()
        };
        let Some(mut device) = device else {
            then(false);
            return;
        };
        self.waiting.replace(Some(vec![Box::new(then)]));
        let display = Rc::clone(self);
        meridian_loop::spawn(async move {
            let asked = meridian_loop::off_thread(move || {
                let answer = device.brightness();
                (device, answer)
            })
            .await;
            let mut taken = false;
            if let Ok((device, answer)) = asked {
                display.device.replace(Some(device));
                match answer {
                    Ok((value, max)) if display.wanted.get().is_none() => {
                        display.max.set(max);
                        display.value.set(value.min(max));
                        display.written.set(None);
                        taken = true;
                    }
                    Ok(_) => {}
                    Err(error) => {
                        let connector = &display.connector;
                        tracing::debug!("{connector} did not tell its brightness: {error}");
                    }
                }
                display.write();
            }
            for then in display.waiting.take().into_iter().flatten() {
                then(taken);
            }
        });
    }

    fn resting(&self) -> bool {
        self.resting_until
            .get()
            .is_some_and(|until| Instant::now() < until)
    }

    fn write(self: &Rc<Self>) {
        if self.resting() {
            return;
        }
        let Some(device) = self.device.take() else {
            return;
        };
        let Some(value) = self.wanted.take() else {
            self.device.replace(Some(device));
            return;
        };
        let display = Rc::clone(self);
        meridian_loop::spawn(async move {
            let (mut device, mut value) = (device, value);
            loop {
                let written = meridian_loop::off_thread(move || {
                    let result = device.set_brightness(value);
                    (device, result)
                })
                .await;
                let Ok((back, result)) = written else {
                    return;
                };
                device = back;
                let succeeded = result.is_ok();
                display.wrote(value, result);
                match display.wanted.take() {
                    Some(next) if !display.resting() && (!succeeded || next != value) => {
                        value = next;
                    }
                    _ => break,
                }
            }
            display.device.replace(Some(device));
        });
    }

    fn wrote(&self, value: u16, result: std::io::Result<()>) {
        let Err(error) = result else {
            self.failures.set(0);
            self.written.set(Some(value));
            return;
        };
        self.written.set(None);
        let failures = self.failures.get() + 1;
        self.failures.set(failures);
        if failures >= FAILURES {
            self.failures.set(0);
            self.resting_until.set(Some(Instant::now() + REST));
            tracing::warn!(
                "{} did not take its brightness {failures} times, left alone for {}s: {error}",
                self.connector,
                REST.as_secs()
            );
        }
    }
}

#[cfg(test)]
mod tests;
