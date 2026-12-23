use std::time::{Duration, Instant};

use super::animation_settle_time;

const MS: Duration = Duration::from_millis(1);

#[test]
fn animation_settle_time_uses_earliest_rendered_target_unless_deferred_or_ahead() {
    let now = Instant::now();
    let target_a = now + 4 * MS;
    let target_b = now + 8 * MS;
    assert_eq!(
        animation_settle_time(now, true, false, [Some(target_a), Some(target_b)]),
        target_a
    );
    assert_eq!(
        animation_settle_time(now, false, false, [Some(target_a)]),
        now
    );
    assert_eq!(
        animation_settle_time(now, true, true, [Some(target_a)]),
        now
    );
    assert_eq!(
        animation_settle_time(now, true, false, [Some(target_a), None]),
        now
    );
    assert_eq!(
        animation_settle_time(now, true, false, [now.checked_sub(2 * MS)]),
        now
    );
    assert_eq!(animation_settle_time(now, true, false, []), now);
}
