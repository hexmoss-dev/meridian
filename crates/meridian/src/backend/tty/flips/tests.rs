use std::time::Instant;

use calloop::EventLoop;

use crate::{
    config::{BackendKind, Config, SettingsSource},
    geometry::Size,
    state::State,
};

#[test]
fn seamless_discovery_reapplies_refresh_policy() {
    let mut event_loop = EventLoop::try_new().expect("event loop");
    let config = Config {
        backend: BackendKind::Headless { outputs: 1 },
        output_size: Some(Size::from((64, 48))),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    let mut state = State::new(&config, &mut event_loop, false).expect("headless state");
    state.shell.desktop.idle_refresh_step_down = false;
    let baseline = state.pacing.refresh_policy_checks;

    state.finish_shown_refresh(Instant::now(), false, false);
    assert_eq!(state.pacing.refresh_policy_checks, baseline);

    state.finish_shown_refresh(Instant::now(), false, true);
    assert_eq!(state.pacing.refresh_policy_checks, baseline + 1);
}

#[test]
fn turn_off_done_clears_retired_only_when_matching_serial_and_dark() {
    use super::super::screen::finish_turn_off_done;

    let mut turning_off = Some(11);
    let mut retired_cleared = false;
    assert!(!finish_turn_off_done(true, &mut turning_off, 10, || {
        retired_cleared = true;
    }));
    assert_eq!(turning_off, Some(11));
    assert!(!retired_cleared);

    assert!(finish_turn_off_done(true, &mut turning_off, 11, || {
        retired_cleared = true;
    }));
    assert_eq!(turning_off, None);
    assert!(retired_cleared);

    // If the display already woke up before Done arrived, keep retired intact
    // until the next lit frame flips.
    let mut awake_turning_off = Some(12);
    let mut awake_cleared = false;
    assert!(finish_turn_off_done(
        false,
        &mut awake_turning_off,
        12,
        || {
            awake_cleared = true;
        },
    ));
    assert_eq!(awake_turning_off, None);
    assert!(!awake_cleared);
}

#[test]
fn turn_off_failure_resets_dark_and_schedules_50ms_retry_only_while_dark() {
    use super::{super::screen::finish_turn_off_failed, TURN_OFF_RETRY};

    let mut dark = true;
    let mut turning_off = Some(21);
    assert_eq!(
        finish_turn_off_failed(&mut dark, &mut turning_off, 20),
        None
    );
    assert!(dark);
    assert_eq!(turning_off, Some(21));

    assert_eq!(
        finish_turn_off_failed(&mut dark, &mut turning_off, 21),
        Some(true)
    );
    assert!(!dark, "failed turn_off must reset dark so retry runs");
    assert_eq!(turning_off, None);

    // Woken display ignores late failure without scheduling turn-off retry.
    let mut awake_dark = false;
    let mut awake_turning_off = Some(22);
    assert_eq!(
        finish_turn_off_failed(&mut awake_dark, &mut awake_turning_off, 22),
        Some(false)
    );
    assert!(!awake_dark);
    assert_eq!(awake_turning_off, None);

    let mut event_loop = EventLoop::try_new().expect("event loop");
    let config = Config {
        backend: BackendKind::Headless { outputs: 1 },
        output_size: Some(Size::from((64, 48))),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    let mut state = State::new(&config, &mut event_loop, false).expect("headless state");
    state.clear_scheduled_frame();
    let now = Instant::now();
    state.schedule_turn_off_retry(now);
    assert_eq!(state.next_frame_due_at(), Some(now + TURN_OFF_RETRY));
}
