use std::collections::HashMap;

use super::*;

fn method_call(sender: &str) -> Message {
    Message::method_call(PATH, "GetCapabilities")
        .expect("method call builder")
        .interface(INTERFACE)
        .expect("interface")
        .sender(sender)
        .expect("sender")
        .build(&())
        .expect("message")
}

#[test]
fn held_calls_cap_messages_per_sender() {
    let mut held = HashMap::new();
    let sender = ":1.10";

    assert!(matches!(
        hold_call(&mut held, sender, method_call(sender)),
        HoldOutcome::StartLookup
    ));
    for _ in 1..MAX_HELD_PER_SENDER {
        assert!(matches!(
            hold_call(&mut held, sender, method_call(sender)),
            HoldOutcome::Queued
        ));
    }
    assert!(matches!(
        hold_call(&mut held, sender, method_call(sender)),
        HoldOutcome::SenderFull(_)
    ));
    assert_eq!(held[sender].len(), MAX_HELD_PER_SENDER);
}

#[test]
fn held_calls_cap_distinct_senders() {
    let mut held = HashMap::new();

    for idx in 0..MAX_HELD_SENDERS {
        let sender = format!(":1.{idx}");
        assert!(matches!(
            hold_call(&mut held, &sender, method_call(&sender)),
            HoldOutcome::StartLookup
        ));
    }
    assert_eq!(held.len(), MAX_HELD_SENDERS);

    let extra = ":1.999";
    assert!(matches!(
        hold_call(&mut held, extra, method_call(extra)),
        HoldOutcome::SendersFull(_)
    ));
    assert_eq!(held.len(), MAX_HELD_SENDERS);

    let existing = ":1.0";
    assert!(matches!(
        hold_call(&mut held, existing, method_call(existing)),
        HoldOutcome::Queued
    ));
    assert_eq!(held[existing].len(), 2);
}
