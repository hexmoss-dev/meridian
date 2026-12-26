use super::*;

const STATUS: &str = r#"{
    "BackendState": "Running",
    "Self": {"ID": "n1", "HostName": "fedora", "DNSName": "desk.tail1234.ts.net.",
             "TailscaleIPs": ["100.64.0.1", "fd7a:115c:a1e0::1"], "Online": true},
    "CurrentTailnet": {"Name": "someone@example.com", "MagicDNSSuffix": "tail1234.ts.net"},
    "Peer": {
        "k1": {"ID": "n2", "HostName": "router", "DNSName": "home-router.tail1234.ts.net.",
               "Online": true, "ExitNode": true, "ExitNodeOption": true},
        "k2": {"ID": "n3", "HostName": "phone", "DNSName": "phone.tail1234.ts.net.",
               "Online": false, "ExitNode": false, "ExitNodeOption": false},
        "k3": {"ID": "n4", "HostName": "vps", "DNSName": "",
               "Online": true, "ExitNode": false, "ExitNodeOption": true}
    }
}"#;

fn read(status: &str, operator: &str) -> Tailnet {
    let prefs = Prefs {
        operator_user: operator.to_owned(),
    };
    tailnet(
        serde_json::from_str(status).expect("a status"),
        &prefs,
        "alex",
        false,
    )
}

#[test]
fn the_exit_node_in_use_and_those_offered_are_read() {
    let tailnet = read(STATUS, "alex");
    assert!(tailnet.exiting());
    assert_eq!(tailnet.exit_node.as_deref(), Some("n2"));
    let offered: Vec<&str> = tailnet.exit_nodes.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(offered, ["home-router", "vps"]);
    assert_eq!(tailnet.name, "desk");
    assert_eq!(tailnet.addresses, ["100.64.0.1", "fd7a:115c:a1e0::1"]);
    assert_eq!(tailnet.tailnet, "someone@example.com");
    assert_eq!(tailnet.peers_online, 2);
    assert!(tailnet.operator);
}

#[test]
fn without_an_exit_node_traffic_does_not_leave_through_tailscale() {
    let tailnet = read(
        &STATUS.replace("\"ExitNode\": true", "\"ExitNode\": false"),
        "",
    );
    assert!(tailnet.running());
    assert!(!tailnet.exiting());
    assert!(!tailnet.operator);
}

#[test]
fn stopped_it_does_not_exit_through_the_node_it_keeps() {
    let tailnet = read(&STATUS.replace("\"Running\"", "\"Stopped\""), "alex");
    assert_eq!(tailnet.state, State::Stopped);
    assert!(!tailnet.exiting());
}

#[test]
fn logged_out_it_needs_a_login() {
    let tailnet = read(
        r#"{"BackendState": "NeedsLogin", "TailscaleIPs": null,
            "Self": {"HostName": "desk", "DNSName": "", "TailscaleIPs": null},
            "CurrentTailnet": null, "Peer": null}"#,
        "",
    );
    assert_eq!(tailnet.state, State::NeedsLogin);
    assert_eq!(tailnet.name, "desk");
}

#[test]
fn tailscaled_is_followed_as_it_starts_tells_and_stops() {
    use std::{
        future::Future,
        io::{BufRead, Write},
        os::unix::net::UnixListener,
        task::{Context, Waker},
    };

    let folder = tempfile::tempdir().unwrap();
    let socket = folder.path().join("tailscaled.sock");
    let mut changes = follow_at(socket.clone());
    assert_eq!(async_io::block_on(changes.next()), Some(()));
    // Not running, it is waited for.
    let listening = {
        let mut started = std::pin::pin!(changes.next());
        let polled = started
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()));
        assert!(polled.is_pending());
        let listening = UnixListener::bind(&socket).unwrap();
        assert_eq!(async_io::block_on(started), Some(()));
        listening
    };
    let (notice, told) = std::sync::mpsc::channel::<()>();
    let tailscaled = std::thread::spawn(move || {
        let (mut connection, _) = listening.accept().unwrap();
        let mut asked = String::new();
        std::io::BufReader::new(&connection)
            .read_line(&mut asked)
            .unwrap();
        assert!(asked.starts_with("GET /localapi/v0/watch-ipn-bus"));
        connection.write_all(b"HTTP/1.0 200 OK\r\n\r\n").unwrap();
        told.recv().unwrap();
        connection.write_all(b"{}\n").unwrap();
    });
    notice.send(()).unwrap();
    assert_eq!(async_io::block_on(changes.next()), Some(()), "the notice");
    tailscaled.join().unwrap();
    assert_eq!(async_io::block_on(changes.next()), Some(()), "its end");
}

#[test]
fn an_answer_is_split_into_its_status_and_body() {
    let (status, body) = split(b"HTTP/1.0 403 Forbidden\r\nX: y\r\n\r\naccess denied\n");
    assert_eq!(status, 403);
    assert_eq!(body, b"access denied\n");
}

