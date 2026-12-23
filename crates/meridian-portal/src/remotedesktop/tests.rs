use super::finite_pair;

#[test]
fn finite_pair_rejects_nan_and_infinity() {
    assert!(finite_pair(f64::NAN, 0.0).is_err());
    assert!(finite_pair(0.0, f64::INFINITY).is_err());
    assert!(finite_pair(f64::NEG_INFINITY, 1.0).is_err());
    assert_eq!(finite_pair(12.5, -3.25), Ok((12.5, -3.25)));
}
