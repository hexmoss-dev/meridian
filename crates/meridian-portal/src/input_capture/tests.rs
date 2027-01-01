use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
};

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

#[test]
fn cancelled_barrier_commit_discards_stale_events_for_next_commit() {
    let mut event_loop = meridian_loop::Loop::new().expect("event loop starts");
    let state = Rc::new(BarrierState::default());

    let (cancel_tx, cancel_rx) = futures_channel::oneshot::channel::<()>();
    let first_done = Rc::new(Cell::new(false));
    {
        let state = Rc::clone(&state);
        let first_done = Rc::clone(&first_done);
        meridian_loop::spawn(async move {
            let commit = state.commit(|| true, || true);
            let _ = futures_util::future::select(std::pin::pin!(commit), cancel_rx).await;
            first_done.set(true);
        });
    }
    event_loop.settle().expect("commit 1 sent");
    assert!(!first_done.get());

    // Cancel commit 1 before the compositor replies with its BarrierRefused + BarriersDone.
    let _ = cancel_tx.send(());
    event_loop.settle().expect("commit 1 cancelled");
    assert!(first_done.get());

    // Start commit 2 while commit 1's events are still in flight.
    let second_result: CommitSlot = Rc::new(RefCell::new(None));
    {
        let state = Rc::clone(&state);
        let slot = Rc::clone(&second_result);
        meridian_loop::spawn(async move {
            let outcome = state.commit(|| true, || true).await;
            slot.replace(Some(outcome));
        });
    }
    event_loop.settle().expect("commit 2 sent");
    assert!(second_result.borrow().is_none());

    // Deliver commit 1's stale BarrierRefused(10) + BarriersDone: commit 2 must NOT complete.
    state.refuse(10);
    state.finish();
    event_loop.settle().expect("commit 1 events drained");
    assert!(
        second_result.borrow().is_none(),
        "commit 2 must ignore cancelled commit 1's BarriersDone"
    );

    // Deliver commit 2's BarrierRefused(20) + BarriersDone.
    state.refuse(20);
    state.finish();
    event_loop.settle().expect("commit 2 completed");
    assert_eq!(*second_result.borrow(), Some(Some(vec![20])));
}

#[test]
fn validate_cursor_position_rejects_non_finite_coordinates() {
    assert_eq!(super::validate_cursor_position(None), Ok(None));
    assert_eq!(
        super::validate_cursor_position(Some((12.5, -3.0))),
        Ok(Some((12.5, -3.0)))
    );
    for bad in [
        (f64::NAN, 10.0),
        (10.0, f64::NAN),
        (f64::INFINITY, 0.0),
        (0.0, f64::NEG_INFINITY),
    ] {
        let (kind, _) = super::validate_cursor_position(Some(bad))
            .expect_err("non-finite cursor_position must be rejected");
        assert_eq!(kind, error::INVALID_ARGS);
    }
}

struct TempRoot(PathBuf);

impl TempRoot {
    fn new() -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        Self(std::env::temp_dir().join(format!(
            "meridian-portal-input-capture-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        )))
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn restore_shortcut_label_reads_store_off_thread() {
    let root = TempRoot::new();
    let store = meridian_config::Store::at(&root.0);
    let mut event_loop = meridian_loop::Loop::new().expect("event loop starts");

    let run = |event_loop: &mut meridian_loop::Loop, store: meridian_config::Store| {
        let label = Rc::new(RefCell::new(None));
        let slot = Rc::clone(&label);
        meridian_loop::spawn(async move {
            slot.replace(Some(super::restore_shortcut_label(store).await));
        });
        event_loop.turn_until(|| label.borrow().is_some());
        label.borrow_mut().take().flatten()
    };

    assert_eq!(
        run(&mut event_loop, store.clone()),
        Some("Super+Escape".to_owned())
    );

    store
        .update::<meridian_config::groups::Shortcuts>(|shortcuts| {
            shortcuts.actions.insert(
                "restore-shortcuts".to_owned(),
                vec!["<Control><Alt>Escape".to_owned()],
            );
        })
        .expect("shortcuts updated");
    assert_eq!(
        run(&mut event_loop, store.clone()),
        Some("Ctrl+Alt+Escape".to_owned())
    );

    store
        .update::<meridian_config::groups::Shortcuts>(|shortcuts| {
            shortcuts
                .actions
                .insert("restore-shortcuts".to_owned(), Vec::new());
        })
        .expect("shortcuts cleared");
    assert_eq!(run(&mut event_loop, store), None);
}
