use std::os::unix::fs::PermissionsExt as _;

use meridian_keyring::control;

#[test]
fn it_speaks_the_daemons_protocol() {
    assert_eq!(super::MAGIC, control::MAGIC);
    assert_eq!(
        [super::LOGIN, super::UNLOCK, super::CHANGE, super::START],
        [
            control::LOGIN,
            control::UNLOCK,
            control::CHANGE,
            control::START
        ]
    );
    assert_eq!(
        *super::encode(super::CHANGE, &[b"old", b"new"]),
        *control::encode(control::CHANGE, &[b"old", b"new"])
    );
    let runtime = std::path::Path::new("/run/user/1000");
    assert_eq!(super::socket_path(runtime), control::socket_path(runtime));
    let sent = super::encode(super::CHANGE, &[b"old", b"new"]);
    let Ok(control::Request::Change { old, new }) = control::read_request(&mut &sent[..]) else {
        panic!("the daemon read no change of password");
    };
    assert_eq!((&*old, &*new), (&b"old"[..], &b"new"[..]));
}

#[test]
fn no_socket_gives_up_in_time() {
    let directory = tempfile::tempdir().expect("tempdir creates");
    std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o700))
        .expect("runtime permissions set");
    let started = std::time::Instant::now();
    let user = super::User {
        uid: rustix::process::geteuid().as_raw(),
        runtime: directory.path().to_owned(),
    };
    assert_eq!(super::hand_over(&user, super::START, &[]), None);
    let elapsed = started.elapsed();
    assert!(elapsed >= super::CONNECT_WITHIN);
    assert!(elapsed < std::time::Duration::from_secs(3));
}

fn accept_until_returned(
    listener: &std::os::unix::net::UnixListener,
    returned: &std::sync::mpsc::Receiver<()>,
) -> Option<std::os::unix::net::UnixStream> {
    loop {
        match listener.accept() {
            Ok((stream, _)) => return Some(stream),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                match returned.recv_timeout(std::time::Duration::from_millis(10)) {
                    Ok(()) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                        return None;
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                }
            }
            Err(_) => return None,
        }
    }
}

fn trickle_peer(
    listener: std::os::unix::net::UnixListener,
    returned: std::sync::mpsc::Receiver<()>,
    expected_len: usize,
) -> std::thread::JoinHandle<usize> {
    listener
        .set_nonblocking(true)
        .expect("listener non-blocking");
    std::thread::spawn(move || {
        let Some(mut stream) = accept_until_returned(&listener, &returned) else {
            return 0;
        };
        let mut buffer = [0u8; 16 * 1024];
        let mut total = 0;
        while returned
            .recv_timeout(std::time::Duration::from_millis(1500))
            .is_err()
        {
            match std::io::Read::read(&mut stream, &mut buffer) {
                Ok(0) | Err(_) => return total,
                Ok(read) => {
                    total += read;
                    if total >= expected_len {
                        return total;
                    }
                }
            }
        }
        while total < expected_len {
            match std::io::Read::read(&mut stream, &mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(read) => total += read,
            }
        }
        total
    })
}

#[test]
fn slow_peer_gives_up_without_leaving_a_thread() {
    const PAYLOAD_LEN: usize = 2 * 1024 * 1024;
    let directory = tempfile::tempdir().expect("tempdir creates");
    std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o700))
        .expect("runtime permissions set");
    let socket = super::socket_path(directory.path());
    std::fs::create_dir_all(socket.parent().expect("socket has parent"))
        .expect("socket directory creates");
    let listener = std::os::unix::net::UnixListener::bind(&socket).expect("listener binds");
    let payload = vec![b'a'; PAYLOAD_LEN];
    let expected_len = super::encode(super::UNLOCK, &[&payload]).len();
    let (tell_returned, returned) = std::sync::mpsc::channel();
    let peer = trickle_peer(listener, returned, expected_len);

    let user = super::User {
        uid: rustix::process::geteuid().as_raw(),
        runtime: directory.path().to_owned(),
    };
    let started = std::time::Instant::now();
    let reply = super::hand_over(&user, super::UNLOCK, &[&payload]);
    let elapsed = started.elapsed();

    let _ = tell_returned.send(());
    let total_read = peer.join().expect("peer thread exits");

    assert_eq!(reply, None);
    assert!(total_read > 0, "hand_over never connected to the slow peer");
    assert!(
        total_read < expected_len,
        "hand_over left a live thread that finished sending all {total_read} bytes after returning"
    );
    assert!(
        elapsed < std::time::Duration::from_secs(6),
        "hand_over exceeded the answer deadline: {elapsed:?}"
    );
}

