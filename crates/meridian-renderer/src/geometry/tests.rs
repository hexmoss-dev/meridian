use super::*;

type Rect = Rectangle<i32, Logical>;

fn rect(x: i32, y: i32, w: i32, h: i32) -> Rect {
    Rectangle::new(Point::new(x, y), Size::new(w, h))
}

fn pixels(rects: &[Rect]) -> Vec<(i32, i32)> {
    let mut pixels: Vec<_> = rects
        .iter()
        .flat_map(|rect| {
            let end = rect.end();
            (rect.loc.y..end.y).flat_map(move |y| (rect.loc.x..end.x).map(move |x| (x, y)))
        })
        .collect();
    pixels.sort_unstable();
    pixels
}

#[test]
fn integer_arithmetic_saturates_and_sizes_stay_whole() {
    let edge = Point::<i32, Logical>::new(i32::MAX, i32::MIN);
    assert_eq!(edge + Point::new(1, 0), edge);
    assert_eq!(edge - Point::new(0, 1), edge);
    assert_eq!(edge + Size::new(1, 0), edge);
    assert_eq!(
        Size::<i32, Logical>::new(3, 3) - Size::new(5, 1),
        Size::new(0, 2)
    );
    assert_eq!(
        Size::<i32, Logical>::new(i32::MAX, 1) + Size::new(1, 1),
        Size::new(i32::MAX, 2)
    );
    assert_eq!(
        Point::<i32, Logical>::new(5, 5) - Size::new(2, 3),
        Point::new(3, 2)
    );
    let mut point = Point::<i32, Logical>::new(1, 1);
    point += Point::new(2, 2);
    point -= Point::new(1, 0);
    assert_eq!(point, Point::new(2, 3));
}

#[test]
#[should_panic = "a negative size"]
fn a_negative_size_is_a_bug() {
    let _ = Size::<i32, Logical>::new(-1, 0);
}

#[test]
fn fractions_become_whole_pixels() {
    let point = Point::<f64, Logical>::new(2.5, -2.5);
    assert_eq!(point.to_i32_round(), Point::new(3, -3));
    assert_eq!(point.to_i32_floor(), Point::new(2, -3));
    assert_eq!(point.to_i32_ceil(), Point::new(3, -2));
    assert_eq!(
        Point::<f64, Logical>::new(1e20, f64::NAN).to_i32_round(),
        Point::new(i32::MAX, 0)
    );
    let size = Size::<f64, Logical>::new(1.5, 2.4);
    assert_eq!(size.to_i32_round(), Size::new(2, 2));
    assert_eq!(size.to_i32_floor(), Size::new(1, 2));
    assert_eq!(size.to_i32_ceil(), Size::new(2, 3));
    let fraction = Rectangle::<f64, Logical>::new(Point::new(0.2, 0.6), Size::new(1.0, 1.0));
    assert_eq!(fraction.to_i32_up(), rect(0, 0, 2, 2));
    assert_eq!(fraction.to_i32_round(), rect(0, 1, 1, 1));
}

#[test]
fn scales_take_coordinates_between_spaces() {
    let logical = rect(1, 2, 3, 4);
    let physical = logical.to_physical(2);
    assert_eq!(
        (
            physical.loc.x,
            physical.loc.y,
            physical.size.w,
            physical.size.h
        ),
        (2, 4, 6, 8)
    );
    assert_eq!(physical.to_logical(2), logical);
    let precise = logical.to_physical_precise_round(1.5);
    assert_eq!(
        (precise.loc.x, precise.loc.y, precise.size.w, precise.size.h),
        (2, 3, 5, 6)
    );
    assert_eq!(
        logical.loc.to_physical_precise_round(1.25),
        Point::new(1, 3)
    );
    assert_eq!(
        logical.size.to_physical_precise_round(1.25),
        Size::new(4, 5)
    );
    assert_eq!(logical.upscale((2, 3)).downscale((2, 3)), logical);
    assert_eq!(Size::<i32, Logical>::new(4, 6) * 2, Size::new(8, 12));
    assert_eq!(Size::<i32, Logical>::new(4, 6) / 2, Size::new(2, 3));
    let ratio = Size::<f64, Physical>::new(4.0, 6.0) / Size::<f64, Logical>::new(2.0, 2.0);
    assert_eq!(ratio, Scale { x: 2.0, y: 3.0 });
    assert_eq!(Scale::from(2.0) * (1.5, 2.0), Scale { x: 3.0, y: 4.0 });
    assert_eq!(Scale::from(2).to_f64(), Scale::from(2.0));
    assert_eq!(
        Size::<i32, Logical>::new(5, 50).clamp((10, 10), (20, 20)),
        Size::new(10, 20)
    );
}

