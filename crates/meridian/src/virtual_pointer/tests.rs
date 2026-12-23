use super::*;

#[test]
fn empty_and_degenerate_bounds_clamp_without_panicking() {
    let empty = Rectangle::default();
    assert_eq!(
        clamp_to_bounds(empty, (15.0, -4.0).into()),
        (0.0, 0.0).into()
    );

    let zero_width = Rectangle::new((10.0, 20.0).into(), (0.0, 100.0).into());
    assert_eq!(
        clamp_to_bounds(zero_width, (50.0, 200.0).into()),
        (10.0, 119.0).into()
    );

    let unit = Rectangle::new((-5.0, 3.0).into(), (1.0, 1.0).into());
    assert_eq!(
        clamp_to_bounds(unit, (100.0, -100.0).into()),
        (-5.0, 3.0).into()
    );

    let normal = Rectangle::new((-1920.0, 0.0).into(), (3840.0, 1080.0).into());
    assert_eq!(
        clamp_to_bounds(normal, (5000.0, -10.0).into()),
        (1919.0, 0.0).into()
    );
}
