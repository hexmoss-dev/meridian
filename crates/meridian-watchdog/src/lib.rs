//! Tells systemd that a part of the session is up, and that it is alive
//! while its main loop runs. A loop stuck for longer than the unit's
//! `WatchdogSec` stops the heartbeats, and systemd ends the part and starts
//! it again, as it does one that crashed.

use std::{
    env,
    ffi::{OsStr, OsString},
    io,
    os::{
        linux::net::SocketAddrExt,
        unix::{
            ffi::OsStrExt,
            net::{SocketAddr, UnixDatagram},
        },
    },
    time::{Duration, Instant},
};

/// What systemd tells the part itself, kept out of the environment of what
/// the part starts: an app, a helper, is not the part.
pub const VARIABLES: [&str; 3] = ["NOTIFY_SOCKET", "WATCHDOG_USEC", "WATCHDOG_PID"];

/// Says the part is ready and, when its unit has a watchdog, sends the
/// heartbeats from the thread's loop from now on. Outside a unit it
/// does nothing.
pub fn ready() {
    let Some(socket) = env::var_os("NOTIFY_SOCKET") else {
        return;
    };
    let pid = env::var("WATCHDOG_PID").ok();
    let own = std::process::id();
    if !for_this_process(pid.as_deref(), own) {
        return;
    }
    tell(&socket, "READY=1");
    let every = heartbeat(
        env::var("WATCHDOG_USEC").ok().as_deref(),
        pid.as_deref(),
        own,
    );
    if let Some(every) = every {
        meridian_loop::every(every, move || tell(&socket, "WATCHDOG=1")).keep();
    }
}

/// A part whose loop has no timers it adds: beats as it comes round.
pub struct Heart {
    socket: Option<OsString>,
    every: Option<Duration>,
    last: Instant,
}

impl Heart {
    /// Says the part is ready. Outside a unit, beating does nothing.
    pub fn start() -> Self {
        let socket = env::var_os("NOTIFY_SOCKET");
        let usec = env::var("WATCHDOG_USEC").ok();
        let pid = env::var("WATCHDOG_PID").ok();
        Self::start_with(socket, usec.as_deref(), pid.as_deref(), std::process::id())
    }

    fn start_with(
        socket: Option<OsString>,
        usec: Option<&str>,
        pid: Option<&str>,
        own: u32,
    ) -> Self {
        if !for_this_process(pid, own) {
            return Self {
                socket: None,
                every: None,
                last: Instant::now(),
            };
        }
        if let Some(socket) = &socket {
            tell(socket, "READY=1");
        }
        Self {
            socket,
            every: heartbeat(usec, pid, own),
            last: Instant::now(),
        }
    }

    /// How often it is to beat; never outside a unit with a watchdog.
    pub fn every(&self) -> Option<Duration> {
        self.socket.as_ref().and(self.every)
    }

    /// Time remaining until the next heartbeat is due.
    pub fn until_beat(&self) -> Option<Duration> {
        self.every()
            .map(|every| every.saturating_sub(self.last.elapsed()))
    }

    /// Tells systemd the part is alive, if that is due.
    pub fn beat(&mut self) {
        if let (Some(socket), Some(every)) = (&self.socket, self.every)
            && self.last.elapsed() >= every
        {
            tell(socket, "WATCHDOG=1");
            self.last = Instant::now();
        }
    }
}

fn for_this_process(pid: Option<&str>, own: u32) -> bool {
    pid.is_none_or(|pid| pid.parse() == Ok(own))
}

/// How often to beat for a watchdog of `usec`, at twice the rate systemd
/// waits for, so that one late beat is not taken for a hang. None when there
/// is no watchdog, or it watches another process: a child of the part's
/// inherits the variables.
fn heartbeat(usec: Option<&str>, pid: Option<&str>, own: u32) -> Option<Duration> {
    let usec: u64 = usec?.parse().ok().filter(|&usec| usec > 0)?;
    if !for_this_process(pid, own) {
        return None;
    }
    Some(Duration::from_micros((usec / 2).max(1)))
}

fn tell(socket: &OsStr, state: &str) {
    if let Err(error) = send(socket, state) {
        tracing::warn!("cannot tell systemd {state}: {error}");
    }
}

fn send(socket: &OsStr, state: &str) -> io::Result<()> {
    let bytes = socket.as_bytes();
    let address = if let Some(name) = bytes.strip_prefix(b"@") {
        if name.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "empty abstract notify socket",
            ));
        }
        SocketAddr::from_abstract_name(name)?
    } else if bytes.starts_with(b"/") && bytes.len() > 1 {
        SocketAddr::from_pathname(socket)?
    } else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "notify socket must start with / or @",
        ));
    };
    let datagram = UnixDatagram::unbound()?;
    datagram.set_nonblocking(true)?;
    datagram.send_to_addr(state.as_bytes(), &address)?;
    Ok(())
}

#[cfg(test)]
mod tests;
