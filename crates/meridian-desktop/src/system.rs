//! Current account names, host name, local network addresses and `os-release` fields.

use std::{
    ffi::{CStr, OsString},
    fs, io,
    mem::offset_of,
    net::Ipv4Addr,
    os::{
        fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd},
        unix::{fs::PermissionsExt, net::UnixListener},
    },
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
};

const FIRST_ACTIVATED_FD: RawFd = 3;
/// Caps `LISTEN_FDS` so an oversized environment value cannot probe arbitrary
/// descriptor ranges.
const MAX_ACTIVATED_FDS: i32 = 64;
const MAX_UNIX_PATH: usize =
    size_of::<libc::sockaddr_un>() - offset_of!(libc::sockaddr_un, sun_path) - 1;
/// Bounds temporary sibling name retries on collision in `listen_unix`.
const TEMP_BIND_ATTEMPTS: usize = 16;

static ACTIVATED_CLAIMED: AtomicBool = AtomicBool::new(false);

/// A user account entry from the system password database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub login: String,
    pub gecos: String,
}

impl Account {
    /// The full-name portion of the GECOS field, or empty when unset.
    #[must_use]
    pub fn full_name(&self) -> String {
        gecos_name(&self.gecos, &self.login)
    }
}

/// The current user's login name, from the password database, else `USER`,
/// else `"somebody"`.
pub fn user_name() -> String {
    account_of(rustix::process::getuid().as_raw())
        .map(|entry| entry.login)
        .filter(|name| !name.is_empty())
        .or_else(|| std::env::var("USER").ok().filter(|name| !name.is_empty()))
        .unwrap_or_else(|| "somebody".to_owned())
}

/// The current user's display name from the password database's GECOS field,
/// else their login name, else `"Unknown"`.
pub fn real_name() -> String {
    match account_of(rustix::process::getuid().as_raw()) {
        Some(entry) => {
            let full = entry.full_name();
            if !full.is_empty() {
                full
            } else if !entry.login.is_empty() {
                entry.login
            } else {
                "Unknown".to_owned()
            }
        }
        None => "Unknown".to_owned(),
    }
}

/// The machine's network host name, or `"localhost"` when unset.
pub fn host_name() -> String {
    let name = rustix::system::uname()
        .nodename()
        .to_string_lossy()
        .into_owned();
    if name.is_empty() {
        "localhost".to_owned()
    } else {
        name
    }
}

#[expect(
    unsafe_code,
    reason = "inspects socket family, type, and listening state through libc"
)]
fn is_listening_unix_stream(fd: BorrowedFd<'_>) -> bool {
    let Ok(stat) = rustix::fs::fstat(fd) else {
        return false;
    };
    if rustix::fs::FileType::from_raw_mode(stat.st_mode) != rustix::fs::FileType::Socket {
        return false;
    }
    let raw = fd.as_raw_fd();
    // SAFETY: all-zero initializes a `sockaddr_storage` out-buffer for getsockname.
    let mut storage: libc::sockaddr_storage = unsafe { std::mem::zeroed() };
    let mut storage_len = size_of::<libc::sockaddr_storage>() as libc::socklen_t;
    // SAFETY: `raw` is an open socket descriptor and `storage` lives through the call.
    if unsafe { libc::getsockname(raw, (&raw mut storage).cast(), &raw mut storage_len) } != 0 {
        return false;
    }
    if i32::from(storage.ss_family) != libc::AF_UNIX {
        return false;
    }
    let mut sock_type: libc::c_int = 0;
    let mut type_len = size_of::<libc::c_int>() as libc::socklen_t;
    // SAFETY: `raw` is an open socket descriptor and `sock_type` lives through the call.
    let got_type = unsafe {
        libc::getsockopt(
            raw,
            libc::SOL_SOCKET,
            libc::SO_TYPE,
            (&raw mut sock_type).cast(),
            &raw mut type_len,
        )
    };
    if got_type != 0 || sock_type != libc::SOCK_STREAM {
        return false;
    }
    let mut listening: libc::c_int = 0;
    let mut accept_len = size_of::<libc::c_int>() as libc::socklen_t;
    // SAFETY: `raw` is an open socket descriptor and `listening` lives through the call.
    let got_accept = unsafe {
        libc::getsockopt(
            raw,
            libc::SOL_SOCKET,
            libc::SO_ACCEPTCONN,
            (&raw mut listening).cast(),
            &raw mut accept_len,
        )
    };
    got_accept == 0 && listening != 0
}

