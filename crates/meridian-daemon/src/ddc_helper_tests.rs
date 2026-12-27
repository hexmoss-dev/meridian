use std::{
    collections::HashMap,
    io,
    path::{Path, PathBuf},
    sync::{
        Arc, Barrier, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
};

use meridian_daemon::ddc_protocol::{Request, Response, valid_connector};

use super::{BusBackend, ConnectorCache, ddc};

struct FakeDevice {
    state: Arc<Mutex<FakeBusState>>,
    barrier: Option<Arc<Barrier>>,
}

struct FakeBusState {
    dead: bool,
    display: ddc::tests::Display,
    sends: usize,
}

impl ddc::Channel for FakeDevice {
    fn send(&mut self, bytes: &[u8]) -> io::Result<()> {
        if let Some(barrier) = &self.barrier {
            barrier.wait();
        }
        let mut state = self.state.lock().unwrap();
        state.sends += 1;
        if state.dead {
            return Err(io::Error::other("ENXIO"));
        }
        state.display.send(bytes)
    }

    fn receive(&mut self, bytes: &mut [u8]) -> io::Result<()> {
        self.state.lock().unwrap().display.receive(bytes)
    }
}

struct FakeConnector {
    connected: bool,
    buses: Vec<PathBuf>,
}

struct FakeBackend {
    connectors: Mutex<HashMap<String, FakeConnector>>,
    buses: Mutex<HashMap<PathBuf, Arc<Mutex<FakeBusState>>>>,
    barrier: Option<Arc<Barrier>>,
    finds: AtomicUsize,
    opens: AtomicUsize,
}

impl FakeBackend {
    fn new() -> Self {
        Self {
            connectors: Mutex::new(HashMap::new()),
            buses: Mutex::new(HashMap::new()),
            barrier: None,
            finds: AtomicUsize::new(0),
            opens: AtomicUsize::new(0),
        }
    }

    fn add_bus(&self, path: &str, dead: bool, brightness: u16) -> Arc<Mutex<FakeBusState>> {
        let state = Arc::new(Mutex::new(FakeBusState {
            dead,
            display: ddc::tests::Display::new(brightness),
            sends: 0,
        }));
        self.buses
            .lock()
            .unwrap()
            .insert(PathBuf::from(path), Arc::clone(&state));
        state
    }

    fn set_connector(&self, name: &str, connected: bool, buses: &[&str]) {
        self.connectors.lock().unwrap().insert(
            name.to_owned(),
            FakeConnector {
                connected,
                buses: buses.iter().map(PathBuf::from).collect(),
            },
        );
    }
}

impl BusBackend for FakeBackend {
    type Device = FakeDevice;

    fn find_connector(&self, connector: &str) -> Option<(PathBuf, Vec<PathBuf>)> {
        self.finds.fetch_add(1, Ordering::Relaxed);
        let connectors = self.connectors.lock().unwrap();
        let entry = connectors.get(connector)?;
        entry
            .connected
            .then(|| (PathBuf::from(connector), entry.buses.clone()))
    }

    fn is_connected(&self, status_path: &Path) -> bool {
        let Some(name) = status_path.to_str() else {
            return false;
        };
        self.connectors
            .lock()
            .unwrap()
            .get(name)
            .is_some_and(|entry| entry.connected)
    }

    fn open_devices(&self, paths: &[PathBuf]) -> io::Result<Vec<Self::Device>> {
        self.opens.fetch_add(1, Ordering::Relaxed);
        let buses = self.buses.lock().unwrap();
        let mut opened = Vec::new();
        for path in paths {
            if let Some(state) = buses.get(path) {
                opened.push(FakeDevice {
                    state: Arc::clone(state),
                    barrier: self.barrier.clone(),
                });
            }
        }
        if opened.is_empty() {
            return Err(io::Error::new(io::ErrorKind::NotFound, "no I2C bus"));
        }
        Ok(opened)
    }
}

#[test]
fn connector_validation_blocks_path_traversal() {
    assert!(valid_connector("DP-1"));
    assert!(valid_connector("HDMI-A-1"));
    assert!(!valid_connector(""));
    assert!(!valid_connector("../i2c-0"));
    assert!(!valid_connector("DP-1/ddc"));
    assert!(!valid_connector(&"A".repeat(65)));
}

#[test]
fn response_roundtrips_error_kinds() {
    let error = std::io::Error::new(std::io::ErrorKind::Unsupported, "no VCP");
    let resp = Response::err(&error);
    let json = serde_json::to_string(&resp).unwrap();
    let parsed: Response = serde_json::from_str(&json).unwrap();
    assert_eq!(
        parsed.into_io_error().kind(),
        std::io::ErrorKind::Unsupported
    );

    let req = Request::Set {
        connector: "DP-1".to_owned(),
        value: 50,
    };
    let parsed_req: Request = serde_json::from_str(&serde_json::to_string(&req).unwrap()).unwrap();
    assert_eq!(parsed_req, req);
}

#[test]
fn cached_device_skips_dead_bus_and_sysfs_scan_on_subsequent_sets() {
    let backend = FakeBackend::new();
    let dead = backend.add_bus("/dev/i2c-2", true, 0);
    let live = backend.add_bus("/dev/i2c-7", false, 40);
    backend.set_connector("DP-1", true, &["/dev/i2c-2", "/dev/i2c-7"]);
    let cache = ConnectorCache::new(backend);

    let got = cache.dispatch(&Request::Get {
        connector: "DP-1".to_owned(),
    });
    assert!(got.ok);
    assert_eq!((got.current, got.max), (Some(40), Some(100)));
    assert_eq!(dead.lock().unwrap().sends, 1);
    assert_eq!(cache.backend.finds.load(Ordering::Relaxed), 1);
    assert_eq!(cache.backend.opens.load(Ordering::Relaxed), 1);

    for level in [50, 60, 70, 80] {
        let set = cache.dispatch(&Request::Set {
            connector: "DP-1".to_owned(),
            value: level,
        });
        assert!(set.ok);
    }
    assert_eq!(live.lock().unwrap().display.brightness, 80);
    assert_eq!(dead.lock().unwrap().sends, 1);
    assert_eq!(cache.backend.finds.load(Ordering::Relaxed), 1);
    assert_eq!(cache.backend.opens.load(Ordering::Relaxed), 1);
}

#[test]
fn disconnected_connector_evicts_cached_device_and_returns_not_found() {
    let backend = FakeBackend::new();
    let live = backend.add_bus("/dev/i2c-7", false, 40);
    backend.set_connector("DP-1", true, &["/dev/i2c-7"]);
    let cache = ConnectorCache::new(backend);

    assert!(
        cache
            .dispatch(&Request::Get {
                connector: "DP-1".to_owned()
            })
            .ok
    );
    cache.backend.set_connector("DP-1", false, &["/dev/i2c-7"]);

    let reply = cache.dispatch(&Request::Set {
        connector: "DP-1".to_owned(),
        value: 90,
    });
    assert!(!reply.ok);
    assert_eq!(reply.into_io_error().kind(), io::ErrorKind::NotFound);
    assert_eq!(live.lock().unwrap().display.brightness, 40);
}

#[test]
fn hotplugged_bus_renumber_recovers_after_cached_device_failure() {
    let backend = FakeBackend::new();
    let old = backend.add_bus("/dev/i2c-7", false, 40);
    let replacement = backend.add_bus("/dev/i2c-10", false, 40);
    backend.set_connector("DP-1", true, &["/dev/i2c-7"]);
    let cache = ConnectorCache::new(backend);

    assert!(
        cache
            .dispatch(&Request::Get {
                connector: "DP-1".to_owned()
            })
            .ok
    );
    old.lock().unwrap().dead = true;
    cache.backend.set_connector("DP-1", true, &["/dev/i2c-10"]);

    let reply = cache.dispatch(&Request::Set {
        connector: "DP-1".to_owned(),
        value: 75,
    });
    assert!(reply.ok);
    assert_eq!(replacement.lock().unwrap().display.brightness, 75);
}

#[test]
fn different_connectors_run_concurrently_without_blocking_each_other() {
    let mut backend = FakeBackend::new();
    backend.barrier = Some(Arc::new(Barrier::new(2)));
    let dp1 = backend.add_bus("/dev/i2c-7", false, 40);
    let dp2 = backend.add_bus("/dev/i2c-8", false, 40);
    backend.set_connector("DP-1", true, &["/dev/i2c-7"]);
    backend.set_connector("DP-2", true, &["/dev/i2c-8"]);
    let cache = Arc::new(ConnectorCache::new(backend));

    let c1 = Arc::clone(&cache);
    let t1 = thread::spawn(move || {
        c1.dispatch(&Request::Set {
            connector: "DP-1".to_owned(),
            value: 60,
        })
    });
    let c2 = Arc::clone(&cache);
    let t2 = thread::spawn(move || {
        c2.dispatch(&Request::Set {
            connector: "DP-2".to_owned(),
            value: 85,
        })
    });
    assert!(t1.join().unwrap().ok);
    assert!(t2.join().unwrap().ok);
    assert_eq!(dp1.lock().unwrap().display.brightness, 60);
    assert_eq!(dp2.lock().unwrap().display.brightness, 85);
}
#[test]
fn unauthorized_peer_is_rejected_without_consuming_slot_or_spawning_worker() {
    let (server, mut client) = std::os::unix::net::UnixStream::pair().expect("socketpair");
    let peers = Arc::new(super::PeerSlots::default());
    let cache = Arc::new(ConnectorCache::new(FakeBackend::new()));

    let spawned = super::accept_peer(server, &peers, &cache, |_, _| false);
    assert!(
        !spawned,
        "unauthorized peer must be rejected before acquiring a slot or spawning a worker"
    );
    assert!(peers.is_idle(), "unauthorized peer must not consume a slot");

    let line = meridian_daemon::ddc_protocol::read_bounded_line(&mut client)
        .expect("unauthorized peer gets refusal reply");
    let response: Response = serde_json::from_str(&line).expect("parse response");
    assert!(!response.ok);
    assert_eq!(
        response.into_io_error().kind(),
        io::ErrorKind::PermissionDenied
    );
}

#[test]
fn sysfs_backend_pairs_status_and_devices_from_same_card_and_deduplicates() {
    let dir = tempfile::tempdir().unwrap();
    let drm = dir.path().join("drm");
    let dev = dir.path().join("dev");

    // card0-HDMI-A-1 is connected without an I2C bus; card1-HDMI-A-1 has i2c-9.
    let card0_hdmi = drm.join("card0-HDMI-A-1");
    std::fs::create_dir_all(&card0_hdmi).unwrap();
    std::fs::write(card0_hdmi.join("status"), "connected\n").unwrap();

    let card1_hdmi = drm.join("card1-HDMI-A-1");
    std::fs::create_dir_all(card1_hdmi.join("i2c-9")).unwrap();
    std::fs::write(card1_hdmi.join("status"), "connected\n").unwrap();

    // Both card0-DP-1 and card1-DP-1 are connected with I2C buses.
    let card0_dp = drm.join("card0-DP-1");
    std::fs::create_dir_all(card0_dp.join("i2c-1")).unwrap();
    std::fs::write(card0_dp.join("status"), "connected\n").unwrap();

    let card1_dp = drm.join("card1-DP-1");
    std::fs::create_dir_all(card1_dp.join("i2c-2")).unwrap();
    std::fs::write(card1_dp.join("status"), "connected\n").unwrap();

    let backend = super::SysfsBackend {
        drm: drm.clone(),
        dev: dev.clone(),
    };
    let (hdmi_status, hdmi_devices) = backend.find_connector("HDMI-A-1").expect("HDMI-A-1 found");
    assert_eq!(hdmi_status, card1_hdmi.join("status"));
    assert_eq!(hdmi_devices, vec![dev.join("i2c-9")]);

    let (dp_status, dp_devices) = backend.find_connector("DP-1").expect("DP-1 found");
    assert_eq!(dp_status, card0_dp.join("status"));
    assert_eq!(dp_devices, vec![dev.join("i2c-1")]);

    let all = ddc::find(&drm, &dev);
    let dp_count = all.iter().filter(|entry| entry.connector == "DP-1").count();
    assert_eq!(dp_count, 1, "ddc::find must not emit duplicate connectors");
}

#[test]
fn long_error_response_roundtrips_within_line_limit() {
    use meridian_daemon::ddc_protocol::{read_bounded_line, write_line};

    let long_message = "bus timeout: ".to_owned() + &"\"detail\"/".repeat(60);
    let error = io::Error::other(long_message);
    let response = Response::err(&error);
    let mut wire = Vec::new();
    write_line(&mut wire, &response).expect("write response");
    let line = read_bounded_line(&mut wire.as_slice()).expect("read within MAX_LINE_BYTES");
    let parsed: Response = serde_json::from_str(&line).expect("valid json");
    assert!(!parsed.ok);
    assert!(parsed.error.is_some());
}
