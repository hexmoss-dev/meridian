//! POSIX `SIGTERM` and `SIGINT` handling backed by an `eventfd` polled
//! alongside Wayland and standard input so signal exit finalizes recordings.

#![expect(
    unsafe_code,
    reason = "registers POSIX SIGTERM and SIGINT handlers and writes to an eventfd"
)]

use std::{
    ffi::c_int,
    io,
    os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd},
    sync::{
        OnceLock,
        atomic::{AtomicBool, AtomicI32, Ordering},
    },
};

use rustix::event::{EventfdFlags, eventfd};

static WAKE_FD: OnceLock<OwnedFd> = OnceLock::new();
static SIGNAL_FD: AtomicI32 = AtomicI32::new(-1);
static TERMINATED: AtomicBool = AtomicBool::new(false);

extern "C" fn on_termination(_signum: c_int) {
    // SAFETY: `__errno_location` returns the thread-local errno pointer; saving
    // and restoring it prevents a signal handler from clobbering interrupted syscalls.
    let saved_errno = unsafe { *libc::__errno_location() };
    TERMINATED.store(true, Ordering::Release);
    let raw = SIGNAL_FD.load(Ordering::Acquire);
    if raw >= 0 {
        // SAFETY: `WAKE_FD` lives for the entire process once initialized, so
        // `raw` stays open and points to the non-blocking eventfd; `write(2)`
        // is async-signal-safe and `EAGAIN` on counter overflow is harmless.
        let fd = unsafe { BorrowedFd::borrow_raw(raw) };
        let _ = rustix::io::write(fd, &1u64.to_ne_bytes());
    }
    // SAFETY: restoring thread-local errno captured on entry.
    unsafe {
        *libc::__errno_location() = saved_errno;
    }
}

/// Installs `SIGTERM` and `SIGINT` handlers that wake [`wake_fd`] instead of
/// terminating abruptly.
///
/// # Errors
/// When the wakeup `eventfd` cannot be created or a handler fails to install.
pub fn install() -> io::Result<()> {
    if WAKE_FD.get().is_none() {
        let fd = eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?;
        let raw = fd.as_raw_fd();
        if WAKE_FD.set(fd).is_ok() {
            SIGNAL_FD.store(raw, Ordering::Release);
        }
    }
    for sig in [libc::SIGTERM, libc::SIGINT] {
        if sig == libc::SIGINT {
            // SAFETY: zeroed sigaction is valid output storage for querying old disposition.
            let mut old: libc::sigaction = unsafe { std::mem::zeroed() };
            // SAFETY: querying current SIGINT disposition with NULL new action.
            if unsafe { libc::sigaction(libc::SIGINT, std::ptr::null(), &raw mut old) } != 0 {
                return Err(io::Error::last_os_error());
            }
            if old.sa_sigaction == libc::SIG_IGN {
                continue;
            }
        }
        // SAFETY: zeroed sigaction is valid; `sa_flags = 0` omits `SA_RESTART`
        // so blocking stdin reads return `EINTR` immediately on termination.
        let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
        action.sa_sigaction = on_termination as *const () as libc::sighandler_t;
        action.sa_flags = 0;
        // SAFETY: `on_termination` uses only async-signal-safe operations and
        // preserves errno; `action` lives through the call.
        if unsafe { libc::sigaction(sig, &raw const action, std::ptr::null_mut()) } != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

pub fn requested() -> bool {
    TERMINATED.load(Ordering::Acquire)
}

pub fn wake_fd() -> Option<BorrowedFd<'static>> {
    WAKE_FD.get().map(OwnedFd::as_fd)
}

#[cfg(test)]
mod tests;
