use super::{rgba_to_bgra, rgba_to_bgra_in_place, test_lock};

#[test]
fn rgba_to_bgra_swizzles_channels_and_optionally_sets_opaque_alpha() {
    let source = [10, 20, 30, 40, 200, 150, 100, 0];
    assert_eq!(
        rgba_to_bgra(&source, false),
        vec![30, 20, 10, 40, 100, 150, 200, 0]
    );
    let mut opaque = source;
    rgba_to_bgra_in_place(&mut opaque, true);
    assert_eq!(opaque, [30, 20, 10, u8::MAX, 100, 150, 200, u8::MAX]);
}

#[test]
fn test_lock_reenters_on_same_thread_and_blocks_peer_until_final_drop() {
    use std::{sync::mpsc, time::Duration};

    let outer = test_lock();
    let inner = test_lock();
    let (tx, rx) = mpsc::channel();
    let peer = std::thread::spawn(move || {
        let _guard = test_lock();
        let _ = tx.send(());
    });

    drop(inner);
    assert!(
        rx.recv_timeout(Duration::from_millis(50)).is_err(),
        "peer thread must stay blocked while outer guard is held"
    );

    drop(outer);
    assert!(
        rx.recv_timeout(Duration::from_secs(2)).is_ok(),
        "peer thread must proceed once final guard drops"
    );
    peer.join().expect("peer joined");
}
