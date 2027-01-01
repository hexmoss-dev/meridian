use super::*;

#[test]
fn refusing_others_leaves_room_for_the_user() {
    let clients = AtomicUsize::new(0);
    for _ in 0..3 {
        assert!(!admit(&clients, false));
    }
    assert!(admit(&clients, true));
    assert_eq!(clients.load(Ordering::SeqCst), 1);
    while admit(&clients, true) {}
    assert_eq!(clients.load(Ordering::SeqCst), MAX_CLIENTS);
    clients.fetch_sub(1, Ordering::SeqCst);
    assert!(admit(&clients, true));
}

#[test]
fn a_process_has_its_parent() {
    assert_eq!(
        meridian_desktop::access::parent_pid(rustix::process::getpid().as_raw_nonzero().get()),
        Some(rustix::process::getppid().map_or(0, |pid| pid.as_raw_nonzero().get()))
    );
    assert_eq!(meridian_desktop::access::parent_pid(-1), None);
}

#[test]
fn keys_are_those_with_a_private_half() {
    let directory = tempfile::tempdir().unwrap();
    let public = "ssh-ed25519 \
        AAAAC3NzaC1lZDI1NTE5AAAAIN3SvaipDwiyYTAcyWyXFhMzzwotumUSXZJ0Soc2BaIb me@host\n";
    for name in ["id_ed25519", "lonely", "broken"] {
        std::fs::write(directory.path().join(format!("{name}.pub")), public).unwrap();
    }
    std::fs::write(directory.path().join("broken.pub"), "nonsense").unwrap();
    std::fs::write(directory.path().join("id_ed25519"), "private").unwrap();
    std::fs::write(directory.path().join("broken"), "private").unwrap();
    let keys = keys(directory.path());
    assert_eq!(keys.len(), 1, "{keys:?}");
    assert_eq!(keys[0].path, directory.path().join("id_ed25519"));
    assert_eq!(keys[0].name(), "me@host");
}

#[test]
fn keys_ignores_symlinked_oversized_and_fifo_public_keys_without_blocking() {
    use std::os::unix::fs::symlink;

    let directory = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let public = "ssh-ed25519 \
        AAAAC3NzaC1lZDI1NTE5AAAAIN3SvaipDwiyYTAcyWyXFhMzzwotumUSXZJ0Soc2BaIb me@host\n";
    let padded = format!("{public}{}", " ".repeat(MAX_PUBLIC_KEY as usize + 64));
    let huge_target = outside.path().join("huge.pub");
    std::fs::write(&huge_target, padded).unwrap();
    std::fs::write(directory.path().join("huge"), "private").unwrap();
    symlink(&huge_target, directory.path().join("huge.pub")).unwrap();

    let fifo_target = outside.path().join("fifo.pub");
    rustix::fs::mknodat(
        rustix::fs::CWD,
        &fifo_target,
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::from_raw_mode(0o600),
        0,
    )
    .unwrap();
    std::fs::write(directory.path().join("pipe"), "private").unwrap();
    symlink(&fifo_target, directory.path().join("pipe.pub")).unwrap();

    let dir_path = directory.path().to_path_buf();
    let (tx, rx) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        let _ = tx.send(keys(&dir_path));
    });
    if let Ok(found) = rx.recv_timeout(Duration::from_millis(500)) {
        worker.join().unwrap();
        assert_eq!(
            found.len(),
            0,
            "symlinked huge/FIFO public keys must be ignored"
        );
    } else {
        let _ = std::fs::OpenOptions::new().write(true).open(&fifo_target);
        let _ = worker.join();
        panic!("keys() blocked reading a symlinked FIFO");
    }
}

#[test]
fn ssh_call_guard_caps_concurrent_dbus_tasks_and_releases_on_drop() {
    let active = Rc::new(Cell::new(0usize));
    let mut guards = Vec::new();
    for _ in 0..MAX_CONCURRENT_SSH_CALLS {
        guards.push(SshCallGuard::acquire(&active).expect("slot available"));
    }
    assert_eq!(active.get(), MAX_CONCURRENT_SSH_CALLS);
    assert!(SshCallGuard::acquire(&active).is_none());

    guards.pop();
    assert_eq!(active.get(), MAX_CONCURRENT_SSH_CALLS - 1);
    assert!(SshCallGuard::acquire(&active).is_some());
    drop(guards);
    assert_eq!(active.get(), 0);
}

#[test]
fn read_client_message_times_out_partial_frames_and_idle_peers() {
    let (mut server, mut client) = UnixStream::pair().expect("socket pair");
    io::Write::write_all(&mut client, &[0x00]).expect("write partial prefix");
    let err = read_client_message(
        &mut server,
        Duration::from_secs(5),
        Duration::from_millis(50),
    )
    .expect_err("partial frame must time out");
    assert!(matches!(
        err.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
    ));

    let (mut server, _idle_client) = UnixStream::pair().expect("socket pair");
    let err = read_client_message(
        &mut server,
        Duration::from_millis(50),
        Duration::from_secs(5),
    )
    .expect_err("idle peer must time out");
    assert!(matches!(
        err.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
    ));
}

#[test]
fn merge_identities_caps_serialized_answer_at_max_message() {
    let extra = (0..32u8).map(|index| Identity {
        blob: vec![index; 10 * 1024],
        comment: vec![b'c'; 2 * 1024],
    });
    let merged = agent::merge_identities(Vec::new(), extra);
    let encoded = agent::identities_answer(&merged);
    assert!(encoded.len() <= agent::MAX_MESSAGE);
    assert!(merged.len() < 32 && !merged.is_empty());
}
