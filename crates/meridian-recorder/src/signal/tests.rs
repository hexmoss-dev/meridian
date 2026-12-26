use super::*;

#[test]
fn install_uses_sigaction_without_sa_restart_and_handler_preserves_errno() {
    install().expect("install signal handlers");

    // SAFETY: zeroed sigaction is valid output storage for querying SIGTERM.
    let mut act: libc::sigaction = unsafe { std::mem::zeroed() };
    // SAFETY: querying current SIGTERM handler with NULL new action.
    let queried = unsafe { libc::sigaction(libc::SIGTERM, std::ptr::null(), &raw mut act) };
    assert_eq!(queried, 0);
    assert_eq!(
        act.sa_flags & libc::SA_RESTART,
        0,
        "SIGTERM handler must not set SA_RESTART so blocking stdin reads return EINTR"
    );

    // SAFETY: thread-local errno pointer is valid for read/write on this thread.
    unsafe {
        *libc::__errno_location() = libc::EACCES;
    }
    on_termination(libc::SIGTERM);
    // SAFETY: reading thread-local errno after handler invocation.
    let after = unsafe { *libc::__errno_location() };
    assert_eq!(after, libc::EACCES, "signal handler must preserve errno");

    // Restore static state so other tests in this binary observe clean state.
    TERMINATED.store(false, Ordering::Release);
    if let Some(fd) = wake_fd() {
        let mut buf = [0u8; 8];
        let _ = rustix::io::read(fd, &mut buf);
    }
}
