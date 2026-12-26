use std::{
    io::{self, Read as _, Write as _},
    os::unix::net::UnixStream,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use rustix::{
    fs::OFlags,
    net::UCred,
    process::{Gid, Pid, Uid},
};

use super::{
    DONE, InFlightGuard, MAX_READING, WRONG_PASSWORD, allow_control_peer, is_login_peer,
    write_reply,
};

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

#[test]
fn write_reply_does_not_block_on_stalled_peer() {
    let (mut server, _stalled_client) = UnixStream::pair().expect("socket pair");
    server.set_nonblocking(true).expect("set nonblocking");
    let filler = [0_u8; 4096];
    loop {
        match server.write(&filler) {
            Ok(0) => break,
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
            Err(error) => panic!("unexpected fill error: {error}"),
        }
    }

    // Match the state left by the blocking reader thread before handing the
    // stream back to the main loop.
    server.set_nonblocking(false).expect("set blocking");
    server
        .set_write_timeout(Some(Duration::from_millis(300)))
        .expect("set write timeout");

    let started = Instant::now();
    write_reply(&mut server, DONE);
    let elapsed = started.elapsed();

    assert!(
        elapsed < Duration::from_millis(100),
        "main-loop reply write blocked for {elapsed:?} on a stalled peer"
    );
    let flags = rustix::fs::fcntl_getfl(&server).expect("fcntl_getfl");
    assert!(
        flags.contains(OFlags::NONBLOCK),
        "reply socket must be switched to nonblocking before writing"
    );
}

#[test]
fn write_reply_sends_single_byte_to_ready_peer() {
    let (mut server, mut client) = UnixStream::pair().expect("socket pair");
    server.set_nonblocking(false).expect("set blocking");

    write_reply(&mut server, WRONG_PASSWORD);

    let mut received = [0_u8; 1];
    client.read_exact(&mut received).expect("read reply byte");
    assert_eq!(received, [WRONG_PASSWORD]);
}

#[test]
fn in_flight_guard_bounds_active_requests_and_releases_on_drop() {
    let active = Arc::new(AtomicUsize::new(0));
    let mut guards = Vec::new();
    for _ in 0..MAX_READING {
        guards.push(InFlightGuard::acquire(&active).expect("slot available"));
    }
    assert_eq!(active.load(Ordering::SeqCst), MAX_READING);
    assert!(
        InFlightGuard::acquire(&active).is_none(),
        "extra request must be rejected while slots are held"
    );

    guards.pop();
    assert_eq!(active.load(Ordering::SeqCst), MAX_READING - 1);
    assert!(InFlightGuard::acquire(&active).is_some());
    drop(guards);
    assert_eq!(active.load(Ordering::SeqCst), 0);
}

#[test]
fn allow_control_peer_accepts_root_login_and_unsandboxed_and_rejects_sandboxed() {
    let unreadable_pid = Pid::from_raw(i32::MAX).expect("non-zero pid");
    let root_peer = UCred {
        pid: unreadable_pid,
        uid: Uid::ROOT,
        gid: Gid::ROOT,
    };
    assert!(allow_control_peer(root_peer, false, |_| {
        panic!("root peer must not read /proc")
    }));

    let user_peer = UCred {
        pid: rustix::process::getpid(),
        uid: Uid::from_raw(1000),
        gid: Gid::from_raw(1000),
    };
    assert!(allow_control_peer(user_peer, true, |_| {
        panic!("login peer must not read /proc")
    }));
    assert!(allow_control_peer(user_peer, false, |_| false));
    assert!(!allow_control_peer(user_peer, false, |_| true));
}
