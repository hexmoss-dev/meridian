use super::*;

#[test]
fn bus_name_sanitizes_desktop_entry_and_name() {
    let id = MprisIdentity::new("Reel Player", "org.hexmoss.Reel");
    let name = id.bus_name(3);
    assert!(name.starts_with("org.mpris.MediaPlayer2.org_hexmoss_Reel.instance"));
    assert!(name.ends_with("_3"));
    assert!(zbus::names::WellKnownName::try_from(name.as_str()).is_ok());

    let fallback = MprisIdentity::new("123!!!", "");
    let name = fallback.bus_name(1);
    assert!(name.starts_with("org.mpris.MediaPlayer2.player.instance"));
    assert!(zbus::names::WellKnownName::try_from(name.as_str()).is_ok());
}

#[test]
fn mpris_loop_runs_on_bus_executor() {
    use std::sync::mpsc;

    use meridian_testing::Bus;

    let dir = tempfile::tempdir().expect("mpris bus dir");
    let bus = Bus::start(dir.path());
    let client = bus.connect();
    let conn = zbus::block_on(
        zbus::connection::Builder::address(bus.address())
            .expect("bus address")
            .internal_executor(false)
            .build(),
    )
    .expect("connect test bus");

    let shared = Arc::new(SharedState::new(
        (640, 360),
        Duration::from_secs(10),
        Vec::new(),
        Vec::new(),
        None,
    ));
    let (cmd_tx, _cmd_rx) = mpsc::channel();
    let inhibitor = Arc::new(SleepInhibitor::new(
        Arc::clone(&shared),
        "TestApp".to_owned(),
    ));
    let on_raise = Arc::new(Mutex::new(None));
    let context = MprisContext {
        shared: Arc::clone(&shared),
        commands: Arc::new(Mutex::new(cmd_tx)),
        inhibitor,
        metadata: Arc::new(Mutex::new((VideoMetadata::new(), 0))),
        on_raise: Arc::clone(&on_raise),
        media_name: "Test".to_owned(),
    };
    let (handle, bus_name) = MprisHandle::start(
        context,
        MprisIdentity::new("Test", "org.hexmoss.meridian.test"),
        Some(conn.clone()),
    );

    std::thread::sleep(Duration::from_millis(50));
    let registered_early =
        zbus::block_on(conn.object_server().interface::<_, RootIface>(MPRIS_PATH)).is_ok();
    assert!(!registered_early, "MPRIS loop ran outside the bus executor");

    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    zbus::block_on(async {
        while !bus.has_owner(&client, &bus_name) {
            assert!(
                std::time::Instant::now() < deadline,
                "timed out waiting for MPRIS name on bus executor"
            );
            conn.executor().tick().await;
        }
    });

    let root_iface = zbus::block_on(conn.object_server().interface::<_, RootIface>(MPRIS_PATH))
        .expect("root iface registered");
    assert!(!zbus::block_on(async {
        root_iface.get().await.can_raise()
    }));

    let raised = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&raised);
    *on_raise.lock().unwrap_or_else(PoisonError::into_inner) =
        Some(Arc::new(move || flag.store(true, Ordering::Release)));
    shared.signal();
    assert!(zbus::block_on(async { root_iface.get().await.can_raise() }));
    zbus::block_on(async { root_iface.get().await.raise() });
    assert!(raised.load(Ordering::Acquire), "Raise must invoke callback");

    drop(handle);
    let release_deadline = std::time::Instant::now() + Duration::from_secs(5);
    zbus::block_on(async {
        while bus.has_owner(&client, &bus_name) {
            assert!(
                std::time::Instant::now() < release_deadline,
                "timed out waiting for MPRIS release on bus executor"
            );
            conn.executor().tick().await;
        }
    });
}

#[test]
fn mpris_seek_to_allows_unknown_duration_and_clamps_known_duration() {
    use std::sync::mpsc;

    let shared = Arc::new(SharedState::new(
        (640, 360),
        Duration::ZERO,
        Vec::new(),
        Vec::new(),
        None,
    ));
    let (cmd_tx, cmd_rx) = mpsc::channel();
    let inhibitor = Arc::new(SleepInhibitor::new(
        Arc::clone(&shared),
        "TestApp".to_owned(),
    ));
    let state = MprisState {
        context: MprisContext {
            shared: Arc::clone(&shared),
            commands: Arc::new(Mutex::new(cmd_tx)),
            inhibitor,
            metadata: Arc::new(Mutex::new((VideoMetadata::new(), 0))),
            on_raise: Arc::new(Mutex::new(None)),
            media_name: "Live".to_owned(),
        },
        identity: MprisIdentity::new("Test", "org.hexmoss.meridian.test"),
        track_id: OwnedObjectPath::try_from("/org/hexmoss/meridian/video/track/1")
            .expect("track path"),
    };

    assert_eq!(state.seek_to(15_000_000), 15_000_000);
    assert!(matches!(
        cmd_rx.try_recv(),
        Ok(Command::Seek(pos, _)) if pos == Duration::from_secs(15)
    ));
    assert_eq!(state.seek_to(-5_000_000), 0);
    assert!(matches!(
        cmd_rx.try_recv(),
        Ok(Command::Seek(pos, _)) if pos == Duration::ZERO
    ));

    shared.duration_ms.store(10_000, Ordering::Release);
    assert_eq!(state.seek_to(15_000_000), 10_000_000);
    assert!(matches!(
        cmd_rx.try_recv(),
        Ok(Command::Seek(pos, _)) if pos == Duration::from_secs(10)
    ));
}
