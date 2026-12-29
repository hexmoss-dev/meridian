//! One meridian-lock a session: it owns its name on the session bus, and a
//! second start asks it over the bus to lock, waiting for the unlock, or
//! to stay as the daemon.

use zbus::{
    Connection,
    fdo::{self, DBusProxy, RequestNameFlags},
    message::Header,
    names::{BusName, UniqueName},
    proxy::CacheProperties,
};

const NAME: &str = "org.hexmoss.meridian.Lock";
const PATH: &str = "/org/hexmoss/meridian/Lock";
/// Caps concurrent D-Bus callers waiting on unlock so a runaway client
/// cannot grow the request channel or waiter queue without bound.
pub const MAX_WAITING_LOCK_CALLERS: usize = 64;

/// What a start of meridian-lock asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asked {
    Lock,
    Daemon,
}

/// Why a request to the running `meridian-lock` instance failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum InstanceError {
    #[error("meridian-lock is already running")]
    AlreadyRunning,
    #[error("too many callers are waiting for unlock")]
    LimitsExceeded,
    #[error("{0}")]
    Failed(String),
}

/// How a request went: the error the start that asked prints, when it failed.
pub type Answer = Result<(), InstanceError>;

/// A request of another start, answered once it is done.
pub struct Request {
    pub asked: Asked,
    pub answer: async_channel::Sender<Answer>,
}

/// What the session bus said of the name.
pub enum Served {
    /// This one owns it, and hears the requests of later starts.
    Owner(zbus::Connection),
    /// Another meridian-lock does.
    Running(zbus::Connection),
}

/// Hears requests at the lock's path and asks for its name, unless
/// another meridian-lock has it.
pub async fn serve(requests: async_channel::Sender<Request>) -> zbus::Result<Served> {
    let bus = meridian_loop::bus::session().await?;
    bus.object_server()
        .at(
            PATH,
            Lock {
                requests,
                is_sandboxed: meridian_desktop::access::sandboxed,
            },
        )
        .await?;
    // Not queued, it owns the name or is told another does.
    match bus
        .request_name_with_flags(NAME, RequestNameFlags::DO_NOT_QUEUE)
        .await
    {
        Ok(_) => Ok(Served::Owner(bus)),
        Err(zbus::Error::NameTaken) => Ok(Served::Running(bus)),
        Err(error) => Err(error),
    }
}

/// Unregisters the lock interface, waits for every in-flight reply to be
/// sent, and flushes the connection before the process exits.
pub async fn finish(bus: &zbus::Connection) {
    let iface = bus.object_server().interface::<_, Lock>(PATH).await.ok();
    let _ = bus.object_server().remove::<Lock, _>(PATH).await;
    let _ = bus.release_name(NAME).await;
    if let Some(iface) = iface {
        let _ = iface.get_mut().await;
    }
    let _ = bus.flush().await;
}

/// Asks the meridian-lock running for `asked`, until it is done.
pub async fn ask(bus: &zbus::Connection, asked: Asked) -> Answer {
    let method = match asked {
        Asked::Lock => "Lock",
        Asked::Daemon => "Daemon",
    };
    bus.call_method(Some(NAME), PATH, Some(NAME), method, &())
        .await
        .map(drop)
        .map_err(|error| {
            let message = meridian_loop::bus::error_message(&error)
                .map_or_else(|| error.to_string(), str::to_owned);
            InstanceError::Failed(message)
        })
}

struct Lock {
    requests: async_channel::Sender<Request>,
    is_sandboxed: fn(u32) -> bool,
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

#[zbus::interface(name = "org.hexmoss.meridian.Lock")]
impl Lock {
    /// Locks the session, answering once it is unlocked.
    async fn lock(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<()> {
        require_unsandboxed(connection, &header, self.is_sandboxed).await?;
        self.ask(Asked::Lock).await
    }

    /// Stays running, locking when idle, before sleep and when the session
    /// manager asks.
    async fn daemon(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<()> {
        require_unsandboxed(connection, &header, self.is_sandboxed).await?;
        self.ask(Asked::Daemon).await
    }
}

impl Lock {
    async fn ask(&self, asked: Asked) -> fdo::Result<()> {
        let (answer, answered) = async_channel::bounded(1);
        let ended = || fdo::Error::Failed("meridian-lock ended".to_owned());
        let too_many =
            || fdo::Error::LimitsExceeded("too many callers are waiting for unlock".to_owned());
        self.requests
            .try_send(Request { asked, answer })
            .map_err(|error| match error {
                async_channel::TrySendError::Full(_) => too_many(),
                async_channel::TrySendError::Closed(_) => ended(),
            })?;
        answered
            .recv()
            .await
            .map_err(|_| ended())?
            .map_err(|error| match error {
                InstanceError::LimitsExceeded => too_many(),
                error => fdo::Error::Failed(error.to_string()),
            })
    }
}

#[cfg(test)]
mod tests;
