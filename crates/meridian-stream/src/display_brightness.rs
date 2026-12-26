//! The client's screen brightness as the stream display's, on the PC's session
//! bus for its brightness controls to show and set, from when the client tells
//! it until the stream ends.

use std::{io, os::fd::OwnedFd, sync::mpsc::Sender, thread};

use meridian_loop::Loop;
use zbus::{
    Connection,
    fdo::{self, DBusProxy, RequestNameFlags, RequestNameReply},
    message::Header,
    names::{BusName, UniqueName},
    object_server::SignalEmitter,
    proxy::CacheProperties,
};

const NAME: &str = "org.hexmoss.meridian.StreamDisplay";
const PATH: &str = "/org/hexmoss/meridian/StreamDisplay";

/// The stream display's brightness, on the bus while kept.
pub struct DisplayBrightness {
    told: async_channel::Sender<f32>,
    thread: Option<thread::JoinHandle<()>>,
}

impl DisplayBrightness {
    /// Puts `display` on the bus at the client's `level`. What the PC sets it
    /// to goes to `set`, waking `wake`.
    ///
    /// # Errors
    /// When the thread cannot be started.
    pub fn start(display: String, level: f32, set: Sender<f32>, wake: OwnedFd) -> io::Result<Self> {
        let (told, telling) = async_channel::unbounded();
        let shown = StreamDisplay {
            display,
            level: f64::from(level),
            set,
            wake,
            is_sandboxed: meridian_desktop::access::sandboxed,
        };
        let thread = thread::Builder::new()
            .name("brightness".to_owned())
            .spawn(move || {
                if let Err(error) = run(shown, telling) {
                    tracing::warn!("the client's brightness cannot be shown: {error}");
                }
            })?;
        Ok(Self {
            told,
            thread: Some(thread),
        })
    }

    /// The client's brightness was set there.
    pub fn tell(&self, level: f32) {
        // Only once the display is no longer shown.
        let _ = self.told.try_send(level);
    }
}

impl Drop for DisplayBrightness {
    fn drop(&mut self) {
        self.told.close();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn run(shown: StreamDisplay, told: async_channel::Receiver<f32>) -> io::Result<()> {
    let mut main_loop = Loop::new()?;
    meridian_loop::spawn(async move {
        if let Err(error) = show(shown, told).await {
            tracing::warn!("the client's brightness is not the PC's to set: {error}");
        }
        meridian_loop::quit();
    });
    main_loop.run()
}

async fn show(shown: StreamDisplay, told: async_channel::Receiver<f32>) -> zbus::Result<()> {
    let bus = zbus::connection::Builder::session()?
        .serve_at(PATH, shown)?
        .build()
        .await?;
    // Owned once the object is there, for whoever sees the name to read it.
    let reply = bus
        .request_name_with_flags(NAME, RequestNameFlags::DoNotQueue.into())
        .await?;
    if reply != RequestNameReply::PrimaryOwner {
        tracing::warn!("{NAME} is taken: the PC cannot set the client's brightness");
    }
    let shown = bus
        .object_server()
        .interface::<_, StreamDisplay>(PATH)
        .await?;
    while let Ok(level) = told.recv().await {
        let mut display = shown.get_mut().await;
        display.level = f64::from(level);
        if let Err(error) = display.brightness_changed(shown.signal_emitter()).await {
            tracing::warn!("the PC is not told the client's brightness: {error}");
        }
    }
    Ok(())
}

struct StreamDisplay {
    display: String,
    level: f64,
    set: Sender<f32>,
    wake: OwnedFd,
    is_sandboxed: fn(u32) -> bool,
}

impl StreamDisplay {
    fn apply_brightness(&mut self, brightness: f64) -> fdo::Result<()> {
        if !brightness.is_finite() {
            return Err(fdo::Error::InvalidArgs(format!(
                "{brightness} is not finite"
            )));
        }
        self.level = brightness.clamp(0.0, 1.0);
        if self.set.send(self.level as f32).is_ok() {
            let _ = rustix::io::write(&self.wake, &1_u64.to_ne_bytes());
        }
        Ok(())
    }
}

async fn require_unsandboxed(
    connection: &Connection,
    header: &Header<'_>,
    is_sandboxed: fn(u32) -> bool,
) -> fdo::Result<()> {
    let sender = header
        .sender()
        .map(UniqueName::as_str)
        .filter(|sender| !sender.is_empty())
        .ok_or_else(|| fdo::Error::AccessDenied("missing bus sender".to_owned()))?;
    let name = BusName::try_from(sender)
        .map_err(|error| fdo::Error::AccessDenied(format!("invalid bus sender: {error}")))?;
    let dbus = DBusProxy::builder(connection)
        .cache_properties(CacheProperties::No)
        .build()
        .await
        .map_err(|error| fdo::Error::AccessDenied(format!("cannot verify caller: {error}")))?;
    let pid = dbus
        .get_connection_unix_process_id(name)
        .await
        .map_err(|error| fdo::Error::AccessDenied(format!("cannot identify caller: {error}")))?;
    let sandboxed = meridian_loop::off_thread(move || is_sandboxed(pid))
        .await
        .unwrap_or(true);
    if sandboxed {
        return Err(fdo::Error::AccessDenied(
            "sandboxed callers are not permitted".to_owned(),
        ));
    }
    Ok(())
}

#[zbus::interface(name = "org.hexmoss.meridian.StreamDisplay")]
impl StreamDisplay {
    async fn set_brightness(
        &mut self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
        brightness: f64,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> fdo::Result<()> {
        require_unsandboxed(connection, &header, self.is_sandboxed).await?;
        self.apply_brightness(brightness)?;
        if let Err(error) = self.brightness_changed(&emitter).await {
            tracing::warn!("the PC is not told the client's brightness: {error}");
        }
        Ok(())
    }

    #[zbus(property)]
    fn display(&self) -> &str {
        &self.display
    }

    #[zbus(property)]
    fn brightness(&self) -> f64 {
        self.level
    }
}

#[cfg(test)]
mod tests;
