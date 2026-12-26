//! Runtime systemd memory and OOM protection for active Meridian graphical
//! sessions, excluding SSH and plain TTY logins.

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    fs,
    io::{self, Read, Write},
    os::{fd::OwnedFd, unix::fs::DirBuilderExt},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use meridian_dmem::{
    Places, children, is_meridian_session, max_total_memory_low, memory_low_for_holder,
    total_ram_bytes,
};
use rustix::fs::{AtFlags, Mode, OFlags};
use tracing::{debug, warn};
use zbus::{
    blocking::Connection,
    zvariant::{OwnedObjectPath, OwnedValue, Value},
};

const SYSTEMD: &str = "org.freedesktop.systemd1";
const SYSTEMD_PATH: &str = "/org/freedesktop/systemd1";
const SYSTEMD_MANAGER: &str = "org.freedesktop.systemd1.Manager";
const SYSTEMD_SLICE: &str = "org.freedesktop.systemd1.Slice";
const SYSTEMD_SERVICE: &str = "org.freedesktop.systemd1.Service";
const SYSTEMD_SCOPE: &str = "org.freedesktop.systemd1.Scope";
const LOGIN1: &str = "org.freedesktop.login1";
const LOGIN1_PATH: &str = "/org/freedesktop/login1";
const LOGIN1_MANAGER: &str = "org.freedesktop.login1.Manager";
const LOGIN1_SESSION: &str = "org.freedesktop.login1.Session";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const NO_SUCH_UNIT: &str = "org.freedesktop.systemd1.NoSuchUnit";
const DEFAULT_STATE_DIR: &str = "/run/meridian-dmem";
// A saved u64 decimal baseline is at most 20 bytes; 64 bytes bounds state file reads.
const MAX_STATE_FILE_BYTES: u64 = 64;
// Caps protected scopes per user to bound MemoryLow inflation and D-Bus work.
const MAX_PROTECTED_SCOPES_PER_USER: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WriteOutcome {
    Applied,
    NoSuchUnit,
    Failed,
}

#[derive(Default)]
struct HolderFloor {
    saved: Option<u64>,
    applied: Option<u64>,
}

impl HolderFloor {
    fn apply(
        &mut self,
        bus: &Connection,
        state_dir: &Path,
        unit: &str,
        interface: &str,
        wanted: u64,
    ) {
        if wanted == 0 {
            return;
        }
        if self.saved.is_none() {
            let prior = read_saved_low(state_dir, unit).or_else(|| {
                let current = unit_property::<u64>(bus, unit, interface, "MemoryLow")?;
                if current >= wanted {
                    return None;
                }
                write_saved_low(state_dir, unit, current);
                Some(current)
            });
            let Some(prior) = prior else {
                return;
            };
            self.saved = Some(prior);
        }
        let Some(floor) = self.saved else {
            return;
        };
        let desired = wanted.max(floor);
        if self.applied != Some(desired)
            && set_memory_low(bus, unit, desired) == WriteOutcome::Applied
        {
            self.applied = Some(desired);
        }
    }

    fn restore(&mut self, bus: &Connection, state_dir: &Path, unit: &str) -> bool {
        let Some(bytes) = self.saved.or_else(|| read_saved_low(state_dir, unit)) else {
            self.applied = None;
            return true;
        };
        match set_memory_low(bus, unit, bytes) {
            WriteOutcome::Applied | WriteOutcome::NoSuchUnit => {
                self.saved = None;
                self.applied = None;
                remove_saved_low(state_dir, unit);
                true
            }
            WriteOutcome::Failed => false,
        }
    }
}

struct SavedScope {
    memory_low: Option<u64>,
    oom_preference: Option<String>,
}

#[derive(Default)]
struct SavedUser {
    slice: HolderFloor,
    manager: HolderFloor,
}

pub struct SessionProtector {
    bus: Connection,
    holder_memory_low: u64,
    max_total_memory_low: u64,
    state_dir: PathBuf,
    user_slice: HolderFloor,
    users: HashMap<u32, SavedUser>,
    scopes: HashMap<String, SavedScope>,
    active_sessions: Option<BTreeSet<(u32, String)>>,
    disconnected: bool,
}

impl SessionProtector {
    pub fn connect() -> Option<Self> {
        let bus = Connection::system()
            .inspect_err(|error| warn!("no system bus for session protection: {error}"))
            .ok()?;
        let total_ram = total_ram_bytes();
        Some(Self::with_bus_and_state(
            bus,
            memory_low_for_holder(total_ram),
            max_total_memory_low(total_ram),
            PathBuf::from(DEFAULT_STATE_DIR),
        ))
    }

