use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::BarrierState;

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
