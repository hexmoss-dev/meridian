use super::region;
use crate::{
    geometry::{Logical, Physical, Rectangle, Transform},
    outputs::{Mode, Output, PhysicalProperties, Subpixel},
};

fn test_output(size: (i32, i32), scale: f64, transform: Transform) -> Output {
    let output = Output::new(
        "TEST-1".to_owned(),
        PhysicalProperties {
            size: (0, 0).into(),
            subpixel: Subpixel::Unknown,
            make: String::new(),
            model: String::new(),
            serial_number: String::new(),
        },
    );
    let mode = Mode {
        size: size.into(),
        refresh: 60_000,
    };
    output.change_current_state(
        Some(mode),
        Some(transform),
        Some(scale),
        Some((0, 0).into()),
    );
    output
}

#[test]
fn screencopy_region_inverse_transforms_rotated_logical_subregions() {
    let panel = (1800, 2880);
    let output = test_output(panel, 2.0, Transform::_270);
    let part = Rectangle::<i32, Logical>::new((1000, 100).into(), (400, 200).into());
    assert_eq!(
        region(&output, Some(part)),
        Some(Rectangle::<i32, Physical>::new(
            (1200, 2000).into(),
            (400, 800).into(),
        ))
    );

    for transform in Transform::ALL {
        let rotated = test_output(panel, 2.0, transform);
        let shown = transform.transform_size(panel.into());
        let logical = Rectangle::<i32, Logical>::new((100, 50).into(), (200, 150).into());
        let physical = logical.to_physical_precise_round(2.0);
        let expected = transform.invert().transform_rect_in(physical, &shown);
        assert_eq!(
            region(&rotated, Some(logical)),
            Some(expected),
            "{transform:?}"
        );
    }

    assert_eq!(
        region(
            &output,
            Some(Rectangle::<i32, Logical>::new(
                (10, 10).into(),
                (0, 50).into()
            ))
        ),
        None
    );
}
