use super::desktop_bounds;

#[test]
fn desktop_bounds_clamps_zero_size_and_overflowing_outputs() {
    assert_eq!(desktop_bounds(&[(10, 20, 0, 0)]), (10, 20, (1, 1)));
    assert_eq!(
        desktop_bounds(&[(i32::MAX - 5, 0, 100, 1080)]),
        (i32::MAX - 5, 0, (5, 1080))
    );
    assert_eq!(
        desktop_bounds(&[(-1920, 0, 1920, 1080), (0, 100, 1280, 720)]),
        (-1920, 0, (3200, 1080))
    );
}
