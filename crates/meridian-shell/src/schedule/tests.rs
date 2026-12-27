use super::*;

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
fn the_hours_can_run_past_midnight() {
    let (ten_pm, seven_am) = (22 * 60, 7 * 60);
    assert!(within(23 * 60, ten_pm, seven_am));
    assert!(within(3 * 60, ten_pm, seven_am));
    assert!(!within(seven_am, ten_pm, seven_am));
    assert!(!within(12 * 60, ten_pm, seven_am));
    assert!(within(13 * 60, 12 * 60, 14 * 60));
    assert!(!within(15 * 60, 12 * 60, 14 * 60));
    assert!(!within(12 * 60, 12 * 60, 12 * 60));
}

#[test]
fn next_transition_handles_daytime_overnight_exact_boundaries_and_degenerate_ranges() {
    let (nine_am, five_pm) = (9 * 60, 17 * 60);
    assert_eq!(
        next_transition(&zoned("UTC", 2026, 6, 10, 8, 30, 0), nine_am, five_pm),
        Some(zoned("UTC", 2026, 6, 10, 9, 0, 0).timestamp())
    );
    assert_eq!(
        next_transition(&zoned("UTC", 2026, 6, 10, 9, 0, 0), nine_am, five_pm),
        Some(zoned("UTC", 2026, 6, 10, 17, 0, 0).timestamp())
    );
    assert_eq!(
        next_transition(&zoned("UTC", 2026, 6, 10, 17, 0, 0), nine_am, five_pm),
        Some(zoned("UTC", 2026, 6, 11, 9, 0, 0).timestamp())
    );

    let (ten_pm, seven_am) = (22 * 60, 7 * 60);
    assert_eq!(
        next_transition(&zoned("UTC", 2026, 6, 10, 12, 0, 0), ten_pm, seven_am),
        Some(zoned("UTC", 2026, 6, 10, 22, 0, 0).timestamp())
    );
    assert_eq!(
        next_transition(&zoned("UTC", 2026, 6, 10, 22, 0, 0), ten_pm, seven_am),
        Some(zoned("UTC", 2026, 6, 11, 7, 0, 0).timestamp())
    );
    assert_eq!(
        next_transition(&zoned("UTC", 2026, 6, 11, 6, 59, 59), ten_pm, seven_am),
        Some(zoned("UTC", 2026, 6, 11, 7, 0, 0).timestamp())
    );
    assert_eq!(
        next_transition(&zoned("UTC", 2026, 6, 11, 7, 0, 0), ten_pm, seven_am),
        Some(zoned("UTC", 2026, 6, 11, 22, 0, 0).timestamp())
    );

    assert_eq!(
        next_transition(&zoned("UTC", 2026, 6, 10, 12, 0, 0), 12 * 60, 12 * 60),
        None
    );
    assert_eq!(
        next_transition(&zoned("UTC", 2026, 6, 10, 12, 0, 0), 0, DAY_MINUTES),
        None
    );
}

#[test]
fn next_transition_handles_dst_spring_forward_and_fall_back() {
    // America/New_York springs forward on 2026-03-08: 01:59:59 EST -> 03:00:00 EDT.
    let before_spring = zoned("America/New_York", 2026, 3, 7, 22, 0, 0);
    let next_morning = next_transition(&before_spring, 22 * 60, 7 * 60).expect("next morning");
    assert_eq!(
        next_morning,
        zoned("America/New_York", 2026, 3, 8, 7, 0, 0).timestamp()
    );
    assert_eq!(
        next_morning.duration_since(before_spring.timestamp()),
        SignedDuration::from_hours(8)
    );

    // Nonexistent 02:30 start boundary activates at the 03:00 EDT jump itself.
    let pre_gap = zoned("America/New_York", 2026, 3, 8, 1, 30, 0);
    let gap_wake = next_transition(&pre_gap, 2 * 60 + 30, 7 * 60).expect("gap wake");
    assert_eq!(
        gap_wake,
        zoned("America/New_York", 2026, 3, 8, 3, 0, 0).timestamp()
    );

    // America/New_York falls back on 2026-11-01: 01:59:59 EDT -> 01:00:00 EST.
    let tz = meridian_time::zone("America/New_York").expect("time zone");
    let first_0145 = tz
        .to_ambiguous_zoned_datetime(jiff::civil::date(2026, 11, 1).at(1, 45, 0, 0))
        .earlier()
        .expect("first 01:45");
    let fallback_instant = tz
        .to_ambiguous_zoned_datetime(jiff::civil::date(2026, 11, 1).at(1, 0, 0, 0))
        .later()
        .expect("second 01:00");
    let second_0130 = tz
        .to_ambiguous_zoned_datetime(jiff::civil::date(2026, 11, 1).at(1, 30, 0, 0))
        .later()
        .expect("second 01:30");

    assert_eq!(
        next_transition(&first_0145, 90, 7 * 60),
        Some(fallback_instant.timestamp())
    );
    assert_eq!(
        next_transition(&fallback_instant, 90, 7 * 60),
        Some(second_0130.timestamp())
    );
}

fn has_timer(schedule: &Schedule) -> bool {
    let timer = schedule.timer.take();
    let armed = timer.is_some();
    schedule.timer.set(timer);
    armed
}

#[test]
fn schedule_arms_exact_timer_only_for_valid_ranges_and_stays_quiet_between_boundaries() {
    use std::{cell::RefCell, time::Instant};

    let mut looping = meridian_loop::Loop::new().expect("event loop");
    let hours = Rc::new(Cell::new(None::<(u32, u32)>));
    let polls = Rc::new(Cell::new(0u32));
    let turned = Rc::new(RefCell::new(Vec::new()));

    let read_hours = Rc::clone(&hours);
    let count_polls = Rc::clone(&polls);
    let record_turn = Rc::clone(&turned);
    let schedule = Schedule::watch(
        Box::new(move || {
            count_polls.set(count_polls.get() + 1);
            read_hours.get()
        }),
        move |on| record_turn.borrow_mut().push(on),
    );
    assert!(!has_timer(&schedule));
    assert_eq!(*turned.borrow(), [] as [bool; 0]);

    // Degenerate windows never transition and must not arm a timer.
    hours.set(Some((12 * 60, 12 * 60)));
    schedule.look();
    assert!(!has_timer(&schedule));

    // Active window starting now and ending 2 hours later arms one timer and does not poll.
    let now_min = minute_of(&meridian_time::now());
    let until_min = (now_min + 120) % DAY_MINUTES;
    hours.set(Some((now_min, until_min)));
    schedule.look();
    assert!(has_timer(&schedule));
    assert_eq!(*turned.borrow(), vec![true]);

    let polls_after_enable = polls.get();
    let deadline = Instant::now() + Duration::from_millis(80);
    while Instant::now() < deadline {
        looping
            .turn(Some(Duration::from_millis(5)))
            .expect("loop turn");
    }
    assert_eq!(
        polls.get(),
        polls_after_enable,
        "enabled schedule away from boundary must not wake periodically"
    );

    hours.set(None);
    schedule.look();
    assert!(!has_timer(&schedule));
    assert_eq!(*turned.borrow(), vec![true, false]);
}
