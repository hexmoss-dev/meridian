use std::{
    fs,
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
};

use zbus::interface;

use super::*;

struct TestBus {
    address: String,
    daemon: Child,
    _dir: tempfile::TempDir,
}

impl TestBus {
    fn start() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("bus.conf");
        fs::write(
            &config,
            format!(
                r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:tmpdir={}</listen>
  <policy context="default">
<allow send_destination="*" eavesdrop="true"/>
<allow eavesdrop="true"/>
<allow own="*"/>
  </policy>
</busconfig>"#,
                dir.path().display()
            ),
        )
        .unwrap();
        let mut daemon = Command::new("dbus-daemon")
            .args([
                format!("--config-file={}", config.display()),
                "--nofork".to_owned(),
                "--nopidfile".to_owned(),
                "--print-address".to_owned(),
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut address = String::new();
        BufReader::new(daemon.stdout.take().unwrap())
            .read_line(&mut address)
            .unwrap();
        Self {
            address: address.trim().to_owned(),
            daemon,
            _dir: dir,
        }
    }
}

impl Drop for TestBus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}

#[derive(Clone, Default)]
struct FakeState {
    sessions: Vec<(String, u32, String, String, String)>,
    memory_low: HashMap<String, u64>,
    oom_pref: HashMap<String, String>,
    fail_reads: HashSet<String>,
    fail_writes: HashSet<String>,
    missing_units: HashSet<String>,
    fail_list_sessions: bool,
    writes: Vec<(String, String, String)>,
    set_calls: Vec<String>,
}

struct FakeLogin1(Arc<Mutex<FakeState>>);

#[interface(name = "org.freedesktop.login1.Manager")]
impl FakeLogin1 {
    fn list_sessions(&self) -> zbus::fdo::Result<Vec<SessionEntry>> {
        let guard = self.0.lock().expect("lock state");
        if guard.fail_list_sessions {
            return Err(zbus::fdo::Error::Failed("login1 restarting".to_owned()));
        }
        Ok(guard
            .sessions
            .iter()
            .map(|(id, uid, ..)| {
                (
                    id.clone(),
                    *uid,
                    "user".to_owned(),
                    "seat0".to_owned(),
                    OwnedObjectPath::try_from(format!("/org/freedesktop/login1/session/{id}"))
                        .expect("session path"),
                )
            })
            .collect())
    }
}

struct FakeSession {
    id: String,
    state: Arc<Mutex<FakeState>>,
}

#[interface(name = "org.freedesktop.login1.Session")]
impl FakeSession {
    #[zbus(property)]
    fn scope(&self) -> String {
        self.field(0)
    }

    #[zbus(property, name = "Type")]
    fn session_type(&self) -> String {
        self.field(1)
    }

    #[zbus(property)]
    fn desktop(&self) -> String {
        self.field(2)
    }
}

impl FakeSession {
    fn field(&self, which: usize) -> String {
        let guard = self.state.lock().unwrap();
        let Some((_, _, scope, kind, desktop)) =
            guard.sessions.iter().find(|(id, ..)| id == &self.id)
        else {
            return String::new();
        };
        match which {
            0 => scope.clone(),
            1 => kind.clone(),
            _ => desktop.clone(),
        }
    }
}

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.freedesktop.systemd1")]
enum FakeSystemdError {
    #[zbus(error)]
    ZBus(zbus::Error),
    NoSuchUnit(String),
    Failed(String),
}

struct FakeSystemd(Arc<Mutex<FakeState>>);

#[interface(name = "org.freedesktop.systemd1.Manager")]
impl FakeSystemd {
    fn get_unit(&self, name: &str) -> zbus::fdo::Result<OwnedObjectPath> {
        if self.0.lock().unwrap().fail_reads.contains(name) {
            return Err(zbus::fdo::Error::Failed(
                "transient read failure".to_owned(),
            ));
        }
        let encoded = name.replace(['-', '.', '@'], "_");
        Ok(OwnedObjectPath::try_from(format!("/org/freedesktop/systemd1/unit/{encoded}")).unwrap())
    }

