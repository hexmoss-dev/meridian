use std::time::{Duration, Instant};

use super::giving_way;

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
