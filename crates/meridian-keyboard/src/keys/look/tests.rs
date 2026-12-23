use super::*;

#[test]
fn toolbar_control_radius_stays_below_circular_half_height() {
    const {
        assert!(TOOL_RADIUS < TOOL_HEIGHT / 2.0 - 0.01);
    }
}