#[test]
fn rectangles_cover_their_inside_but_not_their_far_edges() {
    let window = rect(10, 10, 20, 10);
    assert!(window.contains((10, 10)) && window.contains((29, 19)));
    assert!(!window.contains((30, 10)) && !window.contains((10, 20)));
    assert!(window.contains_rect(window) && window.contains_rect(rect(15, 12, 5, 8)));
    assert!(!window.contains_rect(rect(15, 12, 5, 9)));
    assert!(window.overlaps(rect(29, 19, 5, 5)));
    assert!(!window.overlaps(rect(30, 10, 5, 5)) && !window.overlaps(rect(0, 20, 50, 5)));
    assert!(!window.overlaps(rect(0, 10, 10, 5)) && !window.overlaps(rect(10, 0, 5, 10)));
    assert_eq!(
        window.intersection(rect(25, 0, 10, 15)),
        Some(rect(25, 10, 5, 5))
    );
    assert_eq!(window.intersection(rect(30, 10, 5, 5)), None);
    assert_eq!(window.merge(rect(0, 25, 5, 5)), rect(0, 10, 30, 20));
    assert_eq!(
        Rectangle::from_extremities((1, 2), (4, 6)),
        rect(1, 2, 3, 4)
    );
    assert_eq!(Rect::zero(), rect(0, 0, 0, 0));
    assert!(Rect::zero().is_empty() && rect(0, 0, 3, 0).is_empty() && !window.is_empty());
    assert_eq!(Rect::from_size(Size::new(3, 4)), rect(0, 0, 3, 4));
}

#[test]
fn what_is_left_after_subtracting_is_exact_and_without_overlap() {
    let base = rect(2, 2, 6, 5);
    let cuts = [
        rect(0, 0, 1, 1),
        rect(3, 3, 2, 2),
        rect(0, 0, 20, 20),
        rect(2, 2, 6, 5),
        rect(5, 0, 2, 20),
        rect(0, 4, 20, 1),
        rect(7, 6, 5, 5),
        rect(0, 0, 3, 3),
        rect(8, 2, 3, 3),
    ];
    for cut in cuts {
        let left = Rect::subtract_rects_many([base], [cut]);
        let mut expected = pixels(&[base]);
        expected.retain(|&(x, y)| !cut.contains((x, y)));
        assert_eq!(pixels(&left), expected, "{base:?} less {cut:?}");
        assert!(left.iter().all(|piece| !piece.is_empty()));
    }
    let left = Rect::subtract_rects_many([base, rect(20, 20, 2, 2)], [cuts[1], rect(0, 0, 22, 22)]);
    assert_eq!(left, []);
    let left = Rect::subtract_rects_many([base], [rect(3, 3, 2, 2), rect(5, 0, 2, 20)]);
    let mut expected = pixels(&[base]);
    expected.retain(|&(x, y)| !rect(3, 3, 2, 2).contains((x, y)) && !(5..7).contains(&x));
    assert_eq!(pixels(&left), expected);
}

#[test]
fn a_frame_comes_off_a_rectangle_down_to_nothing() {
    let frame = FrameExtents::new(4, 6, 3, 7);
    assert_eq!(rect(10, 10, 100, 50) - frame, rect(14, 13, 90, 40));
    assert_eq!(rect(10, 10, 8, 8) - frame, rect(14, 13, 0, 0));
    assert_eq!(
        FrameExtents::<i32, Logical>::default(),
        FrameExtents::new(0, 0, 0, 0)
    );
}

#[test]
fn a_flipped_transform_turns_then_flips() {
    let area = Size::<i32, Logical>::new(4, 3);
    let quarter = |point| Transform::_90.transform_point_in(point, &area);
    // The top left corner goes to the top right.
    assert_eq!(quarter(Point::new(0, 0)), Point::new(3, 0));
    let turns = [
        Transform::Normal,
        Transform::_90,
        Transform::_180,
        Transform::_270,
    ];
    let flips = [
        Transform::Flipped,
        Transform::Flipped90,
        Transform::Flipped180,
        Transform::Flipped270,
    ];
    for y in 0..=area.h {
        for x in 0..=area.w {
            let point = Point::new(x, y);
            let mut turned = (point, area);
            for (turn, flip) in turns.into_iter().zip(flips) {
                assert_eq!(turn.transform_point_in(point, &area), turned.0, "{turn:?}");
                let flipped = Transform::Flipped.transform_point_in(turned.0, &turned.1);
                assert_eq!(flip.transform_point_in(point, &area), flipped, "{flip:?}");
                let (at, size) = turned;
                turned = (
                    Transform::_90.transform_point_in(at, &size),
                    Size::new(size.h, size.w),
                );
            }
        }
    }
}

