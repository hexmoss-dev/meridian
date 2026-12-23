use super::*;

#[test]
fn lightness_and_level_turn_into_each_other() {
    for level in [0.001, 0.05, 0.2, 0.5, 1.0] {
        assert!((super::level(lightness(level)) - level).abs() < 1e-9);
    }
}

#[test]
fn brighter_light_calls_for_a_brighter_display() {
    let dark = called_for((1.0f64 + 0.0).log10());
    let room = called_for((1.0f64 + 300.0).log10());
    let day = called_for((1.0f64 + 20_000.0).log10());
    assert!(dark < room && room < day);
    assert!((day - 1.0).abs() < f64::EPSILON);
}

fn easing_at(lux: f64, now: Instant) -> Easing {
    let mut easing = Easing::default();
    easing.read(lux, now);
    easing
}

#[test]
fn the_first_light_is_shown_at_once() {
    let now = Instant::now();
    let mut easing = easing_at(300.0, now);
    let level = easing.step(now).expect("a level");
    let called = called_for(301.0f64.log10());
    assert!((lightness(level) - called).abs() < 1e-9);
    assert!(!easing.easing());
}

#[test]
fn light_a_little_brighter_is_not_followed() {
    let now = Instant::now();
    let mut easing = easing_at(300.0, now);
    easing.step(now);
    easing.read(330.0, now);
    let later = now + Duration::from_secs(10);
    easing.step(later);
    assert!(!easing.easing());
    assert_eq!(easing.step(later + EASE_STEP), None);
}

#[test]
fn the_backlight_eases_toward_much_brighter_light() {
    let now = Instant::now();
    let mut easing = easing_at(10.0, now);
    easing.step(now);
    let mut shown = easing.shown.expect("shown");
    easing.read(10_000.0, now);
    let most = EASE_RATE * EASE_STEP.as_secs_f64() + 1e-9;
    let mut at = now;
    while easing.easing() {
        at += EASE_STEP;
        if let Some(level) = easing.step(at) {
            let now_shown = lightness(level);
            assert!(now_shown > shown && now_shown - shown <= most);
            shown = now_shown;
        }
    }
    assert!((shown - 1.0).abs() <= SETTLED, "full, at {shown}");
}

#[test]
fn a_brightness_set_by_hand_moves_the_curve() {
    let now = Instant::now();
    let mut easing = easing_at(100.0, now);
    easing.step(now).expect("a level");
    easing.set_by_hand(0.9, now);
    assert!(easing.offset > 0.0);
    assert!(!easing.easing(), "it stays where it was set");
    // The same light again calls for where it was set.
    easing.lost();
    easing.read(100.0, now);
    let target = easing.target().expect("a target");
    assert!((level(target) - 0.9).abs() < 1e-9);
}

fn run(easing: &mut Easing, from: Instant, tenths: u32, lux_at: impl Fn(u32) -> f64) -> Vec<f64> {
    let mut last = None;
    let mut asked = Vec::new();
    for tenth in 0..tenths {
        let at = from + Duration::from_millis(u64::from(tenth) * 100);
        let lux = lux_at(tenth);
        if last != Some(lux) {
            easing.read(lux, at);
            last = Some(lux);
        }
        asked.extend(easing.step(at));
    }
    asked
}

fn pulsing(tenth: u32) -> f64 {
    if matches!(tenth % 47, 5 | 6 | 30..=39) || tenth % 31 == 13 {
        47.0
    } else {
        14.0
    }
}

#[test]
fn short_pulses_of_light_are_not_followed() {
    let now = Instant::now();
    let mut easing = easing_at(14.0, now);
    easing.step(now).expect("a level");
    let taken = easing.read;
    let asked = run(&mut easing, now, 600, pulsing);
    assert!(asked.is_empty(), "{asked:?}");
    assert!((easing.read - taken).abs() < f64::EPSILON);
}

#[test]
fn a_quiet_spell_outweighs_a_pulse_however_few_the_readings() {
    let now = Instant::now();
    let mut easing = easing_at(14.0, now);
    easing.step(now);
    let later = now + Duration::from_mins(10);
    easing.read(47.0, later);
    assert_eq!(easing.step(later), None);
    easing.read(14.0, later + Duration::from_millis(500));
    assert_eq!(easing.step(later + Duration::from_millis(500)), None);
}

#[test]
fn a_lasting_change_of_light_is_followed_with_no_more_readings() {
    let now = Instant::now();
    let mut easing = easing_at(14.0, now);
    easing.step(now);
    easing.read(5_000.0, now);
    assert!(easing.easing(), "watching the reading");
    let before = now + BRIGHTER_AFTER.saturating_sub(WATCH_STEP);
    assert_eq!(easing.step(before), None);
    let mut at = before;
    let mut asked = 0;
    for _ in 0..200 {
        at += EASE_STEP;
        asked += usize::from(easing.step(at).is_some());
    }
    assert!(asked > 0);
    assert!(!easing.easing());
    assert!((easing.shown.expect("shown") - called_for(5_001f64.log10())).abs() <= 0.01);
}

