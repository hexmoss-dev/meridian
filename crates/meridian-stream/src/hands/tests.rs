use std::collections::HashSet;

use super::{LookCache, MAX_LOOKS, clear_held_input};

#[test]
fn looks_cache_enforces_max_looks_and_evicts_oldest() {
    let mut cache = LookCache::default();
    let mut evicted = Vec::new();
    for id in 0..(MAX_LOOKS as u64 + 20) {
        if let Some(old) = cache.insert(id, id) {
            evicted.push(old);
        }
    }
    assert_eq!(cache.entries.len(), MAX_LOOKS);
    assert_eq!(cache.order.len(), MAX_LOOKS);
    assert_eq!(evicted, (0_u64..20).collect::<Vec<_>>());
    for id in 20..(MAX_LOOKS as u64 + 20) {
        assert_eq!(cache.entries.get(&id), Some(&id));
    }
}

#[test]
fn looks_cache_never_evicts_active_showing_look() {
    let mut cache = LookCache::default();
    for id in 0..MAX_LOOKS as u64 {
        assert_eq!(cache.insert(id, id), None);
    }
    cache.show(0);

    let mut evicted = Vec::new();
    for id in MAX_LOOKS as u64..(MAX_LOOKS as u64 + 30) {
        if let Some(old) = cache.insert(id, id) {
            evicted.push(old);
        }
    }
    assert_eq!(cache.entries.len(), MAX_LOOKS);
    assert_eq!(cache.get_showing(), Some(&0));
    assert!(
        !evicted.contains(&0),
        "active showing look must never be evicted"
    );
    assert_eq!(evicted, (1_u64..=30).collect::<Vec<_>>());

    // Once hidden, the oldest look becomes eligible for eviction when full again.
    cache.hide();
    let mut hidden_evicted = Vec::new();
    for id in (MAX_LOOKS as u64 + 30)..(MAX_LOOKS as u64 + 30 + MAX_LOOKS as u64) {
        if let Some(old) = cache.insert(id, id) {
            hidden_evicted.push(old);
        }
    }
    assert!(
        hidden_evicted.contains(&0),
        "previously shown look must evict after hide()"
    );
}

#[test]
fn looks_cache_replaces_existing_entry_and_refreshes_recency() {
    let mut cache = LookCache::default();
    for id in 0..MAX_LOOKS as u64 {
        assert_eq!(cache.insert(id, id * 10), None);
    }
    // Replacing an existing id returns its previous value without evicting others.
    assert_eq!(cache.insert(0, 999), Some(0));
    assert_eq!(cache.entries.len(), MAX_LOOKS);
    assert_eq!(cache.entries.get(&0), Some(&999));

    // Look 0 was touched to most-recent, so inserting a new look evicts look 1 instead.
    assert_eq!(cache.insert(1000, 1000), Some(10));
    assert!(cache.entries.contains_key(&0));
    assert!(!cache.entries.contains_key(&1));
}

#[test]
fn reset_session_state_clears_held_input_and_hides_cursor() {
    let mut held = true;
    let mut keys = HashSet::from([30_u32, 42]);
    let mut buttons = HashSet::from([272_u32]);
    let mut fingers = HashSet::from([1_i32, 2]);
    let mut super_waiting = Some(125_u32);
    let mut looks = LookCache::default();
    looks.insert(7, 7_u64);
    looks.show(7);

    clear_held_input(
        &mut held,
        &mut keys,
        &mut buttons,
        &mut fingers,
        &mut super_waiting,
        &mut looks,
    );

    assert!(!held);
    assert_eq!(keys.len(), 0);
    assert_eq!(buttons.len(), 0);
    assert_eq!(fingers.len(), 0);
    assert_eq!(super_waiting, None);
    assert_eq!(looks.showing(), None);
}