fn spawn_one_shot_listener(
    socket: &std::path::Path,
) -> (
    std::sync::Arc<std::sync::atomic::AtomicBool>,
    std::thread::JoinHandle<()>,
) {
    let listener = std::os::unix::net::UnixListener::bind(socket).expect("listener binds");
    listener
        .set_nonblocking(true)
        .expect("listener non-blocking");
    let received = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = std::sync::Arc::clone(&received);
    let handle = std::thread::spawn(move || {
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(400);
        while std::time::Instant::now() < deadline {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buf = [0u8; 16];
                if std::io::Read::read(&mut stream, &mut buf).is_ok_and(|n| n > 0) {
                    flag.store(true, std::sync::atomic::Ordering::Release);
                }
                let _ = std::io::Write::write_all(&mut stream, &[0]);
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    });
    (received, handle)
}

fn assert_runtime_rejected(
    runtime: std::path::PathBuf,
    socket: &std::path::Path,
    uid: u32,
    message: &str,
) {
    let (heard, thread) = spawn_one_shot_listener(socket);
    let user = super::User { uid, runtime };
    assert_eq!(super::hand_over(&user, super::UNLOCK, &[b"secret"]), None);
    thread.join().expect("listener joins");
    assert!(
        !heard.load(std::sync::atomic::Ordering::Acquire),
        "{message}"
    );
}

#[test]
fn hand_over_rejects_insecure_and_symlinked_runtime_dir() {
    let directory = tempfile::tempdir().expect("tempdir creates");
    let uid = rustix::process::geteuid().as_raw();

    let wide_runtime = directory.path().join("wide");
    let wide_socket = super::socket_path(&wide_runtime);
    std::fs::create_dir_all(wide_socket.parent().expect("socket parent"))
        .expect("wide socket dir creates");
    std::fs::set_permissions(&wide_runtime, std::fs::Permissions::from_mode(0o755))
        .expect("wide permissions set");
    assert_runtime_rejected(
        wide_runtime,
        &wide_socket,
        uid,
        "secret was sent through a mode 0755 runtime directory",
    );

    let target_runtime = directory.path().join("target");
    let target_socket = super::socket_path(&target_runtime);
    std::fs::create_dir_all(target_socket.parent().expect("socket parent"))
        .expect("target socket dir creates");
    std::fs::set_permissions(&target_runtime, std::fs::Permissions::from_mode(0o700))
        .expect("target permissions set");
    let link_runtime = directory.path().join("link");
    std::os::unix::fs::symlink(&target_runtime, &link_runtime).expect("symlink creates");
    assert_runtime_rejected(
        link_runtime,
        &target_socket,
        uid,
        "secret was sent through a symlinked runtime directory",
    );
}

#[test]
fn exchange_refuses_peer_with_mismatched_uid() {
    let directory = tempfile::tempdir().expect("tempdir creates");
    let uid = rustix::process::geteuid().as_raw();
    std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o700))
        .expect("runtime permissions set");
    let socket = super::socket_path(directory.path());
    std::fs::create_dir_all(socket.parent().expect("socket parent")).expect("socket dir creates");
    let (heard, listener_thread) = spawn_one_shot_listener(&socket);
    let request = super::encode(super::UNLOCK, &[b"secret"]);
    let runtime = super::open_runtime_dir(directory.path(), uid).expect("valid runtime directory");
    let fd = super::connect_within(
        &runtime,
        uid,
        std::time::Instant::now() + super::CONNECT_WITHIN,
    )
    .expect("connects via verified descriptor");
    let other_uid = rustix::process::Uid::from_raw(uid.wrapping_add(1));
    assert_eq!(super::exchange(&fd, other_uid, &request), None);
    drop(fd);
    listener_thread.join().expect("listener joins");
    assert!(
        !heard.load(std::sync::atomic::Ordering::Acquire),
        "secret bytes were written to a peer with mismatched UID"
    );
}

