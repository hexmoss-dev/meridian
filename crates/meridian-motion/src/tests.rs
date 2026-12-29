use super::*;

fn later(start: Instant, seconds: f64) -> Instant {
    start + Duration::from_secs_f64(seconds)
}

#[test]
fn a_spring_never_passes_its_end_from_rest() {
    let start = Instant::now();
    let value = Animated::at(0.0).toward(100.0, Spring::SMOOTH, start);
    let mut last = 0.0;
    for step in 1..200 {
        let now = later(start, f64::from(step) * 0.005);
        let at = value.value(now);
        assert!(at >= last - 1e-9 && at <= 100.0, "{at} after {last}");
        last = at;
    }
    assert!((last - 100.0).abs() < f64::EPSILON, "{last}");
}

#[test]
fn let_go_fast_near_its_end_it_passes_it_unless_it_is_to_land_there() {
    let start = Instant::now();
    let furthest = |value: Animated| {
        (0..400)
            .map(|step| value.value(later(start, f64::from(step) * 0.005)))
            .fold(0.0, f64::max)
    };
    let thrown = Animated::let_go(0.8, 12.0, 1.0, Spring::SMOOTH, start);
    assert!(furthest(thrown) > 1.01, "{}", furthest(thrown));
    let landing = Animated::landing(0.8, 12.0, 1.0, Spring::SMOOTH, start);
    assert!(furthest(landing) <= 1.0, "{}", furthest(landing));
    assert!((landing.value(start) - 0.8).abs() < 1e-9);
    // Still on its way as fast as that allows, and the other way too.
    assert!(landing.velocity(start) > 3.0, "{}", landing.velocity(start));
    let back = Animated::landing(0.2, -12.0, 0.0, Spring::SMOOTH, start);
    let least = (0..400)
        .map(|step| back.value(later(start, f64::from(step) * 0.005)))
        .fold(1.0, f64::min);
    assert!(least >= 0.0 && back.velocity(start) < -3.0, "{least}");
    // Slower than that, it is let go as it is.
    let slow = Animated::landing(0.4, 3.0, 1.0, Spring::SMOOTH, start);
    assert!((slow.velocity(start) - 3.0).abs() < 1e-9);
}

#[test]
fn it_is_most_of_the_way_well_before_its_response_is_up() {
    let start = Instant::now();
    let value = Animated::at(0.0).toward(1.0, Spring::SMOOTH, start);
    let at = value.value(later(start, Spring::SMOOTH.response * 0.75));
    assert!(at > 0.94, "{at}");
    assert!(!value.done(later(start, Spring::SMOOTH.response)));
    assert!(value.done(later(start, Spring::SMOOTH.response * 2.0)));
}

#[test]
fn sent_elsewhere_half_way_it_keeps_its_place_and_its_speed() {
    let start = Instant::now();
    let value = Animated::at(0.0).toward(100.0, Spring::SMOOTH, start);
    let turn = later(start, 0.08);
    let (at, speed) = (value.value(turn), value.velocity(turn));
    assert!(speed > 100.0, "{speed}");
    let back = value.toward(0.0, Spring::SMOOTH, turn);
    assert!((back.value(turn) - at).abs() < 1e-9);
    assert!((back.velocity(turn) - speed).abs() < 1e-9);
    // Still going the way it was for a moment, before it turns.
    assert!(back.value(later(turn, 0.01)) > at);
    assert!(back.done(later(turn, 2.0)));
}

#[test]
fn let_go_faster_it_gets_near_sooner() {
    let start = Instant::now();
    let near = |velocity: f64| {
        let value = Animated::let_go(0.3, velocity, 1.0, Spring::SMOOTH, start);
        (1..400)
            .map(|step| f64::from(step) * 0.005)
            .find(|&after| value.value(later(start, after)) > 0.9)
            .unwrap()
    };
    assert!(near(4.0) < near(0.0), "{} then {}", near(4.0), near(0.0));
}

#[test]
fn speed_shortens_a_spring() {
    let start = Instant::now();
    let usual = Animated::at(0.0).toward(1.0, Spring::SMOOTH, start);
    let doubled = Animated::at(0.0).toward(1.0, Spring::SMOOTH.at_speed(2.0), start);
    let after = later(start, 0.1);
    assert!(doubled.value(after) > usual.value(after));
    assert!(
        (doubled.value(after) - usual.value(later(start, 0.2))).abs() < 1e-9,
        "twice as fast is as far in half the time"
    );
}

#[test]
fn it_is_near_its_end_before_it_is_done() {
    let start = Instant::now();
    let value = Animated::at(0.0).toward(1.0, Spring::QUICK, start);
    assert!(!value.near(later(start, 0.1), 0.01));
    let nearly = later(start, 0.22);
    assert!(value.near(nearly, 0.01) && !value.done(nearly));
    assert!((value.value(nearly) - 1.0).abs() < 0.01);
    // Thrown from its end, it has yet to go out and come back.
    let thrown = Animated::let_go(1.0, 10.0, 1.0, Spring::QUICK, start);
    assert!(!thrown.near(later(start, 0.001), 0.01));
    assert!(thrown.near(later(start, 0.3), 0.01));
}

#[test]
fn a_value_at_rest_sent_where_it_is_stays_done() {
    let start = Instant::now();
    let value = Animated::at(5.0).toward(5.0, Spring::QUICK, start);
    assert!(value.done(start));
    assert!((value.value(start) - 5.0).abs() < f64::EPSILON);
}