#[test]
fn darker_light_is_followed_later_than_brighter() {
    let now = Instant::now();
    let mut easing = easing_at(1000.0, now);
    easing.step(now);
    easing.read(10.0, now);
    assert_eq!(easing.step(now + BRIGHTER_AFTER), None);
    assert_eq!(
        easing.step(now + DARKER_AFTER.saturating_sub(WATCH_STEP)),
        None
    );
    let darker = now + DARKER_AFTER;
    let level = (0..20)
        .find_map(|step| easing.step(darker + EASE_STEP * step))
        .expect("a level");
    assert!(lightness(level) < called_for(1001f64.log10()));
}

#[test]
fn a_level_set_by_hand_in_a_pulse_holds_once_it_ends() {
    let now = Instant::now();
    let mut easing = easing_at(14.0, now);
    easing.step(now);
    let pulse = now + Duration::from_mins(1);
    easing.read(47.0, pulse);
    easing.set_by_hand(0.6, pulse);
    let wanted = lightness(0.6) - called_for(15f64.log10());
    assert!((easing.offset - wanted).abs() < 1e-9, "{}", easing.offset);
    let asked = run(
        &mut easing,
        pulse,
        300,
        |tenth| {
            if tenth < 5 { 47.0 } else { 14.0 }
        },
    );
    assert!(asked.is_empty(), "{asked:?}");
}

#[test]
fn a_level_set_by_hand_holds_as_the_light_settles() {
    let now = Instant::now();
    let mut easing = easing_at(10.0, now);
    easing.step(now);
    easing.read(1000.0, now);
    let moved = now + DARKER_AFTER;
    easing.step(moved);
    easing.set_by_hand(0.7, moved);
    assert!(!easing.easing(), "it stays where it was set");
    assert_eq!(easing.step(moved + Duration::from_secs(30)), None);
}

#[test]
fn a_change_followed_leaves_the_offset_alone() {
    let now = Instant::now();
    let mut easing = easing_at(14.0, now);
    easing.step(now);
    easing.set_by_hand(0.6, now);
    easing.moved_offset = None;
    let offset = easing.offset;
    let asked = run(&mut easing, now, 300, |_| 5_000.0);
    assert_ne!(asked, [] as [f64; 0]);
    assert!((easing.offset - offset).abs() < f64::EPSILON);
    assert_eq!(easing.moved_offset, None);
}

#[test]
fn a_level_set_by_hand_before_the_first_reading_is_held_from_it() {
    let now = Instant::now();
    let mut easing = Easing::default();
    easing.set_by_hand(0.6, now);
    assert_eq!(easing.moved_offset, None);
    easing.read(14.0, now);
    assert_eq!(easing.step(now), None, "it stays where it was set");
    let wanted = lightness(0.6) - called_for(15f64.log10());
    assert!((easing.moved_offset.expect("an offset") - wanted).abs() < 1e-9);
}

#[test]
fn a_level_set_by_hand_with_the_sensor_let_go_is_held_once_claimed() {
    let now = Instant::now();
    let mut easing = easing_at(14.0, now);
    easing.step(now);
    easing.lost();
    easing.set_by_hand(0.6, now);
    easing.read(100.0, now);
    assert_eq!(easing.step(now), None);
    let target = easing.target().expect("a target");
    assert!((level(target) - 0.6).abs() < 1e-9);
}

#[test]
fn no_light_first_read_waits_for_a_real_reading() {
    let now = Instant::now();
    let mut easing = easing_at(0.0, now);
    assert_eq!(easing.step(now), None);
    assert!(easing.easing(), "still waiting");
    easing.read(4.0, now + Duration::from_millis(400));
    let level = easing
        .step(now + Duration::from_millis(400))
        .expect("a level");
    assert!((lightness(level) - called_for(5.0f64.log10())).abs() < 1e-9);
    assert_eq!(easing.step(now + FIRST_DARK_WAIT), None, "not darkness");
}

#[test]
fn no_light_is_believed_once_nothing_else_is_read() {
    let now = Instant::now();
    let mut easing = easing_at(0.0, now);
    assert_eq!(easing.step(now + FIRST_DARK_WAIT / 2), None);
    let level = easing.step(now + FIRST_DARK_WAIT).expect("a level");
    assert!((lightness(level) - called_for(0.0)).abs() < 1e-9);
    assert!(!easing.easing());
}

#[test]
fn no_level_goes_below_the_lowest() {
    let now = Instant::now();
    let mut easing = easing_at(0.0, now);
    easing.lowest = 0.2;
    assert_eq!(easing.step(now + FIRST_DARK_WAIT), Some(0.2));
}
