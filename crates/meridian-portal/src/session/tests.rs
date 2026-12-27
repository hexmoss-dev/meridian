use super::{MAX_SESSIONS, validate_create};
use meridian_loop::bus::error;

#[test]
fn validate_create_enforces_max_sessions_and_duplicate_paths() {
    assert!(validate_create(0, false, "/session/0").is_ok());
    assert!(validate_create(MAX_SESSIONS - 1, false, "/session/last").is_ok());

    let (kind, _) =
        validate_create(MAX_SESSIONS, false, "/session/over").expect_err("full table must fail");
    assert_eq!(kind, error::LIMITS_EXCEEDED);

    let (kind, _) = validate_create(MAX_SESSIONS, true, "/session/dup")
        .expect_err("duplicate path must return InvalidArgs");
    assert_eq!(kind, error::INVALID_ARGS);
}

#[test]
fn teardown_session_clears_started_immediately() {
    let cancel_start = std::cell::RefCell::new(None);
    let started = std::cell::RefCell::new(Some(super::Started::new(Vec::new())));
    super::teardown_session(&cancel_start, &started);
    assert!(
        started.borrow().is_none(),
        "closing a session must clear Started even while another Rc<Session> exists"
    );
}
