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