    fn set_unit_properties(
        &self,
        name: &str,
        runtime: bool,
        properties: Vec<(String, OwnedValue)>,
    ) -> Result<(), FakeSystemdError> {
        assert!(runtime);
        let mut guard = self.0.lock().unwrap();
        guard.set_calls.push(name.to_owned());
        if guard.missing_units.contains(name) {
            return Err(FakeSystemdError::NoSuchUnit(format!("{name} not loaded")));
        }
        if guard.fail_writes.contains(name) {
            return Err(FakeSystemdError::Failed(
                "transient write failure".to_owned(),
            ));
        }
        for (key, value) in properties {
            if key == "MemoryLow" {
                let bytes = u64::try_from(value).unwrap();
                guard.memory_low.insert(name.to_owned(), bytes);
                guard.writes.push((name.to_owned(), key, bytes.to_string()));
            } else if key == "ManagedOOMPreference" {
                let pref = String::try_from(value).unwrap();
                guard.oom_pref.insert(name.to_owned(), pref.clone());
                guard.writes.push((name.to_owned(), key, pref));
            }
        }
        Ok(())
    }
}

struct FakeSlice {
    unit: String,
    state: Arc<Mutex<FakeState>>,
}

#[interface(name = "org.freedesktop.systemd1.Slice")]
impl FakeSlice {
    #[zbus(property)]
    fn memory_low(&self) -> u64 {
        *self
            .state
            .lock()
            .unwrap()
            .memory_low
            .get(&self.unit)
            .unwrap_or(&0)
    }
}

struct FakeService {
    unit: String,
    state: Arc<Mutex<FakeState>>,
}

#[interface(name = "org.freedesktop.systemd1.Service")]
impl FakeService {
    #[zbus(property)]
    fn memory_low(&self) -> u64 {
        *self
            .state
            .lock()
            .unwrap()
            .memory_low
            .get(&self.unit)
            .unwrap_or(&0)
    }
}

struct FakeScope {
    unit: String,
    state: Arc<Mutex<FakeState>>,
}

#[interface(name = "org.freedesktop.systemd1.Scope")]
impl FakeScope {
    #[zbus(property)]
    fn memory_low(&self) -> u64 {
        *self
            .state
            .lock()
            .unwrap()
            .memory_low
            .get(&self.unit)
            .unwrap_or(&0)
    }

    #[zbus(property, name = "ManagedOOMPreference")]
    fn managed_oom_preference(&self) -> String {
        self.state
            .lock()
            .unwrap()
            .oom_pref
            .get(&self.unit)
            .cloned()
            .unwrap_or_else(|| "none".to_owned())
    }
}

fn setup_bus(state: &Arc<Mutex<FakeState>>) -> (TestBus, Connection, Connection) {
    let bus = TestBus::start();
    let server = zbus::blocking::connection::Builder::address(bus.address.as_str())
        .unwrap()
        .name(LOGIN1)
        .unwrap()
        .name(SYSTEMD)
        .unwrap()
        .serve_at(LOGIN1_PATH, FakeLogin1(Arc::clone(state)))
        .unwrap()
        .serve_at(SYSTEMD_PATH, FakeSystemd(Arc::clone(state)))
        .unwrap()
        .serve_at(
            "/org/freedesktop/login1/session/s1",
            FakeSession {
                id: "s1".to_owned(),
                state: Arc::clone(state),
            },
        )
        .unwrap()
        .serve_at(
            "/org/freedesktop/login1/session/s2",
            FakeSession {
                id: "s2".to_owned(),
                state: Arc::clone(state),
            },
        )
        .unwrap()
        .serve_at(
            "/org/freedesktop/systemd1/unit/user_slice",
            FakeSlice {
                unit: "user.slice".to_owned(),
                state: Arc::clone(state),
            },
        )
        .unwrap()
        .serve_at(
            "/org/freedesktop/systemd1/unit/user_1000_slice",
            FakeSlice {
                unit: "user-1000.slice".to_owned(),
                state: Arc::clone(state),
            },
        )
        .unwrap()
        .serve_at(
            "/org/freedesktop/systemd1/unit/user_1000_service",
            FakeService {
                unit: "user@1000.service".to_owned(),
                state: Arc::clone(state),
            },
        )
        .unwrap()
        .serve_at(
            "/org/freedesktop/systemd1/unit/session_1_scope",
            FakeScope {
                unit: "session-1.scope".to_owned(),
                state: Arc::clone(state),
            },
        )
        .unwrap()
        .serve_at(
            "/org/freedesktop/systemd1/unit/session_2_scope",
            FakeScope {
                unit: "session-2.scope".to_owned(),
                state: Arc::clone(state),
            },
        )
        .unwrap()
        .build()
        .unwrap();
    let client = zbus::blocking::connection::Builder::address(bus.address.as_str())
        .unwrap()
        .build()
        .unwrap();
    (bus, server, client)
}

