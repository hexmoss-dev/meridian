use super::*;

#[test]
fn configures_queue_stays_bounded_when_unacked() {
    let mut configures = Configures::new();
    let total = 2048u32;
    for index in 1..=total {
        configures.sent(Serial::from(index), index);
    }
    assert!(
        configures.sent.len() <= 1024,
        "sent queue grew to {}",
        configures.sent.len()
    );
    assert_eq!(configures.told(), Some(total));
    assert!(!configures.ack(Serial::from(1)));
    assert!(configures.ack(Serial::from(total)));
    assert_eq!(configures.acked(), Some(total));
    assert!(configures.sent.is_empty());
}