#[test]
fn hand_over_rejects_symlinked_subdirectories_and_socket() {
    let directory = tempfile::tempdir().expect("tempdir creates");
    let uid = rustix::process::geteuid().as_raw();

    let outside = directory.path().join("outside");
    std::fs::create_dir_all(outside.join("keyring")).expect("outside dir creates");

    let runtime_meridian_link = directory.path().join("rt-meridian");
    std::fs::create_dir(&runtime_meridian_link).expect("runtime creates");
    std::fs::set_permissions(
        &runtime_meridian_link,
        std::fs::Permissions::from_mode(0o700),
    )
    .expect("runtime permissions set");
    std::os::unix::fs::symlink(&outside, runtime_meridian_link.join("meridian"))
        .expect("meridian symlink creates");
    assert_runtime_rejected(
        runtime_meridian_link,
        &outside.join("keyring").join("control"),
        uid,
        "secret was sent through a symlinked meridian directory",
    );

    let runtime_keyring_link = directory.path().join("rt-keyring");
    std::fs::create_dir_all(runtime_keyring_link.join("meridian"))
        .expect("runtime/meridian creates");
    std::fs::set_permissions(
        &runtime_keyring_link,
        std::fs::Permissions::from_mode(0o700),
    )
    .expect("runtime permissions set");
    let outside_keyring = directory.path().join("outside-keyring");
    std::fs::create_dir(&outside_keyring).expect("outside keyring creates");
    std::os::unix::fs::symlink(
        &outside_keyring,
        runtime_keyring_link.join("meridian").join("keyring"),
    )
    .expect("keyring symlink creates");
    assert_runtime_rejected(
        runtime_keyring_link,
        &outside_keyring.join("control"),
        uid,
        "secret was sent through a symlinked keyring directory",
    );

    let runtime_socket_link = directory.path().join("rt-socket");
    std::fs::create_dir_all(runtime_socket_link.join("meridian").join("keyring"))
        .expect("runtime/meridian/keyring creates");
    std::fs::set_permissions(&runtime_socket_link, std::fs::Permissions::from_mode(0o700))
        .expect("runtime permissions set");
    let outside_socket = directory.path().join("outside-control");
    std::os::unix::fs::symlink(
        &outside_socket,
        runtime_socket_link
            .join("meridian")
            .join("keyring")
            .join("control"),
    )
    .expect("control symlink creates");
    assert_runtime_rejected(
        runtime_socket_link,
        &outside_socket,
        uid,
        "secret was sent through a symlinked control socket",
    );
}

fn host_proc_dir() -> tempfile::TempDir {
    let process = tempfile::tempdir().expect("tempdir creates");
    std::fs::write(
        process.path().join("status"),
        "Name:\tkeyring\nNSpid:\t100\n",
    )
    .expect("write status");
    std::fs::write(
        process.path().join("mountinfo"),
        "36 35 98:0 / / rw - ext4 /dev/sda1 rw\n",
    )
    .expect("write mountinfo");
    std::fs::write(
        process.path().join("cgroup"),
        "0::/user.slice/user-1000.slice/user@1000.service/session.slice/meridian-keyring.service\n",
    )
    .expect("write cgroup");
    process
}