    pub(crate) fn with_bus_and_state(
        bus: Connection,
        holder_memory_low: u64,
        max_total_memory_low: u64,
        state_dir: PathBuf,
    ) -> Self {
        Self {
            bus,
            holder_memory_low,
            max_total_memory_low,
            state_dir,
            user_slice: HolderFloor::default(),
            users: HashMap::new(),
            scopes: HashMap::new(),
            active_sessions: None,
            disconnected: false,
        }
    }

    pub fn is_disconnected(&self) -> bool {
        self.disconnected
    }

    /// Reconciles active Meridian graphical sessions with runtime systemd
    /// `MemoryLow` and `ManagedOOMPreference=avoid`, preserving higher values
    /// and restoring prior settings once a session ends.
    pub fn sync(&mut self, places: &Places) -> Option<&BTreeSet<(u32, String)>> {
        let active = match active_meridian_sessions(&self.bus, places) {
            Ok(active) => {
                self.disconnected = false;
                active
            }
            Err(disconnected) => {
                self.disconnected = disconnected;
                return self.active_sessions.as_ref();
            }
        };
        let mut by_user: HashMap<u32, Vec<String>> = HashMap::new();
        for (uid, scope) in active {
            by_user.entry(uid).or_default().push(scope);
        }
        let mut active_scopes = HashSet::new();
        let mut verified = BTreeSet::new();
        for (&uid, scopes) in &mut by_user {
            scopes.sort_unstable();
            scopes.dedup();
            scopes.truncate(MAX_PROTECTED_SCOPES_PER_USER);
            for scope in scopes.iter() {
                verified.insert((uid, scope.clone()));
                active_scopes.insert(scope.clone());
            }
        }
        self.active_sessions = Some(verified);

        self.restore_gone_scopes(&active_scopes);
        self.restore_gone_users(&by_user);
        let users_dir = places.cgroups.join("user.slice");
        self.restore_orphan_users(&users_dir, &by_user);

        if by_user.is_empty() {
            self.user_slice
                .restore(&self.bus, &self.state_dir, "user.slice");
            return self.active_sessions.as_ref();
        }

        let mut total_holders: u64 = 0;
        for (&uid, scopes) in &by_user {
            let user_holders = (scopes.len() as u64).saturating_add(1);
            total_holders = total_holders.saturating_add(user_holders);
            self.protect_user(uid, user_holders);
            for scope in scopes {
                self.protect_scope(scope);
            }
        }
        let wanted = self
            .holder_memory_low
            .saturating_mul(total_holders)
            .min(self.max_total_memory_low);
        self.user_slice.apply(
            &self.bus,
            &self.state_dir,
            "user.slice",
            SYSTEMD_SLICE,
            wanted,
        );
        self.active_sessions.as_ref()
    }

    fn protect_user(&mut self, uid: u32, holders: u64) {
        let unit_low = self.holder_memory_low.min(self.max_total_memory_low);
        if unit_low == 0 {
            return;
        }
        let slice_name = format!("user-{uid}.slice");
        let manager_name = format!("user@{uid}.service");
        let saved = self.users.entry(uid).or_default();
        let slice_wanted = unit_low
            .saturating_mul(holders)
            .min(self.max_total_memory_low);
        saved.slice.apply(
            &self.bus,
            &self.state_dir,
            &slice_name,
            SYSTEMD_SLICE,
            slice_wanted,
        );
        saved.manager.apply(
            &self.bus,
            &self.state_dir,
            &manager_name,
            SYSTEMD_SERVICE,
            unit_low,
        );
    }

