use super::*;
use crate::geometry::Rectangle;

#[test]
fn a_blur_region_with_many_rectangles_is_bounded_and_drops_negative_ones() {
    let mut rects: Vec<_> = (0..64)
        .map(|row| Rectangle::new((-10, row * 2).into(), (5, 1).into()))
        .collect();
    rects.extend((0..128).map(|at| {
        let x = (at % 16) * 2;
        let y = (at / 16) * 2;
        Rectangle::new((x, y).into(), (1, 1).into())
    }));
    let stored = bounded(RegionAttributes::from_rects(rects));
    assert_eq!(stored.rect_count(), MAX_BLUR_SHAPES);
    assert!(
        stored
            .rects()
            .all(|rect| rect.loc.x >= 0 && rect.loc.y >= 0)
    );

    let small = RegionAttributes::from_rects([
        Rectangle::new((-10, 0).into(), (50, 20).into()),
        Rectangle::new((0, 30).into(), (40, 20).into()),
    ]);
    assert_eq!(bounded(small.clone()), small);
}
