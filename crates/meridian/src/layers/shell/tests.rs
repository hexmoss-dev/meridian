use super::*;

#[test]
fn layer_configures_queue_stays_bounded_when_unacked() {
    let mut pending = PendingSerials::default();
    let total = 2048u32;
    for index in 1..=total {
        pending.push(Serial::from(index));
    }
    assert!(
        pending.0.len() <= MAX_PENDING_CONFIGURES,
        "sent queue grew to {}",
        pending.0.len()
    );
    assert!(!pending.ack(Serial::from(1)));
    assert!(pending.ack(Serial::from(total)));
    assert!(pending.0.is_empty());
}
