use std::{
    ffi::{CStr, CString},
    fs::{self, OpenOptions},
    io,
    os::{
        fd::{AsFd, AsRawFd, BorrowedFd},
        unix::{
            ffi::OsStrExt,
            fs::{OpenOptionsExt, PermissionsExt},
        },
    },
    path::{Path, PathBuf},
};

use crate::users;

// Force-steals the controlling terminal as root when a lingering prior session
// still holds the VT.
pub(super) const TIOCSCTTY_STEAL: libc::c_int = 1;
const SELINUX_ENFORCE_PATH: &str = "/sys/fs/selinux/enforce";
const SELINUX_XATTR: &CStr = c"security.selinux";
const FALLBACK_TTY_CONTEXT: &[u8] = b"system_u:object_r:tty_device_t:s0\0";
const MAX_SELINUX_CONTEXT_BYTES: usize = 256;

pub(super) struct SessionTty {
    pub(super) terminal: fs::File,
    pub(super) path: Option<CString>,
}

pub(super) struct PreparedTty {
    pub(super) tty: SessionTty,
    pub(super) restore: TtyRestore,
}

pub(super) struct TtyRestore {
    path: PathBuf,
    gid: libc::gid_t,
}

impl TtyRestore {
    fn new(vt: u32) -> Self {
        Self {
            path: PathBuf::from(format!("/dev/tty{vt}")),
            gid: users::tty_gid().unwrap_or(0),
        }
    }
}

impl Drop for TtyRestore {
    fn drop(&mut self) {
        if let Err(error) = restore_tty_path(&self.path, 0, self.gid) {
            tracing::warn!("cannot restore {}: {error}", self.path.display());
        }
    }
}

pub(super) fn prepare_tty(
    vt: u32,
    uid: libc::uid_t,
    fallback_gid: libc::gid_t,
) -> io::Result<PreparedTty> {
    let path = format!("/dev/tty{vt}");
    let terminal = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOCTTY)
        .open(&path)?;
    let tty_gid = users::tty_gid().unwrap_or(fallback_gid);
    prepare_tty_fd(terminal.as_fd(), uid, tty_gid)?;
    Ok(PreparedTty {
        tty: SessionTty {
            terminal,
            path: CString::new(path).ok(),
        },
        restore: TtyRestore::new(vt),
    })
}

pub(super) fn prepare_tty_fd(
    fd: BorrowedFd<'_>,
    uid: libc::uid_t,
    gid: libc::gid_t,
) -> io::Result<()> {
    run_with_selinux_relabel(|| apply_tty_fd_attrs(fd, uid, gid), || relabel_tty_fd(fd))
}

pub(super) fn restore_tty_path(path: &Path, uid: libc::uid_t, gid: libc::gid_t) -> io::Result<()> {
    run_with_selinux_relabel(
        || apply_tty_path_attrs(path, uid, gid),
        || relabel_tty_path(path),
    )
}

pub(super) fn run_with_selinux_relabel(
    mut apply: impl FnMut() -> io::Result<()>,
    relabel: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    match apply() {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            if let Err(relabel_error) = relabel() {
                tracing::debug!("TTY SELinux relabel skipped or failed: {relabel_error}");
                return Err(error);
            }
            tracing::warn!("recovered stale SELinux context on session terminal");
            apply()
        }
        Err(error) => Err(error),
    }
}

#[expect(
    unsafe_code,
    reason = "setting TTY ownership and mode uses fchown and fchmod"
)]
fn apply_tty_fd_attrs(fd: BorrowedFd<'_>, uid: libc::uid_t, gid: libc::gid_t) -> io::Result<()> {
    // SAFETY: `fd` is a valid open descriptor for the duration of the call.
    unsafe {
        if libc::fchown(fd.as_raw_fd(), uid, gid) < 0 {
            return Err(io::Error::last_os_error());
        }
        if libc::fchmod(fd.as_raw_fd(), 0o600) < 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

fn apply_tty_path_attrs(path: &Path, uid: libc::uid_t, gid: libc::gid_t) -> io::Result<()> {
    std::os::unix::fs::chown(path, Some(uid), Some(gid))?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o620))
}