#[test]
fn spring_handles_nan_subnormal_and_huge_response_without_hanging_or_panicking() {
    let start = Instant::now();
    let (away, vel) = Spring::new(f64::NAN).after(1.0, 0.0, 0.1);
    assert!(away.is_finite() && vel.is_finite());

    let (away, vel) = Spring::SMOOTH.after(1.0, 0.0, f64::NAN);
    assert!(away.is_finite() && vel.is_finite());

    // Huge response must not panic on Instant overflow in ends().
    let huge = Animated::let_go(0.0, 0.0, 1.0, Spring::new(1e18), start);
    let _ = huge.ends();
    assert!(huge.value(start).is_finite());

    // Subnormal response where step == 0.0 must terminate immediately.
    let (tx, rx) = std::sync::mpsc::channel();
    let handle = std::thread::spawn(move || {
        let sub = Animated::let_go(0.0, 0.0, 1.0, Spring::new(f64::from_bits(1)), start);
        let _ = tx.send(sub.done(start));
    });
    let done = rx
        .recv_timeout(Duration::from_millis(200))
        .expect("subnormal spring settling must terminate");
    assert!(done);
    handle.join().expect("spring thread");
}

#[test]
fn motion_style_names_round_trip_and_default_to_depth_peel() {
    assert_eq!(MotionStyle::default(), MotionStyle::DepthPeel);
    for style in MotionStyle::ALL {
        assert_eq!(MotionStyle::named(style.name()), Some(style));
    }
    assert_eq!(MotionStyle::named("unknown"), None);
}

#[test]
fn preset_springs_match_damping_character_and_preserve_velocity_handoff() {
    let start = Instant::now();

    // Depth Peel stays critically damped with zero overshoot from rest.
    let peel = Spring::SMOOTH.for_style(MotionStyle::DepthPeel);
    assert!((peel.response - 0.41).abs() < 1e-6);
    assert!((peel.damping - 1.0).abs() < 1e-6);
    let peel_anim = Animated::at(0.0).toward(1.0, peel, start);
    for step in 0..240 {
        let v = peel_anim.value(later(start, f64::from(step) * 0.005));
        assert!(v <= 1.0 + 1e-9, "DepthPeel overshot: {v}");
    }

    // Magnetic Fan uses lightly underdamped springs with gentle overshoot and clean settle.
    let fan = Spring::SMOOTH.for_style(MotionStyle::MagneticFan);
    assert!((fan.response - 0.36).abs() < 1e-6);
    assert!((fan.damping - 0.76).abs() < 1e-6);
    let fan_anim = Animated::at(0.0).toward(1.0, fan, start);
    let fan_peak = (0..240)
        .map(|step| fan_anim.value(later(start, f64::from(step) * 0.005)))
        .fold(0.0, f64::max);
    assert!(fan_peak > 1.01 && fan_peak < 1.06, "fan peak {fan_peak}");
    assert!(fan_anim.done(later(start, 2.0)));
    assert!((fan_anim.value(later(start, 2.0)) - 1.0).abs() < 1e-9);

    // Mid-flight reversal on an underdamped spring preserves position and velocity.
    let turn = later(start, 0.08);
    let (at, vel) = (fan_anim.value(turn), fan_anim.velocity(turn));
    let reversed = fan_anim.toward(0.0, fan, turn);
    assert!((reversed.value(turn) - at).abs() < 1e-9);
    assert!((reversed.velocity(turn) - vel).abs() < 1e-9);

    // Stack Lift is faster and near-critically-damped.
    let lift = Spring::SMOOTH.for_style(MotionStyle::StackLift);
    assert!((lift.response - 0.35).abs() < 1e-6);
    assert!((lift.damping - 0.94).abs() < 1e-6);
    let lift_anim = Animated::at(0.0).toward(1.0, lift, start);
    let lift_peak = (0..240)
        .map(|step| lift_anim.value(later(start, f64::from(step) * 0.005)))
        .fold(0.0, f64::max);
    assert!((1.0..1.01).contains(&lift_peak), "lift peak {lift_peak}");

    // Critically damped copy eliminates overshoot for reduced motion / opacity / 1:1 resize.
    let calm = fan.critically_damped();
    assert!((calm.damping - 1.0).abs() < 1e-9);
    let calm_anim = Animated::at(0.0).toward(1.0, calm, start);
    for step in 0..240 {
        let v = calm_anim.value(later(start, f64::from(step) * 0.005));
        assert!(v <= 1.0 + 1e-9, "critically damped overshot: {v}");
    }
}

#[test]
fn delayed_animated_holds_initial_value_until_start_and_then_settles() {
    let now = Instant::now();
    let delayed_start = later(now, 0.08);
    let anim = Animated::let_go(0.0, 0.0, 1.0, Spring::SMOOTH, delayed_start);
    assert!(!anim.done(now));
    assert!((anim.value(now) - 0.0).abs() < 1e-9);
    assert!((anim.velocity(now) - 0.0).abs() < 1e-9);
    let mid_delay = later(now, 0.04);
    assert!(!anim.done(mid_delay));
    assert!((anim.value(mid_delay) - 0.0).abs() < 1e-9);
    let after_start = later(delayed_start, 0.10);
    assert!(anim.value(after_start) > 0.2 && anim.value(after_start) < 1.0);
    let settled = later(delayed_start, 2.0);
    assert!(anim.done(settled));
    assert!((anim.value(settled) - 1.0).abs() < 1e-9);
}
