use meridian_loop::bus::error;

use super::{ConcurrencyLimit, can_track_access_request};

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