#[expect(
    unsafe_code,
    reason = "systemd socket activation hands over descriptors 3..3+LISTEN_FDS once"
)]
fn claim_activated_listeners(only_first: bool) -> Vec<(RawFd, String, UnixListener)> {
    let Some(pid) = std::env::var("LISTEN_PID")
        .ok()
        .and_then(|value| value.parse::<u32>().ok())
    else {
        return Vec::new();
    };
    let Some(count) = std::env::var("LISTEN_FDS")
        .ok()
        .and_then(|value| value.parse::<i32>().ok())
    else {
        return Vec::new();
    };
    if pid != std::process::id() || !(1..=MAX_ACTIVATED_FDS).contains(&count) {
        return Vec::new();
    }
    // Claim process-wide ownership before borrowing any raw descriptor so
    // concurrent callers cannot race fstat/fcntl against another drop's close.
    if ACTIVATED_CLAIMED.swap(true, Ordering::AcqRel) {
        return Vec::new();
    }
    let fd_names = std::env::var("LISTEN_FDNAMES").unwrap_or_default();
    let mut names = fd_names.split(':');
    let mut claimed = Vec::new();
    for raw_fd in FIRST_ACTIVATED_FD..FIRST_ACTIVATED_FD + count {
        let name = names.next().unwrap_or_default().to_owned();
        // SAFETY: `F_GETFD` tests whether `raw_fd` is open without taking ownership.
        if unsafe { libc::fcntl(raw_fd, libc::F_GETFD) } < 0 {
            continue;
        }
        // SAFETY: `ACTIVATED_CLAIMED` grants exclusive access to the inherited
        // activation descriptors and `F_GETFD` confirmed `raw_fd` is open.
        let borrowed = unsafe { BorrowedFd::borrow_raw(raw_fd) };
        if rustix::io::fcntl_setfd(borrowed, rustix::io::FdFlags::CLOEXEC).is_err() {
            continue;
        }
        if only_first && raw_fd != FIRST_ACTIVATED_FD {
            continue;
        }
        if !is_listening_unix_stream(borrowed) {
            continue;
        }
        // SAFETY: `ACTIVATED_CLAIMED` ensures single adoption and `borrowed`
        // was verified above to be an open, listening AF_UNIX SOCK_STREAM socket.
        let owned = unsafe { OwnedFd::from_raw_fd(raw_fd) };
        claimed.push((raw_fd, name, UnixListener::from(owned)));
    }
    claimed
}

/// Returns every validated listening Unix stream socket passed via systemd
/// socket activation (`LISTEN_PID`, `LISTEN_FDS`, and `LISTEN_FDNAMES`),
/// paired with its configured name. Descriptors are claimed once per process
/// and marked `FD_CLOEXEC`.
#[must_use]
pub fn activated_unix_listeners() -> Vec<(String, UnixListener)> {
    claim_activated_listeners(false)
        .into_iter()
        .map(|(_, name, listener)| (name, listener))
        .collect()
}

/// Returns the listening Unix stream socket passed on descriptor 3 via systemd
/// socket activation (`LISTEN_PID` and `LISTEN_FDS`), if valid and not already
/// claimed by this process. Any additional activation descriptors are marked
/// `FD_CLOEXEC` and left unclaimed.
#[must_use]
pub fn activated_unix_listener() -> Option<UnixListener> {
    claim_activated_listeners(true)
        .into_iter()
        .find_map(|(raw_fd, _, listener)| (raw_fd == FIRST_ACTIVATED_FD).then_some(listener))
}

