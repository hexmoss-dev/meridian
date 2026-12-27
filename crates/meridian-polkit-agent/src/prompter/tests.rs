use std::collections::VecDeque;

use super::{Callback, Callers, MAX_WAITING, MAX_WAITING_PER_SENDER, queue_room};

#[test]
fn caller_cache_fails_closed_on_errors_and_disconnects() {
    let mut callers = Callers::default();

    callers.begin_lookup(":1.10");
    assert!(callers.finish_lookup(":1.10", Some(true)));
    assert_eq!(callers.cached(":1.10"), Some(true));
    callers.left(":1.10");
    assert_eq!(callers.cached(":1.10"), None);

    callers.begin_lookup(":1.11");
    assert!(!callers.finish_lookup(":1.11", Some(false)));
    assert_eq!(callers.cached(":1.11"), Some(false));

    callers.begin_lookup(":1.12");
    assert!(!callers.finish_lookup(":1.12", None));
    assert_eq!(callers.cached(":1.12"), None);

    callers.begin_lookup(":1.13");
    callers.left(":1.13");
    assert!(!callers.finish_lookup(":1.13", Some(true)));
    assert_eq!(callers.cached(":1.13"), None);
}

#[test]
fn queue_room_caps_each_sender_and_total_waiting() {
    let mut waiting = VecDeque::new();
    for slot in 0..MAX_WAITING_PER_SENDER {
        assert!(queue_room(&waiting, ":1.1").is_ok());
        waiting.push_back(Callback {
            name: ":1.1".to_owned(),
            path: format!("/p/{slot}"),
        });
    }
    assert!(queue_room(&waiting, ":1.1").is_err());
    assert!(queue_room(&waiting, ":1.2").is_ok());

    waiting.pop_front();
    assert!(queue_room(&waiting, ":1.1").is_ok());

    for slot in waiting.len()..MAX_WAITING {
        waiting.push_back(Callback {
            name: format!(":1.{slot}"),
            path: format!("/p/{slot}"),
        });
    }
    assert!(queue_room(&waiting, ":1.999").is_err());
}

#[test]
fn callers_cache_respects_bound() {
    let mut callers = Callers::default();
    for idx in 0..256 {
        let sender = format!(":1.{idx}");
        callers.begin_lookup(&sender);
        assert!(callers.finish_lookup(&sender, Some(true)));
    }
    callers.begin_lookup(":1.256");
    assert!(callers.finish_lookup(":1.256", Some(true)));
    assert_eq!(
        callers.cached(":1.256"),
        None,
        "caller cache must stay capped at 256 entries"
    );

    callers.clear();
    assert_eq!(callers.cached(":1.0"), None);
    callers.begin_lookup(":1.256");
    assert!(callers.finish_lookup(":1.256", Some(true)));
    assert_eq!(callers.cached(":1.256"), Some(true));
}
