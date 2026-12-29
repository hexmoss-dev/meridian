use std::{sync::mpsc, thread, time::Duration};

use meridian_testing::{Bus, wait_until};
use rustix::event::{EventfdFlags, eventfd};

use super::{NAME, PATH, StreamDisplay};

fn spawn_stream_display(
    address: String,
    initial: f64,
    is_sandboxed: fn(u32) -> bool,
) -> (
    mpsc::Receiver<f32>,
    async_channel::Sender<()>,
    thread::JoinHandle<()>,
) {
    let (set_tx, set_rx) = mpsc::channel();
    let (stop_tx, stop_rx) = async_channel::bounded(1);
    let wake = eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK).expect("eventfd");
    let shown = StreamDisplay {
        display: "STREAM-1".to_owned(),
        level: initial,
        set: set_tx,
        wake,
        is_sandboxed,
    };
    let handle = thread::spawn(move || {
        let mut running = meridian_loop::Loop::new().expect("loop");
        meridian_loop::spawn(async move {
            let _bus = zbus::connection::Builder::address(address.as_str())
                .serve_at(PATH, shown)
                .name(NAME)
                .build()
                .await
                .expect("bus connection");
            let _ = stop_rx.recv().await;
            meridian_loop::quit();
        });
        running.run().expect("loop runs");
    });
    (set_rx, stop_tx, handle)
}

#[test]
fn stream_display_rejects_non_finite_and_sandboxed_callers() {
    let dir = tempfile::tempdir().expect("tempdir");

    let denied_bus = Bus::start(&dir.path().join("bus-denied"));
    let (set_rx, stop_tx, handle) =
        spawn_stream_display(denied_bus.address().to_owned(), 0.4, |pid| {
            pid == std::process::id()
        });
    let client = denied_bus.connect();
    wait_until("StreamDisplay on bus", || {
        denied_bus.has_owner(&client, NAME)
    });
    let error = zbus::block_on(client.call_method(
        Some(NAME),
        PATH,
        Some(NAME),
        "SetBrightness",
        &(0.8_f64,),
    ))
    .expect_err("sandboxed caller must be denied");
    assert!(
        error.to_string().contains("AccessDenied"),
        "expected AccessDenied, got {error}"
    );
    assert!(set_rx.try_recv().is_err());
    drop(stop_tx);
    handle.join().expect("server thread exits");

    let allowed_bus = Bus::start(&dir.path().join("bus-allowed"));
    let (set_rx, stop_tx, handle) = spawn_stream_display(
        allowed_bus.address().to_owned(),
        0.4,
        meridian_desktop::access::sandboxed,
    );
    let client = allowed_bus.connect();
    wait_until("StreamDisplay on bus", || {
        allowed_bus.has_owner(&client, NAME)
    });

    for invalid in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let error = zbus::block_on(client.call_method(
            Some(NAME),
            PATH,
            Some(NAME),
            "SetBrightness",
            &(invalid,),
        ))
        .expect_err("non-finite brightness must fail");
        assert!(
            error.to_string().contains("InvalidArgs"),
            "expected InvalidArgs for {invalid}, got {error}"
        );
    }
    assert!(set_rx.try_recv().is_err());

    zbus::block_on(client.call_method(Some(NAME), PATH, Some(NAME), "SetBrightness", &(0.75_f64,)))
        .expect("unsandboxed SetBrightness succeeds");
    let sent = set_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("brightness sent");
    assert!((sent - 0.75).abs() < 1e-6);

    drop(stop_tx);
    handle.join().expect("server thread exits");
}
