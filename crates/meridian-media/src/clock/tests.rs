use super::*;

#[test]
fn position_scales_wall_time_by_the_rate_and_keeps_it_across_changes() {
    let start = Instant::now();
    let at = |millis| start + Duration::from_millis(millis);
    let mut clock = PlaybackClock::new(Duration::from_secs(10));
    assert_eq!(clock.position(at(500)), Duration::from_secs(10));

    clock.play(start);
    clock.set_rate(1.5, start);
    assert_eq!(clock.position(at(2000)), Duration::from_secs(13));

    clock.set_rate(0.5, at(2000));
    assert_eq!(clock.position(at(2000)), Duration::from_secs(13));
    assert_eq!(clock.position(at(4000)), Duration::from_secs(14));

    clock.pause(at(4000));
    assert!(!clock.is_playing());
    assert_eq!(clock.position(at(9000)), Duration::from_secs(14));

    clock.seek(Duration::from_secs(1), at(9000));
    clock.play(at(9000));
    assert_eq!(clock.position(at(11_000)), Duration::from_secs(2));
    assert_eq!(clock.position(at(8000)), Duration::from_secs(1));
}

#[test]
fn rates_are_clamped_to_the_offered_range() {
    let mut clock = PlaybackClock::new(Duration::ZERO);
    let now = Instant::now();
    clock.set_rate(8.0, now);
    assert!((clock.rate() - 2.0).abs() < f32::EPSILON);
    clock.set_rate(0.1, now);
    assert!((clock.rate() - 0.5).abs() < f32::EPSILON);
    clock.set_rate(f32::NAN, now);
    assert!((clock.rate() - 1.0).abs() < f32::EPSILON);
}