fn fake_places() -> (tempfile::TempDir, Places) {
    let dir = tempfile::tempdir().unwrap();
    let places = Places {
        cgroups: dir.path().join("cgroup"),
        processes: dir.path().join("proc"),
    };
    fs::create_dir_all(
        places
            .cgroups
            .join("user.slice/user-1000.slice/user@1000.service"),
    )
    .unwrap();
    (dir, places)
}

#[test]
fn protects_meridian_session_skips_redundant_writes_and_restores_on_exit() {
    let state = Arc::new(Mutex::new(FakeState::default()));
    state.lock().unwrap().sessions = vec![
        (
            "s1".to_owned(),
            1000,
            "session-1.scope".to_owned(),
            "wayland".to_owned(),
            "meridian".to_owned(),
        ),
        (
            "s2".to_owned(),
            1000,
            "session-2.scope".to_owned(),
            "unspecified".to_owned(),
            String::new(),
        ),
    ];
    let (_bus, _server, client) = setup_bus(&state);
    let (_dir, places) = fake_places();
    let mut protector = SessionProtector::with_bus(client, 100);

    protector.sync(&places);
    {
        let guard = state.lock().unwrap();
        assert_eq!(guard.memory_low.get("session-1.scope"), Some(&100));
        assert_eq!(
            guard.oom_pref.get("session-1.scope").map(String::as_str),
            Some("avoid")
        );
        assert_eq!(guard.memory_low.get("user@1000.service"), Some(&100));
        assert_eq!(guard.memory_low.get("user-1000.slice"), Some(&200));
        assert_eq!(guard.memory_low.get("user.slice"), Some(&200));
        assert!(!guard.memory_low.contains_key("session-2.scope"));
    }

    state.lock().unwrap().writes.clear();
    protector.sync(&places);
    assert!(
        state.lock().unwrap().writes.is_empty(),
        "unchanged sync should emit zero SetUnitProperties calls"
    );

    state.lock().unwrap().sessions.clear();
    protector.sync(&places);
    let guard = state.lock().unwrap();
    assert_eq!(guard.memory_low.get("session-1.scope"), Some(&0));
    assert_eq!(
        guard.oom_pref.get("session-1.scope").map(String::as_str),
        Some("none")
    );
    assert_eq!(guard.memory_low.get("user@1000.service"), Some(&0));
    assert_eq!(guard.memory_low.get("user-1000.slice"), Some(&0));
    assert_eq!(guard.memory_low.get("user.slice"), Some(&0));
}

