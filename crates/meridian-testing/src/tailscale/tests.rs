use super::*;

#[test]
fn dropping_tailscaled_stops_its_accept_thread() {
    let dir = tempfile::tempdir().expect("temp dir");
    let socket = dir.path().join("tailscaled.sock");
    let server = Tailscaled::bind_at(socket.clone(), "{}", false, None);
    let shared = Arc::downgrade(&server.shared);
    assert!(shared.strong_count() >= 2);
    drop(server);
    assert_eq!(
        shared.strong_count(),
        0,
        "accept thread still holds Tailscaled shared state after drop"
    );
    assert!(!socket.exists());
}
