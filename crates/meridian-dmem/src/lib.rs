//! Graphics memory kept for a cgroup over the dmem controller: what a
//! cgroup has in `dmem.low` of a GPU's memory is evicted to system memory
//! only once nothing unprotected is left there, and only as far as its
//! parents keep that much too.
//!
//! The controller has to be turned on in each cgroup down from the root
//! before its children have the files. Root turns it on down to each user's
//! slice, which gives their systemd the files; the session turns it on from
//! there down to app.slice, where each app has a unit of its own. Root must
//! not turn it on inside a user's systemd: that cgroup is made empty and
//! its process put in after, which the kernel refuses once the controller
//! is on for children, and the user's systemd fails to start.

pub mod xattr;

use std::{
    collections::BTreeSet,
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

use rustix::fs::{Mode, OFlags};

// Bounds per-scope /proc reads so a user cannot force unbounded allocation or
// PID scans inside the root daemon.
const MAX_PROC_READ_BYTES: usize = 64 * 1024;
const MAX_PIDS_PER_SCOPE: usize = 256;
const TRUSTED_COMPOSITOR_EXES: &[&str] = &["/usr/libexec/meridian-compositor", "/usr/bin/meridian"];

/// Where cgroups and processes are found: the system's own, or a made up
/// tree to try things on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Places {
    pub cgroups: PathBuf,
    pub processes: PathBuf,
}

impl Places {
    pub fn system() -> Self {
        Self {
            cgroups: "/sys/fs/cgroup".into(),
            processes: "/proc".into(),
        }
    }

    /// The GPU memory the controller keeps count of: a line of
    /// `dmem.capacity` for each device's region, as `DRIVER/DEVICE/REGION
    /// BYTES`. The kernel leaves the name to the driver: amdgpu and xe give
    /// `drm/…`, NVIDIA's open modules `nvidia/…/vidmem`. Some drivers list
    /// regions of none.
    pub fn regions(&self) -> Vec<Region> {
        let capacity = fs::read_to_string(self.cgroups.join("dmem.capacity")).unwrap_or_default();
        capacity
            .lines()
            .filter_map(|line| {
                let (name, bytes) = line.split_once(' ')?;
                let bytes = bytes.trim().parse().ok()?;
                let of_a_device = name.split('/').map(str::is_empty).eq([false; 3]);
                (of_a_device && bytes > 0).then(|| Region {
                    name: name.to_owned(),
                    bytes,
                })
            })
            .collect()
    }

    /// The cgroup of a user's systemd, which it hands its units' cgroups.
    pub fn user_manager(&self, uid: u32) -> PathBuf {
        self.cgroups
            .join("user.slice")
            .join(format!("user-{uid}.slice"))
            .join(format!("user@{uid}.service"))
    }

    /// Whether graphics memory can be kept for a user's apps: the kernel
    /// counts some, and root turned the controller on down to the user's
    /// systemd, which is to turn it on for its units.
    pub fn available(&self, uid: u32) -> bool {
        !self.regions().is_empty() && self.user_manager(uid).join("dmem.low").exists()
    }

    /// Whether a user's systemd can weigh CPU time between their units: the
    /// cpu controller is handed to it, as systemd hands it by default.
    pub fn weighs_cpu(&self, uid: u32) -> bool {
        fs::read_to_string(self.user_manager(uid).join("cgroup.controllers"))
            .is_ok_and(|controllers| controllers.split_whitespace().any(|name| name == "cpu"))
    }

    /// The cgroup a process is in, from the root of the tree.
    pub fn cgroup_of(&self, pid: u32) -> Option<String> {
        let listed =
            fs::read_to_string(self.processes.join(pid.to_string()).join("cgroup")).ok()?;
        listed
            .lines()
            .find_map(|line| line.strip_prefix("0::"))
            .map(str::to_owned)
    }

    /// The unit of a user's app a process runs in, when it has one under
    /// app.slice: a scope or service of its own, or a slice around those.
    pub fn app_unit(&self, uid: u32, pid: u32) -> Option<String> {
        let relative = self.app_cgroup(uid, pid)?;
        relative
            .components()
            .next()
            .and_then(|first| first.as_os_str().to_str())
            .map(str::to_owned)
    }

    /// Relative path under `app.slice` for `pid`'s actual cgroup, preserving
    /// nested sub-cgroups such as Flatpak's `app` leaf or D-Bus sub-slices.
    pub fn app_cgroup(&self, uid: u32, pid: u32) -> Option<PathBuf> {
        let cgroup = self.cgroup_of(pid)?;
        let apps = format!("/user.slice/user-{uid}.slice/user@{uid}.service/app.slice/");
        let tail = cgroup.strip_prefix(&apps)?.trim_end_matches('/');
        if tail.is_empty() {
            return None;
        }
        let mut relative = PathBuf::new();
        for segment in tail.split('/') {
            if segment.is_empty() || segment == "." || segment == ".." {
                return None;
            }
            relative.push(segment);
        }
        Some(relative)
    }
}

