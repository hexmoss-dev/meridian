use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use super::{DarkenGate, run_darken_and_lock};

#[test]
fn darken_and_lock_blanks_before_locking() {
    let mut running = meridian_loop::Loop::new().expect("event loop");
    let gate = DarkenGate::default();
    let (done_tx, done_rx) = async_channel::bounded::<()>(1);
    let events = Rc::new(RefCell::new(Vec::new()));
    let darken_events = Rc::clone(&events);
    let lock_events = Rc::clone(&events);

    let token = gate.begin();
    let task_gate = gate.clone();
    meridian_loop::spawn(async move {
        run_darken_and_lock(
            task_gate,
            token,
            move || async move {
                darken_events.borrow_mut().push("darken-start");
                let _ = done_rx.recv().await;
                darken_events.borrow_mut().push("darken-done");
            },
            move || lock_events.borrow_mut().push("lock"),
        )
        .await;
        meridian_loop::quit();
    });

    done_tx.try_send(()).expect("release darken");
    running.run().expect("run loop");
    assert_eq!(*events.borrow(), ["darken-start", "darken-done", "lock"]);
}

#[test]
fn darken_and_lock_skips_when_canceled_before_darken() {
    let mut running = meridian_loop::Loop::new().expect("event loop");
    let gate = DarkenGate::default();
    let (wait_tx, wait_rx) = async_channel::bounded::<()>(1);
    let darkened = Rc::new(Cell::new(false));
    let locked = Rc::new(Cell::new(false));
    let darkened_cb = Rc::clone(&darkened);
    let locked_cb = Rc::clone(&locked);

    let token = gate.begin();
    let task_gate = gate.clone();
    meridian_loop::spawn(async move {
        let _ = wait_rx.recv().await;
        run_darken_and_lock(
            task_gate,
            token,
            move || async move {
                darkened_cb.set(true);
            },
            move || locked_cb.set(true),
        )
        .await;
        meridian_loop::quit();
    });

    // Lid reopens while an async logind call is still in flight.
    gate.cancel();
    wait_tx.try_send(()).expect("release logind wait");

    running.run().expect("run loop");
    assert!(
        !darkened.get(),
        "output power off must not run after lid-open canceled the gate"
    );
    assert!(
        !locked.get(),
        "lock must not run after lid-open canceled the gate"
    );
}

#[test]
fn darken_and_lock_ignores_superseded_token() {
    let mut running = meridian_loop::Loop::new().expect("event loop");
    let gate = DarkenGate::default();
    let (first_tx, first_rx) = async_channel::bounded::<()>(1);
    let (second_tx, second_rx) = async_channel::bounded::<()>(1);
    let dark_count = Rc::new(Cell::new(0_u32));
    let lock_count = Rc::new(Cell::new(0_u32));

    let first = gate.begin();
    let first_gate = gate.clone();
    let first_dark = Rc::clone(&dark_count);
    let first_lock = Rc::clone(&lock_count);
    meridian_loop::spawn(async move {
        let _ = first_rx.recv().await;
        run_darken_and_lock(
            first_gate,
            first,
            move || async move {
                first_dark.set(first_dark.get() + 1);
            },
            move || first_lock.set(first_lock.get() + 1),
        )
        .await;
    });

    let second = gate.begin();
    let second_gate = gate.clone();
    let second_dark = Rc::clone(&dark_count);
    let second_lock = Rc::clone(&lock_count);
    meridian_loop::spawn(async move {
        let _ = second_rx.recv().await;
        run_darken_and_lock(
            second_gate,
            second,
            move || async move {
                second_dark.set(second_dark.get() + 1);
            },
            move || second_lock.set(second_lock.get() + 1),
        )
        .await;
        meridian_loop::quit();
    });

    first_tx.try_send(()).expect("release first");
    second_tx.try_send(()).expect("release second");

    running.run().expect("run loop");
    assert_eq!(dark_count.get(), 1);
    assert_eq!(lock_count.get(), 1);
}
