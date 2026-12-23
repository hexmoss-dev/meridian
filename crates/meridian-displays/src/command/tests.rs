use super::*;

#[test]
fn parse_settings_rejects_non_finite_and_non_positive_scale() {
    let names = vec!["DP-1".to_owned()];
    for bad in ["inf", "-inf", "NaN", "0", "-1.5"] {
        let words = vec!["DP-1".to_owned(), "scale".to_owned(), bad.to_owned()];
        assert!(
            parse_settings(&words, &names).is_err(),
            "scale {bad} must fail"
        );
    }
    let words = vec!["DP-1".to_owned(), "scale".to_owned(), "1.5".to_owned()];
    let parsed = parse_settings(&words, &names).expect("valid scale parses");
    assert_eq!(parsed[0].scale, Some(1.5));
}

#[test]
fn set_mode_rejects_invalid_and_out_of_range_refresh_rates() {
    let mut setup = Setup::of(&Head::default());
    for bad in [
        "1280x720@NaN",
        "1280x720@inf",
        "1280x720@-inf",
        "1280x720@-60",
        "1280x720@0",
        "1280x720@0.0001",
        "1280x720@1e12",
        "1280x720@1e308",
    ] {
        assert!(!set_mode(&mut setup, bad), "mode {bad} must be rejected");
    }
    assert!(set_mode(&mut setup, "1280x720@60"));
    assert_eq!(
        (setup.width, setup.height, setup.refresh),
        (1280, 720, 60_000)
    );
}
