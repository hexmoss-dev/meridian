use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use super::{giving_way, missing_mime_types};

#[test]
fn the_read_stalled_longest_gives_way_once_past_the_bound() {
    let start = Instant::now();
    let now = start + Duration::from_secs(30);
    let stalled = Duration::from_secs(10);
    let ago = |seconds: u64| start + Duration::from_secs(30 - seconds);
    assert_eq!(
        giving_way([(1, ago(12)), (2, ago(30)), (3, ago(1))], now, stalled),
        Some(2)
    );
    assert_eq!(giving_way([(1, ago(9)), (2, ago(10))], now, stalled), None);
    assert_eq!(giving_way([], now, stalled), None);
}

#[test]
fn atom_cache_stops_interning_once_limit_is_reached() {
    let mut interned = HashMap::new();
    for index in 0..2046_u32 {
        interned.insert(format!("application/x-cached-{index}"), index + 100);
    }
    let batch: Vec<String> = (0..10)
        .map(|index| format!("application/x-fresh-{index}"))
        .collect();
    let to_intern = missing_mime_types(&interned, interned.len(), &batch);
    assert_eq!(
        to_intern.len(),
        2,
        "atom cache must cap interning at 2048 total cached atoms"
    );
}
