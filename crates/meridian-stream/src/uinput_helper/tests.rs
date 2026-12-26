use super::*;

#[test]
fn active_slot_releases_on_worker_panic_and_enforces_limit() {
    let active = Arc::new(AtomicUsize::new(0));
    let slot = ActiveSlot::acquire(&active, 1).expect("first slot acquired");
    assert!(ActiveSlot::acquire(&active, 1).is_none());
    assert_eq!(active.load(Ordering::Acquire), 1);

    let handle = thread::spawn(move || {
        let _slot = slot;
        panic!("simulated worker panic");
    });
    assert!(handle.join().is_err());
    assert_eq!(active.load(Ordering::Acquire), 0);

    let reacquired = ActiveSlot::acquire(&active, 1).expect("slot available after panic");
    assert_eq!(active.load(Ordering::Acquire), 1);
    drop(reacquired);
    assert_eq!(active.load(Ordering::Acquire), 0);
}

#[test]
fn unauthorized_peer_is_rejected_before_acquiring_slot_or_spawning() {
    let (server, mut client) = UnixStream::pair().expect("socketpair");
    let active = Arc::new(AtomicUsize::new(0));
    let mut spawned = false;

    dispatch_peer(
        server,
        &active,
        MAX_ACTIVE_PADS,
        |_, _| false,
        |_, _, _, _| {
            spawned = true;
        },
    );

    assert!(
        !spawned,
        "unauthorized peer must be rejected before spawning a worker"
    );
    assert_eq!(
        active.load(Ordering::Acquire),
        0,
        "unauthorized peer must not consume an active pad slot"
    );
    let reply = uinput_protocol::read_reply(&mut client);
    assert!(
        reply.is_err(),
        "unauthorized peer must receive an error reply"
    );
}