#[test]
fn peer_allowed_requires_matching_uid_and_unsandboxed_peer() {
    let uid = rustix::process::Uid::from_raw(1000);
    let other = rustix::process::Uid::from_raw(1001);
    assert!(super::peer_allowed(uid, uid, || false));
    assert!(!super::peer_allowed(uid, uid, || true));
    assert!(!super::peer_allowed(uid, other, || false));
}

#[test]
fn exchange_refuses_sandboxed_same_uid_peer() {
    let directory = tempfile::tempdir().expect("tempdir creates");
    let uid = rustix::process::geteuid().as_raw();
    std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o700))
        .expect("runtime permissions set");
    let socket = super::socket_path(directory.path());
    std::fs::create_dir_all(socket.parent().expect("socket parent")).expect("socket dir creates");
    let (heard, listener_thread) = spawn_one_shot_listener(&socket);
    let request = super::encode(super::UNLOCK, &[b"secret"]);
    let runtime = super::open_runtime_dir(directory.path(), uid).expect("valid runtime directory");
    let fd = super::connect_within(
        &runtime,
        uid,
        std::time::Instant::now() + super::CONNECT_WITHIN,
    )
    .expect("connects via verified descriptor");
    let expected = rustix::process::Uid::from_raw(uid);
    assert_eq!(
        super::exchange_with(&fd, expected, &request, |_| true),
        None
    );
    drop(fd);
    listener_thread.join().expect("listener joins");
    assert!(
        !heard.load(std::sync::atomic::Ordering::Acquire),
        "secret bytes were written to a sandboxed same-UID peer"
    );
}

#[test]
fn sandboxed_at_detects_sandboxes_and_fails_closed() {
    assert!(!super::peer_sandboxed(std::process::id()));

    let process = host_proc_dir();
    assert!(!super::sandboxed_at(process.path()));

    let child_ns = host_proc_dir();
    std::fs::write(
        child_ns.path().join("status"),
        "Name:\tapp\nNSpid:\t100\t1\n",
    )
    .expect("write NSpid");
    assert!(super::sandboxed_at(child_ns.path()));

    let flatpak_mount = host_proc_dir();
    std::fs::write(
        flatpak_mount.path().join("mountinfo"),
        "38 35 98:0 / /.flatpak-info ro,nosuid,nodev - tmpfs tmpfs rw\n",
    )
    .expect("write mountinfo");
    assert!(super::sandboxed_at(flatpak_mount.path()));

    for scope in [
        "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-flatpak-org.example.App-42.scope\n",
        "0::/user.slice/user-1000.slice/user@1000.service/app.slice/snap.example.app-42.scope\n",
    ] {
        let sandbox_cg = host_proc_dir();
        std::fs::write(sandbox_cg.path().join("cgroup"), scope).expect("write cgroup");
        assert!(super::sandboxed_at(sandbox_cg.path()));
    }

    let flatpak_root = host_proc_dir();
    std::fs::create_dir(flatpak_root.path().join("root")).expect("create root");
    assert!(!super::sandboxed_at(flatpak_root.path()));
    std::fs::write(
        flatpak_root.path().join("root/.flatpak-info"),
        "[Application]\n",
    )
    .expect("write .flatpak-info");
    assert!(super::sandboxed_at(flatpak_root.path()));

    for missing in ["status", "mountinfo", "cgroup"] {
        let incomplete = host_proc_dir();
        std::fs::remove_file(incomplete.path().join(missing)).expect("remove proc file");
        assert!(super::sandboxed_at(incomplete.path()), "missing {missing}");
    }

    let oversized = host_proc_dir();
    std::fs::write(
        oversized.path().join("mountinfo"),
        vec![b'x'; super::MAX_PROC_FILE_BYTES + 1],
    )
    .expect("write oversized mountinfo");
    assert!(super::sandboxed_at(oversized.path()));

    assert!(super::sandboxed_at(&process.path().join("gone")));
}
