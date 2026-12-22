use super::*;

const PERIOD: u32 = 11_111_000;
const PERIOD_US: i64 = 11_111;
const RATE_MHZ: u32 = 90_000;

#[test]
fn nothing_comes_before_a_second_has_passed() {
    let start = Instant::now();
    let mut steering = Steering::new(start, Some(RATE_MHZ));
    let mut at = 0;
    for _ in 0..FEWEST {
        steering.shown(5000, at, PERIOD);
        at += PERIOD_US;
    }
    assert_eq!(steering.due(start + Duration::from_millis(999)), None);
}

#[test]
fn too_few_pictures_say_nothing() {
    let start = Instant::now();
    let mut steering = Steering::new(start, Some(RATE_MHZ));
    for _ in 0..FEWEST - 1 {
        steering.shown(9000, 0, PERIOD);
    }
    assert_eq!(steering.due(start + EVERY), None);
}

#[test]
fn a_display_with_no_period_is_not_steered() {
    let start = Instant::now();
    let mut steering = Steering::new(start, Some(RATE_MHZ));
    for _ in 0..90 {
        steering.shown(5000, 0, 0);
    }
    assert_eq!(steering.due(start + EVERY), None);
}

fn waits_at(phase: i64, spread: i64, need: i64) -> Vec<i64> {
    (0..90)
        .map(|at| {
            // Evenly over the spread, in no order.
            let late = (at * 37 % 90) * spread / 90;
            need + (phase - late - need).rem_euclid(PERIOD_US)
        })
        .collect()
}

fn show(steering: &mut Steering, waits: &[i64], shown_us: i64) -> i64 {
    let mut at = shown_us;
    for &wait in waits {
        steering.shown(wait, at, PERIOD);
        at += PERIOD_US;
    }
    at
}

fn settle_with(start_phase: i64, waits: impl Fn(i64) -> Vec<i64>) -> (i64, i64, Vec<i32>) {
    let mut now = Instant::now();
    let mut steering = Steering::new(now, Some(RATE_MHZ));
    let mut phase = start_phase;
    let mut shifts = Vec::new();
    let mut at = 0;
    for _ in 0..40 {
        at = show(&mut steering, &waits(phase), at);
        now += EVERY;
        if let Some(steer) = steering.due(now) {
            phase -= i64::from(steer.shift_ns) / 1000;
            shifts.push(steer.shift_ns);
        }
    }
    let longest = waits(phase).into_iter().max().unwrap();
    (phase, longest, shifts)
}

fn settle(start_phase: i64, spread: i64, need: i64) -> (i64, i64, Vec<i32>) {
    settle_with(start_phase, |phase| waits_at(phase, spread, need))
}

#[test]
fn it_settles_with_all_pictures_as_late_as_can_be_from_anywhere() {
    const NEED: i64 = 2000;
    const SPREAD: i64 = 6000;
    for start in [0, 2500, 5000, 7500, 10_000] {
        let (_, longest, shifts) = settle(start, SPREAD, NEED);
        assert!(
            longest <= NEED + SPREAD + 3 * MARGIN_US,
            "from {start}: the longest wait is {longest}, after {shifts:?}"
        );
    }
}

#[test]
fn it_stays_still_once_settled() {
    let (_, _, shifts) = settle(5000, 6000, 2000);
    assert!(shifts[20..].iter().all(|&shift| shift == 0), "{shifts:?}");
}

#[test]
fn a_few_pictures_coming_late_do_not_move_it() {
    const NEED: i64 = 2000;
    let waits = |phase| {
        let mut waits = waits_at(phase, 3000, NEED);
        // One picture in a hundred, held up by something on its way.
        waits[10] = NEED + (phase - 8000 - NEED).rem_euclid(PERIOD_US);
        waits
    };
    let (_, longest, shifts) = settle_with(5000, waits);
    assert!(shifts[20..].iter().all(|&shift| shift == 0), "{shifts:?}");
    assert!(longest < NEED + 3000 + PERIOD_US, "{longest}");
}

