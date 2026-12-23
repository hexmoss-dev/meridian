use super::LIST_RADIUS;

#[test]
fn list_radius_stays_below_compact_single_row_squircle_cap() {
    const {
        let compact_row = meridian_toolkit::Density::Compact.metrics().row_height;
        assert!(LIST_RADIUS < compact_row / (2.0 * meridian_toolkit::style::CONTINUOUS));
    }
}
