use std::time::Duration;

use meridian_testing::{Bus, Service};

use super::*;

const FAILING_SCREENSAVER_XML: &str = r#"<node><interface name="org.freedesktop.ScreenSaver">
      <method name="Inhibit">
        <arg type="s" direction="in"/>
        <arg type="s" direction="in"/>
        <arg type="u" direction="out"/>
      </method>
    </interface></node>"#;

#[test]
fn failed_inhibit_retries_only_after_pause_transition() {
    let dir = tempfile::tempdir().expect("bus dir");
    let bus = Bus::start(dir.path());
    let screensaver = Service::builder(SCREENSAVER_SERVICE)
        .object(SCREENSAVER_PATH, FAILING_SCREENSAVER_XML, |_| {
            Err((
                "org.freedesktop.DBus.Error.Failed".to_owned(),
                "unavailable".to_owned(),
            ))
        })
        .start(bus.address());

    let conn = zbus::block_on(
        zbus::connection::Builder::address(bus.address())
            .expect("bus address")
            .build(),
    )
    .expect("connect test bus");
    let shared = SharedState::new(
        (640, 360),
        Duration::from_secs(10),
        Vec::new(),
        Vec::new(),
        None,
    );
    let stop = AtomicBool::new(false);
    let mut state = HoldState::default();

    shared.playing.store(true, Ordering::Release);
    for _ in 0..4 {
        zbus::block_on(sync_hold(&conn, &shared, "TestApp", &stop, &mut state));
    }
    assert_eq!(
        screensaver.calls_to("Inhibit").len(),
        1,
        "failed acquisition must not retry on subsequent playback wakeups"
    );

    shared.playing.store(false, Ordering::Release);
    zbus::block_on(sync_hold(&conn, &shared, "TestApp", &stop, &mut state));

    shared.playing.store(true, Ordering::Release);
    for _ in 0..3 {
        zbus::block_on(sync_hold(&conn, &shared, "TestApp", &stop, &mut state));
    }
    assert_eq!(
        screensaver.calls_to("Inhibit").len(),
        2,
        "resuming after pause must retry acquisition once"
    );
}

#[test]
fn watcher_runs_on_bus_executor() {
    let dir = tempfile::tempdir().expect("bus dir");
    let bus = Bus::start(dir.path());
    let screensaver = Service::builder(SCREENSAVER_SERVICE)
        .object(SCREENSAVER_PATH, FAILING_SCREENSAVER_XML, |_| {
            Err((
                "org.freedesktop.DBus.Error.Failed".to_owned(),
                "unavailable".to_owned(),
            ))
        })
        .start(bus.address());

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
    shared.playing.store(true, Ordering::Release);
    let inhibitor = SleepInhibitor::new(Arc::clone(&shared), "TestApp".to_owned());
    inhibitor.attach_bus(conn.clone());

    std::thread::sleep(Duration::from_millis(50));
    let wake_pending = {
        let slot = inhibitor
            .slot
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        slot.running
            .as_ref()
            .expect("watcher started")
            .wake
            .is_full()
    };
    assert!(wake_pending, "inhibit loop ran outside the bus executor");

    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    zbus::block_on(async {
        while screensaver.calls_to("Inhibit").is_empty() {
            assert!(
                std::time::Instant::now() < deadline,
                "timed out waiting for Inhibit call on bus executor"
            );
            conn.executor().tick().await;
        }
    });
    drop(inhibitor);
}
