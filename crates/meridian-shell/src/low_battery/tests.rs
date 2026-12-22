use std::{
    pin::Pin,
    task::{Context, Poll, Waker},
};

use super::*;

struct PendingPost {
    id: Rc<Cell<Option<u32>>>,
    waker: Rc<RefCell<Option<Waker>>>,
}

impl PendingPost {
    fn new() -> (Self, Self) {
        let id = Rc::new(Cell::new(None));
        let waker = Rc::new(RefCell::new(None));
        (
            Self {
                id: Rc::clone(&id),
                waker: Rc::clone(&waker),
            },
            Self { id, waker },
        )
    }

    fn resolve(&self, id: u32) {
        self.id.set(Some(id));
        if let Some(waker) = self.waker.borrow_mut().take() {
            waker.wake();
        }
    }
}

impl Future for PendingPost {
    type Output = zbus::Result<u32>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        if let Some(id) = self.id.get() {
            Poll::Ready(Ok(id))
        } else {
            self.waker.replace(Some(cx.waker().clone()));
            Poll::Pending
        }
    }
}

fn test_low_battery() -> LowBattery {
    LowBattery {
        battery: RefCell::default(),
        profiles: RefCell::default(),
        warning: Rc::new(Warning::new()),
        before: RefCell::default(),
        starting: RefCell::default(),
    }
}

#[test]
fn the_battery_is_low_and_critical_only_while_it_runs_the_computer() {
    assert_eq!(stage(50.0, true, 20, 5), Stage::Fine);
    assert_eq!(stage(20.0, true, 20, 5), Stage::Low);
    assert_eq!(stage(5.0, true, 20, 5), Stage::Critical);
    assert_eq!(stage(3.0, false, 20, 5), Stage::Fine);
}

#[test]
fn charger_connecting_during_in_flight_post_closes_stale_notification() {
    let mut event_loop = meridian_loop::Loop::new().expect("event loop");
    let low = test_low_battery();
    let closed = Rc::new(RefCell::new(Vec::new()));
    let (future, handle) = PendingPost::new();

    low.warning.stage.set(Stage::Low);
    let closed_on_post = Rc::clone(&closed);
    low.post_warning(future, move |id| closed_on_post.borrow_mut().push(id));
    event_loop.settle().expect("settle pending post");

    low.warning.stage.set(Stage::Fine);
    let closed_on_clear = Rc::clone(&closed);
    low.clear_warning(move |id| closed_on_clear.borrow_mut().push(id));
    event_loop.settle().expect("settle clear");

    handle.resolve(42);
    event_loop.settle().expect("settle resolved post");

    assert_eq!(
        low.warning.shown.get(),
        0,
        "stale low-battery notification id must not be kept after charging resumes"
    );
    assert_eq!(
        &*closed.borrow(),
        &[42],
        "stale low-battery notification must be closed once post resolves"
    );
}

#[test]
fn superseded_in_flight_warning_does_not_overwrite_newer_notification() {
    let mut event_loop = meridian_loop::Loop::new().expect("event loop");
    let low = test_low_battery();
    let closed = Rc::new(RefCell::new(Vec::new()));
    let (low_future, low_handle) = PendingPost::new();
    let (crit_future, crit_handle) = PendingPost::new();

    low.warning.stage.set(Stage::Low);
    let closed_low = Rc::clone(&closed);
    low.post_warning(low_future, move |id| closed_low.borrow_mut().push(id));
    event_loop.settle().expect("settle low post");

    low.warning.stage.set(Stage::Critical);
    let closed_crit = Rc::clone(&closed);
    low.post_warning(crit_future, move |id| closed_crit.borrow_mut().push(id));
    event_loop.settle().expect("settle critical post");

    crit_handle.resolve(20);
    event_loop.settle().expect("settle critical resolve");
    assert_eq!(low.warning.shown.get(), 20);

    low_handle.resolve(10);
    event_loop.settle().expect("settle stale low resolve");

    assert_eq!(
        low.warning.shown.get(),
        20,
        "superseded low warning must not overwrite newer critical notification id"
    );
    assert_eq!(
        &*closed.borrow(),
        &[10],
        "superseded low warning notification must be closed"
    );
}

#[test]
fn superseded_post_returning_active_replaces_id_keeps_active_notification() {
    let mut event_loop = meridian_loop::Loop::new().expect("event loop");
    let low = test_low_battery();
    let closed = Rc::new(RefCell::new(Vec::new()));
    let (low_future, low_handle) = PendingPost::new();
    let (crit_future, crit_handle) = PendingPost::new();

    low.warning.stage.set(Stage::Low);
    let closed_low = Rc::clone(&closed);
    low.post_warning(low_future, move |id| closed_low.borrow_mut().push(id));
    event_loop.settle().expect("settle low post");

    low.warning.stage.set(Stage::Critical);
    let closed_crit = Rc::clone(&closed);
    low.post_warning(crit_future, move |id| closed_crit.borrow_mut().push(id));
    event_loop.settle().expect("settle critical post");

    crit_handle.resolve(7);
    event_loop.settle().expect("settle critical resolve");
    low_handle.resolve(7);
    event_loop.settle().expect("settle stale low resolve");

    assert_eq!(low.warning.shown.get(), 7);
    assert!(closed.borrow().is_empty());
}