#[expect(
    unsafe_code,
    reason = "binds a Unix socket after setting initial permissions with fchmod"
)]
fn bind_unix_at(path: &Path, initial_mode: u32) -> io::Result<UnixListener> {
    let bytes = path.as_os_str().as_encoded_bytes();
    if bytes.is_empty() || bytes.len() > MAX_UNIX_PATH || bytes.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "socket path is invalid for sockaddr_un",
        ));
    }
    // SAFETY: creates an AF_UNIX SOCK_STREAM socket with SOCK_CLOEXEC.
    let fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fd` is a freshly created descriptor owned exclusively here.
    let socket = unsafe { OwnedFd::from_raw_fd(fd) };
    rustix::fs::fchmod(
        &socket,
        rustix::fs::Mode::from_raw_mode(initial_mode & 0o777),
    )?;
    // SAFETY: all-zero initializes `sockaddr_un` with trailing NUL padding in `sun_path`.
    let mut addr: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
    // SAFETY: `bytes.len() <= MAX_UNIX_PATH` leaves room for the trailing NUL byte.
    unsafe {
        std::ptr::copy_nonoverlapping(
            bytes.as_ptr(),
            addr.sun_path.as_mut_ptr().cast::<u8>(),
            bytes.len(),
        );
    }
    let addr_len = (offset_of!(libc::sockaddr_un, sun_path) + bytes.len() + 1) as libc::socklen_t;
    // SAFETY: `socket` is open and `addr` is valid for `addr_len` bytes.
    if unsafe { libc::bind(socket.as_raw_fd(), (&raw const addr).cast(), addr_len) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `socket` is bound and ready to listen.
    if unsafe { libc::listen(socket.as_raw_fd(), 128) } != 0 {
        let error = io::Error::last_os_error();
        let _ = fs::remove_file(path);
        return Err(error);
    }
    Ok(UnixListener::from(socket))
}

fn next_temp_socket_path(parent: &Path) -> PathBuf {
    static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    parent.join(format!(".s{}-{seq}", std::process::id()))
}

fn bind_unix_direct(path: &Path, mode: u32) -> io::Result<UnixListener> {
    let _ = fs::remove_file(path);
    let listener = bind_unix_at(path, mode)?;
    if let Err(error) = fs::set_permissions(path, fs::Permissions::from_mode(mode)) {
        let _ = fs::remove_file(path);
        return Err(error);
    }
    Ok(listener)
}

fn bind_unix_atomic_with(
    path: &Path,
    mode: u32,
    mut next_path: impl FnMut() -> PathBuf,
) -> io::Result<UnixListener> {
    for _ in 0..TEMP_BIND_ATTEMPTS {
        let temp_path = next_path();
        if temp_path.as_os_str().as_encoded_bytes().len() > MAX_UNIX_PATH {
            return bind_unix_direct(path, mode);
        }
        match bind_unix_at(&temp_path, mode & 0o600) {
            Ok(listener) => {
                let permissions = fs::Permissions::from_mode(mode);
                if let Err(error) = fs::set_permissions(&temp_path, permissions)
                    .and_then(|()| fs::rename(&temp_path, path))
                {
                    let _ = fs::remove_file(&temp_path);
                    return Err(error);
                }
                return Ok(listener);
            }
            Err(error) if error.kind() == io::ErrorKind::AddrInUse => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AddrInUse,
        "could not allocate temporary socket path",
    ))
}

fn bind_unix_atomic(path: &Path, mode: u32) -> io::Result<UnixListener> {
    let parent = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    bind_unix_atomic_with(path, mode, || next_temp_socket_path(parent))
}

/// Returns the systemd socket-activated Unix listener when present, or binds
/// `path` (creating parent folders and applying `mode` before exposing `path`).
/// The returned boolean is `true` when socket-activated.
///
/// # Errors
/// Returns an error if creating parent folders, binding `path`, or setting its
/// permissions fails.
pub fn listen_unix(path: &Path, mode: u32) -> io::Result<(UnixListener, bool)> {
    if let Some(listener) = activated_unix_listener() {
        return Ok((listener, true));
    }
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    Ok((bind_unix_atomic(path, mode)?, false))
}

/// The value of `key` in `/etc/os-release` or `/usr/lib/os-release`.
pub fn os_info(key: &str) -> Option<String> {
    static OS_RELEASE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    let text = OS_RELEASE
        .get_or_init(|| {
            fs::read_to_string("/etc/os-release")
                .or_else(|_| fs::read_to_string("/usr/lib/os-release"))
                .ok()
        })
        .as_deref()?;
    parse_os_release(text, key)
}

/// Looks up `uid` in the system password database (including NSS sources).
#[must_use]
#[expect(
    unsafe_code,
    reason = "reads a user's passwd entry via libc::getpwuid_r"
)]
pub fn account_of(uid: u32) -> Option<Account> {
    let mut size = 16_384;
    loop {
        let mut buffer = vec![0u8; size];
        // SAFETY: libc::passwd is a plain C struct; zeroing initializes all fields
        // before getpwuid_r populates them.
        let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
        let mut found = std::ptr::null_mut();
        // SAFETY: every pointer is valid for the call and `buffer.len()` matches `buffer`.
        let status = unsafe {
            libc::getpwuid_r(
                uid,
                &raw mut entry,
                buffer.as_mut_ptr().cast::<libc::c_char>(),
                buffer.len(),
                &raw mut found,
            )
        };
        if status == libc::ERANGE && size < 1024 * 1024 {
            size *= 2;
            continue;
        }
        if status != 0 || found.is_null() {
            return None;
        }
        let login = if entry.pw_name.is_null() {
            String::new()
        } else {
            // SAFETY: getpwuid_r succeeded and returned a non-null `found`, so `pw_name`
            // points to a NUL-terminated string inside `buffer`.
            unsafe { CStr::from_ptr(entry.pw_name) }
                .to_string_lossy()
                .into_owned()
        };
        let gecos = if entry.pw_gecos.is_null() {
            String::new()
        } else {
            // SAFETY: getpwuid_r succeeded and returned a non-null `found`, so `pw_gecos`
            // points to a NUL-terminated string inside `buffer`.
            unsafe { CStr::from_ptr(entry.pw_gecos) }
                .to_string_lossy()
                .into_owned()
        };
        return Some(Account { login, gecos });
    }
}

const VIRTUAL_INTERFACE_PREFIXES: &[&str] = &[
    "incusbr", "lxdbr", "lxcbr", "docker", "br-", "virbr", "veth", "podman", "cni",
];

/// Reports whether `name` matches a container or VM virtual bridge interface
/// whose IPv4 address is not reachable from external LAN peers.
pub fn is_virtual_interface(name: &str) -> bool {
    VIRTUAL_INTERFACE_PREFIXES
        .iter()
        .any(|prefix| name.starts_with(prefix))
}

/// Active, non-loopback, non-point-to-point, non-link-local, non-virtual IPv4
/// addresses on this host, each paired with its interface name.
///
/// # Errors
/// When `getifaddrs` fails.
#[expect(
    unsafe_code,
    reason = "enumerates interface IPv4 addresses via libc::getifaddrs"
)]
pub fn local_ipv4_addresses() -> io::Result<Vec<(String, Ipv4Addr)>> {
    struct IfAddrs(*mut libc::ifaddrs);
    impl Drop for IfAddrs {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` was returned by `libc::getifaddrs` and has not been freed.
                unsafe { libc::freeifaddrs(self.0) };
            }
        }
    }

    let mut head = std::ptr::null_mut();
    // SAFETY: `head` is a valid out-pointer for `getifaddrs`.
    if unsafe { libc::getifaddrs(&raw mut head) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let _guard = IfAddrs(head);

    let want = (libc::IFF_UP | libc::IFF_RUNNING) as u32;
    let skip = (libc::IFF_LOOPBACK | libc::IFF_POINTOPOINT) as u32;
    let mut addresses = Vec::new();
    let mut cursor = head;
    while !cursor.is_null() {
        // SAFETY: `cursor` walks the valid linked list owned by `_guard`.
        let entry = unsafe { &*cursor };
        cursor = entry.ifa_next;
        if (entry.ifa_flags & want) != want || (entry.ifa_flags & skip) != 0 {
            continue;
        }
        if entry.ifa_name.is_null() || entry.ifa_addr.is_null() {
            continue;
        }
        // SAFETY: `ifa_addr` is non-null and points to a valid `sockaddr` header.
        let family = unsafe { (*entry.ifa_addr).sa_family };
        if i32::from(family) != libc::AF_INET {
            continue;
        }
        // SAFETY: `sa_family == AF_INET`, so `ifa_addr` points to a `sockaddr_in`.
        let addr_in =
            unsafe { std::ptr::read_unaligned(entry.ifa_addr.cast::<libc::sockaddr_in>()) };
        let ip = Ipv4Addr::from(u32::from_be(addr_in.sin_addr.s_addr));
        if ip.is_link_local() {
            continue;
        }
        // SAFETY: `ifa_name` is non-null and NUL-terminated.
        let name = unsafe { CStr::from_ptr(entry.ifa_name) }
            .to_string_lossy()
            .into_owned();
        if is_virtual_interface(&name) {
            continue;
        }
        addresses.push((name, ip));
    }
    Ok(addresses)
}

