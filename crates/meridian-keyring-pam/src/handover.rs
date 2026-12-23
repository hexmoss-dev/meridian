//! The hand-over itself: a request to the daemon's control socket, reached
//! through verified non-symlink directory and socket descriptors and checked
//! against the target user's peer credentials before sending any secret. It
//! waits a bounded time and gives up silently.

use std::{
    os::fd::{AsRawFd, OwnedFd},
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    fs::{CWD, FileType, Mode, OFlags, fstat, openat},
    io::Errno,
    net::{
        AddressFamily, RecvFlags, SendFlags, SocketAddrUnix, SocketFlags, SocketType, connect,
        recv, send, socket_with, sockopt,
    },
    process::Uid,
};
use zeroize::Zeroizing;

pub const MAGIC: &[u8; 4] = b"MKC1";
pub const LOGIN: u8 = 1;
pub const UNLOCK: u8 = 2;
pub const CHANGE: u8 = 3;
pub const START: u8 = 4;

const CONNECT_WITHIN: Duration = Duration::from_secs(1);
const ANSWER_WITHIN: Duration = Duration::from_secs(5);

/// Whose keyring, and where their runtime directory is.
pub struct User {
    pub uid: u32,
    pub runtime: PathBuf,
}

fn open_runtime_dir(path: &Path, uid: u32) -> Option<OwnedFd> {
    if !path.is_absolute() {
        return None;
    }
    let fd = openat(
        CWD,
        path,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .ok()?;
    let stat = fstat(&fd).ok()?;
    let valid = FileType::from_raw_mode(stat.st_mode) == FileType::Directory
        && stat.st_uid == uid
        && (stat.st_mode & 0o777) == 0o700;
    valid.then_some(fd)
}

/// Whether `path` is a real directory owned by `uid` with mode `0700`.
pub fn valid_runtime_dir(path: &Path, uid: u32) -> bool {
    open_runtime_dir(path, uid).is_some()
}

fn open_subdir(dir: &OwnedFd, name: &str, uid: u32) -> Result<OwnedFd, Errno> {
    let fd = openat(
        dir,
        name,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    let stat = fstat(&fd)?;
    if FileType::from_raw_mode(stat.st_mode) != FileType::Directory || stat.st_uid != uid {
        return Err(Errno::ACCESS);
    }
    Ok(fd)
}

fn open_control_socket(runtime: &OwnedFd, uid: u32) -> Result<OwnedFd, Errno> {
    let meridian = open_subdir(runtime, "meridian", uid)?;
    let keyring = open_subdir(&meridian, "keyring", uid)?;
    let control = openat(
        &keyring,
        "control",
        OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    let stat = fstat(&control)?;
    if FileType::from_raw_mode(stat.st_mode) != FileType::Socket || stat.st_uid != uid {
        return Err(Errno::ACCESS);
    }
    Ok(control)
}

/// Sends `operation` with `fields` to `user`'s keyring; the daemon's
/// one-byte answer, if it gave one in time.
pub fn hand_over(user: &User, operation: u8, fields: &[&[u8]]) -> Option<u8> {
    let runtime = open_runtime_dir(&user.runtime, user.uid)?;
    let request = encode(operation, fields);
    let fd = connect_within(&runtime, user.uid, Instant::now() + CONNECT_WITHIN)?;
    exchange(&fd, Uid::from_raw(user.uid), &request)
}

fn try_connect(control: &OwnedFd, deadline: Instant) -> Option<OwnedFd> {
    let path = format!("/proc/self/fd/{}", control.as_raw_fd());
    let address = SocketAddrUnix::new(path.as_bytes()).ok()?;
    let fd = socket_with(
        AddressFamily::UNIX,
        SocketType::STREAM,
        SocketFlags::NONBLOCK | SocketFlags::CLOEXEC,
        None,
    )
    .ok()?;
    match connect(&fd, &address) {
        Ok(()) => Some(fd),
        Err(Errno::INPROGRESS)
            if wait_ready(&fd, PollFlags::OUT, deadline)
                && sockopt::socket_error(&fd) == Ok(Ok(())) =>
        {
            Some(fd)
        }
        Err(_) => None,
    }
}

fn connect_within(runtime: &OwnedFd, uid: u32, deadline: Instant) -> Option<OwnedFd> {
    loop {
        match open_control_socket(runtime, uid) {
            Ok(control) => {
                if let Some(fd) = try_connect(&control, deadline) {
                    return Some(fd);
                }
            }
            Err(Errno::NOENT) => {}
            Err(_) => return None,
        }
        let remaining = deadline.checked_duration_since(Instant::now())?;
        if remaining.is_zero() {
            return None;
        }
        thread::sleep(remaining.min(Duration::from_millis(50)));
    }
}

fn wait_ready(fd: &OwnedFd, events: PollFlags, deadline: Instant) -> bool {
    loop {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            return false;
        };
        if remaining.is_zero() {
            return false;
        }
        let Ok(timeout) = Timespec::try_from(remaining) else {
            return false;
        };
        let mut fds = [PollFd::new(fd, events)];
        match poll(&mut fds, Some(&timeout)) {
            Ok(0) => return false,
            Ok(_) => return true,
            Err(Errno::INTR) => {}
            Err(_) => return false,
        }
    }
}

fn send_all_within(fd: &OwnedFd, mut bytes: &[u8], deadline: Instant) -> bool {
    while !bytes.is_empty() {
        match send(fd, bytes, SendFlags::NOSIGNAL) {
            Ok(0) => return false,
            Ok(written) => bytes = &bytes[written..],
            Err(Errno::INTR) => {
                if Instant::now() >= deadline {
                    return false;
                }
            }
            Err(Errno::AGAIN) => {
                if !wait_ready(fd, PollFlags::OUT, deadline) {
                    return false;
                }
            }
            Err(_) => return false,
        }
    }
    true
}

fn recv_byte_within(fd: &OwnedFd, deadline: Instant) -> Option<u8> {
    let mut answer = [0u8; 1];
    loop {
        match recv(fd, &mut answer[..], RecvFlags::empty()) {
            Ok((0, _)) => return None,
            Ok(_) => return Some(answer[0]),
            Err(Errno::INTR) => {
                if Instant::now() >= deadline {
                    return None;
                }
            }
            Err(Errno::AGAIN) => {
                if !wait_ready(fd, PollFlags::IN, deadline) {
                    return None;
                }
            }
            Err(_) => return None,
        }
    }
}

fn exchange(fd: &OwnedFd, expected_uid: Uid, request: &[u8]) -> Option<u8> {
    let peer = sockopt::socket_peercred(fd).ok()?;
    if peer.uid != expected_uid {
        return None;
    }
    let deadline = Instant::now() + ANSWER_WITHIN;
    send_all_within(fd, request, deadline)
        .then(|| recv_byte_within(fd, deadline))
        .flatten()
}

#[cfg(test)]
fn socket_path(runtime: &Path) -> PathBuf {
    runtime.join("meridian").join("keyring").join("control")
}

fn encode(operation: u8, fields: &[&[u8]]) -> Zeroizing<Vec<u8>> {
    // Sized up front: growing would leave copies of the password behind.
    let length = MAGIC.len() + 1 + fields.iter().map(|field| 4 + field.len()).sum::<usize>();
    let mut bytes = Zeroizing::new(Vec::with_capacity(length));
    bytes.extend_from_slice(MAGIC);
    bytes.push(operation);
    for field in fields {
        let len = u32::try_from(field.len()).unwrap_or(u32::MAX);
        bytes.extend_from_slice(&len.to_le_bytes());
        bytes.extend_from_slice(field);
    }
    bytes
}

#[cfg(test)]
mod tests;
