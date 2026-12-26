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

#[test]
fn lock_for_caps_waiting_callers_and_reclaims_closed_waiters() {
    use std::cell::{Cell, RefCell};

    use super::{InstanceError, Locker, MAX_WAITING_LOCK_CALLERS};

    let locker = Locker {
        bus: None,
        screen: RefCell::default(),
        daemon: RefCell::default(),
        waiting: RefCell::default(),
        locked: Cell::new(false),
        sleep_prep: RefCell::default(),
        sleep_blank_wait: RefCell::default(),
        exit_status: Cell::new(0),
    };

    let mut receivers = Vec::with_capacity(MAX_WAITING_LOCK_CALLERS);
    for _ in 0..MAX_WAITING_LOCK_CALLERS {
        let (tx, rx) = async_channel::bounded(1);
        locker.lock_for(Some(tx));
        assert!(rx.try_recv().is_err());
        receivers.push(rx);
    }
    assert_eq!(locker.waiting.borrow().len(), MAX_WAITING_LOCK_CALLERS);

    let (overflow_tx, overflow_rx) = async_channel::bounded(1);
    locker.lock_for(Some(overflow_tx));
    assert_eq!(
        overflow_rx.try_recv(),
        Ok(Err(InstanceError::LimitsExceeded)),
        "65th waiting lock caller must be rejected immediately with LimitsExceeded"
    );
    assert_eq!(locker.waiting.borrow().len(), MAX_WAITING_LOCK_CALLERS);

    // Dropping one disconnected caller frees its slot for a new caller.
    drop(receivers.pop());
    let (reclaimed_tx, reclaimed_rx) = async_channel::bounded(1);
    locker.lock_for(Some(reclaimed_tx));
    assert!(
        reclaimed_rx.try_recv().is_err(),
        "reclaimed slot must accept a new waiting caller"
    );
    assert_eq!(locker.waiting.borrow().len(), MAX_WAITING_LOCK_CALLERS);
}

#[test]
fn daemon_exit_status_stays_zero_after_transient_lock_refusal() {
    use std::cell::{Cell, RefCell};

    use super::{Daemon, Locker, SleepBackoff, SleepPrep};

    let _loop = meridian_loop::Loop::new().expect("main loop");
    let locker = Locker {
        bus: None,
        screen: RefCell::default(),
        daemon: RefCell::new(Some(Daemon {
            power: RefCell::default(),
            device: Cell::new(meridian_device::Device::Desktop),
            on_battery: Cell::new(false),
            _following_power: meridian_loop::Task::start(std::future::pending()),
            audio_active: Cell::new(false),
            _following_audio: meridian_loop::Task::start(std::future::pending()),
            idle: None,
            suspend_due: Cell::new(false),
            suspending: Cell::new(false),
            retry_suspend: Cell::new(false),
            dark: Cell::new(false),
            dark_long: Cell::new(false),
            dark_wait: RefCell::default(),
            dark_lock_wait: RefCell::default(),
            sleep_backoff: RefCell::new(SleepBackoff::default()),
            unused: Cell::new(false),
            players: meridian_mpris::Players::watch(|| {}),
            logind: RefCell::default(),
            screensaver: None,
        })),
        waiting: RefCell::default(),
        locked: Cell::new(false),
        sleep_prep: RefCell::new(SleepPrep::default()),
        sleep_blank_wait: RefCell::default(),
        exit_status: Cell::new(0),
    };

    locker.on_ended(true);
    assert_eq!(
        locker.exit_status(),
        0,
        "transient lock refusal in daemon mode must not leave exit_status non-zero"
    );
}
