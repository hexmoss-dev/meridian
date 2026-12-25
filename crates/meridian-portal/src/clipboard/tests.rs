use std::collections::VecDeque;

use super::{MAX_PENDING_OFFERS, push_pending_offer};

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
