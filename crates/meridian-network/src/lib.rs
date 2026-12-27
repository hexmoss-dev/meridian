//! Whether the network reaches beyond this machine: a default route in
//! the kernel's routing table, and each change of the table as the kernel
//! tells of it. With `http`, what an address holds, fetched, and the TLS
//! settings other HTTP clients share.

#[cfg(feature = "http")]
mod http;

#[cfg(feature = "http")]
pub use http::{fetch, tls_config};

use std::{
    io,
    os::fd::{AsFd, BorrowedFd, OwnedFd},
};

use rustix::{
    io::Errno,
    net::{AddressFamily, SocketFlags, SocketType, netlink},
};

const ROUTE_GROUPS: u32 = 0x40 | 0x400;
const ERROR: u16 = 2;
const DONE: u16 = 3;
const NEW_ROUTE: u16 = 24;
const DELETED_ROUTE: u16 = 25;
const GET_ROUTE: u16 = 26;
const DUMP: u16 = 0x1 | 0x300;
#[cfg(test)]
const MAIN_TABLE: u8 = 254;
const LOCAL_TABLE: u8 = 255;
const RTA_TABLE: u16 = 15;
const UNICAST: u8 = 1;
/// The size of `nlmsghdr`, and of the `rtmsg` after it.
const HEADER: usize = 16;
const ROUTE: usize = 12;

/// Whether there is a default route that leads somewhere. When the table
/// cannot be read, the network is taken to be there, so that nothing
/// waits on a network this cannot see.
#[must_use]
pub fn online() -> bool {
    match default_route() {
        Ok(found) => found,
        Err(error) => {
            tracing::warn!("the routing table was not read: {error}");
            true
        }
    }
}

fn default_route() -> io::Result<bool> {
    let socket = socket()?;
    let mut request = Vec::with_capacity(HEADER + ROUTE);
    request.extend_from_slice(&u32::try_from(HEADER + ROUTE).unwrap_or(0).to_ne_bytes());
    request.extend_from_slice(&GET_ROUTE.to_ne_bytes());
    request.extend_from_slice(&DUMP.to_ne_bytes());
    // Its sequence number and port, then an rtmsg of any family.
    request.extend_from_slice(&[0; 8 + ROUTE]);
    rustix::net::send(&socket, &request, rustix::net::SendFlags::empty())?;
    let mut buffer = vec![0; 32 * 1024];
    let mut found = false;
    loop {
        let read = match rustix::io::read(&socket, &mut buffer) {
            Ok(read) => read,
            Err(Errno::INTR) => continue,
            Err(error) => return Err(error.into()),
        };
        for (kind, body) in messages(&buffer[..read]) {
            match kind {
                DONE => return Ok(found),
                ERROR => return Err(io::Error::other("the kernel refused the request")),
                _ => found |= is_default(kind, body),
            }
        }
        if read == 0 {
            return Ok(found);
        }
    }
}

/// What changed in the routing table since last read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Change {
    /// A route was added or taken away.
    pub routes: bool,
    /// A default route that leads somewhere was added, as when a network
    /// comes or another takes over.
    pub default_added: bool,
}

/// The routing table followed: each change of it is read off this.
pub struct Routes {
    socket: async_io::Async<OwnedFd>,
    buffer: Vec<u8>,
}

impl Routes {
    /// Follows the routing table from now on.
    ///
    /// # Errors
    /// When the kernel's netlink socket cannot be opened.
    pub fn follow() -> io::Result<Self> {
        let socket = socket()?;
        rustix::fs::fcntl_setfl(&socket, rustix::fs::OFlags::NONBLOCK)?;
        rustix::net::bind(&socket, &netlink::SocketAddrNetlink::new(0, ROUTE_GROUPS))?;
        Ok(Self {
            socket: async_io::Async::new(socket)?,
            buffer: vec![0; 32 * 1024],
        })
    }

    /// Reads what the kernel told since last asked. Changes told faster
    /// than they were read are lost, and any of them may have been one.
    ///
    /// # Errors
    /// When the socket can no longer be read.
    pub fn changed(&mut self) -> io::Result<Change> {
        let mut changed = Change::default();
        loop {
            match rustix::io::read(self.socket.get_ref(), &mut self.buffer) {
                Ok(0) | Err(Errno::AGAIN) => return Ok(changed),
                Ok(read) => {
                    for (kind, body) in messages(&self.buffer[..read]) {
                        changed.routes |= matches!(kind, NEW_ROUTE | DELETED_ROUTE);
                        changed.default_added |= is_default(kind, body);
                    }
                }
                Err(Errno::NOBUFS) => {
                    changed = Change {
                        routes: true,
                        default_added: true,
                    };
                }
                Err(Errno::INTR) => {}
                Err(error) => return Err(error.into()),
            }
        }
    }

    /// Waits for the next change of the table.
    ///
    /// # Errors
    /// When the socket can no longer be read.
    pub async fn next(&mut self) -> io::Result<Change> {
        loop {
            let changed = self.changed()?;
            if changed.routes {
                return Ok(changed);
            }
            self.socket.readable().await?;
        }
    }
}

impl AsFd for Routes {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.socket.get_ref().as_fd()
    }
}

fn socket() -> io::Result<OwnedFd> {
    Ok(rustix::net::socket_with(
        AddressFamily::NETLINK,
        SocketType::RAW,
        SocketFlags::CLOEXEC,
        // NETLINK_ROUTE is the default protocol.
        None,
    )?)
}

fn messages(read: &[u8]) -> impl Iterator<Item = (u16, &[u8])> {
    let mut rest = read;
    std::iter::from_fn(move || {
        let header = rest.get(..HEADER)?;
        let length = u32::from_ne_bytes([header[0], header[1], header[2], header[3]]) as usize;
        let kind = u16::from_ne_bytes([header[4], header[5]]);
        if length < HEADER || length > rest.len() {
            return None;
        }
        let body = &rest[HEADER..length];
        rest = rest.get(length.next_multiple_of(4)..).unwrap_or_default();
        Some((kind, body))
    })
}

fn route_table(body: &[u8], fallback: u8) -> u32 {
    let mut rest = body.get(ROUTE..).unwrap_or_default();
    while rest.len() >= 4 {
        let length = usize::from(u16::from_ne_bytes([rest[0], rest[1]]));
        let kind = u16::from_ne_bytes([rest[2], rest[3]]);
        if length < 4 || length > rest.len() {
            break;
        }
        if kind == RTA_TABLE && length >= 8 {
            return u32::from_ne_bytes([rest[4], rest[5], rest[6], rest[7]]);
        }
        rest = rest.get(length.next_multiple_of(4)..).unwrap_or_default();
    }
    u32::from(fallback)
}

fn is_default(kind: u16, body: &[u8]) -> bool {
    // rtmsg: family, destination length, source length, tos, table,
    // protocol, scope, type.
    if kind != NEW_ROUTE {
        return false;
    }
    let Some(route) = body.get(..ROUTE) else {
        return false;
    };
    if route[1] != 0 || route[2] != 0 || route[7] != UNICAST {
        return false;
    }
    let table = route_table(body, route[4]);
    table != 0 && table != u32::from(LOCAL_TABLE)
}

#[cfg(test)]
mod tests;
