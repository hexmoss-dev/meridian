use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use meridian_loop::{Loop, bus::owned};
use meridian_testing::{Bus, Reply, Service};

use super::*;

#[test]
fn brightness_rejects_non_finite_and_clamps_out_of_range() {
    let prop = |value: f64| HashMap::from([("Brightness".to_owned(), owned(value))]);
    assert_eq!(brightness(&prop(f64::NAN)), None);
    assert_eq!(brightness(&prop(f64::INFINITY)), None);
    assert_eq!(brightness(&prop(f64::NEG_INFINITY)), None);
    assert_eq!(brightness(&prop(1.5)), Some(1.0));
    assert_eq!(brightness(&prop(-0.2)), Some(0.0));
    assert_eq!(brightness(&prop(0.42)), Some(0.42));
}

#[test]
fn overlapping_sets_serialize_coalesce_and_land_latest_value() {
    let dir = tempfile::tempdir().expect("tempdir");
    let bus = Bus::start(dir.path());
    let received: Arc<Mutex<Vec<f64>>> = Arc::new(Mutex::new(Vec::new()));
    let received_handler = Arc::clone(&received);
    let call_count = Arc::new(AtomicUsize::new(0));
    let count_handler = Arc::clone(&call_count);
    let xml = format!(
        r#"<node><interface name="{INTERFACE}">
            <method name="SetBrightness"><arg type="d" direction="in"/></method>
            <property name="Display" type="s" access="read"/>
            <property name="Brightness" type="d" access="read"/>
        </interface></node>"#
    );
    let _service = Service::builder(NAME)
        .object_with_properties(
            PATH,
            &xml,
            [
                ("Display", owned("STREAM-1")),
                ("Brightness", owned(0.3_f64)),
            ],
            move |call, _| {
                let (level,): (f64,) = call.args();
                if count_handler.fetch_add(1, Ordering::SeqCst) == 0 {
                    std::thread::sleep(Duration::from_millis(60));
                }
                received_handler.lock().unwrap().push(level);
                Ok(Reply::empty())
            },
        )
        .start(bus.address());

    let mut running = Loop::new().expect("loop");
    let address = bus.address().to_owned();
    let connection = {
        let mut connect = pin!(async {
            zbus::connection::Builder::address(address.as_str())
                .expect("address")
                .build()
                .await
                .expect("connect")
        });
        let waker = std::task::Waker::noop();
        loop {
            if let std::task::Poll::Ready(conn) = connect
                .as_mut()
                .poll(&mut std::task::Context::from_waker(waker))
            {
                break conn;
            }
            running
                .turn(Some(Duration::from_millis(5)))
                .expect("loop turns");
        }
    };

    let streamed = Streamed::follow(&connection, || {});
    running.turn_until(|| streamed.shown().is_some());

    assert!(streamed.set("STREAM-1", 0.2));
    running.turn_until(|| call_count.load(Ordering::SeqCst) == 1);
    assert!(streamed.set("STREAM-1", 0.4));
    assert!(streamed.set("STREAM-1", 0.6));
    assert!(streamed.set("STREAM-1", 0.8));
    assert!(streamed.set("STREAM-1", 0.95));

    running.turn_until(|| received.lock().unwrap().last().copied() == Some(0.95));
    let recorded = received.lock().unwrap().clone();
    assert_eq!(
        recorded,
        vec![0.2, 0.95],
        "expected serialized coalesced writes [0.2, 0.95], got {recorded:?}"
    );
}
