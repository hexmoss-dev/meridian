use std::time::Duration;

use super::DrawnAfter;

const MS: Duration = Duration::from_millis(1);

#[test]
fn buffers_lately_drawn_within_a_time_are_until_one_of_the_last_few_is_not() {
    let drawn = DrawnAfter::default();
    assert!(drawn.within(8 * MS), "none drawn late yet");
    drawn.drawn(3 * MS);
    drawn.drawn(20 * MS);
    assert!(!drawn.within(8 * MS));
    for _ in 0..3 {
        drawn.drawn(4 * MS);
    }
    assert!(!drawn.within(8 * MS), "still among the last few");
    drawn.drawn(4 * MS);
    assert!(drawn.within(8 * MS));
}
