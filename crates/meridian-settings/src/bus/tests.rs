use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

use meridian_testing::{Bus, Reply, Service};

use super::*;

const TEST_SERVICE: &str = "org.example.MeridianBusFollowTest";
const TEST_PATH: &str = "/org/example/Test";
const TEST_IFACE: &str = "org.example.Test";
const TEST_XML: &str = r#"<node><interface name="org.example.Test">
  <signal name="Ping"/>
</interface></node>"#;

#[test]
fn initial_follow_reads_immediately_and_debounces_followup_bursts() {
    let dir = tempfile::tempdir().expect("tempdir");
    let bus = Bus::start(dir.path());
    let service = Service::builder(TEST_SERVICE)
        .object(TEST_PATH, TEST_XML, |_| Ok(Reply::empty()))
        .start(bus.address());
    let connection = zbus::block_on(async {
        zbus::connection::Builder::address(bus.address())
            .expect("bus address")
            .build()
            .await
            .expect("bus connection")
    });

    let settle = Duration::from_millis(250);
    let reads: Rc<RefCell<Vec<(Instant, bool)>>> = Rc::default();
    let recorded = Rc::clone(&reads);
    let started = Instant::now();
    let mut running = meridian_loop::Loop::new().expect("event loop");

    let follower = meridian_loop::Task::start(async move {
        follow_on_with_settle(
            &connection,
            TEST_SERVICE,
            false,
            settle,
            &move |_, there| {
                recorded.borrow_mut().push((Instant::now(), there));
            },
        )
        .await
        .expect("follow_on_with_settle");
    });

    let reads_driver = Rc::clone(&reads);
    meridian_loop::spawn(async move {
        let deadline = Instant::now() + Duration::from_secs(3);
        while reads_driver.borrow().is_empty() && Instant::now() < deadline {
            async_io::Timer::after(Duration::from_millis(5)).await;
        }
        assert_eq!(reads_driver.borrow().len(), 1, "initial read must fire");
        let (first_at, first_running) = reads_driver.borrow()[0];
        assert!(first_running, "service is running on the test bus");
        assert!(
            first_at.duration_since(started) < Duration::from_millis(150),
            "initial follow read stalled for {:?} (expected immediate read without {settle:?} settle)",
            first_at.duration_since(started)
        );

        let burst_at = Instant::now();
        for _ in 0..5 {
            service.emit(TEST_PATH, TEST_IFACE, "Ping", &());
        }
        let deadline = Instant::now() + Duration::from_secs(3);
        while reads_driver.borrow().len() < 2 && Instant::now() < deadline {
            async_io::Timer::after(Duration::from_millis(10)).await;
        }
        assert_eq!(
            reads_driver.borrow().len(),
            2,
            "follow-up burst must trigger one settled read"
        );
        let (second_at, _) = reads_driver.borrow()[1];
        assert!(
            second_at.duration_since(burst_at) >= Duration::from_millis(200),
            "follow-up burst fired too early ({:?}), bypassing settle debounce",
            second_at.duration_since(burst_at)
        );

        async_io::Timer::after(Duration::from_millis(150)).await;
        assert_eq!(
            reads_driver.borrow().len(),
            2,
            "burst signals must coalesce into a single follow-up read"
        );
        drop(follower);
        meridian_loop::quit();
    });

    running.run().expect("event loop runs");
    assert_eq!(reads.borrow().len(), 2);
}
