use super::{
    CallerGate, GateDecision, MAX_CACHED_SENDERS, MAX_HELD_PER_SENDER, MAX_HELD_SENDERS, PATH,
    allow_pid_lookup, disconnected_sender,
};

fn action_call(sender: Option<&str>) -> zbus::Message {
    let mut builder = zbus::Message::method_call(PATH, "Activate")
        .expect("method call builder")
        .interface("org.gtk.Actions")
        .expect("interface");
    if let Some(sender) = sender {
        builder = builder.sender(sender).expect("sender");
    }
    builder.build(&()).expect("message")
}

#[test]
fn caller_gate_denies_missing_sender_sandboxed_pid_and_lookup_error() {
    let mut gate = CallerGate::default();
    assert!(matches!(
        gate.admit(action_call(None)),
        GateDecision::Deny(_)
    ));

    assert!(allow_pid_lookup(&Ok(1234), |_| false));
    assert!(!allow_pid_lookup(&Ok(1234), |_| true));
    assert!(!allow_pid_lookup(
        &Err(zbus::fdo::Error::NameHasNoOwner("gone".to_owned())),
        |_| false
    ));

    let GateDecision::StartLookup { sender, generation } = gate.admit(action_call(Some(":1.10")))
    else {
        panic!("expected lookup start for sandboxed sender");
    };
    let (allowed, held) = gate.finish_lookup(&sender, generation, false);
    assert!(!allowed);
    assert_eq!(held.len(), 1);
    assert!(matches!(
        gate.admit(action_call(Some(":1.10"))),
        GateDecision::Deny(_)
    ));

    let GateDecision::StartLookup { sender, generation } = gate.admit(action_call(Some(":1.11")))
    else {
        panic!("expected lookup start for unsandboxed sender");
    };
    let (allowed, held) = gate.finish_lookup(&sender, generation, true);
    assert!(allowed);
    assert_eq!(held.len(), 1);
    assert!(matches!(
        gate.admit(action_call(Some(":1.11"))),
        GateDecision::Allow(_)
    ));
}

#[test]
fn caller_gate_bounds_held_queues_and_clears_cache_on_disconnect_and_overflow() {
    let mut gate = CallerGate::default();

    let GateDecision::StartLookup {
        sender: first,
        generation: first_gen,
    } = gate.admit(action_call(Some(":1.1")))
    else {
        panic!("expected lookup start");
    };
    for _ in 1..MAX_HELD_PER_SENDER {
        assert!(matches!(
            gate.admit(action_call(Some(":1.1"))),
            GateDecision::Queued
        ));
    }
    assert!(matches!(
        gate.admit(action_call(Some(":1.1"))),
        GateDecision::LimitsExceeded(_, _)
    ));

    for idx in 2..=MAX_HELD_SENDERS {
        let sender = format!(":1.{idx}");
        assert!(matches!(
            gate.admit(action_call(Some(&sender))),
            GateDecision::StartLookup { .. }
        ));
    }
    assert!(matches!(
        gate.admit(action_call(Some(":1.999"))),
        GateDecision::LimitsExceeded(_, _)
    ));

    // Disconnect invalidates an in-flight lookup and fails closed.
    gate.sender_disconnected(&first);
    let (allowed, held) = gate.finish_lookup(&first, first_gen, true);
    assert!(!allowed);
    assert_eq!(held.len(), MAX_HELD_PER_SENDER);

    // Fill cache to MAX_CACHED_SENDERS and confirm cap, disconnect eviction, and overflow clear.
    let mut cache_gate = CallerGate::default();
    for idx in 0..=MAX_CACHED_SENDERS + 5 {
        let sender = format!(":2.{idx}");
        let GateDecision::StartLookup { generation, .. } =
            cache_gate.admit(action_call(Some(&sender)))
        else {
            panic!("expected lookup start for {sender}");
        };
        let (allowed, _) = cache_gate.finish_lookup(&sender, generation, true);
        assert!(allowed);
    }
    assert_eq!(cache_gate.allowed.len(), MAX_CACHED_SENDERS);

    assert_eq!(disconnected_sender("org.example.App", ":2.0", ""), None);
    assert_eq!(disconnected_sender(":2.0", ":2.0", ""), Some(":2.0"));
    cache_gate.sender_disconnected(":2.0");
    assert!(matches!(
        cache_gate.admit(action_call(Some(":2.0"))),
        GateDecision::StartLookup { .. }
    ));

    cache_gate.clear_cache();
    assert!(cache_gate.allowed.is_empty());
    assert!(matches!(
        cache_gate.admit(action_call(Some(":2.1"))),
        GateDecision::StartLookup { .. }
    ));
}
