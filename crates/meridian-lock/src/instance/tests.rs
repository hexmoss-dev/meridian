use futures_util::FutureExt as _;
use zbus::fdo;

use super::{Asked, InstanceError, Lock, MAX_WAITING_LOCK_CALLERS, Request};

#[test]
fn lock_ask_rejects_full_request_channel_with_limits_exceeded() {
    let (requests_tx, _requests_rx) = async_channel::bounded(MAX_WAITING_LOCK_CALLERS);
    for _ in 0..MAX_WAITING_LOCK_CALLERS {
        let (answer, _answered) = async_channel::bounded(1);
        requests_tx
            .try_send(Request {
                asked: Asked::Lock,
                answer,
            })
            .expect("fill channel");
    }

    let lock = Lock {
        requests: requests_tx,
        is_sandboxed: |_| false,
    };
    let result = lock.ask(Asked::Lock).now_or_never();
    assert!(
        matches!(result, Some(Err(fdo::Error::LimitsExceeded(_)))),
        "full request channel must immediately return fdo::Error::LimitsExceeded, got {result:?}"
    );
}

#[test]
fn lock_ask_maps_waiter_cap_reply_to_limits_exceeded() {
    let (requests_tx, requests_rx) = async_channel::bounded(1);
    let lock = Lock {
        requests: requests_tx,
        is_sandboxed: |_| false,
    };
    let mut future = std::pin::pin!(lock.ask(Asked::Lock));
    assert!(future.as_mut().now_or_never().is_none());

    let request = requests_rx.try_recv().expect("queued request");
    request
        .answer
        .try_send(Err(InstanceError::LimitsExceeded))
        .expect("send cap error");

    let result = future.now_or_never();
    assert!(
        matches!(result, Some(Err(fdo::Error::LimitsExceeded(_)))),
        "waiter cap error must map to fdo::Error::LimitsExceeded, got {result:?}"
    );
}

struct TempFolder(std::path::PathBuf);

impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn serve_lock_instance(
    address: String,
    is_sandboxed: fn(u32) -> bool,
) -> (
    std::sync::Arc<std::sync::atomic::AtomicUsize>,
    async_channel::Sender<()>,
    std::thread::JoinHandle<()>,
) {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    let accepted = Arc::new(AtomicUsize::new(0));
    let accepted_clone = Arc::clone(&accepted);
    let (stop_tx, stop_rx) = async_channel::bounded::<()>(1);
    let handle = std::thread::spawn(move || {
        let mut running = meridian_loop::Loop::new().expect("loop");
        meridian_loop::spawn(async move {
            let (requests_tx, requests_rx) = async_channel::bounded(MAX_WAITING_LOCK_CALLERS);
            let _bus = zbus::connection::Builder::address(address.as_str())
                .expect("bus address")
                .serve_at(
                    super::PATH,
                    Lock {
                        requests: requests_tx,
                        is_sandboxed,
                    },
                )
                .expect("serve_at")
                .name(super::NAME)
                .expect("name")
                .build()
                .await
                .expect("bus connection");
            let responder = meridian_loop::Task::start(async move {
                while let Ok(request) = requests_rx.recv().await {
                    accepted_clone.fetch_add(1, Ordering::AcqRel);
                    let _ = request.answer.try_send(Ok(()));
                }
            });
            let _ = stop_rx.recv().await;
            drop(responder);
            meridian_loop::quit();
        });
        running.run().expect("loop runs");
    });
    (accepted, stop_tx, handle)
}

#[test]
fn sandboxed_caller_is_denied_lock_and_daemon() {
    use std::sync::atomic::Ordering;

    use meridian_testing::{Bus, wait_until};

    let dir = TempFolder(std::env::temp_dir().join(format!(
        "meridian-lock-instance-sandbox-{}",
        std::process::id()
    )));
    std::fs::create_dir_all(&dir.0).expect("temp dir");

    let denied_bus = Bus::start(&dir.0.join("bus-denied"));
    let (accepted, stop_tx, handle) = serve_lock_instance(denied_bus.address().to_owned(), |pid| {
        pid == std::process::id()
    });
    let client = denied_bus.connect();
    wait_until("Lock on bus", || denied_bus.has_owner(&client, super::NAME));
    for method in ["Lock", "Daemon"] {
        let error = client
            .call_method(
                Some(super::NAME),
                super::PATH,
                Some(super::NAME),
                method,
                &(),
            )
            .expect_err("sandboxed caller must be denied");
        assert!(
            error.to_string().contains("AccessDenied"),
            "{method}: expected AccessDenied, got {error}"
        );
    }
    assert_eq!(accepted.load(Ordering::Acquire), 0);
    drop(stop_tx);
    handle.join().expect("server thread exits");

    let allowed_bus = Bus::start(&dir.0.join("bus-allowed"));
    let (accepted, stop_tx, handle) = serve_lock_instance(
        allowed_bus.address().to_owned(),
        meridian_desktop::access::sandboxed,
    );
    let client = allowed_bus.connect();
    wait_until("Lock on bus", || {
        allowed_bus.has_owner(&client, super::NAME)
    });
    client
        .call_method(
            Some(super::NAME),
            super::PATH,
            Some(super::NAME),
            "Lock",
            &(),
        )
        .expect("unsandboxed Lock succeeds");
    assert_eq!(accepted.load(Ordering::Acquire), 1);
    drop(stop_tx);
    handle.join().expect("server thread exits");
}