    fn protect_scope(&mut self, scope: &str) {
        if self.scopes.contains_key(scope) {
            return;
        }
        let Some(current_low) = unit_property::<u64>(&self.bus, scope, SYSTEMD_SCOPE, "MemoryLow")
        else {
            return;
        };
        let Some(current_oom) =
            unit_property::<String>(&self.bus, scope, SYSTEMD_SCOPE, "ManagedOOMPreference")
        else {
            return;
        };
        let saved_low = (self.holder_memory_low > 0 && current_low < self.holder_memory_low)
            .then_some(current_low);
        let saved_oom = (current_oom == "none").then_some(current_oom);

        let mut props: Vec<(&str, Value<'_>)> = Vec::new();
        if saved_low.is_some() {
            props.push(("MemoryLow", Value::from(self.holder_memory_low)));
        }
        if saved_oom.is_some() {
            props.push(("ManagedOOMPreference", Value::from("avoid")));
        }
        if !props.is_empty() && set_properties(&self.bus, scope, props) != WriteOutcome::Applied {
            return;
        }
        self.scopes.insert(
            scope.to_owned(),
            SavedScope {
                memory_low: saved_low,
                oom_preference: saved_oom,
            },
        );
    }

    fn restore_gone_scopes(&mut self, active: &HashSet<String>) {
        let gone: Vec<String> = self
            .scopes
            .keys()
            .filter(|scope| !active.contains(*scope))
            .cloned()
            .collect();
        for scope in gone {
            let Some(saved) = self.scopes.remove(&scope) else {
                continue;
            };
            let mut props: Vec<(&str, Value<'_>)> = Vec::new();
            if let Some(low) = saved.memory_low {
                props.push(("MemoryLow", Value::from(low)));
            }
            if let Some(pref) = saved.oom_preference {
                props.push(("ManagedOOMPreference", Value::from(pref)));
            }
            if !props.is_empty() {
                let _ = set_properties(&self.bus, &scope, props);
            }
        }
    }

    fn restore_gone_users(&mut self, active: &HashMap<u32, Vec<String>>) {
        let gone: Vec<u32> = self
            .users
            .keys()
            .filter(|uid| !active.contains_key(*uid))
            .copied()
            .collect();
        for uid in gone {
            let Some(mut saved) = self.users.remove(&uid) else {
                continue;
            };
            let slice_name = format!("user-{uid}.slice");
            let manager_name = format!("user@{uid}.service");
            let manager_ok = saved
                .manager
                .restore(&self.bus, &self.state_dir, &manager_name);
            let slice_ok = saved.slice.restore(&self.bus, &self.state_dir, &slice_name);
            if !manager_ok || !slice_ok {
                self.users.insert(uid, saved);
            }
        }
    }

    fn restore_orphan_users(&self, users_dir: &Path, active: &HashMap<u32, Vec<String>>) {
        for slice_dir in children(users_dir, "user-", ".slice") {
            let Some(slice_name) = slice_dir.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            let Some(uid) = slice_name
                .strip_prefix("user-")
                .and_then(|rest| rest.strip_suffix(".slice"))
                .and_then(|text| text.parse::<u32>().ok())
            else {
                continue;
            };
            if active.contains_key(&uid) || self.users.contains_key(&uid) {
                continue;
            }
            let manager_name = format!("user@{uid}.service");
            HolderFloor::default().restore(&self.bus, &self.state_dir, &manager_name);
            HolderFloor::default().restore(&self.bus, &self.state_dir, slice_name);
        }
    }
}

fn state_file_name(unit: &str) -> Option<String> {
    let valid = !unit.is_empty()
        && unit != "."
        && unit != ".."
        && unit
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'@'));
    valid.then(|| format!("{unit}.memory-low"))
}

fn open_state_dir(state_dir: &Path, create: bool) -> io::Result<OwnedFd> {
    if create {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(state_dir)?;
    }
    let dir_fd = rustix::fs::open(
        state_dir,
        OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::RDONLY,
        Mode::empty(),
    )?;
    if create {
        rustix::fs::fchmod(&dir_fd, Mode::from_raw_mode(0o700))?;
    }
    Ok(dir_fd)
}

fn read_saved_low(state_dir: &Path, unit: &str) -> Option<u64> {
    let name = state_file_name(unit)?;
    let dir_fd = open_state_dir(state_dir, false).ok()?;
    let fd = rustix::fs::openat(
        &dir_fd,
        &name,
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK | OFlags::NOFOLLOW,
        Mode::empty(),
    )
    .ok()?;
    let file = fs::File::from(fd);
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || metadata.len() > MAX_STATE_FILE_BYTES {
        return None;
    }
    let mut bytes = Vec::with_capacity(usize::try_from(metadata.len()).unwrap_or(0));
    file.take(MAX_STATE_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_STATE_FILE_BYTES {
        return None;
    }
    std::str::from_utf8(&bytes).ok()?.trim().parse().ok()
}

fn write_saved_low(state_dir: &Path, unit: &str, bytes: u64) {
    static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);
    let Some(name) = state_file_name(unit) else {
        return;
    };
    let dir_fd = match open_state_dir(state_dir, true) {
        Ok(fd) => fd,
        Err(error) => {
            debug!("could not open state dir {}: {error}", state_dir.display());
            return;
        }
    };
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let temp = format!(".tmp-{}-{seq}", std::process::id());
    let fd = match rustix::fs::openat(
        &dir_fd,
        &temp,
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::from_raw_mode(0o600),
    ) {
        Ok(fd) => fd,
        Err(error) => {
            debug!("could not create state temp for {unit}: {error}");
            return;
        }
    };
    let write_result = fs::File::from(fd).write_all(bytes.to_string().as_bytes());
    if let Err(error) = write_result {
        let _ = rustix::fs::unlinkat(&dir_fd, &temp, AtFlags::empty());
        debug!("could not write saved MemoryLow for {unit}: {error}");
        return;
    }
    match rustix::fs::linkat(&dir_fd, &temp, &dir_fd, &name, AtFlags::empty()) {
        Ok(()) | Err(rustix::io::Errno::EXIST) => {}
        Err(error) => debug!("could not publish saved MemoryLow for {unit}: {error}"),
    }
    let _ = rustix::fs::unlinkat(&dir_fd, &temp, AtFlags::empty());
}

