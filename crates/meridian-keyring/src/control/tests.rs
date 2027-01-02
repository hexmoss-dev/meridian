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

#[test]
fn socket_path_login_uid_and_request_framing_round_trip_and_enforce_bounds() {
    use std::path::Path;

    use super::{
        CHANGE, LOGIN, MAX_PASSWORD, Request, RequestError, START, UNLOCK, encode, login_uid,
        read_request, socket_path,
    };

    assert_eq!(
        socket_path(Path::new("/run/user/1000")),
        Path::new("/run/user/1000/meridian/keyring/control")
    );
    if std::env::var_os(super::LOGIN_UID).is_none() {
        assert_eq!(login_uid(), 0);
    }

    let exact_pw = vec![b'p'; MAX_PASSWORD];
    let encoded_login = encode(LOGIN, &[&exact_pw]);
    assert_eq!(encoded_login.capacity(), encoded_login.len());
    let Ok(Request::Login(decoded)) = read_request(&mut encoded_login.as_slice()) else {
        panic!("exact MAX_PASSWORD login must decode");
    };
    assert_eq!(&*decoded, exact_pw.as_slice());

    let encoded_change = encode(CHANGE, &[b"old", b"new-pw"]);
    assert_eq!(encoded_change.capacity(), encoded_change.len());
    let Ok(Request::Change { old, new }) = read_request(&mut encoded_change.as_slice()) else {
        panic!("change request must decode");
    };
    assert_eq!(&*old, b"old");
    assert_eq!(&*new, b"new-pw");

    let encoded_unlock = encode(UNLOCK, &[b"sec"]);
    assert_eq!(encoded_unlock.capacity(), encoded_unlock.len());
    assert!(matches!(
        read_request(&mut encoded_unlock.as_slice()),
        Ok(Request::Unlock(pw)) if &*pw == b"sec"
    ));

    let encoded_start = encode(START, &[]);
    assert_eq!(encoded_start.capacity(), encoded_start.len());
    assert!(matches!(
        read_request(&mut encoded_start.as_slice()),
        Ok(Request::Start)
    ));

    let mut bad_magic = encoded_start.to_vec();
    bad_magic[0] = b'X';
    assert!(matches!(
        read_request(&mut bad_magic.as_slice()),
        Err(RequestError::NotOne)
    ));

    let too_long = vec![b'a'; MAX_PASSWORD + 1];
    let encoded_too_long = encode(UNLOCK, &[&too_long]);
    assert!(matches!(
        read_request(&mut encoded_too_long.as_slice()),
        Err(RequestError::TooLong(n)) if n == MAX_PASSWORD + 1
    ));
}

#[test]
fn control_socket_refuses_non_login_login_request_and_answers_start() {
    use super::{DONE, LOGIN, REFUSED, START, encode, listen};
    use crate::{service::Daemon, store::Store};

    let dir = tempfile::tempdir().expect("tempdir");
    let bus = meridian_testing::Bus::start(&dir.path().join("bus"));
    let address = bus.address().to_owned();
    let store_dir = dir.path().join("keyrings");
    let sock_path = dir.path().join("control");

    let mut main_loop = meridian_loop::Loop::new().expect("main loop");
    meridian_loop::spawn(async move {
        let connection = zbus::connection::Builder::address(address.as_str())
            .build()
            .await
            .expect("connect");
        let store = Store::open(&store_dir).expect("open store");
        let daemon = Daemon::start(connection, store);
        let _listener = listen(&sock_path, None, &daemon).expect("listen");

        let send_op = |path: std::path::PathBuf, wire: Vec<u8>| async move {
            meridian_loop::off_thread(move || {
                let mut stream = UnixStream::connect(&path).expect("connect control");
                stream
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .expect("timeout");
                stream.write_all(&wire).expect("write wire");
                let mut reply = [0_u8; 1];
                stream.read_exact(&mut reply).expect("read reply");
                reply[0]
            })
            .await
            .expect("off_thread")
        };

        assert_eq!(
            send_op(sock_path.clone(), encode(START, &[]).to_vec()).await,
            DONE
        );
        if !rustix::process::getuid().is_root() && std::env::var_os(super::LOGIN_UID).is_none() {
            let reply = send_op(sock_path.clone(), encode(LOGIN, &[b"pw"]).to_vec()).await;
            assert_eq!(reply, REFUSED);
        }
        meridian_loop::quit();
    });
    main_loop.run().expect("run loop");
}
