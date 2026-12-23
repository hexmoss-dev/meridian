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
        parent_of(rustix::process::getpid().as_raw_nonzero().get()),
        Some(rustix::process::getppid().map_or(0, |pid| pid.as_raw_nonzero().get()))
    );
    assert_eq!(parent_of(-1), None);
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