/// Memory reclaim floor per protected session holder (`session-N.scope` or
/// `session.slice`): one sixteenth of system RAM, capped at 256 MiB.
pub fn memory_low_for_holder(total_ram_bytes: u64) -> u64 {
    (total_ram_bytes / 16).min(256 << 20)
}

/// Hard ceiling on aggregate `user.slice` `MemoryLow`: one quarter of physical RAM.
pub fn max_total_memory_low(total_ram_bytes: u64) -> u64 {
    total_ram_bytes / 4
}

/// Installed physical RAM in bytes from `/proc/meminfo`, or `0` if unreadable.
pub fn total_ram_bytes() -> u64 {
    let Ok(meminfo) = fs::read_to_string("/proc/meminfo") else {
        return 0;
    };
    parse_memtotal_bytes(&meminfo)
}

fn parse_memtotal_bytes(meminfo: &str) -> u64 {
    meminfo
        .lines()
        .find_map(|line| {
            let rest = line.strip_prefix("MemTotal:")?.trim();
            let kib: u64 = rest.split_whitespace().next()?.parse().ok()?;
            Some(kib.saturating_mul(1024))
        })
        .unwrap_or(0)
}

/// Whether `scope` under `user-{uid}.slice` is a Meridian graphical session,
/// excluding SSH logins and plain TTY shells.
pub fn is_meridian_session(
    places: &Places,
    uid: u32,
    scope: &str,
    session_type: &str,
    desktop: &str,
    seat: &str,
) -> bool {
    is_meridian_session_with(
        places,
        uid,
        scope,
        session_type,
        desktop,
        seat,
        TRUSTED_COMPOSITOR_EXES,
    )
}

fn is_meridian_session_with(
    places: &Places,
    uid: u32,
    scope: &str,
    session_type: &str,
    desktop: &str,
    seat: &str,
    trusted_exes: &[&str],
) -> bool {
    if session_type == "wayland" && desktop.eq_ignore_ascii_case("meridian") {
        return true;
    }
    if session_type != "tty" || seat.is_empty() {
        return false;
    }
    if scope.is_empty() || scope.contains('/') || scope == "." || scope == ".." {
        return false;
    }
    let scope_dir = places
        .cgroups
        .join("user.slice")
        .join(format!("user-{uid}.slice"))
        .join(scope);
    scope_has_meridian_compositor_with(places, &scope_dir, trusted_exes)
}

fn scope_has_meridian_compositor(places: &Places, scope_dir: &Path) -> bool {
    scope_has_meridian_compositor_with(places, scope_dir, TRUSTED_COMPOSITOR_EXES)
}

fn scope_has_meridian_compositor_with(
    places: &Places,
    scope_dir: &Path,
    trusted_exes: &[&str],
) -> bool {
    let procs_path = scope_dir.join("cgroup.procs");
    let Some(bytes) = read_bounded_bytes(&procs_path, MAX_PROC_READ_BYTES) else {
        return false;
    };
    let procs = String::from_utf8_lossy(&bytes);
    procs.lines().take(MAX_PIDS_PER_SCOPE).any(|line| {
        let Ok(pid) = line.trim().parse::<u32>() else {
            return false;
        };
        is_meridian_compositor_pid(places, pid, trusted_exes)
    })
}

fn read_bounded_bytes(path: &Path, limit: usize) -> Option<Vec<u8>> {
    let fd = rustix::fs::open(
        path,
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK,
        Mode::empty(),
    )
    .ok()?;
    let file = fs::File::from(fd);
    let mut bytes = Vec::new();
    file.take(u64::try_from(limit).unwrap_or(u64::MAX))
        .read_to_end(&mut bytes)
        .ok()?;
    Some(bytes)
}

fn is_meridian_compositor_pid(places: &Places, pid: u32, trusted_exes: &[&str]) -> bool {
    let dir = places.processes.join(pid.to_string());
    let Ok(exe) = fs::read_link(dir.join("exe")) else {
        return false;
    };
    let Some(exe_str) = exe.to_str() else {
        return false;
    };
    if !trusted_exes.contains(&exe_str) {
        return false;
    }
    let Some(name) = exe.file_name().and_then(|value| value.to_str()) else {
        return false;
    };
    if name == "meridian-compositor" {
        return true;
    }
    if name != "meridian" {
        return false;
    }
    let Some(cmdline) = read_bounded_bytes(&dir.join("cmdline"), MAX_PROC_READ_BYTES) else {
        return false;
    };
    cmdline
        .split(|&byte| byte == 0)
        .any(|arg| arg == b"--session")
}