#[test]
fn transforms_are_undone_by_their_inverse() {
    let area = Size::<i32, Logical>::new(4, 3);
    for transform in Transform::ALL {
        let turned = transform.transform_size(area);
        assert_eq!(turned == area, transform.degrees() % 180 == 0);
        assert_eq!(transform.invert().invert(), transform);
        for y in 0..=area.h {
            for x in 0..=area.w {
                let point = Point::new(x, y);
                let there = transform.transform_point_in(point, &area);
                assert_eq!(
                    transform.invert().transform_point_in(there, &turned),
                    point,
                    "{transform:?}"
                );
            }
        }
    }
}

#[test]
fn a_transformed_rectangle_covers_the_transformed_pixels() {
    let area = Size::<f64, Logical>::new(5.0, 3.0);
    let inside = Rectangle::<f64, Logical>::new(Point::new(1.0, 0.0), Size::new(3.0, 2.0));
    for transform in Transform::ALL {
        let turned = transform.transform_rect_in(inside, &area);
        for y in 0..3 {
            for x in 0..5 {
                let center = Point::new(f64::from(x) + 0.5, f64::from(y) + 0.5);
                let there = transform.transform_point_in(center, &area);
                assert_eq!(
                    turned.contains(there),
                    inside.contains(center),
                    "{transform:?} at {x}, {y}"
                );
            }
        }
    }
}

#[test]
fn buffer_coordinates_go_there_and_back() {
    let area = Size::<i32, Logical>::new(40, 30);
    let place = rect(5, 6, 10, 8);
    for transform in Transform::ALL {
        let buffer_area = area.to_buffer(2, transform);
        let in_buffer = place.to_buffer(2, transform, &area);
        assert_eq!(in_buffer.to_logical(2, transform, &buffer_area), place);
        let point = place.loc.to_buffer(2, transform, &area);
        assert_eq!(point.to_logical(2, transform, &buffer_area), place.loc);
        assert_eq!(buffer_area.to_logical(2, transform), area);
    }
}

#[test]
fn transforms_name_the_wire_ones() {
    for transform in Transform::ALL {
        assert_eq!(Transform::of_wire(transform.wire()), transform);
        assert_eq!(transform.flipped(), transform.wire() >= 4);
    }
    assert_eq!(Transform::Flipped270.degrees(), 270);
}

#[test]
fn subtract_rects_into_skips_disjoint_and_touching_without_allocating() {
    let mut left = vec![rect(10, 10, 20, 20)];
    let ptr = left.as_ptr();
    let cap = left.capacity();
    let mut next = Vec::new();
    Rectangle::subtract_rects_into(
        &mut left,
        &mut next,
        [
            rect(0, 0, 10, 10),
            rect(30, 10, 10, 20),
            rect(10, 30, 20, 10),
            rect(50, 50, 10, 10),
            rect(15, 15, 0, 10),
        ],
    );
    assert_eq!(left, [rect(10, 10, 20, 20)]);
    assert_eq!(left.as_ptr(), ptr);
    assert_eq!(left.capacity(), cap);
    assert_eq!(next.capacity(), 0);
}

#[test]
fn subtract_rects_many_handles_partial_full_and_multiple_overlaps() {
    let base = rect(0, 0, 40, 40);
    let partial = Rectangle::subtract_rects_many([base], [rect(10, 10, 20, 20)]);
    let partial_area: i32 = partial.iter().map(|r| r.size.w * r.size.h).sum();
    assert_eq!(partial_area, 40 * 40 - 20 * 20);
    assert!(partial.iter().all(|r| !r.overlaps(rect(10, 10, 20, 20))));

    let covered =
        Rectangle::subtract_rects_many([base], [rect(0, 0, 40, 40), rect(10, 10, 10, 10)]);
    assert_eq!(covered, []);

    let multi = Rectangle::subtract_rects_many(
        [base],
        [
            rect(0, 0, 20, 25),
            rect(15, 15, 25, 25),
            rect(100, 0, 10, 10),
        ],
    );
    for (idx, a) in multi.iter().enumerate() {
        for b in &multi[idx + 1..] {
            assert!(!a.overlaps(*b), "{a:?} and {b:?} overlap");
        }
        assert!(!a.overlaps(rect(0, 0, 20, 25)));
        assert!(!a.overlaps(rect(15, 15, 25, 25)));
    }
    let expected_area = 40 * 40 - 20 * 25 - 25 * 25 + 5 * 10;
    let multi_area: i32 = multi.iter().map(|r| r.size.w * r.size.h).sum();
    assert_eq!(multi_area, expected_area);
}
