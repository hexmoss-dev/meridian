use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

use super::CapturePacer;

#[test]
fn pacer_enforces_minimum_interval_and_renegotiation() {
    let mut pacer = CapturePacer::default();
    let t0 = Instant::now();

    // Unbounded stream never delays capture.
    assert_eq!(pacer.delay_until(t0), None);
    pacer.record_frame(t0);
    assert_eq!(pacer.delay_until(t0), None);

    // Renegotiating from unbounded to capped enforces the cap against the last frame.
    pacer.set_interval(Some(Duration::from_millis(50)));
    assert_eq!(
        pacer.delay_until(t0 + Duration::from_millis(10)),
        Some(Duration::from_millis(40))
    );
    assert_eq!(pacer.delay_until(t0 + Duration::from_millis(50)), None);
    assert_eq!(pacer.delay_until(t0 + Duration::from_millis(75)), None);

    // Lowering the interval mid-wait allows capture immediately once already past due.
    let t1 = t0 + Duration::from_millis(100);
    pacer.record_frame(t1);
    pacer.set_interval(Some(Duration::from_secs(1)));
    assert_eq!(
        pacer.delay_until(t1 + Duration::from_millis(20)),
        Some(Duration::from_millis(980))
    );
    pacer.set_interval(Some(Duration::from_millis(15)));
    assert_eq!(pacer.delay_until(t1 + Duration::from_millis(20)), None);

    // Raising the interval mid-wait extends the remaining delay.
    pacer.set_interval(Some(Duration::from_millis(80)));
    assert_eq!(
        pacer.delay_until(t1 + Duration::from_millis(20)),
        Some(Duration::from_millis(60))
    );

    // Clearing the format removes both the rate cap and the last frame timestamp.
    pacer.clear();
    assert_eq!(pacer.delay_until(t1), None);
    pacer.set_interval(Some(Duration::from_millis(50)));
    assert_eq!(pacer.delay_until(t1), None);
}

#[test]
fn pacer_timer_schedules_next_capture_when_due_without_firing_early() {
    let mut event_loop = meridian_loop::Loop::new().expect("event loop starts");
    let mut pacer = CapturePacer::default();
    let interval = Duration::from_millis(45);
    pacer.set_interval(Some(interval));

    let fired_at = Rc::new(Cell::new(None));
    let fire_count = Rc::new(Cell::new(0u32));

    // First frame runs immediately.
    assert!(pacer.ready_or_schedule(Instant::now(), || panic!("first frame must not arm timer")));

    let delivered_at = Instant::now();
    pacer.record_frame(delivered_at);

    // Subsequent capture requests before due arm one timer and do not capture early.
    let on_due = {
        let fired_at = Rc::clone(&fired_at);
        let fire_count = Rc::clone(&fire_count);
        move || {
            fired_at.set(Some(Instant::now()));
            fire_count.set(fire_count.get() + 1);
        }
    };
    assert!(!pacer.ready_or_schedule(delivered_at, on_due));
    // Repeated checks (such as pointer metadata cycles or retries) keep the existing timer.
    assert!(
        !pacer.ready_or_schedule(delivered_at + Duration::from_millis(5), || {
            panic!("already-armed timer must not be replaced");
        })
    );

    event_loop.turn_until(|| fired_at.get().is_some());
    pacer.timer_fired();
    let elapsed = fired_at
        .get()
        .expect("timer fired")
        .saturating_duration_since(delivered_at);
    assert_eq!(fire_count.get(), 1);
    assert!(
        elapsed >= interval,
        "timer fired early after {elapsed:?} < {interval:?}"
    );
    assert!(pacer.ready_or_schedule(Instant::now(), || panic!(
        "due capture must run immediately"
    )));
}

#[test]
fn pacer_cancels_pending_timer_on_pause_stop_renegotiation_and_drop() {
    let mut event_loop = meridian_loop::Loop::new().expect("event loop starts");
    let stale_fires = Rc::new(Cell::new(0u32));

    let arm = |pacer: &mut CapturePacer, delay: Duration, counter: &Rc<Cell<u32>>| {
        let now = Instant::now();
        pacer.set_interval(Some(delay));
        pacer.record_frame(now);
        let counter = Rc::clone(counter);
        assert!(!pacer.ready_or_schedule(now, move || {
            counter.set(counter.get() + 1);
        }));
    };

    // Pause cancels the timer.
    let mut paused = CapturePacer::default();
    arm(&mut paused, Duration::from_millis(25), &stale_fires);
    paused.cancel();

    // Stop / format clear cancels the timer.
    let mut cleared = CapturePacer::default();
    arm(&mut cleared, Duration::from_millis(25), &stale_fires);
    cleared.clear();

    // Renegotiation cancels the old timer before arming or running under the new rate.
    let mut renegotiated = CapturePacer::default();
    arm(&mut renegotiated, Duration::from_millis(25), &stale_fires);
    renegotiated.set_interval(None);
    assert!(renegotiated.ready_or_schedule(Instant::now(), || {
        panic!("unbounded renegotiation must run immediately")
    }));

    // Dropping the pacer cancels the timer.
    {
        let mut dropped = CapturePacer::default();
        arm(&mut dropped, Duration::from_millis(25), &stale_fires);
    }

    let wait_until = Instant::now() + Duration::from_millis(60);
    event_loop.turn_until(|| Instant::now() >= wait_until);
    assert_eq!(
        stale_fires.get(),
        0,
        "canceled timers must never wake after pause, clear, renegotiation, or drop"
    );
}
