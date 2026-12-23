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
