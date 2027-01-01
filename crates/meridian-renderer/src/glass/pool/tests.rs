use super::*;

#[test]
fn srgb_to_light_handles_transparent_and_premultiplied_colors() {
    assert_eq!(srgb_to_light([0.0, 0.0, 0.0, 0.0]), [0.0, 0.0, 0.0, 0.0]);
    let white = srgb_to_light([1.0, 1.0, 1.0, 1.0]);
    assert!((white[0] - 1.0).abs() < 1e-6);
    assert!((white[3] - 1.0).abs() < 1e-6);

    let half_gray = srgb_to_light([0.25, 0.25, 0.25, 0.5]);
    let expected = 0.5_f32.powf(2.2) * 0.5;
    assert!((half_gray[0] - expected).abs() < 1e-6);
    assert!((half_gray[3] - 0.5).abs() < 1e-6);
}

#[test]
fn moved_axis_locks_to_grid_and_rejects_oversized_spans() {
    assert_eq!(moved_axis(100, 40, 80, 0, 400, 16), Some(80));
    assert_eq!(moved_axis(0, 40, 500, 0, 400, 16), None);
    assert_eq!(moved_axis(100, 80, 40, 0, 400, 16), None);
    // When wanted + unit exceeds room, falls back to exact ideal inside bounds.
    assert_eq!(moved_axis(2, 10, 26, 0, 30, 16), Some(0));
}

#[test]
fn moved_over_stays_aligned_across_travel_and_rejects_too_small_size() {
    let whole = Rectangle::from_size((800, 600).into());
    let size = Size::from((160, 128));
    for step in 0..20 {
        let needed = Rectangle::new((40 + step * 17, 60 + step * 9).into(), (100, 80).into());
        let placed = moved_over(size, needed, whole, (3, 1.0)).expect("aligned placement");
        assert!(placed.contains_rect(needed));
        assert!(whole.contains_rect(placed));
        assert_eq!(placed.loc.x % 8, 0);
        assert_eq!(placed.loc.y % 8, 0);
    }
    let too_wide = Rectangle::new((10, 10).into(), (200, 80).into());
    assert_eq!(moved_over(size, too_wide, whole, (3, 1.0)), None);
}
