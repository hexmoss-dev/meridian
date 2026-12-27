use std::collections::VecDeque;

use super::{MAX_PENDING_EVENTS, Notify, push_pending};

#[test]
fn pending_queue_caps_at_max_events_and_keeps_newest() {
    let mut pending = VecDeque::new();
    for index in 0..(MAX_PENDING_EVENTS + 16) {
        push_pending(&mut pending, Notify::TouchUp { slot: index as u32 });
    }
    assert_eq!(pending.len(), MAX_PENDING_EVENTS);
    assert!(matches!(
        pending.front(),
        Some(Notify::TouchUp { slot: 16 })
    ));
}

#[test]
fn connect_queue_enforces_max_pending_connects() {
    let mut queue = VecDeque::new();
    for _ in 0..16 {
        let (tx, _rx) = futures_channel::oneshot::channel();
        assert!(super::try_queue_connect(&mut queue, tx));
    }
    let (tx, _rx) = futures_channel::oneshot::channel();
    assert!(
        !super::try_queue_connect(&mut queue, tx),
        "17th pending EIS connect must be rejected"
    );
    assert_eq!(queue.len(), 16);
}
