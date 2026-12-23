use meridian_renderer::{
    geometry::{Point, Rectangle, Size},
    glass::Shape,
};

use super::strips;

fn shape(width: i32, height: i32, radii: [i32; 4]) -> Shape {
    Shape {
        rect: Rectangle::new(Point::from((5, 7)), Size::from((width, height))),
        radii,
        opacity: 1.0,
    }
}

#[test]
fn a_square_pane_is_one_strip_and_a_rounded_one_steps_in_at_its_corners() {
    assert_eq!(strips(&shape(10, 6, [0; 4])), [(5, 7, 10, 6)]);
    assert_eq!(
        strips(&shape(10, 8, [3, 0, 3, 0])),
        [
            (6, 7, 9, 1),
            (5, 8, 10, 1),
            (5, 9, 10, 1),
            (5, 10, 10, 2),
            (5, 14, 9, 1),
            (5, 13, 10, 1),
            (5, 12, 10, 1),
        ]
    );
    assert_eq!(strips(&shape(0, 6, [3; 4])), []);
}
