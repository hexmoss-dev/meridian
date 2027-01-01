//! Telling a sandboxed app from the rest of the session, as the session's
//! services do before answering one.

use std::{
    collections::HashMap,
    fs::File,
    io::Read as _,
    os::{fd::OwnedFd, unix::fs::MetadataExt as _},
    path::Path,
};

use rustix::fs::{Mode, OFlags, fstat, open, openat};

// Real `.flatpak-info` files are a few kilobytes; 64 KiB stops oversized files
// from consuming memory during caller checks.
const MAX_FLATPAK_INFO_BYTES: u64 = 64 * 1024;
// Bubblewrap `bwrapinfo.json` holds namespace IDs and `child-pid` (~120 bytes);
// 4 KiB bounds reads against corrupted or oversized files.
const MAX_BWRAP_INFO_BYTES: u64 = 4 * 1024;
// Bounds `/proc/<pid>/status` parent walks during host instance verification
// against deep process trees or cyclic fixtures.
const MAX_ANCESTOR_DEPTH: usize = 64;

/// Whether the process `pid` runs in a sandbox, failing closed when its
/// `/proc` metadata cannot be read.
#[must_use]
pub fn sandboxed(pid: u32) -> bool {
    sandboxed_at(&Path::new("/proc").join(pid.to_string()))
}

/// The app id of the sandboxed process `pid`, as its sandbox names it.
#[must_use]
pub fn app_id(pid: u32) -> Option<String> {
    let runtime_dir = meridian_dirs::runtime_dir();
    let uid = rustix::process::geteuid().as_raw();
    app_id_in(Path::new("/proc"), pid, runtime_dir.as_deref(), uid)
}

/// The systemd app scope unit (`app-*.scope`) containing `pid`, when present.
#[must_use]
pub fn scope_unit(pid: u32) -> Option<String> {
    let cgroup =
        std::fs::read_to_string(Path::new("/proc").join(pid.to_string()).join("cgroup")).ok()?;
    scope_unit_in(&cgroup)
}

/// Extracts the `app-*.scope` segment from a `/proc/<pid>/cgroup` listing.
#[must_use]
pub fn scope_unit_in(cgroup: &str) -> Option<String> {
    cgroup.lines().find_map(|line| {
        line.rsplit('/').find_map(|segment| {
            (segment.starts_with("app-") && segment.strip_suffix(".scope").is_some())
                .then(|| segment.to_owned())
        })
    })
}

fn is_valid_app_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 255
        && id != "."
        && id != ".."
        && !id.bytes().any(|byte| {
            matches!(byte, b'/' | b'\\') || byte.is_ascii_control() || byte.is_ascii_whitespace()
        })
}

fn is_valid_instance_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 255
        && id != "."
        && id != ".."
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

struct FlatpakInfo {
    app_id: String,
    instance_id: Option<String>,
    dev: u64,
    ino: u64,
}

struct HostInstanceContext<'a> {
    proc_root: &'a Path,
    pid: u32,
    runtime_dir: &'a Path,
    expected_uid: u32,
}

fn read_bounded_fd(
    fd: OwnedFd,
    limit: u64,
    expected_uid: Option<u32>,
) -> Option<(String, u64, u64)> {
    let file = File::from(fd);
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || metadata.len() > limit {
        return None;
    }
    if expected_uid.is_some_and(|uid| metadata.uid() != uid) {
        return None;
    }
    let mut text = String::new();
    file.take(limit + 1).read_to_string(&mut text).ok()?;
    if text.len() as u64 > limit {
        return None;
    }
    Some((text, metadata.dev(), metadata.ino()))
}

fn parse_flatpak_info(text: &str, dev: u64, ino: u64) -> Option<FlatpakInfo> {
    let keyfile = crate::KeyFile::parse(text);
    let app_id = keyfile
        .string("Application", "name")
        .filter(|id| !id.is_empty())?;
    let instance_id = keyfile
        .string("Instance", "instance-id")
        .filter(|id| !id.is_empty());
    Some(FlatpakInfo {
        app_id,
        instance_id,
        dev,
        ino,
    })
}

fn read_flatpak_info(path: &Path) -> Option<FlatpakInfo> {
    let fd = open(
        path,
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK | OFlags::NOFOLLOW,
        Mode::empty(),
    )
    .ok()?;
    let (text, dev, ino) = read_bounded_fd(fd, MAX_FLATPAK_INFO_BYTES, None)?;
    parse_flatpak_info(&text, dev, ino)
}