fn gecos_name(gecos: &str, login: &str) -> String {
    let raw = gecos.split(',').next().unwrap_or("").trim();
    if !raw.contains('&') {
        return raw.to_owned();
    }
    let mut expanded_login = String::with_capacity(login.len());
    let mut chars = login.chars();
    if let Some(first) = chars.next() {
        for upper in first.to_uppercase() {
            expanded_login.push(upper);
        }
        expanded_login.push_str(chars.as_str());
    }
    raw.replace('&', &expanded_login)
}

fn parse_os_release(text: &str, key: &str) -> Option<String> {
    let mut found = None;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((name, value)) = trimmed.split_once('=') else {
            continue;
        };
        if name.trim() == key {
            found = Some(unquote_os_release(value.trim()));
        }
    }
    found
}

fn unquote_os_release(value: &str) -> String {
    if let Some(inner) = value
        .strip_prefix('\'')
        .and_then(|rest| rest.strip_suffix('\''))
    {
        return inner.to_owned();
    }
    let inner = value
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .unwrap_or(value);
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\'
            && let Some(escaped) = chars.next()
        {
            out.push(escaped);
        } else {
            out.push(ch);
        }
    }
    out
}

/// Escapes `name` for use inside a systemd unit name, encoding characters
/// outside `[A-Za-z0-9:_.]` as `\xNN`.
#[must_use]
pub fn unit_escape(name: &str) -> String {
    name.bytes()
        .map(|byte| match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b':' | b'_' | b'.' => {
                char::from(byte).to_string()
            }
            _ => format!("\\x{byte:02x}"),
        })
        .collect()
}

