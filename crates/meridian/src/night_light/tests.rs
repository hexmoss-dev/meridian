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