fn remove_saved_low(state_dir: &Path, unit: &str) {
    let Some(name) = state_file_name(unit) else {
        return;
    };
    let Ok(dir_fd) = open_state_dir(state_dir, false) else {
        return;
    };
    let _ = rustix::fs::unlinkat(&dir_fd, &name, AtFlags::empty());
}

type SessionEntry = (String, u32, String, String, OwnedObjectPath);

fn active_meridian_sessions(bus: &Connection, places: &Places) -> Result<Vec<(u32, String)>, bool> {
    let reply = match bus.call_method(
        Some(LOGIN1),
        LOGIN1_PATH,
        Some(LOGIN1_MANAGER),
        "ListSessions",
        &(),
    ) {
        Ok(reply) => reply,
        Err(error) => {
            let disconnected = matches!(error, zbus::Error::InputOutput(_));
            warn!("could not list login sessions: {error}");
            return Err(disconnected);
        }
    };
    let sessions = match reply.body().deserialize::<Vec<SessionEntry>>() {
        Ok(sessions) => sessions,
        Err(error) => {
            warn!("could not decode login sessions: {error}");
            return Err(false);
        }
    };
    let mut found = Vec::new();
    for (_, uid, _, seat, path) in sessions {
        let Some(state) = session_string(bus, &path, "State") else {
            continue;
        };
        if !matches!(state.as_str(), "active" | "online") {
            continue;
        }
        let Some(scope) = session_string(bus, &path, "Scope") else {
            continue;
        };
        let Some(session_type) = session_string(bus, &path, "Type") else {
            continue;
        };
        let desktop = session_string(bus, &path, "Desktop").unwrap_or_default();
        if !scope.is_empty()
            && is_meridian_session(places, uid, &scope, &session_type, &desktop, &seat)
        {
            found.push((uid, scope));
        }
    }
    Ok(found)
}

fn session_string(bus: &Connection, path: &OwnedObjectPath, property: &str) -> Option<String> {
    let value: OwnedValue = bus
        .call_method(
            Some(LOGIN1),
            path.as_str(),
            Some(PROPERTIES),
            "Get",
            &(LOGIN1_SESSION, property),
        )
        .ok()?
        .body()
        .deserialize()
        .ok()?;
    String::try_from(value).ok()
}

fn unit_object_path(bus: &Connection, unit: &str) -> Option<OwnedObjectPath> {
    bus.call_method(
        Some(SYSTEMD),
        SYSTEMD_PATH,
        Some(SYSTEMD_MANAGER),
        "GetUnit",
        &(unit,),
    )
    .ok()?
    .body()
    .deserialize()
    .ok()
}

fn unit_property<T: TryFrom<OwnedValue>>(
    bus: &Connection,
    unit: &str,
    interface: &str,
    property: &str,
) -> Option<T> {
    let path = unit_object_path(bus, unit)?;
    let value: OwnedValue = bus
        .call_method(
            Some(SYSTEMD),
            path.as_str(),
            Some(PROPERTIES),
            "Get",
            &(interface, property),
        )
        .ok()?
        .body()
        .deserialize()
        .ok()?;
    T::try_from(value).ok()
}

fn set_memory_low(bus: &Connection, unit: &str, bytes: u64) -> WriteOutcome {
    set_properties(bus, unit, vec![("MemoryLow", Value::from(bytes))])
}

fn set_properties(
    bus: &Connection,
    unit: &str,
    properties: Vec<(&str, Value<'_>)>,
) -> WriteOutcome {
    match bus.call_method(
        Some(SYSTEMD),
        SYSTEMD_PATH,
        Some(SYSTEMD_MANAGER),
        "SetUnitProperties",
        &(unit, true, properties),
    ) {
        Ok(_) => WriteOutcome::Applied,
        Err(zbus::Error::MethodError(name, _, _)) if name.as_str() == NO_SUCH_UNIT => {
            debug!("{unit} ended before runtime properties were applied");
            WriteOutcome::NoSuchUnit
        }
        Err(error) => {
            warn!("could not set runtime properties on {unit}: {error}");
            WriteOutcome::Failed
        }
    }
}

#[cfg(test)]
mod tests;
