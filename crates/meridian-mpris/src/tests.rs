use super::*;

#[test]
fn rate_distinguishes_absent_default_from_explicit_zero() {
    let default_playing = Playing::default();
    assert_eq!(default_playing.rate_millis, None);
    assert!((default_playing.rate() - 1.0).abs() < 1e-6);

    let buffering = Playing {
        rate_millis: Some(0),
        ..Playing::default()
    };
    assert_eq!(buffering.rate(), 0.0);

    let fast = Playing {
        rate_millis: Some(1500),
        ..Playing::default()
    };
    assert!((fast.rate() - 1.5).abs() < 1e-6);
}

#[test]
fn rate_millis_from_properties_preserves_zero_and_defaults_absent_or_non_finite() {
    let mut props = Properties::new();
    assert_eq!(rate_millis_from_properties(&props), None);

    props.insert(
        "Rate".to_owned(),
        Variant::from(0.0f64).try_into().expect("variant"),
    );
    assert_eq!(rate_millis_from_properties(&props), Some(0));

    props.insert(
        "Rate".to_owned(),
        Variant::from(-1.0f64).try_into().expect("variant"),
    );
    assert_eq!(rate_millis_from_properties(&props), Some(0));

    props.insert(
        "Rate".to_owned(),
        Variant::from(f64::NAN).try_into().expect("variant"),
    );
    assert_eq!(rate_millis_from_properties(&props), None);

    props.insert(
        "Rate".to_owned(),
        Variant::from(1.25f64).try_into().expect("variant"),
    );
    assert_eq!(rate_millis_from_properties(&props), Some(1250));
}
