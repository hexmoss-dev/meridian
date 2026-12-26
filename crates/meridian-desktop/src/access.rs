//! Telling a sandboxed app from the rest of the session, as the session's
//! services do before answering one.

use std::{collections::HashMap, io::Read as _, path::Path};

// Real `.flatpak-info` files are a few kilobytes; 64 KiB stops oversized files
// from consuming memory during caller checks.
const MAX_FLATPAK_INFO_BYTES: u64 = 64 * 1024;

/// Whether the process `pid` runs in a sandbox, failing closed when its
/// `/proc` metadata cannot be read.
#[must_use]
pub fn sandboxed(pid: u32) -> bool {
    sandboxed_at(&Path::new("/proc").join(pid.to_string()))
}

/// The app id of the sandboxed process `pid`, as its sandbox names it.
#[must_use]
pub fn app_id(pid: u32) -> Option<String> {
    app_id_at(&Path::new("/proc").join(pid.to_string()))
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

fn read_flatpak_info(path: &Path) -> Option<String> {
    let fd = rustix::fs::open(
        path,
        rustix::fs::OFlags::RDONLY
            | rustix::fs::OFlags::CLOEXEC
            | rustix::fs::OFlags::NONBLOCK
            | rustix::fs::OFlags::NOFOLLOW,
        rustix::fs::Mode::empty(),
    )
    .ok()?;
    let file = std::fs::File::from(fd);
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || metadata.len() > MAX_FLATPAK_INFO_BYTES {
        return None;
    }
    let mut text = String::new();
    file.take(MAX_FLATPAK_INFO_BYTES + 1)
        .read_to_string(&mut text)
        .ok()?;
    if text.len() as u64 > MAX_FLATPAK_INFO_BYTES {
        return None;
    }
    crate::KeyFile::parse(&text)
        .string("Application", "name")
        .filter(|id| !id.is_empty())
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

fn app_id_at(process: &Path) -> Option<String> {
    let cgroup_id = cgroup_flatpak_app_id(process);
    let ro_mount = std::fs::read_to_string(process.join("mountinfo"))
        .is_ok_and(|mountinfo| has_ro_flatpak_mount(&mountinfo));
    let file_id = ro_mount
        .then(|| read_flatpak_info(&process.join("root/.flatpak-info")))
        .flatten();
    match (cgroup_id, file_id) {
        (Some(cg), Some(file)) if cg != file => None,
        (Some(cg), _) => is_valid_app_id(&cg).then_some(cg),
        (None, Some(file)) => is_valid_app_id(&file).then_some(file),
        (None, None) => None,
    }
}

fn unescape_systemd_unit(escaped: &str) -> String {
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
