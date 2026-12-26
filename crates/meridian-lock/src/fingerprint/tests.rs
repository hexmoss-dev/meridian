use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use super::{Handlers, Reader, TRIES};

#[derive(Default)]
struct Counts {
    told: Cell<u32>,
    missed: Cell<u32>,
    matched: Cell<u32>,
    done: Cell<u32>,
}

fn test_reader(prior: u32) -> (Rc<Reader>, Rc<Counts>) {
    let counts = Rc::new(Counts::default());
    let (told, missed, matched, done) = (
        Rc::clone(&counts),
        Rc::clone(&counts),
        Rc::clone(&counts),
        Rc::clone(&counts),
    );
    let reader = Rc::new(Reader {
        handlers: Handlers {
            ready: Box::new(|_| {}),
            told: Box::new(move |_| told.told.set(told.told.get() + 1)),
            missed: Box::new(move || missed.missed.set(missed.missed.get() + 1)),
            matched: Box::new(move || matched.matched.set(matched.matched.get() + 1)),
            done: Box::new(move || done.done.set(done.done.get() + 1)),
        },
        stopped: Cell::new(prior >= TRIES),
        misses: Cell::new(prior),
        claimed: RefCell::default(),
        gate: Rc::new(futures_util::lock::Mutex::new(())),
    });
    (reader, counts)
}

#[test]
fn prior_misses_count_toward_lockout() {
    let (reader, counts) = test_reader(TRIES - 1);
    reader.status("verify-no-match", true);
    assert_eq!(counts.missed.get(), 1);
    assert_eq!(counts.told.get(), 1);
    assert_eq!(counts.done.get(), 1);
    assert!(reader.stopped.get());

    reader.status("verify-match", true);
    assert_eq!(counts.matched.get(), 0);
}

#[test]
fn exhausted_reader_ignores_events() {
    let (reader, counts) = test_reader(TRIES);
    reader.status("verify-no-match", true);
    reader.status("verify-match", true);
    assert_eq!(counts.missed.get(), 0);
    assert_eq!(counts.matched.get(), 0);
    assert_eq!(counts.done.get(), 0);
}

#[test]
fn device_error_emits_done_without_counting_miss() {
    let (reader, counts) = test_reader(0);
    reader.status("verify-disconnected", true);
    assert_eq!(counts.missed.get(), 0);
    assert_eq!(counts.done.get(), 1);
    assert_eq!(reader.misses.get(), 0);
}
