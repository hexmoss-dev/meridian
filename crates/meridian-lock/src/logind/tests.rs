use std::os::unix::net::UnixStream;

use super::*;

#[test]
fn delay_slot_drops_late_fd_after_allow_sleep() {
    let mut slot = DelaySlot::default();
    let started = slot.begin().expect("starts delay request");
    assert!(slot.begin().is_none(), "concurrent request skipped");

    slot.allow();

    let fd = OwnedFd::from(UnixStream::pair().expect("socket pair").0);
    assert!(!slot.finish(started, Some(fd)));
    assert!(slot.fd.is_none());

    let next = slot.begin().expect("re-acquires after wake");
    let fd = OwnedFd::from(UnixStream::pair().expect("socket pair").0);
    assert!(slot.finish(next, Some(fd)));
    assert!(slot.fd.is_some());
}

#[test]
fn blocks_suspend_checks_idle_and_sleep_inhibitors() {
    assert!(!blocks_suspend(""));
    assert!(!blocks_suspend("handle-power-key:handle-lid-switch"));
    assert!(blocks_suspend("idle"));
    assert!(blocks_suspend("sleep"));
    assert!(blocks_suspend("handle-power-key:sleep:shutdown"));
}
