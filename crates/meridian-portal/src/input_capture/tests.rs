use std::cell::{Cell, RefCell};
use std::rc::Rc;

use meridian_loop::bus::error;

use super::{
    BarrierState, MAX_BARRIERS, MAX_PENDING_CONNECTS, MAX_SESSIONS, validate_barriers,
    validate_create, validate_pending_connects,
};

type CommitSlot = Rc<RefCell<Option<Option<Vec<u32>>>>>;

#[test]
fn cancelling_in_flight_barrier_commit_returns_none() {
    let mut event_loop = meridian_loop::Loop::new().expect("event loop starts");
    let state = Rc::new(BarrierState::default());
    let open = Rc::new(Cell::new(true));
    let first_result: CommitSlot = Rc::new(RefCell::new(None));
    let second_result: CommitSlot = Rc::new(RefCell::new(None));

    let spawn_commit = |slot: CommitSlot, id: u32| {
        let state = Rc::clone(&state);
        let open = Rc::clone(&open);
        meridian_loop::spawn(async move {
            let outcome = state
                .commit(
                    || open.get(),
                    || {
                        state.refuse(id);
                        true
                    },
                )
                .await;
            slot.replace(Some(outcome));
        });
    };

    spawn_commit(Rc::clone(&first_result), 1);
    spawn_commit(Rc::clone(&second_result), 2);
    event_loop.settle().expect("loop settles");
    assert!(first_result.borrow().is_none());
    assert!(second_result.borrow().is_none());

    open.set(false);
    state.cancel();
    event_loop.settle().expect("loop settles after cancel");
    assert_eq!(*first_result.borrow(), Some(None));
    assert_eq!(*second_result.borrow(), Some(None));
}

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
fn validate_pending_connects_enforces_limit() {
    assert!(validate_pending_connects(0).is_ok());
    assert!(validate_pending_connects(MAX_PENDING_CONNECTS - 1).is_ok());

    let (kind, _) =
        validate_pending_connects(MAX_PENDING_CONNECTS).expect_err("full connect queue must fail");
    assert_eq!(kind, error::LIMITS_EXCEEDED);
}

#[test]
fn validate_barriers_enforces_limit() {
    assert!(validate_barriers(0).is_ok());
    assert!(validate_barriers(MAX_BARRIERS).is_ok());

    let (kind, _) =
        validate_barriers(MAX_BARRIERS + 1).expect_err("oversized barrier list must fail");
    assert_eq!(kind, error::LIMITS_EXCEEDED);
}