fn open_verified_dir(
    parent: Option<&OwnedFd>,
    path: &Path,
    expected_uid: u32,
    reject_group_write: bool,
) -> Option<OwnedFd> {
    let flags = OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::RDONLY | OFlags::CLOEXEC;
    let fd = match parent {
        Some(dir) => openat(dir, path, flags, Mode::empty()).ok()?,
        None => open(path, flags, Mode::empty()).ok()?,
    };
    let stat = fstat(&fd).ok()?;
    let forbidden_mode = if reject_group_write { 0o022 } else { 0o002 };
    if stat.st_uid != expected_uid || (stat.st_mode & forbidden_mode) != 0 {
        return None;
    }
    Some(fd)
}

fn verify_host_info_file(
    instance_dir: &OwnedFd,
    proc_info: &FlatpakInfo,
    instance_id: &str,
    expected_uid: u32,
) -> bool {
    let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK | OFlags::NOFOLLOW;
    let Ok(fd) = openat(instance_dir, "info", flags, Mode::empty()) else {
        return false;
    };
    let Some((text, dev, ino)) = read_bounded_fd(fd, MAX_FLATPAK_INFO_BYTES, Some(expected_uid))
    else {
        return false;
    };
    if (dev, ino) != (proc_info.dev, proc_info.ino) {
        return false;
    }
    parse_flatpak_info(&text, dev, ino).is_some_and(|host_info| {
        host_info.app_id == proc_info.app_id
            && host_info.instance_id.as_deref() == Some(instance_id)
    })
}

fn verify_bwrap_ancestor(instance_dir: &OwnedFd, host: &HostInstanceContext<'_>) -> bool {
    let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK | OFlags::NOFOLLOW;
    let Ok(fd) = openat(instance_dir, "bwrapinfo.json", flags, Mode::empty()) else {
        return false;
    };
    let Some((json, _, _)) = read_bounded_fd(fd, MAX_BWRAP_INFO_BYTES, Some(host.expected_uid))
    else {
        return false;
    };
    let Some(child_pid) = parse_bwrap_child_pid(&json) else {
        return false;
    };
    pid_has_ancestor(host.proc_root, host.pid, child_pid)
}

fn verify_host_flatpak_instance(info: &FlatpakInfo, host: &HostInstanceContext<'_>) -> bool {
    if !is_valid_app_id(&info.app_id) {
        return false;
    }
    let Some(instance_id) = info
        .instance_id
        .as_deref()
        .filter(|id| is_valid_instance_id(id))
    else {
        return false;
    };
    let Some(runtime_fd) = open_verified_dir(None, host.runtime_dir, host.expected_uid, true)
    else {
        return false;
    };
    let Some(flatpak_fd) = open_verified_dir(
        Some(&runtime_fd),
        Path::new(".flatpak"),
        host.expected_uid,
        false,
    ) else {
        return false;
    };
    let Some(instance_dir) = open_verified_dir(
        Some(&flatpak_fd),
        Path::new(instance_id),
        host.expected_uid,
        false,
    ) else {
        return false;
    };
    verify_host_info_file(&instance_dir, info, instance_id, host.expected_uid)
        && verify_bwrap_ancestor(&instance_dir, host)
}

fn pid_has_ancestor(proc_root: &Path, pid: u32, ancestor: u32) -> bool {
    if pid == 0 || ancestor == 0 {
        return false;
    }
    let mut current = pid;
    for _ in 0..MAX_ANCESTOR_DEPTH {
        if current == ancestor {
            return true;
        }
        let Some(parent) = proc_ppid(proc_root, current) else {
            return false;
        };
        if parent == 0 || parent == current {
            return false;
        }
        current = parent;
    }
    false
}

fn proc_ppid(proc_root: &Path, pid: u32) -> Option<u32> {
    let status = std::fs::read_to_string(proc_root.join(pid.to_string()).join("status")).ok()?;
    status
        .lines()
        .find_map(|line| line.strip_prefix("PPid:")?.trim().parse::<u32>().ok())
}

fn skip_json_ws(bytes: &[u8], mut pos: usize) -> usize {
    while bytes.get(pos).is_some_and(u8::is_ascii_whitespace) {
        pos += 1;
    }
    pos
}

fn read_json_string(bytes: &[u8], start: usize) -> Option<(&str, usize)> {
    if bytes.get(start) != Some(&b'"') {
        return None;
    }
    let mut pos = start + 1;
    let mut escaped = false;
    while let Some(&byte) = bytes.get(pos) {
        if escaped {
            escaped = false;
        } else if byte == b'\\' {
            escaped = true;
        } else if byte == b'"' {
            let text = std::str::from_utf8(&bytes[start + 1..pos]).ok()?;
            return Some((text, pos + 1));
        }
        pos += 1;
    }
    None
}

fn read_json_u32(bytes: &[u8], start: usize) -> Option<u32> {
    let mut end = start;
    while bytes.get(end).is_some_and(u8::is_ascii_digit) {
        end += 1;
    }
    if end == start {
        return None;
    }
    let next = skip_json_ws(bytes, end);
    if !matches!(bytes.get(next), Some(b',' | b'}')) {
        return None;
    }
    std::str::from_utf8(&bytes[start..end]).ok()?.parse().ok()
}

