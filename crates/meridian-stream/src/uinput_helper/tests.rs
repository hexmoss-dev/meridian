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