/// The least CPU utilization, in percent, the focused app's cgroup is
/// given (`cpu.uclamp.min`): enough on a CPU with small cores, or one whose
/// clock follows how busy it is, for a frame's work to be done at a
/// mid clock, without the clock and the big cores every busy task would
/// get with more.
pub const FOCUSED_UCLAMP_MIN: u32 = 50;

/// The extended attribute on a cgroup whose clamp Meridian lifted, keeping
/// the clamp to give it back: a service that sets clamps for the whole
/// session sets this one in its place, and the clamp itself only higher.
pub const CLAMP_BEFORE: &str = "user.meridian.uclamp-min";

/// The extended attribute saving a cgroup's prior `MemoryLow` value across
/// service restarts and session exits.
pub const MEMORY_LOW_BEFORE: &str = "user.meridian.memory-low";

/// Lifts the clamp of each user's slices, and of their systemd, to at least
/// [`FOCUSED_UCLAMP_MIN`]: a cgroup's clamp is capped by its parents', which
/// the kernel starts at 0, and the session lifts the focused app's and
/// app.slice's from there. Only a cgroup whose children have the cpu
/// controller is lifted; theirs would otherwise run at its clamp. A higher
/// clamp stays, marked with [`CLAMP_BEFORE`] all the same, so that it is
/// not lowered under the focused app's. Answers whether there is a clamp to
/// lift.
pub fn lift_users_clamps(places: &Places) -> bool {
    let users = places.cgroups.join("user.slice");
    if !users.join("cpu.uclamp.min").exists() {
        return false;
    }
    let mut cgroups = vec![users.clone()];
    for slice in children(&users, "user-", ".slice") {
        cgroups.extend(children(&slice, "user@", ".service"));
        cgroups.push(slice);
    }
    for cgroup in &cgroups {
        if let Err(error) = lift_clamp(cgroup)
            && error.kind() != io::ErrorKind::NotFound
        {
            tracing::warn!("the clamp of {} not lifted: {error}", cgroup.display());
        }
    }
    true
}

fn lift_clamp(cgroup: &Path) -> io::Result<()> {
    let below = fs::read_to_string(cgroup.join("cgroup.subtree_control"))?;
    if !below.split_whitespace().any(|name| name == "cpu") {
        return Ok(());
    }
    let file = cgroup.join("cpu.uclamp.min");
    let read = fs::read_to_string(&file)?;
    let clamp = match read.trim() {
        "max" => 100.0,
        clamp => clamp.parse().unwrap_or(0.0),
    };
    match rustix::fs::setxattr(
        cgroup,
        CLAMP_BEFORE,
        read.trim().as_bytes(),
        rustix::fs::XattrFlags::CREATE,
    ) {
        Ok(()) | Err(rustix::io::Errno::EXIST) => {}
        Err(error) => return Err(error.into()),
    }
    if clamp < f64::from(FOCUSED_UCLAMP_MIN) {
        write(&file, &FOCUSED_UCLAMP_MIN.to_string())?;
    }
    Ok(())
}

/// A GPU's memory, as the controller names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Region {
    pub name: String,
    pub bytes: u64,
}

/// Turns the controller on for the cgroups under `cgroup`.
///
/// # Errors
/// When the controller is not on in `cgroup` itself, or the file is not
/// ours to write.
pub fn turn_on_below(cgroup: &Path) -> io::Result<()> {
    let file = cgroup.join("cgroup.subtree_control");
    if fs::read_to_string(&file).is_ok_and(|enabled| {
        enabled
            .split_whitespace()
            .any(|name| name == "dmem" || name == "+dmem")
    }) {
        return Ok(());
    }
    write(&file, "+dmem")
}

/// Keeps `share` of each region for `cgroup`, 0 keeping nothing.
///
/// # Errors
/// When `cgroup` has no such file, as it has not while the controller is
/// off in its parent, or it is not ours to write.
pub fn keep(cgroup: &Path, regions: &[Region], share: f64) -> io::Result<()> {
    let file = cgroup.join("dmem.low");
    for region in regions {
        let bytes = (region.bytes as f64 * share.clamp(0.0, 1.0)) as u64;
        write(&file, &format!("{} {bytes}", region.name))?;
    }
    Ok(())
}

/// What a login session holds outright of a region: a tenth of it, up to
/// 512 MiB. The compositor runs there, and every frame shown goes through
/// it, a game's too; what it uses is far less, and only what is used is
/// held.
pub fn held_for_session(region: &Region) -> u64 {
    (region.bytes / 10).min(512 << 20)
}

/// Maximum per-user `dmem.min` holders (`user@{uid}.service` plus active
/// Meridian graphical `session-*.scope` units).
pub const MAX_DMEM_HOLDERS_PER_USER: usize = 4;

