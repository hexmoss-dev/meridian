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

#[test]
fn resolve_poster_runs_off_thread_and_handles_missing_owner() {
    let mut running = meridian_loop::Loop::new().expect("event loop");
    let results = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let captured = std::rc::Rc::clone(&results);
    meridian_loop::spawn(async move {
        let gone = resolve_poster(Err(zbus::fdo::Error::NameHasNoOwner("gone".to_owned()))).await;
        let failed = resolve_poster(Err(zbus::fdo::Error::Failed("err".to_owned()))).await;
        let own = resolve_poster(Ok(std::process::id())).await;
        captured.borrow_mut().extend([gone, failed, own]);
    });
    running.turn_until(|| results.borrow().len() == 3);
    let results = results.borrow();
    assert_eq!(results[0], None);
    assert_eq!(results[1], Some(Poster::App(None)));
    assert_eq!(results[2], Some(Poster::Session));
}

#[test]
fn posters_cache_enforces_upper_bound() {
    let mut posters = HashMap::new();
    for idx in 0..(MAX_CACHED_POSTERS + 50) {
        cache_poster(&mut posters, format!(":1.{idx}"), Poster::Session);
    }
    assert!(
        posters.len() <= MAX_CACHED_POSTERS,
        "posters cache grew to {} (> {MAX_CACHED_POSTERS})",
        posters.len()
    );
}

#[test]
fn lock_screen_filters_each_notification_before_grouping() {
    let make = |id: u32, app: &str, settings: &str, icon: &str| Notification {
        id,
        owner: None,
        poster: None,
        app: app.to_owned(),
        entry: String::new(),
        settings: settings.to_owned(),
        summary: String::new(),
        body: String::new(),
        icon: icon.to_owned(),
        png: None,
        picture: None,
        actions: Vec::new(),
        default_action: String::new(),
        critical: false,
        low: false,
        transient: false,
        resident: false,
        timeout: -1,
        reply_placeholder: String::new(),
        time: i64::from(id),
    };
    let hidden = ["hidden-mail"];
    let allow = |settings: &str| !hidden.contains(&settings);

    // Unblocked app spoofing the same display name as a hidden app must not
    // expose the hidden app's notification count.
    let leak_case = vec![
        make(1, "Mail", "hidden-mail", "mail-hidden"),
        make(2, "Mail", "other-app", "mail-other"),
    ];
    assert_eq!(
        lock_screen_entries(&leak_case, allow),
        vec![("Mail".to_owned(), "mail-other".to_owned(), 1)]
    );

    // Hidden app posting newer with another app's display name must not
    // suppress the visible app's notification on the lock screen.
    let suppress_case = vec![
        make(1, "Mail", "other-app", "mail-other"),
        make(2, "Mail", "hidden-mail", "mail-hidden"),
    ];
    assert_eq!(
        lock_screen_entries(&suppress_case, allow),
        vec![("Mail".to_owned(), "mail-other".to_owned(), 1)]
    );

    // Only hidden notifications present -> nothing reported.
    let only_hidden = vec![make(1, "Mail", "hidden-mail", "mail-hidden")];
    assert_eq!(lock_screen_entries(&only_hidden, allow), Vec::new());
}

#[test]
fn departed_senders_identifies_missing_cached_posters() {
    let mut posters = HashMap::new();
    posters.insert(":1.1".to_owned(), Poster::Session);
    posters.insert(
        ":1.2".to_owned(),
        Poster::App(Some("org.example.A".to_owned())),
    );
    let live = HashSet::from([":1.1".to_owned()]);
    let gone = departed_senders(&posters, &[], &live);
    assert_eq!(gone, vec![":1.2".to_owned()]);
}
