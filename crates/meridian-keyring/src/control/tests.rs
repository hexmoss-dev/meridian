use rustix::{
    net::UCred,
    process::{Gid, Pid, Uid},
};

use super::is_login_peer;

#[test]
fn login_peer_uses_peercred_without_reading_proc() {
    let unreadable_pid = Pid::from_raw(i32::MAX).expect("non-zero pid");
    let root_under_hidepid = UCred {
        pid: unreadable_pid,
        uid: Uid::ROOT,
        gid: Gid::ROOT,
    };
    assert!(
        is_login_peer(root_under_hidepid, 0),
        "root peer must be accepted via SO_PEERCRED even when /proc/<pid>/status is unreadable"
    );

    let user_uid = Uid::from_raw(1000);
    let user_group = Gid::from_raw(1000);
    let user_peer = UCred {
        pid: rustix::process::getpid(),
        uid: user_uid,
        gid: user_group,
    };
    assert!(
        !is_login_peer(user_peer, 0),
        "non-root user peer must be rejected when login_uid is root"
    );

    let user_under_hidepid = UCred {
        pid: unreadable_pid,
        uid: user_uid,
        gid: user_group,
    };
    assert!(
        is_login_peer(user_under_hidepid, 1000),
        "configured login_uid peer must be accepted via SO_PEERCRED without /proc"
    );
}