/// Root's part, for every user there is: the controller on down to each
/// user's slice, never inside their systemd, and all of each region kept for
/// their slice, their systemd and verified Meridian graphical sessions, next
/// to the system's services. Each verified graphical session and its user's
/// systemd hold [`held_for_session`] outright up to
/// [`MAX_DMEM_HOLDERS_PER_USER`] per user, while aggregate `dmem.min` is
/// capped at half of each region. Answers with the users' slices, to follow
/// for systemds and sessions to come.
///
/// # Errors
/// When the controller cannot be turned on for the users.
pub fn set_up_users(
    places: &Places,
    regions: &[Region],
    active_sessions: Option<&BTreeSet<(u32, String)>>,
) -> io::Result<Vec<PathBuf>> {
    let users = places.cgroups.join("user.slice");
    turn_on_below(&places.cgroups)?;
    turn_on_below(&users)?;
    keep(&users, regions, 1.0)?;
    let mut slices = Vec::new();
    let mut all_holders: usize = 0;
    for slice in children(&users, "user-", ".slice") {
        let (Ok(()), Ok(())) = (turn_on_below(&slice), keep(&slice, regions, 1.0)) else {
            continue;
        };
        all_holders =
            all_holders.saturating_add(set_up_user_slice(places, &slice, regions, active_sessions));
        slices.push(slice);
    }
    hold(&users, regions, all_holders)?;
    Ok(slices)
}

fn parse_user_slice_uid(slice: &Path) -> Option<u32> {
    slice
        .file_name()?
        .to_str()?
        .strip_prefix("user-")?
        .strip_suffix(".slice")?
        .parse()
        .ok()
}

fn is_verified_session_scope(
    places: &Places,
    uid: Option<u32>,
    scope: &Path,
    active_sessions: Option<&BTreeSet<(u32, String)>>,
) -> bool {
    if let Some(active) = active_sessions {
        let Some(uid) = uid else {
            return false;
        };
        let Some(name) = scope.file_name().and_then(|name| name.to_str()) else {
            return false;
        };
        return active.contains(&(uid, name.to_owned()));
    }
    scope_has_meridian_compositor(places, scope)
}

fn set_up_user_slice(
    places: &Places,
    slice: &Path,
    regions: &[Region],
    active_sessions: Option<&BTreeSet<(u32, String)>>,
) -> usize {
    let uid = parse_user_slice_uid(slice);
    let mut managers = children(slice, "user@", ".service");
    managers.sort();
    let mut scopes = children(slice, "session-", ".scope");
    scopes.sort();
    let verified: Vec<bool> = scopes
        .iter()
        .map(|scope| is_verified_session_scope(places, uid, scope, active_sessions))
        .collect();
    let has_session = verified.iter().any(|&ok| ok);
    let mut user_holders = 0;
    for manager in &managers {
        // Gone meanwhile, when the user logs out.
        let _ = keep(manager, regions, 1.0);
        let hold_count = usize::from(has_session && user_holders < MAX_DMEM_HOLDERS_PER_USER);
        let _ = hold(manager, regions, hold_count);
        user_holders += hold_count;
    }
    for (scope, is_meridian) in scopes.iter().zip(verified) {
        if is_meridian && user_holders < MAX_DMEM_HOLDERS_PER_USER {
            let _ = keep(scope, regions, 1.0).and_then(|()| hold(scope, regions, 1));
            user_holders += 1;
        } else {
            let _ = hold(scope, regions, 0);
        }
    }
    let _ = hold(slice, regions, user_holders);
    user_holders
}

/// Holds outright, in `dmem.min`, what `holders` login sessions hold,
/// capped at half of each region so unreclaimable holds cannot starve
/// active workloads.
///
/// # Errors
/// When `cgroup` has no such file, as it has not while the controller is
/// off in its parent, or it is not ours to write.
pub fn hold(cgroup: &Path, regions: &[Region], holders: usize) -> io::Result<()> {
    let file = cgroup.join("dmem.min");
    for region in regions {
        let bytes = held_for_session(region)
            .saturating_mul(holders as u64)
            .min(region.bytes / 2);
        write(&file, &format!("{} {bytes}", region.name))?;
    }
    Ok(())
}

/// The cgroups under `parent` named `prefix`…`suffix`.
pub fn children(parent: &Path, prefix: &str, suffix: &str) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(parent) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            name.starts_with(prefix) && name.ends_with(suffix) && entry.path().is_dir()
        })
        .map(|entry| entry.path())
        .collect()
}

fn write(file: &Path, line: &str) -> io::Result<()> {
    fs::OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(file)?
        .write_all(line.as_bytes())
}

#[cfg(test)]
mod tests;
