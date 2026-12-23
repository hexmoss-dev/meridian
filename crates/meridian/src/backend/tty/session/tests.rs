use std::cell::{Cell, RefCell};

use rustix::fs::MemfdFlags;

use super::*;

#[test]
fn seat_disable_event_marks_inactive_without_immediate_ack() {
    let active = Cell::new(true);
    let changes = apply_seat_events(&active, vec![SeatEvent::Disable]);
    assert_eq!(changes, vec![Change::Paused]);
    assert!(!active.get());

    let changes = apply_seat_events(&active, vec![SeatEvent::Enable]);
    assert_eq!(changes, vec![Change::Activated]);
    assert!(active.get());
}

fn fd_is_open(raw: std::os::fd::RawFd) -> bool {
    // SAFETY: `ManagedFd::drop` invokes the close callback before dropping `fd`,
    // so `raw` remains a valid open descriptor for the duration of this call.
    let borrowed = unsafe { BorrowedFd::borrow_raw(raw) };
    rustix::fs::fstat(borrowed).is_ok()
}

#[test]
fn managed_fd_closes_by_device_id_before_closing_descriptor() {
    let closed = Rc::new(RefCell::new(Vec::<(i32, bool)>::new()));
    let fd_one = rustix::fs::memfd_create(c"seat-fd-1", MemfdFlags::CLOEXEC).expect("memfd 1");
    let raw_one = fd_one.as_raw_fd();
    let closed_one = Rc::clone(&closed);
    let handle_one = ManagedFd::new(fd_one, 101_i32, move |id| {
        closed_one.borrow_mut().push((id, fd_is_open(raw_one)));
    });
    drop(handle_one);

    // A subsequent open may reuse `raw_one`; its handle must close its own device id.
    let fd_two = rustix::fs::memfd_create(c"seat-fd-2", MemfdFlags::CLOEXEC).expect("memfd 2");
    let raw_two = fd_two.as_raw_fd();
    let closed_two = Rc::clone(&closed);
    let handle_two = ManagedFd::new(fd_two, 202_i32, move |id| {
        closed_two.borrow_mut().push((id, fd_is_open(raw_two)));
    });
    drop(handle_two);

    assert_eq!(*closed.borrow(), vec![(101, true), (202, true)]);
}