fn serve_one_notice(listening: std::os::unix::net::UnixListener) -> std::thread::JoinHandle<()> {
    use std::io::{BufRead, Write};

    std::thread::spawn(move || {
        let (mut connection, _) = listening.accept().expect("accept");
        let mut asked = String::new();
        std::io::BufReader::new(&connection)
            .read_line(&mut asked)
            .expect("read request");
        assert!(asked.starts_with("GET /localapi/v0/watch-ipn-bus"));
        connection
            .write_all(b"HTTP/1.0 200 OK\r\n\r\n{}\n")
            .expect("write notice");
    })
}

fn wait_within<F: std::future::Future + Unpin>(
    future: F,
    timeout: std::time::Duration,
) -> Result<F::Output, ()> {
    use futures_util::future::{Either, select};

    async_io::block_on(async {
        match select(future, async_io::Timer::after(timeout)).await {
            Either::Left((value, _)) => Ok(value),
            Either::Right(_) => Err(()),
        }
    })
}

#[test]
fn changes_follows_socket_when_runtime_folder_is_created_later() {
    use std::{
        future::Future,
        os::unix::net::UnixListener,
        task::{Context, Waker},
        time::Duration,
    };

    let folder = tempfile::tempdir().expect("temp dir");
    let runtime = folder.path().join("tailscale");
    let socket = runtime.join("tailscaled.sock");
    let mut changes = follow_at(socket.clone());
    assert_eq!(async_io::block_on(changes.next()), Some(()));

    let listening = {
        let mut waiting = std::pin::pin!(changes.next());
        let polled = waiting
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()));
        assert!(polled.is_pending());

        std::fs::create_dir(&runtime).expect("create runtime dir");
        let listening = UnixListener::bind(&socket).expect("bind socket");
        assert_eq!(wait_within(waiting, Duration::from_secs(1)), Ok(Some(())));
        listening
    };

    let server = serve_one_notice(listening);
    assert_eq!(
        wait_within(std::pin::pin!(changes.next()), Duration::from_secs(1)),
        Ok(Some(()))
    );
    server.join().expect("server thread");
}

#[test]
fn changes_recovers_after_runtime_folder_is_removed_and_recreated() {
    use std::{
        future::Future,
        os::unix::net::UnixListener,
        task::{Context, Waker},
        time::Duration,
    };

    let folder = tempfile::tempdir().expect("temp dir");
    let runtime = folder.path().join("tailscale");
    std::fs::create_dir(&runtime).expect("create runtime dir");
    let socket = runtime.join("tailscaled.sock");

    let first = serve_one_notice(UnixListener::bind(&socket).expect("bind first"));
    let mut changes = follow_at(socket.clone());
    assert_eq!(async_io::block_on(changes.next()), Some(()));
    assert_eq!(
        wait_within(std::pin::pin!(changes.next()), Duration::from_secs(1)),
        Ok(Some(()))
    );
    assert_eq!(
        wait_within(std::pin::pin!(changes.next()), Duration::from_secs(1)),
        Ok(Some(()))
    );
    first.join().expect("first server");
    assert_eq!(
        wait_within(std::pin::pin!(changes.next()), Duration::from_secs(1)),
        Ok(Some(()))
    );

    std::fs::remove_dir_all(&runtime).expect("remove runtime dir");

    let second_listener = {
        let mut waiting = std::pin::pin!(changes.next());
        let polled = waiting
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()));
        assert!(polled.is_pending());

        std::fs::create_dir(&runtime).expect("recreate runtime dir");
        let second_listener = UnixListener::bind(&socket).expect("bind second");
        assert_eq!(wait_within(waiting, Duration::from_secs(1)), Ok(Some(())));
        second_listener
    };

    let second = serve_one_notice(second_listener);
    assert_eq!(
        wait_within(std::pin::pin!(changes.next()), Duration::from_secs(1)),
        Ok(Some(()))
    );
    second.join().expect("second server");
}

#[test]
fn changes_reconnects_when_stream_closes_without_recreating_socket() {
    use std::{
        io::{BufRead, Write},
        os::unix::net::UnixListener,
        time::Duration,
    };

    let folder = tempfile::tempdir().expect("temp dir");
    let socket = folder.path().join("tailscaled.sock");
    let listener = UnixListener::bind(&socket).expect("bind socket");

    let server = std::thread::spawn(move || {
        for _ in 0..2 {
            let (mut conn, _) = listener.accept().expect("accept");
            let mut line = String::new();
            std::io::BufReader::new(&conn)
                .read_line(&mut line)
                .expect("read request");
            assert!(line.starts_with("GET /localapi/v0/watch-ipn-bus"));
            conn.write_all(b"HTTP/1.0 200 OK\r\n\r\n{}\n")
                .expect("write notice");
        }
    });

    let mut changes = follow_at(socket);
    // 1: initial Tell, 2: HTTP header end, 3: first notice, 4: first stream EOF.
    for step in 0..4 {
        assert_eq!(
            wait_within(std::pin::pin!(changes.next()), Duration::from_secs(1)),
            Ok(Some(())),
            "initial stream step {step}"
        );
    }
    // 5: reconnects on the same socket path and receives second stream header/notice.
    assert_eq!(
        wait_within(std::pin::pin!(changes.next()), Duration::from_secs(1)),
        Ok(Some(())),
        "must reconnect when watch-ipn-bus closes without unlinking socket"
    );
    server.join().expect("server finishes both connections");
}

