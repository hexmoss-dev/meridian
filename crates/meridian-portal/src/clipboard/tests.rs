use std::collections::VecDeque;

use super::{
    LockState, MAX_MIME_TYPE_BYTES, MAX_PENDING_OFFERS, is_blocked_while_locked, parse_lock_event,
    push_pending_offer, validate_mime_types,
};

#[test]
fn validate_mime_types_rejects_empty_nul_control_and_oversized_entries() {
    assert!(validate_mime_types(&["text/plain".to_owned(), "image/png".to_owned()]).is_ok());
    assert!(validate_mime_types(&["a".repeat(MAX_MIME_TYPE_BYTES)]).is_ok());
    assert!(validate_mime_types(&[String::new()]).is_err());
    assert!(validate_mime_types(&["text/plain\0bad".to_owned()]).is_err());
    assert!(validate_mime_types(&["text/plain\r\n".to_owned()]).is_err());
    assert!(validate_mime_types(&["a".repeat(MAX_MIME_TYPE_BYTES + 1)]).is_err());
}

#[test]
fn push_pending_offer_evicts_oldest_once_limit_is_reached() {
    let mut pending = VecDeque::new();
    for id in 0..MAX_PENDING_OFFERS {
        assert_eq!(push_pending_offer(&mut pending, id), None);
    }
    assert_eq!(pending.len(), MAX_PENDING_OFFERS);

    assert_eq!(
        push_pending_offer(&mut pending, MAX_PENDING_OFFERS),
        Some(0)
    );
    assert_eq!(pending.len(), MAX_PENDING_OFFERS);
    assert_eq!(pending.front(), Some(&1));
    assert_eq!(pending.back(), Some(&MAX_PENDING_OFFERS));

    assert_eq!(
        push_pending_offer(&mut pending, MAX_PENDING_OFFERS + 1),
        Some(1)
    );
    assert_eq!(pending.len(), MAX_PENDING_OFFERS);
    assert_eq!(pending.front(), Some(&2));
    assert_eq!(pending.back(), Some(&(MAX_PENDING_OFFERS + 1)));
}

#[test]
fn lock_state_tracks_lock_events_and_ignores_unrelated_events() {
    let state = LockState::new_unwatched();
    assert!(!state.is_locked());

    assert_eq!(
        parse_lock_event(&serde_json::json!({"event": "overview", "open": true})),
        None
    );
    assert_eq!(
        parse_lock_event(&serde_json::json!({"event": "lock", "locked": "yes"})),
        None
    );
    assert_eq!(
        parse_lock_event(&serde_json::json!({"event": "lock", "locked": true})),
        Some(true)
    );

    state.handle_event(&serde_json::json!({"event": "overview", "open": true}));
    assert!(!state.is_locked());

    state.handle_event(&serde_json::json!({"event": "lock", "locked": true}));
    assert!(state.is_locked());

    state.handle_event(&serde_json::json!({"event": "lock", "locked": "bad"}));
    assert!(state.is_locked());

    state.handle_event(&serde_json::json!({"event": "lock", "locked": false}));
    assert!(!state.is_locked());
}

#[test]
fn locked_clipboard_blocks_selection_read_write_and_set_only() {
    assert!(is_blocked_while_locked("SetSelection"));
    assert!(is_blocked_while_locked("SelectionRead"));
    assert!(is_blocked_while_locked("SelectionWrite"));
    assert!(!is_blocked_while_locked("SelectionWriteDone"));
    assert!(!is_blocked_while_locked("UnknownMethod"));
}
