use super::*;

fn scheduled(from: u32, to: u32) -> NightLight {
    NightLight {
        enabled: true,
        scheduled: true,
        from,
        to,
        ..NightLight::default()
    }
}

#[test]
fn neutral_is_every_channel_whole() {
    let gains = gains(f64::from(NEUTRAL));
    assert!(
        gains.iter().all(|gain| (gain - 1.0).abs() < 1e-9),
        "{gains:?}"
    );
}

#[test]
fn warmer_takes_blue_first_then_green() {
    let [red, green, blue] = gains(4000.0);
    assert!((red - 1.0).abs() < 1e-9);
    assert!(blue < green && green < 1.0, "{green} {blue}");
}

#[test]
fn a_night_across_midnight_fades_in_and_out() {
    let settings = scheduled(20, 6);
    assert!((nightness(&settings, 12.0) - 0.0).abs() < 1e-9);
    assert!((nightness(&settings, 20.25) - 0.5).abs() < 1e-9);
    assert!((nightness(&settings, 2.0) - 1.0).abs() < 1e-9);
    assert!((nightness(&settings, 6.25) - 0.5).abs() < 1e-9);
    assert!((nightness(&settings, 7.0) - 0.0).abs() < 1e-9);
}

#[test]
fn unscheduled_it_is_night_all_day() {
    let settings = NightLight {
        scheduled: false,
        ..scheduled(20, 6)
    };
    assert!((nightness(&settings, 12.0) - 1.0).abs() < 1e-9);
    assert!((warmth(&settings, 1.0) - f64::from(settings.temperature)).abs() < 1e-9);
}

#[test]
fn a_ramp_runs_from_black_to_the_channels_gain() {
    let [red, _, blue] = ramps(4000.0, 256);
    assert_eq!((red[0], red[255]), (0, 65535));
    assert!(blue[255] < 65535 && blue[128] < blue[255]);
}

fn zoned(
    zone: &str,
    year: i16,
    month: i8,
    day: i8,
    hour: i8,
    minute: i8,
    second: i8,
) -> ZonedDateTime {
    let tz = meridian_time::zone(zone).expect("time zone");
    jiff::civil::date(year, month, day)
        .at(hour, minute, second, 0)
        .to_zoned_datetime(tz)
        .expect("zoned time")
}

#[test]
fn next_schedule_wake_sleeps_across_flat_day_and_night_and_steps_in_ramps() {
    let settings = scheduled(20, 6);

    assert_eq!(
        next_schedule_wake(
            &NightLight {
                enabled: false,
                ..settings
            },
            &zoned("UTC", 2026, 6, 10, 12, 0, 0)
        ),
        None
    );
    assert_eq!(
        next_schedule_wake(
            &NightLight {
                scheduled: false,
                ..settings
            },
            &zoned("UTC", 2026, 6, 10, 12, 0, 0)
        ),
        None
    );
    assert_eq!(
        next_schedule_wake(&scheduled(20, 20), &zoned("UTC", 2026, 6, 10, 12, 0, 0)),
        None
    );
    assert_eq!(
        next_schedule_wake(&scheduled(0, 24), &zoned("UTC", 2026, 6, 10, 12, 0, 0)),
        None
    );

    // Flat day sleeps directly to sunset ramp start (20:00).
    assert_eq!(
        next_schedule_wake(&settings, &zoned("UTC", 2026, 6, 10, 12, 0, 0)),
        Some(zoned("UTC", 2026, 6, 10, 20, 0, 0).timestamp())
    );
    // Inside sunset ramp [20:00, 20:30), steps one minute at a time.
    assert_eq!(
        next_schedule_wake(&settings, &zoned("UTC", 2026, 6, 10, 20, 0, 0)),
        Some(zoned("UTC", 2026, 6, 10, 20, 1, 0).timestamp())
    );
    assert_eq!(
        next_schedule_wake(&settings, &zoned("UTC", 2026, 6, 10, 20, 15, 23)),
        Some(zoned("UTC", 2026, 6, 10, 20, 16, 0).timestamp())
    );
    assert_eq!(
        next_schedule_wake(&settings, &zoned("UTC", 2026, 6, 10, 20, 29, 0)),
        Some(zoned("UTC", 2026, 6, 10, 20, 30, 0).timestamp())
    );
    // Flat night [20:30, 06:00) sleeps directly to sunrise ramp start (06:00).
    assert_eq!(
        next_schedule_wake(&settings, &zoned("UTC", 2026, 6, 10, 20, 30, 0)),
        Some(zoned("UTC", 2026, 6, 11, 6, 0, 0).timestamp())
    );
    assert_eq!(
        next_schedule_wake(&settings, &zoned("UTC", 2026, 6, 11, 2, 0, 0)),
        Some(zoned("UTC", 2026, 6, 11, 6, 0, 0).timestamp())
    );
    // Inside sunrise ramp [06:00, 06:30), steps one minute at a time.
    assert_eq!(
        next_schedule_wake(&settings, &zoned("UTC", 2026, 6, 11, 6, 0, 0)),
        Some(zoned("UTC", 2026, 6, 11, 6, 1, 0).timestamp())
    );
    assert_eq!(
        next_schedule_wake(&settings, &zoned("UTC", 2026, 6, 11, 6, 29, 0)),
        Some(zoned("UTC", 2026, 6, 11, 6, 30, 0).timestamp())
    );
    // Flat day resumes at 06:30 and sleeps directly to 20:00.
    assert_eq!(
        next_schedule_wake(&settings, &zoned("UTC", 2026, 6, 11, 6, 30, 0)),
        Some(zoned("UTC", 2026, 6, 11, 20, 0, 0).timestamp())
    );

    // DST spring-forward night sleeps 8.5 real hours from 20:30 EST to 06:00 EDT.
    let spring_night = zoned("America/New_York", 2026, 3, 7, 20, 30, 0);
    let spring_wake = next_schedule_wake(&settings, &spring_night).expect("spring wake");
    assert_eq!(
        spring_wake,
        zoned("America/New_York", 2026, 3, 8, 6, 0, 0).timestamp()
    );
    assert_eq!(
        spring_wake.duration_since(spring_night.timestamp()),
        SignedDuration::from_mins(8 * 60 + 30)
    );
}

#[test]
fn schedule_timer_arms_only_when_enabled_and_scheduled() {
    let (_event_loop, mut state, _output) = crate::state::tests::headless_state();
    assert!(
        state.shell.warmth.schedule.is_none(),
        "disabled night light must not arm a schedule timer"
    );

    state.shell.desktop.night_light = NightLight {
        enabled: true,
        scheduled: false,
        ..NightLight::default()
    };
    state.follow_night_light();
    assert!(
        state.shell.warmth.schedule.is_none(),
        "unscheduled night light must not arm a schedule timer"
    );

    state.shell.desktop.night_light = scheduled(20, 6);
    state.follow_night_light();
    assert!(
        state.shell.warmth.schedule.is_some(),
        "scheduled night light must arm a timerfd schedule source"
    );

    state.shell.desktop.night_light = scheduled(18, 18);
    state.follow_night_light();
    assert!(
        state.shell.warmth.schedule.is_none(),
        "equal schedule endpoints must remove the schedule timer"
    );

    state.shell.desktop.night_light = scheduled(20, 6);
    state.follow_night_light();
    assert!(state.shell.warmth.schedule.is_some());

    state.shell.desktop.night_light.enabled = false;
    state.follow_night_light();
    assert!(
        state.shell.warmth.schedule.is_none(),
        "disabling night light must remove its schedule timer"
    );
}
