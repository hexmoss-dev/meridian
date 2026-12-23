use std::time::Duration;

use super::{
    MIN_REAL_SLEEP, SLEEP_AFTER_DARK, SLEEP_RETRY_BASE, SLEEP_RETRY_MAX, SleepBackoff, SleepPrep,
};

#[test]
fn sleep_backoff_doubles_and_caps_after_failed_suspends() {
    let mut backoff = SleepBackoff::default();
    let mut asleep = Duration::from_secs(10);

    assert_eq!(backoff.woke(asleep), (SLEEP_AFTER_DARK, false));

    let expected = [
        SLEEP_RETRY_BASE,
        SLEEP_RETRY_BASE * 2,
        SLEEP_RETRY_BASE * 4,
        SLEEP_RETRY_BASE * 8,
        SLEEP_RETRY_BASE * 16,
        SLEEP_RETRY_MAX,
        SLEEP_RETRY_MAX,
    ];
    for (attempt, want) in expected.into_iter().enumerate() {
        backoff.begin(asleep);
        asleep += Duration::from_millis(50);
        let (delay, backed_off) = backoff.woke(asleep);
        assert_eq!(delay, want, "attempt {}", attempt + 1);
        assert!(backed_off, "attempt {}", attempt + 1);
        assert_eq!(backoff.failures(), (attempt + 1) as u32);
        assert_eq!(backoff.next_delay(), want);
    }

    backoff.begin(asleep);
    asleep += MIN_REAL_SLEEP;
    assert_eq!(backoff.woke(asleep), (SLEEP_AFTER_DARK, false));
    assert_eq!(backoff.failures(), 0);
    assert_eq!(backoff.next_delay(), SLEEP_AFTER_DARK);
}

#[test]
fn sleep_backoff_resets_on_display_wake_or_activity() {
    let mut backoff = SleepBackoff::default();
    let asleep = Duration::from_secs(20);
    backoff.begin(asleep);
    assert_eq!(backoff.woke(asleep), (SLEEP_RETRY_BASE, true));
    assert_eq!(backoff.next_delay(), SLEEP_RETRY_BASE);

    backoff.reset();
    assert_eq!(backoff.next_delay(), SLEEP_AFTER_DARK);

    backoff.begin(asleep);
    assert_eq!(backoff.woke(asleep), (SLEEP_RETRY_BASE, true));
}

#[test]
fn sleep_backoff_preserves_delay_on_unpaired_wake() {
    let mut backoff = SleepBackoff::default();
    let asleep = Duration::from_secs(30);
    backoff.begin(asleep);
    assert_eq!(backoff.woke(asleep), (SLEEP_RETRY_BASE, true));
    backoff.begin(asleep);
    assert_eq!(backoff.woke(asleep), (SLEEP_RETRY_BASE * 2, true));

    assert_eq!(backoff.woke(asleep), (SLEEP_RETRY_BASE * 2, false));
    assert_eq!(backoff.failures(), 2);
    assert_eq!(backoff.next_delay(), SLEEP_RETRY_BASE * 2);
}

#[test]
fn sleep_prep_waits_for_both_lock_and_blank_in_either_order() {
    let mut prep = SleepPrep::default();
    assert!(!prep.lock_done(), "normal lock does not release sleep");
    assert!(!prep.blank_done(), "normal blank does not release sleep");

    assert!(!prep.begin(true, true));
    assert!(!prep.lock_done());
    assert!(prep.blank_done());
    assert!(!prep.blank_done(), "releasing once clears pending");

    assert!(!prep.begin(true, true));
    assert!(!prep.blank_done());
    assert!(prep.lock_done());
}

#[test]
fn sleep_prep_handles_already_locked_or_already_dark_and_woke() {
    let mut prep = SleepPrep::default();
    assert!(prep.begin(false, false));

    assert!(!prep.begin(false, true));
    assert!(prep.blank_done());

    assert!(!prep.begin(true, true));
    prep.woke();
    assert!(!prep.lock_done());
    assert!(!prep.blank_done());
}