fn skip_json_container(bytes: &[u8], start: usize) -> Option<usize> {
    let mut pos = start;
    let mut depth = 0_usize;
    while let Some(&byte) = bytes.get(pos) {
        match byte {
            b'"' => pos = read_json_string(bytes, pos)?.1,
            b'{' | b'[' => {
                depth += 1;
                pos += 1;
            }
            b'}' | b']' => {
                depth = depth.checked_sub(1)?;
                pos += 1;
                if depth == 0 {
                    return Some(pos);
                }
            }
            _ => pos += 1,
        }
    }
    None
}

fn skip_json_value(bytes: &[u8], start: usize) -> Option<usize> {
    match *bytes.get(start)? {
        b'"' => read_json_string(bytes, start).map(|(_, next)| next),
        b'{' | b'[' => skip_json_container(bytes, start),
        _ => {
            let mut pos = start;
            while let Some(&byte) = bytes.get(pos) {
                if matches!(byte, b',' | b'}' | b']') || byte.is_ascii_whitespace() {
                    break;
                }
                pos += 1;
            }
            (pos > start).then_some(pos)
        }
    }
}

fn parse_bwrap_child_pid(json: &str) -> Option<u32> {
    let bytes = json.as_bytes();
    let mut pos = skip_json_ws(bytes, 0);
    if bytes.get(pos) != Some(&b'{') {
        return None;
    }
    pos += 1;
    loop {
        pos = skip_json_ws(bytes, pos);
        if bytes.get(pos) == Some(&b'}') {
            return None;
        }
        let (key, next) = read_json_string(bytes, pos)?;
        pos = skip_json_ws(bytes, next);
        if bytes.get(pos) != Some(&b':') {
            return None;
        }
        pos = skip_json_ws(bytes, pos + 1);
        if key == "child-pid" {
            return read_json_u32(bytes, pos).filter(|&pid| pid > 0);
        }
        pos = skip_json_value(bytes, pos)?;
        pos = skip_json_ws(bytes, pos);
        match bytes.get(pos) {
            Some(&b',') => pos += 1,
            _ => return None,
        }
    }
}

fn cgroup_flatpak_app_id(process: &Path) -> Option<String> {
    // As in sandboxed_at: the scope is app-flatpak-<app id>-<number>.scope.
    let cgroup = std::fs::read_to_string(process.join("cgroup")).ok()?;
    cgroup.lines().find_map(|line| {
        line.rsplit('/').find_map(|segment| {
            let scope = segment
                .strip_prefix("app-flatpak-")?
                .strip_suffix(".scope")?;
            let (id, number) = scope.rsplit_once('-')?;
            (!id.is_empty()
                && !number.is_empty()
                && number.bytes().all(|byte| byte.is_ascii_digit()))
            .then(|| unescape_systemd_unit(id))
        })
    })
}

fn app_id_in(
    proc_root: &Path,
    pid: u32,
    runtime_dir: Option<&Path>,
    expected_uid: u32,
) -> Option<String> {
    let process = proc_root.join(pid.to_string());
    let host = runtime_dir.map(|runtime_dir| HostInstanceContext {
        proc_root,
        pid,
        runtime_dir,
        expected_uid,
    });
    app_id_for_process(&process, host.as_ref())
}

#[cfg(test)]
fn app_id_at(process: &Path) -> Option<String> {
    app_id_for_process(process, None)
}

fn app_id_for_process(process: &Path, host: Option<&HostInstanceContext<'_>>) -> Option<String> {
    let cgroup_id = cgroup_flatpak_app_id(process);
    let ro_mount = std::fs::read_to_string(process.join("mountinfo"))
        .is_ok_and(|mountinfo| has_ro_flatpak_mount(&mountinfo));
    let proc_info = ro_mount
        .then(|| read_flatpak_info(&process.join("root/.flatpak-info")))
        .flatten();
    if let Some(cg) = cgroup_id {
        if proc_info.as_ref().is_some_and(|info| info.app_id != cg) {
            return None;
        }
        return is_valid_app_id(&cg).then_some(cg);
    }
    let info = proc_info?;
    let host = host?;
    verify_host_flatpak_instance(&info, host).then_some(info.app_id)
}

/// Decodes `\xHH` byte escapes used in systemd unit and scope names,
/// returning `escaped` unchanged if the decoded bytes are not valid UTF-8.
#[must_use]
pub fn unescape_systemd_unit(escaped: &str) -> String {
    let bytes = escaped.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\'
            && i + 3 < bytes.len()
            && bytes[i + 1] == b'x'
            && let Ok(hex) = std::str::from_utf8(&bytes[i + 2..i + 4])
            && let Ok(value) = u8::from_str_radix(hex, 16)
        {
            out.push(value);
            i += 4;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| escaped.to_owned())
}

