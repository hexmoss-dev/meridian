use serde_json::json;

use super::SliderSpec;

#[test]
fn slider_spec_drops_inverted_empty_negative_step_or_non_finite_ranges() {
    for invalid in [
        json!({"type": "slider", "id": "x", "min": 2}),
        json!({"type": "slider", "id": "x", "min": 1, "max": 1}),
        json!({"type": "slider", "id": "x", "min": 0, "max": 1, "step": -0.1}),
        json!({"type": "slider", "id": "x", "min": -1e308, "max": 1e308}),
    ] {
        assert!(
            SliderSpec::parse(&invalid, None).is_none(),
            "should drop {invalid}"
        );
    }
    let valid = json!({"type": "slider", "id": "x", "min": 0, "max": 1});
    assert!(SliderSpec::parse(&valid, Some(f64::NAN)).is_none());
    assert!(SliderSpec::parse(&valid, Some(f64::INFINITY)).is_none());
}

#[test]
fn slider_spec_quantizes_and_clamps_valid_ranges() {
    let part = json!({
        "type": "slider",
        "id": "vol",
        "min": 10.0,
        "max": 20.0,
        "step": 2.5,
        "value": 15.0
    });
    let spec = SliderSpec::parse(&part, None).expect("valid slider");
    assert!((spec.share - 0.5).abs() < 1e-6);
    assert!((spec.value_at(0.3) - 12.5).abs() < 1e-6);
    assert!((spec.value_at(1.5) - 20.0).abs() < 1e-6);
    assert!((spec.value_at(f32::NAN) - 10.0).abs() < 1e-6);

    let continuous = json!({"type": "slider", "id": "c", "step": 0.0, "value": 5.0});
    let spec = SliderSpec::parse(&continuous, None).expect("continuous slider");
    assert!((spec.share - 1.0).abs() < 1e-6);
    assert!((spec.value_at(0.25) - 0.25).abs() < 1e-6);
}
