use super::*;

fn sample_call(sender: &str) -> Message {
    Message::method_call(ROOT, "ReadAlias")
        .expect("builder")
        .sender(sender)
        .expect("sender")
        .build(&("default",))
        .expect("message")
}

#[test]
fn pending_senders_cap_rejects_excess_senders() {
    let mut pending = HashMap::new();
    for idx in 0..MAX_PENDING_SENDERS {
        let sender = format!(":1.{idx}");
        assert_eq!(
            queue_pending(&mut pending, &sender, sample_call(&sender)),
            PendingOutcome::StartLookup
        );
    }
    assert_eq!(pending.len(), MAX_PENDING_SENDERS);

    assert_eq!(
        queue_pending(&mut pending, ":1.overflow", sample_call(":1.overflow")),
        PendingOutcome::SendersFull
    );
    assert_eq!(pending.len(), MAX_PENDING_SENDERS);

    assert_eq!(
        queue_pending(&mut pending, ":1.0", sample_call(":1.0")),
        PendingOutcome::Queued
    );
    assert_eq!(pending[":1.0"].len(), 2);
}

#[test]
fn callers_cache_cap_bounds_entries() {
    let mut callers = HashMap::new();
    for idx in 0..MAX_CACHED_CALLERS {
        cache_caller(&mut callers, format!(":1.{idx}"), Caller::Session);
    }
    assert_eq!(callers.len(), MAX_CACHED_CALLERS);

    cache_caller(&mut callers, ":1.extra".to_owned(), Caller::App(None));
    assert_eq!(callers.len(), MAX_CACHED_CALLERS);
    assert!(!callers.contains_key(":1.extra"));

    cache_caller(
        &mut callers,
        ":1.0".to_owned(),
        Caller::App(Some("org.example.App".to_owned())),
    );
    assert_eq!(
        callers.get(":1.0"),
        Some(&Caller::App(Some("org.example.App".to_owned())))
    );
}
