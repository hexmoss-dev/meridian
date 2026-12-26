use std::collections::VecDeque;

use meridian_loop::bus::error;

use super::{
    ConcurrencyLimit, MAX_IN_FLIGHT_CALLS, MAX_NON_DESKTOP_IN_FLIGHT, MAX_NON_DESKTOP_PER_SENDER,
    PendingCalls, can_track_access_request,
};

#[test]
fn track_access_request_refuses_when_request_already_exported() {
    assert!(can_track_access_request(false, false));
    assert!(!can_track_access_request(false, true));
    assert!(
        !can_track_access_request(true, false),
        "must not record caller owner for an already-registered Desktop Request"
    );
}

#[test]
fn concurrency_limit_caps_active_and_releases_on_drop() {
    let limit = ConcurrencyLimit::new(2);
    let first = limit.acquire("test").expect("first slot");
    let second = limit.acquire("test").expect("second slot");
    let (kind, _) = limit.acquire("test").expect_err("third slot must fail");
    assert_eq!(kind, error::LIMITS_EXCEEDED);

    drop(first);
    let third = limit.acquire("test").expect("slot freed after drop");
    drop(second);
    drop(third);
}

fn dummy_message() -> zbus::Message {
    zbus::Message::method_call("/org/freedesktop/portal/desktop", "Ping")
        .expect("message builder")
        .build(&())
        .expect("message")
}

#[test]
fn pending_calls_caps_non_desktop_while_reserving_desktop_headroom() {
    let mut pending = PendingCalls::default();
    assert!(pending.admit(":1.other", false));

    let sender_queue = pending
        .per_sender
        .entry(":1.other".to_owned())
        .or_insert_with(VecDeque::new);
    for _ in 0..MAX_NON_DESKTOP_PER_SENDER {
        sender_queue.push_back(dummy_message());
        pending.total += 1;
        pending.non_desktop += 1;
    }
    assert!(!pending.admit(":1.other", false));
    assert!(pending.admit(":1.another", false));

    pending.non_desktop = MAX_NON_DESKTOP_IN_FLIGHT;
    pending.total = MAX_NON_DESKTOP_IN_FLIGHT;
    assert!(!pending.admit(":1.another", false));
    assert!(pending.admit(":1.desktop", true));

    pending.total = MAX_IN_FLIGHT_CALLS;
    assert!(!pending.admit(":1.desktop", true));
}
