use super::*;

use meridian_loop::bus::owned;
use zbus::zvariant::{ObjectPath, OwnedValue};

fn object(
    path: &str,
    interfaces: &[(&str, &[(&str, OwnedValue)])],
) -> (OwnedObjectPath, HashMap<String, Properties>) {
    (
        OwnedObjectPath::try_from(path.to_owned()).expect("an object path"),
        interfaces
            .iter()
            .map(|(interface, properties)| {
                (
                    (*interface).to_owned(),
                    properties
                        .iter()
                        .map(|(name, value)| ((*name).to_owned(), value.clone()))
                        .collect(),
                )
            })
            .collect(),
    )
}

fn path(path: &str) -> OwnedValue {
    owned(ObjectPath::try_from(path.to_owned()).expect("an object path"))
}

#[test]
fn a_network_found_over_several_technologies_is_listed_once() {
    let found = |code: &str, name: &str, status: u32, technology: u32| -> Properties {
        [
            ("operator-code", owned(code)),
            ("operator-long", owned(name)),
            ("status", owned(status)),
            ("access-technology", owned(technology)),
        ]
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value))
        .collect()
    };
    let listed = networks(&[
        found("26203", "Other Mobile", 3, 1 << 14),
        found("26202", "Near Mobile", 1, 1 << 5),
        found("26201", "Home Mobile", 1, 1 << 1),
        found("26201", "Home Mobile", 2, 1 << 14),
        found("26202", "", 1, 1 << 14),
    ]);
    let network = |code: &str, name: &str, current, forbidden| Network {
        code: code.to_owned(),
        name: name.to_owned(),
        technology: Some(Technology::Lte),
        current,
        forbidden,
    };
    assert_eq!(
        listed,
        [
            network("26201", "Home Mobile", true, false),
            network("26202", "Near Mobile", false, false),
            network("26203", "Other Mobile", false, true),
        ]
    );
}

#[test]
fn the_fastest_technology_a_modem_tells_of_is_the_one_named() {
    let named = |bits: u32| Technology::fastest(bits).map(Technology::letters);
    assert_eq!(named(0), None);
    assert_eq!(named(1 << 1), Some("G"));
    assert_eq!(named(1 << 3 | 1 << 4), Some("E"));
    assert_eq!(named(1 << 5), Some("3G"));
    assert_eq!(named(1 << 5 | 1 << 6 | 1 << 7), Some("H"));
    assert_eq!(named(1 << 8 | 1 << 9), Some("H+"));
    assert_eq!(named(1 << 10), Some("1X"));
    assert_eq!(named(1 << 10 | 1 << 12), Some("3G"));
    assert_eq!(named(1 << 9 | 1 << 14), Some("LTE"));
    assert_eq!(named(1 << 14 | 1 << 15), Some("5G"));
    assert_eq!(
        Technology::fastest(1 << 6 | 1 << 7).map(Technology::name),
        Some("HSUPA")
    );
}

