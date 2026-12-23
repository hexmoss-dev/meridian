use super::*;

#[test]
fn sched_attr_matches_linux_ver1_abi_size() {
    assert_eq!(size_of::<SchedAttr>(), SCHED_ATTR_SIZE_VER1 as usize);
}

#[test]
fn thread_state_distinguishes_live_and_gone_tids() {
    let self_tid = rustix::thread::gettid().as_raw_nonzero().get();
    assert_eq!(thread_state(self_tid), ThreadState::Normal);
    assert_eq!(thread_state(i32::MAX), ThreadState::Gone);
}

#[test]
fn lowering_own_util_min_to_zero_succeeds_or_reports_unsupported() {
    let res = set_util_min(0, Some(0));
    if let Err(err) = res {
        assert!(
            matches!(
                err.raw_os_error(),
                Some(libc::EOPNOTSUPP | libc::EINVAL | libc::ENOSYS | libc::EPERM)
            ),
            "unexpected error lowering util_min: {err}"
        );
    }
}