#[test]
fn changes_wakes_on_socket_chmod_after_permission_denied() {
    use std::{
        os::unix::{fs::PermissionsExt, net::UnixListener},
        time::Duration,
    };

    let folder = tempfile::tempdir().expect("temp dir");
    let socket = folder.path().join("tailscaled.sock");
    let listener = UnixListener::bind(&socket).expect("bind socket");
    std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o000))
        .expect("restrict socket mode");

    let mut changes = follow_at(socket.clone());
    assert_eq!(
        wait_within(std::pin::pin!(changes.next()), Duration::from_secs(1)),
        Ok(Some(()))
    );

    let chmod_path = socket.clone();
    let releaser = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(60));
        std::fs::set_permissions(&chmod_path, std::fs::Permissions::from_mode(0o600))
            .expect("restore socket mode");
    });
    let server = serve_one_notice(listener);

    // Must wake promptly on IN_ATTRIB (Tell), then connect and deliver the notice.
    assert_eq!(
        wait_within(std::pin::pin!(changes.next()), Duration::from_secs(1)),
        Ok(Some(()))
    );
    assert_eq!(
        wait_within(std::pin::pin!(changes.next()), Duration::from_secs(1)),
        Ok(Some(()))
    );
    releaser.join().expect("chmod thread");
    server.join().expect("server thread");
}

#[test]
fn changes_rejects_non_2xx_http_status_without_body_wakes() {
    use std::{
        io::{BufRead, Write},
        os::unix::net::UnixListener,
        sync::mpsc,
        time::Duration,
    };

    let folder = tempfile::tempdir().expect("temp dir");
    let socket = folder.path().join("tailscaled.sock");
    let listening = UnixListener::bind(&socket).expect("bind socket");
    let (done_tx, done_rx) = mpsc::channel::<()>();
    let server = std::thread::spawn(move || {
        let (mut connection, _) = listening.accept().expect("accept");
        let mut asked = String::new();
        std::io::BufReader::new(&connection)
            .read_line(&mut asked)
            .expect("read request");
        connection
            .write_all(b"HTTP/1.0 500 Internal Server Error\r\n\r\nerr1\nerr2\nerr3\n")
            .expect("write error response");
        let _ = done_rx.recv_timeout(Duration::from_secs(2));
    });

    let mut changes = follow_at(socket);
    assert_eq!(async_io::block_on(changes.next()), Some(()));
    assert_eq!(
        wait_within(std::pin::pin!(changes.next()), Duration::from_millis(500)),
        Ok(Some(())),
        "HTTP 500 must transition immediately to Gone"
    );
    assert_eq!(
        wait_within(std::pin::pin!(changes.next()), Duration::from_millis(100)),
        Err(()),
        "error body lines must not trigger spurious wakes"
    );
    let _ = done_tx.send(());
    server.join().expect("server thread");
}

#[test]
fn changes_drops_oversized_notice_line_without_hanging() {
    use std::{
        io::{BufRead, Write},
        os::unix::net::UnixListener,
        sync::mpsc,
        time::Duration,
    };

    let folder = tempfile::tempdir().expect("temp dir");
    let socket = folder.path().join("tailscaled.sock");
    let listening = UnixListener::bind(&socket).expect("bind socket");
    let (done_tx, done_rx) = mpsc::channel::<()>();
    let server = std::thread::spawn(move || {
        let (mut connection, _) = listening.accept().expect("accept");
        let mut asked = String::new();
        std::io::BufReader::new(&connection)
            .read_line(&mut asked)
            .expect("read request");
        connection
            .write_all(b"HTTP/1.0 200 OK\r\n\r\n")
            .expect("write headers");
        let chunk = vec![b'a'; 64 * 1024];
        for _ in 0..17 {
            if connection.write_all(&chunk).is_err() {
                break;
            }
        }
        let _ = done_rx.recv_timeout(Duration::from_secs(2));
    });

    let mut changes = follow_at(socket);
    assert_eq!(async_io::block_on(changes.next()), Some(()));
    assert_eq!(
        wait_within(std::pin::pin!(changes.next()), Duration::from_millis(500)),
        Ok(Some(())),
        "headers complete"
    );
    assert_eq!(
        wait_within(std::pin::pin!(changes.next()), Duration::from_millis(500)),
        Ok(Some(())),
        "oversized unterminated line must drop to Gone promptly"
    );
    let _ = done_tx.send(());
    server.join().expect("server thread");
}

#[test]
fn cached_user_name_resolves_off_thread_and_reuses_cache() {
    let first = async_io::block_on(cached_user_name());
    let second = async_io::block_on(cached_user_name());
    assert_eq!(first, second);
    assert!(first.is_some_and(|name| !name.is_empty()));
}
