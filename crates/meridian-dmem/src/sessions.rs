//! Runtime systemd memory and OOM protection for active Meridian graphical
//! sessions, excluding SSH and plain TTY logins.

use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

use meridian_dmem::{
    MEMORY_LOW_BEFORE, Places, children, is_meridian_session, memory_low_for_holder,
    total_ram_bytes, xattr,
};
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
    fn apply(&mut self, bus: &Connection, cgroup: &Path, unit: &str, interface: &str, wanted: u64) {
        if wanted == 0 {
            return;
        }
        if self.saved.is_none() {
            let prior = read_saved_low(cgroup).or_else(|| {
                let current = unit_property::<u64>(bus, unit, interface, "MemoryLow")?;
                if current >= wanted {
                    return None;
                }
                write_saved_low(cgroup, current);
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

    fn restore(&mut self, bus: &Connection, cgroup: &Path, unit: &str) -> bool {
        let Some(bytes) = self.saved.or_else(|| read_saved_low(cgroup)) else {
            self.applied = None;
            return true;
        };
        match set_memory_low(bus, unit, bytes) {
            WriteOutcome::Applied | WriteOutcome::NoSuchUnit => {
                self.saved = None;
                self.applied = None;
                xattr::remove(cgroup, MEMORY_LOW_BEFORE);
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
    user_slice: HolderFloor,
    users: HashMap<u32, SavedUser>,
    scopes: HashMap<String, SavedScope>,
}

impl SessionProtector {
    pub fn connect() -> Option<Self> {
        let bus = Connection::system()
            .inspect_err(|error| warn!("no system bus for session protection: {error}"))
            .ok()?;
        Some(Self::with_bus(
            bus,
            memory_low_for_holder(total_ram_bytes()),
        ))
    }

    pub(crate) fn with_bus(bus: Connection, holder_memory_low: u64) -> Self {
        Self {
            bus,
            holder_memory_low,
            user_slice: HolderFloor::default(),
            users: HashMap::new(),
            scopes: HashMap::new(),
        }
    }

    /// Reconciles active Meridian graphical sessions with runtime systemd
    /// `MemoryLow` and `ManagedOOMPreference=avoid`, preserving higher values
    /// and restoring prior settings once a session ends.
    pub fn sync(&mut self, places: &Places) {
        let Some(active) = active_meridian_sessions(&self.bus, places) else {
            return;
        };
        let mut by_user: HashMap<u32, Vec<String>> = HashMap::new();
        let mut active_scopes = HashSet::new();
        for (uid, scope) in active {
            active_scopes.insert(scope.clone());
            by_user.entry(uid).or_default().push(scope);
        }

        self.restore_gone_scopes(&active_scopes);
        self.restore_gone_users(places, &by_user);
        let users_dir = places.cgroups.join("user.slice");
        self.restore_orphan_users(&users_dir, &by_user);

        if by_user.is_empty() {
            self.user_slice.restore(&self.bus, &users_dir, "user.slice");
            return;
        }

        let mut total_holders: u64 = 0;
        for (&uid, scopes) in &by_user {
            let user_holders = (scopes.len() as u64).saturating_add(1);
            total_holders = total_holders.saturating_add(user_holders);
            self.protect_user(places, uid, user_holders);
            for scope in scopes {
                self.protect_scope(scope);
            }
        }
        let wanted = self.holder_memory_low.saturating_mul(total_holders);
        self.user_slice
            .apply(&self.bus, &users_dir, "user.slice", SYSTEMD_SLICE, wanted);
    }

    fn protect_user(&mut self, places: &Places, uid: u32, holders: u64) {
        let unit_low = self.holder_memory_low;
        if unit_low == 0 {
            return;
        }
        let slice_name = format!("user-{uid}.slice");
        let manager_name = format!("user@{uid}.service");
        let slice_dir = places.cgroups.join("user.slice").join(&slice_name);
        let manager_dir = slice_dir.join(&manager_name);
        let saved = self.users.entry(uid).or_default();
        saved.slice.apply(
            &self.bus,
            &slice_dir,
            &slice_name,
            SYSTEMD_SLICE,
            unit_low.saturating_mul(holders),
        );
        saved.manager.apply(
            &self.bus,
            &manager_dir,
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

    fn restore_gone_users(&mut self, places: &Places, active: &HashMap<u32, Vec<String>>) {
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
            let slice_dir = places.cgroups.join("user.slice").join(&slice_name);
            let manager_ok =
                saved
                    .manager
                    .restore(&self.bus, &slice_dir.join(&manager_name), &manager_name);
            let slice_ok = saved.slice.restore(&self.bus, &slice_dir, &slice_name);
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
            HolderFloor::default().restore(
                &self.bus,
                &slice_dir.join(&manager_name),
                &manager_name,
            );
            HolderFloor::default().restore(&self.bus, &slice_dir, slice_name);
        }
    }
}

fn read_saved_low(cgroup: &Path) -> Option<u64> {
    xattr::read_u64(cgroup, MEMORY_LOW_BEFORE)
}

fn write_saved_low(cgroup: &Path, bytes: u64) {
    if let Err(error) = xattr::save_once(cgroup, MEMORY_LOW_BEFORE, &bytes.to_string()) {
        debug!(
            "could not stash {MEMORY_LOW_BEFORE} on {}: {error}",
            cgroup.display()
        );
    }
}

type SessionEntry = (String, u32, String, String, OwnedObjectPath);

fn active_meridian_sessions(bus: &Connection, places: &Places) -> Option<Vec<(u32, String)>> {
    let reply = match bus.call_method(
        Some(LOGIN1),
        LOGIN1_PATH,
        Some(LOGIN1_MANAGER),
        "ListSessions",
        &(),
    ) {
        Ok(reply) => reply,
        Err(error) => {
            warn!("could not list login sessions: {error}");
            return None;
        }
    };
    let sessions = match reply.body().deserialize::<Vec<SessionEntry>>() {
        Ok(sessions) => sessions,
        Err(error) => {
            warn!("could not decode login sessions: {error}");
            return None;
        }
    };
    let mut found = Vec::new();
    for (_, uid, _, _, path) in sessions {
        let Some(scope) = session_string(bus, &path, "Scope") else {
            continue;
        };
        let Some(session_type) = session_string(bus, &path, "Type") else {
            continue;
        };
        let desktop = session_string(bus, &path, "Desktop").unwrap_or_default();
        if !scope.is_empty() && is_meridian_session(places, uid, &scope, &session_type, &desktop) {
            found.push((uid, scope));
        }
    }
    Some(found)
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