#[test]
fn preserves_stronger_values_and_retries_after_transient_read_error() {
    let state = Arc::new(Mutex::new(FakeState::default()));
    {
        let mut guard = state.lock().unwrap();
        guard.sessions.push((
            "s1".to_owned(),
            1000,
            "session-1.scope".to_owned(),
            "wayland".to_owned(),
            "meridian".to_owned(),
        ));
        guard.memory_low.insert("user.slice".to_owned(), 500);
        guard
            .oom_pref
            .insert("session-1.scope".to_owned(), "omit".to_owned());
        guard.fail_reads.insert("session-1.scope".to_owned());
        guard.fail_reads.insert("user-1000.slice".to_owned());
    }
    let (_bus, _server, client) = setup_bus(&state);
    let (_dir, places) = fake_places();
    let mut protector = SessionProtector::with_bus(client, 100);

    protector.sync(&places);
    {
        let guard = state.lock().unwrap();
        assert_eq!(guard.memory_low.get("user.slice"), Some(&500));
        assert!(!guard.memory_low.contains_key("session-1.scope"));
        assert!(!guard.memory_low.contains_key("user-1000.slice"));
    }

    state.lock().unwrap().fail_reads.clear();
    protector.sync(&places);
    let guard = state.lock().unwrap();
    assert_eq!(guard.memory_low.get("session-1.scope"), Some(&100));
    assert_eq!(
        guard.oom_pref.get("session-1.scope").map(String::as_str),
        Some("omit")
    );
    assert_eq!(guard.memory_low.get("user-1000.slice"), Some(&200));
    assert_eq!(guard.memory_low.get("user.slice"), Some(&500));
}

#[test]
fn recovers_saved_memory_low_from_xattrs_after_restart() {
    let state = Arc::new(Mutex::new(FakeState::default()));
    {
        let mut guard = state.lock().unwrap();
        guard.sessions.push((
            "s1".to_owned(),
            1000,
            "session-1.scope".to_owned(),
            "wayland".to_owned(),
            "meridian".to_owned(),
        ));
        guard.memory_low.insert("user.slice".to_owned(), 50);
        guard.memory_low.insert("user-1000.slice".to_owned(), 25);
    }
    let (_bus, _server, client) = setup_bus(&state);
    let (_dir, places) = fake_places();
    let mut first = SessionProtector::with_bus(client.clone(), 100);
    first.sync(&places);
    drop(first);

    // Simulate daemon restart after the session has already ended.
    state.lock().unwrap().sessions.clear();
    let mut restarted = SessionProtector::with_bus(client, 100);
    restarted.sync(&places);
    let guard = state.lock().unwrap();
    assert_eq!(guard.memory_low.get("user.slice"), Some(&50));
    assert_eq!(guard.memory_low.get("user-1000.slice"), Some(&25));
    assert_eq!(guard.memory_low.get("user@1000.service"), Some(&0));
}

#[test]
fn skips_reconciliation_when_list_sessions_fails() {
    let state = Arc::new(Mutex::new(FakeState::default()));
    {
        let mut guard = state.lock().expect("lock state");
        guard.sessions.push((
            "s1".to_owned(),
            1000,
            "session-1.scope".to_owned(),
            "wayland".to_owned(),
            "meridian".to_owned(),
        ));
        guard.memory_low.insert("user.slice".to_owned(), 50);
        guard.memory_low.insert("user-1000.slice".to_owned(), 25);
    }
    let (_bus, _server, client) = setup_bus(&state);
    let (_dir, places) = fake_places();
    let mut protector = SessionProtector::with_bus(client, 100);

    protector.sync(&places);
    let user_slice_dir = places.cgroups.join("user.slice");
    assert_eq!(read_saved_low(&user_slice_dir), Some(50));

    state.lock().expect("lock state").fail_list_sessions = true;
    protector.sync(&places);
    {
        let guard = state.lock().expect("lock state");
        assert_eq!(guard.memory_low.get("session-1.scope"), Some(&100));
        assert_eq!(
            guard.oom_pref.get("session-1.scope").map(String::as_str),
            Some("avoid")
        );
        assert_eq!(guard.memory_low.get("user@1000.service"), Some(&100));
        assert_eq!(guard.memory_low.get("user-1000.slice"), Some(&200));
        assert_eq!(guard.memory_low.get("user.slice"), Some(&200));
    }
    assert_eq!(read_saved_low(&user_slice_dir), Some(50));

    {
        let mut guard = state.lock().expect("lock state");
        guard.fail_list_sessions = false;
        guard.sessions.clear();
    }
    protector.sync(&places);
    let guard = state.lock().expect("lock state");
    assert_eq!(guard.memory_low.get("user.slice"), Some(&50));
    assert_eq!(guard.memory_low.get("user-1000.slice"), Some(&25));
    assert_eq!(guard.memory_low.get("user@1000.service"), Some(&0));
}