#[test]
fn a_modem_is_read_with_its_network() {
    let objects: Objects = [
        object(
            "/org/freedesktop/ModemManager1/Modem/1",
            &[
                (
                    MODEM,
                    &[
                        ("State", owned(11i32)),
                        ("SignalQuality", owned((64u32, true))),
                        ("AccessTechnologies", owned(1u32 << 14)),
                        ("UnlockRequired", owned(1u32)),
                        (
                            "UnlockRetries",
                            owned(HashMap::from([(2u32, 3u32), (4, 10)])),
                        ),
                        ("Sim", path("/org/freedesktop/ModemManager1/SIM/3")),
                        (
                            "SimSlots",
                            owned(
                                ["/", "/org/freedesktop/ModemManager1/SIM/3"]
                                    .map(|slot| ObjectPath::try_from(slot).expect("an object path"))
                                    .to_vec(),
                            ),
                        ),
                        ("PrimarySimSlot", owned(2u32)),
                        ("SupportedModes", owned(vec![(4u32 | 8, 8u32), (4, 0)])),
                        ("CurrentModes", owned((4u32 | 8, 8u32))),
                        ("OwnNumbers", owned(vec!["+4915100000000"])),
                        ("EquipmentIdentifier", owned("490154203237518")),
                    ],
                ),
                (
                    MODEM_3GPP,
                    &[
                        ("RegistrationState", owned(5u32)),
                        ("OperatorName", owned("Far Mobile")),
                        ("EnabledFacilityLocks", owned(1u32 | 4)),
                    ],
                ),
            ],
        ),
        object("/org/freedesktop/ModemManager1/Other", &[("other", &[])]),
    ]
    .into();
    assert_eq!(
        modems(&objects),
        [Found {
            modem: Modem {
                path: "/org/freedesktop/ModemManager1/Modem/1".to_owned(),
                state: State::Registered,
                lock: Lock::None,
                tries: None,
                signal: 64,
                technology: Some(Technology::Lte),
                roaming: true,
                operator: "Far Mobile".to_owned(),
                sim: None,
                modes: vec![Modes::from_raw((4 | 8, 8)), Modes::from_raw((4, 0))],
                mode: Some(Modes::from_raw((4 | 8, 8))),
                slots: Vec::new(),
                slot: 1,
                numbers: vec!["+4915100000000".to_owned()],
                imei: "490154203237518".to_owned(),
                pin_lock: true,
            },
            sim: Some("/org/freedesktop/ModemManager1/SIM/3".to_owned()),
            slots: vec![
                None,
                Some("/org/freedesktop/ModemManager1/SIM/3".to_owned())
            ],
        },]
    );
}

#[test]
fn a_modem_without_a_sim_is_read_as_having_none() {
    let objects: Objects = [object(
        "/org/freedesktop/ModemManager1/Modem/0",
        &[(
            MODEM,
            &[
                ("State", owned(-1i32)),
                ("StateFailedReason", owned(2u32)),
                ("UnlockRequired", owned(4u32)),
                (
                    "UnlockRetries",
                    owned(HashMap::from([(2u32, 0u32), (4, 10)])),
                ),
                ("Sim", path("/")),
            ],
        )],
    )]
    .into();
    assert_eq!(
        modems(&objects),
        [Found {
            modem: Modem {
                path: "/org/freedesktop/ModemManager1/Modem/0".to_owned(),
                state: State::NoSim,
                lock: Lock::Puk,
                tries: Some(10),
                ..Modem::default()
            },
            sim: None,
            slots: Vec::new(),
        }]
    );
}

#[test]
fn a_sim_is_read_with_its_operator() {
    let properties: Properties = [
        ("SimIdentifier", "8949000000000000001"),
        ("OperatorIdentifier", "26201"),
        ("OperatorName", "Home Mobile"),
    ]
    .into_iter()
    .map(|(name, value)| (name.to_owned(), owned(value)))
    .collect();
    assert_eq!(
        sim("/sim", &properties),
        Sim {
            path: "/sim".to_owned(),
            iccid: "8949000000000000001".to_owned(),
            operator_code: "26201".to_owned(),
            operator: "Home Mobile".to_owned(),
        }
    );
}

#[test]
fn a_modem_is_as_far_along_as_its_state_says() {
    let states = [-1, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11].map(|state| State::from_raw(state, 0));
    assert_eq!(State::from_raw(-1, 2), State::NoSim);
    assert_eq!(State::from_raw(-1, 3), State::Unusable);
    assert_eq!(
        states,
        [
            State::Unusable,
            State::Unusable,
            State::Unusable,
            State::Locked,
            State::Off,
            State::Off,
            State::Off,
            State::Searching,
            State::Searching,
            State::Registered,
            State::Registered,
            State::Registered,
            State::Registered,
        ]
    );
}

struct TestBus {
    address: String,
    daemon: std::process::Child,
    dir: std::path::PathBuf,
}

