use super::*;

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

fn has_timer(schedule: &Schedule) -> bool {
    let timer = schedule.timer.take();
    let armed = timer.is_some();
    schedule.timer.set(timer);
    armed
}

#[test]
fn disabled_schedule_does_not_arm_timer_and_enabling_then_disabling_toggles_it() {
    use std::cell::RefCell;

    let _looping = meridian_loop::Loop::new().expect("event loop");
    let hours = Rc::new(Cell::new(None::<(u32, u32)>));
    let turned = Rc::new(RefCell::new(Vec::new()));

    let read_hours = Rc::clone(&hours);
    let record_turn = Rc::clone(&turned);
    let schedule = Schedule::watch(Box::new(move || read_hours.get()), move |on| {
        record_turn.borrow_mut().push(on);
    });
    assert!(
        !has_timer(&schedule),
        "disabled schedule must not arm a repeating timer"
    );
    assert!(turned.borrow().is_empty());

    // Enable across the full 24h day so the current minute is inside the window.
    hours.set(Some((0, 24 * 60)));
    schedule.look();
    assert!(
        has_timer(&schedule),
        "enabling schedule must arm the repeating timer"
    );
    assert_eq!(*turned.borrow(), vec![true]);

    // Disabling must drop the timer and turn the active schedule back off.
    hours.set(None);
    schedule.look();
    assert!(
        !has_timer(&schedule),
        "disabling schedule must drop the repeating timer"
    );
    assert_eq!(*turned.borrow(), vec![true, false]);
}

#[test]
fn disabled_schedule_causes_zero_timer_wakeups_on_event_loop() {
    use std::time::Instant;

    let mut looping = meridian_loop::Loop::new().expect("event loop");
    let hours = Rc::new(Cell::new(None::<(u32, u32)>));
    let polls = Rc::new(Cell::new(0u32));

    let read_hours = Rc::clone(&hours);
    let count_polls = Rc::clone(&polls);
    let schedule = Schedule::watch_every(
        Duration::from_millis(15),
        Box::new(move || {
            count_polls.set(count_polls.get() + 1);
            read_hours.get()
        }),
        |_| {},
    );
    assert_eq!(polls.get(), 1, "watch_every should evaluate once at start");

    let turn_for = |looping: &mut meridian_loop::Loop, duration: Duration| {
        let deadline = Instant::now() + duration;
        while Instant::now() < deadline {
            looping
                .turn(Some(Duration::from_millis(5)))
                .expect("loop turn");
        }
    };

    turn_for(&mut looping, Duration::from_millis(60));
    assert_eq!(
        polls.get(),
        1,
        "disabled schedule must cause zero timer wakeups"
    );

    hours.set(Some((0, 24 * 60)));
    schedule.look();
    let deadline = Instant::now() + Duration::from_secs(1);
    while polls.get() < 4 && Instant::now() < deadline {
        looping
            .turn(Some(Duration::from_millis(5)))
            .expect("loop turn");
    }
    assert!(
        polls.get() >= 4,
        "enabled schedule must tick repeatedly on the event loop, got {} polls",
        polls.get()
    );

    hours.set(None);
    schedule.look();
    let after_disable = polls.get();
    turn_for(&mut looping, Duration::from_millis(60));
    assert_eq!(
        polls.get(),
        after_disable,
        "disabling schedule must stop all further timer wakeups"
    );
}