#[test]
fn preserves_saved_xattr_when_restore_write_fails_and_retries() {
    let state = Arc::new(Mutex::new(FakeState::default()));
    {
        let mut guard = state.lock().unwrap();
        guard.sessions.push((
            "s1".to_owned(),
            1000,
            "session-1.scope".to_owned(),
            "wayland".to_owned(),
            "meridian".to_owned(),
        ));
        guard.memory_low.insert("user.slice".to_owned(), 50);
        guard.memory_low.insert("user-1000.slice".to_owned(), 25);
    }
    let (_bus, _server, client) = setup_bus(&state);
    let (_dir, places) = fake_places();
    let mut protector = SessionProtector::with_bus(client, 100);

    protector.sync(&places);
    let user_slice_dir = places.cgroups.join("user.slice");
    let user_1000_dir = user_slice_dir.join("user-1000.slice");
    assert_eq!(read_saved_low(&user_slice_dir), Some(50));
    assert_eq!(read_saved_low(&user_1000_dir), Some(25));

    {
        let mut guard = state.lock().unwrap();
        guard.sessions.clear();
        guard.fail_writes.insert("user.slice".to_owned());
        guard.fail_writes.insert("user-1000.slice".to_owned());
    }
    protector.sync(&places);
    assert_eq!(read_saved_low(&user_slice_dir), Some(50));
    assert_eq!(read_saved_low(&user_1000_dir), Some(25));
    {
        let guard = state.lock().unwrap();
        assert_eq!(guard.memory_low.get("user.slice"), Some(&200));
        assert_eq!(guard.memory_low.get("user-1000.slice"), Some(&200));
    }

    state.lock().unwrap().fail_writes.clear();
    protector.sync(&places);
    assert_eq!(read_saved_low(&user_slice_dir), None);
    assert_eq!(read_saved_low(&user_1000_dir), None);
    let guard = state.lock().unwrap();
    assert_eq!(guard.memory_low.get("user.slice"), Some(&50));
    assert_eq!(guard.memory_low.get("user-1000.slice"), Some(&25));
}

#[test]
fn clears_saved_state_and_does_not_requeue_when_unit_is_gone() {
    let state = Arc::new(Mutex::new(FakeState::default()));
    {
        let mut guard = state.lock().unwrap();
        guard.sessions.push((
            "s1".to_owned(),
            1000,
            "session-1.scope".to_owned(),
            "wayland".to_owned(),
            "meridian".to_owned(),
        ));
        guard.memory_low.insert("user.slice".to_owned(), 50);
        guard.memory_low.insert("user-1000.slice".to_owned(), 25);
    }
    let (_bus, _server, client) = setup_bus(&state);
    let (_dir, places) = fake_places();
    let mut protector = SessionProtector::with_bus(client, 100);

    protector.sync(&places);
    let user_1000_dir = places.cgroups.join("user.slice/user-1000.slice");
    assert_eq!(read_saved_low(&user_1000_dir), Some(25));

    {
        let mut guard = state.lock().unwrap();
        guard.sessions.clear();
        guard.missing_units.insert("user-1000.slice".to_owned());
        guard.missing_units.insert("user@1000.service".to_owned());
        guard.set_calls.clear();
    }
    protector.sync(&places);
    assert_eq!(read_saved_low(&user_1000_dir), None);
    assert!(protector.users.is_empty());

    state.lock().unwrap().set_calls.clear();
    protector.sync(&places);
    assert_eq!(
        state.lock().unwrap().set_calls,
        Vec::<String>::new(),
        "gone user with NoSuchUnit should not be retried on later syncs"
    );
}