/// What `count` pictures over `refreshes` have to spare: a bunch with 6 to
/// 8 ms each, and `late` of them come 2 ms after the last of it.
fn spare_with(count: usize, late: usize, refreshes: u64) -> Option<i64> {
    let bunch = i64::try_from(count - late).unwrap();
    let waits: Vec<i64> = (0..bunch)
        .map(|at| 6000 + at * 2000 / bunch)
        .chain(std::iter::repeat_n(4000, late))
        .collect();
    time_to_spare(&waits, 0, PERIOD_US, refreshes, MARGIN_US)
}

#[test]
fn a_picture_may_come_too_late_once_a_hundred_refreshes() {
    // Two seconds at 90 Hz: one late picture is let go, not two or three.
    assert_eq!(spare_with(180, 1, 180), Some(6000));
    assert_eq!(spare_with(180, 2, 180), Some(4000));
    assert_eq!(spare_with(180, 3, 180), Some(4000));
    // Half as many pictures over as many refreshes: still one.
    assert_eq!(spare_with(90, 1, 180), Some(6000));
    // Two seconds at 144 Hz: two, not three.
    assert_eq!(spare_with(288, 2, 288), Some(6000));
    assert_eq!(spare_with(288, 3, 288), Some(4000));
}

#[test]
fn a_spread_too_wide_to_fit_in_a_refresh_does_not_move_it() {
    let (_, _, shifts) = settle(5000, PERIOD_US * 2, 2000);
    assert!(shifts.iter().all(|&shift| shift == 0), "{shifts:?}");
}

#[test]
fn a_drifting_clock_is_followed() {
    const NEED: i64 = 2000;
    const SPREAD: i64 = 4000;
    let mut now = Instant::now();
    let mut steering = Steering::new(now, Some(RATE_MHZ));
    let mut phase = NEED + SPREAD + 2000;
    let mut at = 0;
    let mut longest = Vec::new();
    for _ in 0..200 {
        // The PC's clock 50 parts in a million fast: pictures come sooner
        // each time.
        phase += 100;
        let waits = waits_at(phase, SPREAD, NEED);
        longest.push(waits.iter().copied().max().unwrap());
        at = show(&mut steering, &waits, at);
        now += EVERY;
        if let Some(steer) = steering.due(now) {
            phase -= i64::from(steer.shift_ns) / 1000;
        }
    }
    let settled = &longest[20..];
    assert!(
        settled
            .iter()
            .all(|&most| most <= NEED + SPREAD + 3 * MARGIN_US),
        "{settled:?}"
    );
}

#[test]
fn the_period_sent_is_the_one_the_display_keeps() {
    const KEPT_NS: i64 = 11_108_500;
    let mut now = Instant::now();
    let mut steering = Steering::new(now, Some(RATE_MHZ));
    let mut refreshes = 0;
    let mut sent = 0;
    for _ in 0..10 {
        for _ in 0..180 {
            steering.shown(5000, refreshes * KEPT_NS / 1000, PERIOD);
            refreshes += 1;
        }
        now += EVERY;
        sent = steering.due(now).unwrap().period_ns;
    }
    assert!((i64::from(sent) - KEPT_NS).abs() < 20, "{sent}");
}

#[test]
fn a_rate_fitting_the_refreshes_is_kept_in_step_and_another_is_not() {
    assert_eq!(refreshes_a_picture(90_050, 90_000), Some(1));
    assert_eq!(refreshes_a_picture(120_000, 60_000), Some(2));
    assert_eq!(refreshes_a_picture(90_000, 60_000), None);
    let start = Instant::now();
    let mut steering = Steering::new(start, Some(RATE_MHZ / 2));
    let mut at = 0;
    for _ in 0..90 {
        steering.shown(5000, at, PERIOD);
        at += PERIOD_US * 2;
    }
    let steer = steering.due(start + EVERY).unwrap();
    assert_eq!(steer.period_ns, PERIOD * 2);
    let mut free = Steering::new(start, None);
    for _ in 0..90 {
        free.shown(5000, 0, PERIOD);
    }
    assert_eq!(free.due(start + EVERY), None);
}