impl TestBus {
    fn start() -> Self {
        use std::{
            io::{BufRead, BufReader},
            process::{Command, Stdio},
            sync::atomic::{AtomicU64, Ordering},
        };

        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "meridian-modem-bus-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        std::fs::create_dir_all(&dir).expect("create bus dir");
        let config = dir.join("bus.conf");
        std::fs::write(
            &config,
            format!(
                "<busconfig><type>session</type><listen>unix:tmpdir={}</listen>\
                 <policy context=\"default\"><allow send_destination=\"*\" eavesdrop=\"true\"/>\
                 <allow eavesdrop=\"true\"/><allow own=\"*\"/></policy></busconfig>",
                dir.display()
            ),
        )
        .expect("write bus config");
        let mut daemon = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", config.display()))
            .args(["--nofork", "--nopidfile", "--print-address"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn dbus-daemon");
        let mut address = String::new();
        BufReader::new(daemon.stdout.take().expect("daemon stdout"))
            .read_line(&mut address)
            .expect("read bus address");
        Self {
            address: address.trim().to_owned(),
            daemon,
            dir,
        }
    }
}

impl Drop for TestBus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

struct FakeMmState {
    locked: bool,
    signal: u32,
    iccid: String,
    operator_code: String,
    operator_name: String,
    sim_reads: usize,
    get_objects_calls: usize,
    get_objects_delay_ms: u64,
}

struct FakeObjectManager(std::sync::Arc<std::sync::Mutex<FakeMmState>>);

#[zbus::interface(name = "org.freedesktop.DBus.ObjectManager")]
impl FakeObjectManager {
    async fn get_managed_objects(&self) -> Objects {
        let (delay_ms, locked, signal) = {
            let mut state = self.0.lock().expect("lock state");
            state.get_objects_calls += 1;
            (state.get_objects_delay_ms, state.locked, state.signal)
        };
        if delay_ms > 0 {
            async_io::Timer::after(Duration::from_millis(delay_ms)).await;
        }
        let (modem_state, lock) = if locked { (3i32, 2u32) } else { (11i32, 1u32) };
        [object(
            "/org/freedesktop/ModemManager1/Modem/0",
            &[
                (
                    MODEM,
                    &[
                        ("State", owned(modem_state)),
                        ("SignalQuality", owned((signal, true))),
                        ("UnlockRequired", owned(lock)),
                        ("Sim", path("/org/freedesktop/ModemManager1/SIM/0")),
                    ],
                ),
                (MODEM_3GPP, &[("RegistrationState", owned(1u32))]),
            ],
        )]
        .into()
    }
}

struct FakeModem(std::sync::Arc<std::sync::Mutex<FakeMmState>>);

#[zbus::interface(name = "org.freedesktop.ModemManager1.Modem")]
impl FakeModem {
    #[zbus(property)]
    fn unlock_required(&self) -> u32 {
        if self.0.lock().expect("lock state").locked {
            2
        } else {
            1
        }
    }

    #[zbus(property)]
    fn signal_quality(&self) -> (u32, bool) {
        (self.0.lock().expect("lock state").signal, true)
    }
}

struct FakeSim(std::sync::Arc<std::sync::Mutex<FakeMmState>>);

#[zbus::interface(name = "org.freedesktop.ModemManager1.Sim")]
impl FakeSim {
    #[zbus(property)]
    fn sim_identifier(&self) -> String {
        let mut state = self.0.lock().expect("lock state");
        state.sim_reads += 1;
        state.iccid.clone()
    }

    #[zbus(property)]
    fn operator_identifier(&self) -> String {
        self.0.lock().expect("lock state").operator_code.clone()
    }

    #[zbus(property)]
    fn operator_name(&self) -> String {
        self.0.lock().expect("lock state").operator_name.clone()
    }

    async fn send_pin(
        &self,
        pin: &str,
        #[zbus(object_server)] server: &zbus::ObjectServer,
    ) -> zbus::fdo::Result<()> {
        assert_eq!(pin, "1234");
        {
            let mut state = self.0.lock().expect("lock state");
            state.locked = false;
            state.operator_code = "26201".to_owned();
            state.operator_name = "Home Mobile".to_owned();
        }
        let iface = server
            .interface::<_, FakeModem>("/org/freedesktop/ModemManager1/Modem/0")
            .await
            .expect("modem iface");
        iface
            .get()
            .await
            .unlock_required_changed(iface.signal_emitter())
            .await
            .expect("emit unlock");
        Ok(())
    }
}

async fn next_modems(changes: &mut Changes) -> Vec<Modem> {
    let next = pin!(changes.next());
    let timeout = pin!(async_io::Timer::after(Duration::from_secs(3)));
    match futures_util::future::select(next, timeout).await {
        Either::Left((Some(modems), _)) => modems,
        Either::Left((None, _)) => panic!("modem stream ended"),
        Either::Right(_) => panic!("timed out waiting for modem state"),
    }
}

async fn start_fake_mm(
    address: &str,
    state: &std::sync::Arc<std::sync::Mutex<FakeMmState>>,
) -> Connection {
    use std::sync::Arc;

    zbus::connection::Builder::address(address)
        .expect("server builder")
        .serve_at(PATH, FakeObjectManager(Arc::clone(state)))
        .expect("serve manager")
        .serve_at(
            "/org/freedesktop/ModemManager1/Modem/0",
            FakeModem(Arc::clone(state)),
        )
        .expect("serve modem")
        .serve_at(
            "/org/freedesktop/ModemManager1/SIM/0",
            FakeSim(Arc::clone(state)),
        )
        .expect("serve sim")
        .name(SERVICE)
        .expect("service name")
        .build()
        .await
        .expect("server connect")
}

#[test]
fn sim_cache_refreshes_on_pin_unlock_and_sim_property_signal() {
    use std::sync::{Arc, Mutex};

    let bus = TestBus::start();
    let state = Arc::new(Mutex::new(FakeMmState {
        locked: true,
        signal: 40,
        iccid: "8949000000000000001".to_owned(),
        operator_code: String::new(),
        operator_name: String::new(),
        sim_reads: 0,
        get_objects_calls: 0,
        get_objects_delay_ms: 0,
    }));
    async_io::block_on(async {
        let server = start_fake_mm(&bus.address, &state).await;
        let client = zbus::connection::Builder::address(bus.address.as_str())
            .expect("client builder")
            .build()
            .await
            .expect("client connect");
        let mut changes = follow(&client).await.expect("follow");

        let locked = next_modems(&mut changes).await;
        assert_eq!(locked[0].lock, Lock::Pin);
        assert_eq!(locked[0].sim.as_ref().expect("sim").operator_code, "");

        send_pin(&client, "/org/freedesktop/ModemManager1/SIM/0", "1234")
            .await
            .expect("send pin");
        let unlocked = next_modems(&mut changes).await;
        assert_eq!(unlocked[0].lock, Lock::None);
        let sim = unlocked[0].sim.as_ref().expect("unlocked sim");
        assert_eq!(sim.operator_code, "26201");
        assert_eq!(sim.operator, "Home Mobile");

        let reads_after_unlock = state.lock().expect("lock state").sim_reads;
        state.lock().expect("lock state").signal = 80;
        let modem_iface = server
            .object_server()
            .interface::<_, FakeModem>("/org/freedesktop/ModemManager1/Modem/0")
            .await
            .expect("modem iface");
        modem_iface
            .get()
            .await
            .signal_quality_changed(modem_iface.signal_emitter())
            .await
            .expect("emit signal");
        assert_eq!(next_modems(&mut changes).await[0].signal, 80);
        assert_eq!(
            state.lock().expect("lock state").sim_reads,
            reads_after_unlock
        );

        state.lock().expect("lock state").operator_name = "Carrier Plus".to_owned();
        let sim_iface = server
            .object_server()
            .interface::<_, FakeSim>("/org/freedesktop/ModemManager1/SIM/0")
            .await
            .expect("sim iface");
        sim_iface
            .get()
            .await
            .operator_name_changed(sim_iface.signal_emitter())
            .await
            .expect("emit sim property");
        let renamed = next_modems(&mut changes).await;
        assert_eq!(
            renamed[0].sim.as_ref().expect("renamed sim").operator,
            "Carrier Plus"
        );
    });
}

#[test]
fn rapid_signals_do_not_cancel_in_flight_read_and_bearer_signals_are_ignored() {
    use std::sync::{Arc, Mutex};

    let bus = TestBus::start();
    let state = Arc::new(Mutex::new(FakeMmState {
        locked: false,
        signal: 40,
        iccid: "8949000000000000001".to_owned(),
        operator_code: "26201".to_owned(),
        operator_name: "Home Mobile".to_owned(),
        sim_reads: 0,
        get_objects_calls: 0,
        get_objects_delay_ms: 0,
    }));
    async_io::block_on(async {
        let server = start_fake_mm(&bus.address, &state).await;
        let client = zbus::connection::Builder::address(bus.address.as_str())
            .expect("client builder")
            .build()
            .await
            .expect("client connect");
        let mut changes = follow(&client).await.expect("follow");

        let initial = next_modems(&mut changes).await;
        assert_eq!(initial[0].signal, 40);

        {
            let mut guard = state.lock().expect("lock state");
            guard.get_objects_calls = 0;
            guard.get_objects_delay_ms = 120;
            guard.signal = 65;
        }
        let modem_iface = server
            .object_server()
            .interface::<_, FakeModem>("/org/freedesktop/ModemManager1/Modem/0")
            .await
            .expect("modem iface");
        modem_iface
            .get()
            .await
            .signal_quality_changed(modem_iface.signal_emitter())
            .await
            .expect("emit initial signal");

        let emit_burst = async {
            for level in [70_u32, 75, 85] {
                async_io::Timer::after(Duration::from_millis(25)).await;
                state.lock().expect("lock state").signal = level;
                modem_iface
                    .get()
                    .await
                    .signal_quality_changed(modem_iface.signal_emitter())
                    .await
                    .expect("emit burst signal");
            }
        };
        let (first, ()) = futures_util::future::join(next_modems(&mut changes), emit_burst).await;
        let calls_after_first = state.lock().expect("lock state").get_objects_calls;
        assert_eq!(
            calls_after_first, 1,
            "in-flight read should finish without cancelling on burst signals"
        );
        assert_eq!(first[0].signal, 65);

        let settled = next_modems(&mut changes).await;
        assert_eq!(settled[0].signal, 85);
        assert_eq!(state.lock().expect("lock state").get_objects_calls, 2);

        let calls_before_bearer = state.lock().expect("lock state").get_objects_calls;
        let empty_changed: HashMap<&str, zbus::zvariant::Value<'_>> = HashMap::new();
        let empty_invalidated: Vec<&str> = Vec::new();
        server
            .emit_signal(
                None::<&str>,
                "/org/freedesktop/ModemManager1/Bearer/0",
                meridian_loop::bus::PROPERTIES,
                "PropertiesChanged",
                &(
                    "org.freedesktop.ModemManager1.Bearer",
                    empty_changed,
                    empty_invalidated,
                ),
            )
            .await
            .expect("emit bearer signal");
        let wait = pin!(changes.next());
        let timeout = pin!(async_io::Timer::after(Duration::from_millis(120)));
        assert!(
            matches!(
                futures_util::future::select(wait, timeout).await,
                Either::Right(_)
            ),
            "bearer PropertiesChanged should not wake modem stream"
        );
        assert_eq!(
            state.lock().expect("lock state").get_objects_calls,
            calls_before_bearer
        );
    });
}
