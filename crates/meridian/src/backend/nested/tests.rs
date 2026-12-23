use super::damage_in_buffer;
use crate::geometry::{Physical, Rectangle, Size, Transform};

#[test]
fn nested_damage_is_inverse_transformed_into_raw_buffer_coordinates() {
    let raw = Size::<i32, Physical>::from((1800, 2880));
    let damaged = [Rectangle::<i32, Physical>::new(
        (2000, 200).into(),
        (800, 400).into(),
    )];
    assert_eq!(
        damage_in_buffer(&damaged, raw, Transform::_270),
        vec![Rectangle::<i32, Physical>::new(
            (1200, 2000).into(),
            (400, 800).into(),
        )]
    );
    for transform in Transform::ALL {
        let shown = transform.transform_size(raw);
        let rect = Rectangle::<i32, Physical>::new((100, 50).into(), (300, 200).into());
        let expected = transform.invert().transform_rect_in(rect, &shown);
        assert_eq!(
            damage_in_buffer(&[rect], raw, transform),
            vec![expected],
            "{transform:?}"
        );
    }
}
