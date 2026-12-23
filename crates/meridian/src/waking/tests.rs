use super::*;

const BOOTED: Duration = Duration::ZERO;

fn at(seconds: u64) -> InputTime {
    InputTime::from_micros(seconds * 1_000_000)
}

#[test]
fn a_press_as_the_machine_wakes_woke_it_and_one_later_did_not() {
    let mut waking = Waking::default();
    waking.looked(BOOTED, at(10));
    waking.looked(BOOTED, at(11));
    assert!(!waking.waking_at(at(11)));
    let slept = BOOTED + Duration::from_mins(10);
    waking.looked(slept, at(12));
    assert!(waking.waking_at(at(12)), "the waking press");
    waking.looked(slept, at(13));
    assert!(waking.waking_at(at(13)), "still waking");
    waking.looked(slept, at(15));
    assert!(!waking.waking_at(at(15)), "awake by then");
}

#[test]
fn a_press_stamped_before_the_wake_was_seen_woke_it() {
    let mut waking = Waking::default();
    waking.looked(BOOTED, at(10));
    waking.looked(BOOTED + Duration::from_mins(1), at(12));
    assert!(waking.waking_at(at(11)));
}

#[test]
fn the_clocks_read_apart_are_no_wake() {
    let mut waking = Waking::default();
    waking.looked(BOOTED, at(10));
    waking.looked(BOOTED + Duration::from_micros(3), at(11));
    assert!(!waking.waking_at(at(11)));
}

#[test]
fn a_sleep_before_the_session_started_is_no_wake() {
    let mut waking = Waking::default();
    waking.looked(BOOTED + Duration::from_mins(1), at(100));
    assert!(!waking.waking_at(at(100)));
}

#[test]
fn record_resume_advances_baseline_so_later_power_press_is_not_swallowed() {
    let mut waking = Waking::default();
    waking.looked(BOOTED, at(10));
    let slept = BOOTED + Duration::from_mins(5);
    waking.record_resume(slept, at(12));
    assert!(waking.waking_at(at(13)));
    waking.looked(slept, at(20));
    assert!(!waking.waking_at(at(20)));
}

#[test]
fn clear_wake_allows_immediate_power_press_after_non_power_wake() {
    let mut waking = Waking::default();
    waking.looked(BOOTED, at(10));
    let slept = BOOTED + Duration::from_mins(5);
    waking.record_resume(slept, at(12));
    assert!(waking.waking_at(at(12)));
    waking.clear_wake();
    waking.looked(slept, at(13));
    assert!(!waking.waking_at(at(13)));
}
