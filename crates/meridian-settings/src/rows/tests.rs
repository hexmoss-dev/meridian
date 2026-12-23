use super::*;

#[test]
fn seconds_read_in_the_largest_whole_unit() {
    assert_eq!(describe_seconds(420), "7 minutes");
    assert_eq!(describe_seconds(3600), "1 hour");
    assert_eq!(describe_seconds(45), "45 seconds");
}

#[test]
fn twelve_hour_conversion_round_trips_every_hour() {
    for hour in 0..24 {
        let shown = twelve_hour(hour);
        assert!((1..=12).contains(&shown), "hour {hour} -> {shown}");
        assert_eq!(hour_from_twelve(shown, hour >= 12), hour);
    }
    assert_eq!(
        format_time_with(21 * 60 + 5, meridian_time::Clock::TwentyFourHour),
        "21:05"
    );
    let twelve = format_time_with(21 * 60 + 5, meridian_time::Clock::TwelveHour);
    assert!(twelve.contains("9:05") && twelve.contains("PM"), "{twelve}");
}
