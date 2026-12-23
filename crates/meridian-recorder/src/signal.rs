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

const SIGINT: c_int = 2;
const SIGTERM: c_int = 15;
const SIG_IGN: usize = 1;
const SIG_ERR: usize = usize::MAX;

static WAKE_FD: OnceLock<OwnedFd> = OnceLock::new();
static SIGNAL_FD: AtomicI32 = AtomicI32::new(-1);
static TERMINATED: AtomicBool = AtomicBool::new(false);

unsafe extern "C" {
    fn signal(signum: c_int, handler: usize) -> usize;
}

extern "C" fn on_termination(_signum: c_int) {
    TERMINATED.store(true, Ordering::Release);
    let raw = SIGNAL_FD.load(Ordering::Acquire);
    if raw >= 0 {
        // SAFETY: `WAKE_FD` lives for the entire process once initialized, so
        // `raw` stays open and points to the non-blocking eventfd; `write(2)`
        // is async-signal-safe and `EAGAIN` on counter overflow is harmless.
        let fd = unsafe { BorrowedFd::borrow_raw(raw) };
        let _ = rustix::io::write(fd, &1u64.to_ne_bytes());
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
    let handler = on_termination as *const () as usize;
    for sig in [SIGTERM, SIGINT] {
        // SAFETY: `on_termination` is an `extern "C" fn(c_int)` using only
        // async-signal-safe atomic operations and `write(2)` on a live eventfd.
        let prev = unsafe { signal(sig, handler) };
        if prev == SIG_ERR {
            return Err(io::Error::last_os_error());
        }
        if sig == SIGINT && prev == SIG_IGN {
            // SAFETY: restoring inherited `SIG_IGN` disposition for `SIGINT`.
            let _ = unsafe { signal(SIGINT, SIG_IGN) };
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