pub(super) fn validate_tty_selinux_context(raw: &[u8]) -> Option<Vec<u8>> {
    let trimmed = raw.strip_suffix(&[0]).unwrap_or(raw);
    if trimmed.is_empty() || !trimmed.iter().all(u8::is_ascii_graphic) {
        return None;
    }
    let text = std::str::from_utf8(trimmed).ok()?;
    if !text.contains(":tty_device_t:") {
        return None;
    }
    let mut nul_terminated = Vec::with_capacity(trimmed.len() + 1);
    nul_terminated.extend_from_slice(trimmed);
    nul_terminated.push(0);
    Some(nul_terminated)
}

#[expect(
    unsafe_code,
    reason = "reads the reference SELinux context from /dev/tty0 via getxattr"
)]
fn default_tty_selinux_context() -> Option<Vec<u8>> {
    if !Path::new(SELINUX_ENFORCE_PATH).exists() {
        return None;
    }
    let mut buffer = [0_u8; MAX_SELINUX_CONTEXT_BYTES];
    // SAFETY: `/dev/tty0` and `SELINUX_XATTR` are valid NUL-terminated strings
    // and `buffer` has length `MAX_SELINUX_CONTEXT_BYTES`.
    let read = unsafe {
        libc::getxattr(
            c"/dev/tty0".as_ptr(),
            SELINUX_XATTR.as_ptr(),
            buffer.as_mut_ptr().cast(),
            buffer.len(),
        )
    };
    if let Ok(len) = usize::try_from(read)
        && len > 0
        && let Some(context) = validate_tty_selinux_context(&buffer[..len])
    {
        return Some(context);
    }
    Some(FALLBACK_TTY_CONTEXT.to_vec())
}

#[expect(
    unsafe_code,
    reason = "restores a stale SELinux TTY label via fsetxattr"
)]
fn relabel_tty_fd(fd: BorrowedFd<'_>) -> io::Result<()> {
    let context =
        default_tty_selinux_context().ok_or_else(|| io::Error::from_raw_os_error(libc::ENOTSUP))?;
    // SAFETY: `fd` is open, `SELINUX_XATTR` is NUL-terminated, and `context`
    // is valid for `context.len()` bytes.
    let rc = unsafe {
        libc::fsetxattr(
            fd.as_raw_fd(),
            SELINUX_XATTR.as_ptr(),
            context.as_ptr().cast(),
            context.len(),
            0,
        )
    };
    if rc < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[expect(
    unsafe_code,
    reason = "restores a stale SELinux TTY label by path via setxattr"
)]
fn relabel_tty_path(path: &Path) -> io::Result<()> {
    let context =
        default_tty_selinux_context().ok_or_else(|| io::Error::from_raw_os_error(libc::ENOTSUP))?;
    let c_path = CString::new(path.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid tty path"))?;
    // SAFETY: `c_path` and `SELINUX_XATTR` are NUL-terminated, and `context`
    // is valid for `context.len()` bytes.
    let rc = unsafe {
        libc::setxattr(
            c_path.as_ptr(),
            SELINUX_XATTR.as_ptr(),
            context.as_ptr().cast(),
            context.len(),
            0,
        )
    };
    if rc < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[expect(
    unsafe_code,
    reason = "controlling TTY handover runs async-signal-safe syscalls between fork and exec"
)]
pub(super) unsafe fn claim_controlling_tty(tty_path: &CStr) -> io::Result<()> {
    // SAFETY: async-signal-safe ioctl/signal/vhangup/open/dup2/close on pre-allocated tty_path.
    unsafe {
        if libc::ioctl(0, libc::TIOCSCTTY, TIOCSCTTY_STEAL) < 0 {
            return Err(io::Error::last_os_error());
        }
        libc::signal(libc::SIGHUP, libc::SIG_IGN);
        if libc::vhangup() == 0 {
            let reopened = libc::open(tty_path.as_ptr(), libc::O_RDWR | libc::O_NOCTTY);
            if reopened < 0 {
                let error = io::Error::last_os_error();
                libc::signal(libc::SIGHUP, libc::SIG_DFL);
                return Err(error);
            }
            if reopened != 0 {
                if libc::dup2(reopened, 0) < 0 {
                    let error = io::Error::last_os_error();
                    libc::close(reopened);
                    libc::signal(libc::SIGHUP, libc::SIG_DFL);
                    return Err(error);
                }
                libc::close(reopened);
            }
            if libc::ioctl(0, libc::TIOCSCTTY, TIOCSCTTY_STEAL) < 0 {
                let error = io::Error::last_os_error();
                libc::signal(libc::SIGHUP, libc::SIG_DFL);
                return Err(error);
            }
        }
        libc::signal(libc::SIGHUP, libc::SIG_DFL);
        Ok(())
    }
}
