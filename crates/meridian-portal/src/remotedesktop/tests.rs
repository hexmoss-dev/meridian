use meridian_loop::bus::error;

use super::{finite_pair, stream_mapping};
use crate::session::Started;

#[test]
fn finite_pair_rejects_nan_and_infinity() {
    assert!(finite_pair(f64::NAN, 0.0).is_err());
    assert!(finite_pair(0.0, f64::INFINITY).is_err());
    assert!(finite_pair(f64::NEG_INFINITY, 1.0).is_err());
    assert!(finite_pair(1e300, 0.0).is_err());
    assert!(finite_pair(0.0, -1e300).is_err());
    assert_eq!(finite_pair(12.5, -3.25), Ok((12.5, -3.25)));
}

#[test]
fn stream_mapping_rejects_unknown_node_with_invalid_args() {
    let started = Started::new(Vec::new());
    let (kind, _) = stream_mapping(&started, 99_999).expect_err("unknown stream must fail");
    assert_eq!(kind, error::INVALID_ARGS);
}