fn has_child_pid_namespace(status: &str) -> bool {
    status.lines().any(|line| {
        line.strip_prefix("NSpid:")
            .is_some_and(|pids| pids.split_whitespace().count() > 1)
    })
}

fn has_flatpak_mount(mountinfo: &str) -> bool {
    mountinfo
        .lines()
        .any(|line| line.split_whitespace().nth(4) == Some("/.flatpak-info"))
}

fn has_ro_flatpak_mount(mountinfo: &str) -> bool {
    mountinfo.lines().any(|line| {
        let mut fields = line.split_whitespace();
        fields.nth(4) == Some("/.flatpak-info")
            && fields
                .next()
                .is_some_and(|options| options.split(',').any(|option| option == "ro"))
    })
}

fn has_sandbox_cgroup(cgroup: &str) -> bool {
    cgroup.lines().any(|line| {
        line.split('/')
            .any(|segment| segment.starts_with("app-flatpak-") || segment.starts_with("snap."))
    })
}

fn sandboxed_at(process: &Path) -> bool {
    // World-readable /proc/<pid> metadata stays accessible even when
    // /proc/<pid>/root fails with EACCES under PR_SET_DUMPABLE=0 or dropped
    // CAP_SYS_PTRACE.
    let Ok(status) = std::fs::read_to_string(process.join("status")) else {
        return true;
    };
    if has_child_pid_namespace(&status) {
        return true;
    }
    let Ok(mountinfo) = std::fs::read_to_string(process.join("mountinfo")) else {
        return true;
    };
    if has_flatpak_mount(&mountinfo) {
        return true;
    }
    let Ok(cgroup) = std::fs::read_to_string(process.join("cgroup")) else {
        return true;
    };
    if has_sandbox_cgroup(&cgroup) {
        return true;
    }
    matches!(process.join("root").try_exists(), Ok(true))
        && process
            .join("root/.flatpak-info")
            .try_exists()
            .unwrap_or(true)
}

/// Whether `pid` (owned by `uid`) is an unsandboxed process belonging to root
/// or to a user currently owning an active local seat session.
#[must_use]
pub fn allow_seat_peer(pid: u32, uid: u32) -> bool {
    if sandboxed(pid) {
        return false;
    }
    if uid == 0 {
        return true;
    }
    uid_owns_active_seat(
        uid,
        Path::new("/run/systemd/seats"),
        Path::new("/run/systemd/sessions"),
    )
}

fn uid_owns_active_seat(uid: u32, seats_dir: &Path, sessions_dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(seats_dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let Ok(seat) = std::fs::read_to_string(entry.path()) else {
            continue;
        };
        let Some(active) = seat
            .lines()
            .find_map(|line| line.strip_prefix("ACTIVE="))
            .map(str::trim)
            .filter(|id| !id.is_empty() && !id.contains('/'))
        else {
            continue;
        };
        let Ok(session) = std::fs::read_to_string(sessions_dir.join(active)) else {
            continue;
        };
        let session_uid = session
            .lines()
            .find_map(|line| line.strip_prefix("UID="))
            .and_then(|value| value.trim().parse::<u32>().ok());
        let is_user = session
            .lines()
            .find_map(|line| line.strip_prefix("CLASS="))
            .is_none_or(|class| class.trim() == "user");
        if session_uid == Some(uid) && is_user {
            return true;
        }
    }
    false
}

/// The parent process ID of `pid` from `/proc/<pid>/stat`, when readable.
#[must_use]
pub fn parent_pid(pid: i32) -> Option<i32> {
    if pid <= 0 {
        return None;
    }
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    parent_pid_in(&stat)
}

fn parent_pid_in(stat: &str) -> Option<i32> {
    // The process name in parentheses may hold spaces or parentheses, so the
    // fields following it begin after the last closing parenthesis.
    let (_, rest) = stat.rsplit_once(')')?;
    rest.split_whitespace().nth(1)?.parse().ok()
}

/// The callers asked about, each with whether it left the bus meanwhile:
/// the bus answers and tells of callers leaving over two connections, in
/// either order. Unique names are never used again on a bus.
#[derive(Default)]
pub struct Lookups(HashMap<String, bool>);

impl Lookups {
    pub fn start(&mut self, name: &str) {
        self.0.insert(name.to_owned(), false);
    }

    pub fn left(&mut self, name: &str) {
        if let Some(left) = self.0.get_mut(name) {
            *left = true;
        }
    }

    /// Whether `name` is still on the bus as it is known.
    pub fn end(&mut self, name: &str) -> bool {
        self.0.remove(name) == Some(false)
    }
}

#[cfg(test)]
mod tests;