/// Standard helper binary directories across Linux distributions.
pub const LIBEXEC_DIRS: &[&str] = &["/usr/libexec", "/usr/lib/meridian", "/usr/lib"];

/// Whether `dir` is an existing directory safe to load helper binaries from
/// for effective user `euid`: root-owned without group/world write bits, or
/// owned by `euid` without world write bits.
#[must_use]
pub fn is_trusted_dir(dir: &Path, euid: u32) -> bool {
    use std::os::unix::fs::MetadataExt as _;

    fs::metadata(dir).is_ok_and(|meta| {
        if !meta.is_dir() {
            return false;
        }
        let mode = meta.permissions().mode();
        if meta.uid() == 0 {
            (mode & 0o022) == 0
        } else {
            meta.uid() == euid && (mode & 0o002) == 0
        }
    })
}

/// Locates `name` inside the first directory in `dirs` where it exists as a
/// regular file.
#[must_use]
pub fn find_binary_in(name: &str, dirs: &[&Path]) -> Option<PathBuf> {
    dirs.iter()
        .map(|dir| dir.join(name))
        .find(|path| path.is_file())
}

/// Locates `name` beside the running executable first (development and tests),
/// then under `fallback_dir`, and finally under [`LIBEXEC_DIRS`].
#[must_use]
pub fn find_binary(name: &str, fallback_dir: &str) -> Option<PathBuf> {
    let sibling = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join(name)))
        .filter(|path| path.is_file());
    if sibling.is_some() {
        return sibling;
    }
    let mut dirs = Vec::with_capacity(1 + LIBEXEC_DIRS.len());
    dirs.push(Path::new(fallback_dir));
    for &dir in LIBEXEC_DIRS {
        if dir != fallback_dir {
            dirs.push(Path::new(dir));
        }
    }
    find_binary_in(name, &dirs)
}

/// Returns the resolved path to `systemd-run` when the current user's systemd
/// manager is listening at `$XDG_RUNTIME_DIR/systemd/private`.
#[must_use]
pub fn systemd_run() -> Option<PathBuf> {
    let manager = meridian_dirs::runtime_dir()?.join("systemd/private");
    if !manager.exists() {
        return None;
    }
    crate::entry::find_program("systemd-run")
}

/// Builds a `systemd-run --user --scope` prefix placing the launched program
/// into `slice` under a unique scope before `exec`, returning
/// `(systemd_run_path, prefix_args)`.
#[must_use]
pub fn scope_prefix(
    unit_prefix: &str,
    slice: &str,
    description: Option<&str>,
) -> Option<(PathBuf, Vec<OsString>)> {
    let run = systemd_run()?;
    let unit = next_scope_unit(unit_prefix);
    let args = scope_args(&unit, slice, description);
    Some((run, args))
}

fn next_scope_unit(unit_prefix: &str) -> String {
    static MADE: AtomicU64 = AtomicU64::new(0);
    let seq = MADE.fetch_add(1, Ordering::Relaxed) + 1;
    // Use one alphanumeric suffix token so xdg-desktop-portal parses the app ID.
    format!("{unit_prefix}-{}s{seq}.scope", std::process::id())
}

fn scope_args(unit: &str, slice: &str, description: Option<&str>) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec![
        "--user".into(),
        "--scope".into(),
        "--quiet".into(),
        "--collect".into(),
        format!("--unit={unit}").into(),
        format!("--slice={slice}").into(),
    ];
    if let Some(description) = description {
        args.push(format!("--description={description}").into());
    }
    args.push("--".into());
    args
}

#[cfg(test)]
mod tests;
