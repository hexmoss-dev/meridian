use super::*;

#[test]
fn it_beats_twice_as_often_as_systemd_waits() {
    assert_eq!(
        heartbeat(Some("20000000"), None, 7),
        Some(Duration::from_secs(10))
    );
    assert_eq!(
        heartbeat(Some("20000000"), Some("7"), 7),
        Some(Duration::from_secs(10))
    );
}

#[test]
fn a_watchdog_for_another_process_is_not_ours() {
    assert_eq!(heartbeat(Some("20000000"), Some("8"), 7), None);
    assert_eq!(heartbeat(Some("20000000"), Some("parent"), 7), None);
}

#[test]
fn without_a_watchdog_it_does_not_beat() {
    assert_eq!(heartbeat(None, None, 7), None);
    assert_eq!(heartbeat(Some("0"), None, 7), None);
    assert_eq!(heartbeat(Some("soon"), None, 7), None);
}

#[test]
fn a_one_microsecond_watchdog_still_beats_on_a_nonzero_interval() {
    assert_eq!(
        heartbeat(Some("1"), None, 7),
        Some(Duration::from_micros(1))
    );
}

#[test]
fn states_reach_a_socket_on_a_path() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("notify");
    let systemd = UnixDatagram::bind(&path).unwrap();
    send(path.as_os_str(), "READY=1").unwrap();
    let mut heard = [0; 64];
    let length = systemd.recv(&mut heard).unwrap();
    assert_eq!(&heard[..length], b"READY=1");
}

#[test]
fn states_reach_an_abstract_socket() {
    let name = format!("meridian-watchdog-test-{}", std::process::id());
    let address = SocketAddr::from_abstract_name(name.as_bytes()).unwrap();
    let systemd = UnixDatagram::bind_addr(&address).unwrap();
    send(OsStr::new(&format!("@{name}")), "WATCHDOG=1").unwrap();
    let mut heard = [0; 64];
    let length = systemd.recv(&mut heard).unwrap();
    assert_eq!(&heard[..length], b"WATCHDOG=1");
}

#[test]
fn until_beat_tracks_remaining_time_until_next_heartbeat() {
    let heart = Heart {
        socket: Some(OsString::from("@unused")),
        every: Some(Duration::from_secs(10)),
        last: Instant::now().checked_sub(Duration::from_secs(6)).unwrap(),
    };
    let remaining = heart.until_beat().expect("watchdog active");
    assert!(remaining <= Duration::from_secs(4));
    assert!(remaining >= Duration::from_secs(2));
}

#[test]
fn send_rejects_relative_or_empty_notify_socket_paths() {
    for bad in ["relative.sock", "", "/", "@"] {
        let error = send(OsStr::new(bad), "READY=1").expect_err("invalid socket must fail");
        assert_eq!(
            error.kind(),
            io::ErrorKind::InvalidInput,
            "expected InvalidInput for {bad:?}, got {error:?}"
        );
    }
}

#[test]
fn watchdog_pid_mismatch_suppresses_ready_and_heartbeat() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("notify");
    let systemd = UnixDatagram::bind(&path).unwrap();
    systemd.set_nonblocking(true).unwrap();

    let foreign = Heart::start_with(
        Some(path.as_os_str().to_owned()),
        Some("20000000"),
        Some("8"),
        7,
    );
    assert_eq!(foreign.every(), None);
    let mut heard = [0; 64];
    let recv_err = systemd
        .recv(&mut heard)
        .expect_err("foreign WATCHDOG_PID must not send READY=1");
    assert_eq!(recv_err.kind(), io::ErrorKind::WouldBlock);

    let own = Heart::start_with(
        Some(path.as_os_str().to_owned()),
        Some("20000000"),
        Some("7"),
        7,
    );
    assert_eq!(own.every(), Some(Duration::from_secs(10)));
    let length = systemd.recv(&mut heard).unwrap();
    assert_eq!(&heard[..length], b"READY=1");
}

#[test]
fn send_does_not_block_when_notify_socket_queue_is_full() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("notify-full");
    let _systemd = UnixDatagram::bind(&path).unwrap();
    let payload = "X".repeat(4096);
    let mut hit_would_block = false;
    for _ in 0..4096 {
        match send(path.as_os_str(), &payload) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                hit_would_block = true;
                break;
            }
            Err(error) => panic!("unexpected send error: {error:?}"),
        }
    }
    assert!(
        hit_would_block,
        "non-blocking send should return WouldBlock on full queue"
    );
}