#[test]
fn a_steer_comes_back_as_it_went() {
    let steer = Steer {
        period_ns: PERIOD,
        shift_ns: -1500,
    };
    assert_eq!(Steer::read(&steer.datagram()), Some(steer));
    assert_eq!(Steer::read(&[0; 9]), None);
}

#[test]
fn a_single_two_refresh_hitch_does_not_inflate_need() {
    let start = Instant::now();
    let mut steering = Steering::new(start, Some(RATE_MHZ));
    let mut at = 0;
    for i in 0..90 {
        let wait = if i == 40 { PERIOD_US * 2 + 2000 } else { 5000 };
        steering.shown(wait, at, PERIOD);
        at += PERIOD_US;
    }
    assert!(steering.due(start + EVERY).is_some());
    assert_eq!(steering.need_us(), 0);
}

#[test]
fn initial_pull_in_steers_after_one_second_with_wider_margin() {
    let start = Instant::now();
    let mut steering = Steering::new(start, Some(RATE_MHZ));
    let mut at = 0;
    for _ in 0..FEWEST {
        steering.shown(6000, at, PERIOD);
        at += PERIOD_US;
    }
    let first = steering
        .due(start + Duration::from_secs(1))
        .expect("first pull-in steer runs after 1 second");
    assert!(first.shift_ns > 0, "expected positive shift, got {first:?}");
    // A 700 us wait sits inside the 750 us arrival margin and must not pull later.
    for _ in 0..FEWEST {
        steering.shown(700, at, PERIOD);
        at += PERIOD_US;
    }
    let tight = steering
        .due(start + Duration::from_secs(2))
        .expect("second pull-in steer runs after 2 seconds");
    assert!(
        tight.shift_ns <= 0,
        "700 us wait should not steer later past 750 us margin: {tight:?}"
    );
}

#[test]
fn steering_recomputes_refresh_divisor_on_live_panel_rate_change() {
    let mut now = Instant::now();
    let mut steering = Steering::new(now, Some(60_000));
    let p120 = 8_333_333_u32;
    let p60 = 16_666_667_u32;
    let p90 = 11_111_111_u32;
    let mut at = 0_i64;
    for _ in 0..60 {
        steering.shown(4000, at, p120);
        at += 16_667;
    }
    now += EVERY;
    let at_120 = steering.due(now).expect("60 fps on 120 Hz");
    assert!((i64::from(at_120.period_ns) - 16_666_666).abs() < 2_000);

    // Panel steps down seamlessly to 60 Hz: stream period stays 16.67 ms (1:1), not 33.33 ms.
    for _ in 0..60 {
        steering.shown(4000, at, p60);
        at += 16_667;
    }
    now += EVERY;
    let at_60 = steering.due(now).expect("60 fps on 60 Hz");
    assert!((i64::from(at_60.period_ns) - 16_666_667).abs() < 2_000);

    // Panel switches to 90 Hz (non-integer divisor for 60 fps): stops steering.
    for _ in 0..60 {
        steering.shown(4000, at, p90);
        at += 16_667;
    }
    now += EVERY;
    assert_eq!(steering.due(now), None);
}

#[test]
fn sub_percent_period_refinement_preserves_steering_samples() {
    let start = Instant::now();
    let mut steering = Steering::new(start, Some(120_000));
    let mut at = 0_i64;
    // Period refines by a few nanoseconds between flips as panel crystal calibrates.
    for i in 0..80_u32 {
        let refined = 8_333_038 + (i % 5);
        steering.shown(5000, at, refined);
        at += 8_333;
    }
    assert!(
        steering.due(start + Duration::from_secs(1)).is_some(),
        "sub-percent period refinements must not clear waits_us"
    );
}
