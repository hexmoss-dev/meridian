use super::*;

#[test]
fn each_side_up_turns_the_picture_back_upright() {
    assert_eq!(
        Orientation::parse("left-up").map(Orientation::transform),
        Some(Transform::_90)
    );
    assert_eq!(
        Orientation::parse("right-up").map(Orientation::transform),
        Some(Transform::_270)
    );
    assert_eq!(
        Orientation::parse("bottom-up").map(Orientation::transform),
        Some(Transform::_180)
    );
    assert_eq!(Orientation::parse("undefined"), None);
}

#[test]
fn fingers_turn_with_the_display() {
    // Of a display 300 wide and 200 tall, turned to stand 200 wide.
    let size = Size::from((200, 300));
    let corner = |transform, at| touched_on(transform, at, size);
    // Turned a quarter anticlockwise, the picture's top left shows at
    // the touchscreen's bottom left, and its top right at its top left.
    assert_eq!(corner(Transform::_90, (0.0, 1.0)), (0.0, 0.0).into());
    assert_eq!(corner(Transform::_90, (0.0, 0.0)), (200.0, 0.0).into());
    assert_eq!(corner(Transform::_270, (1.0, 0.0)), (0.0, 0.0).into());
    assert_eq!(corner(Transform::_180, (1.0, 1.0)), (0.0, 0.0).into());
    assert_eq!(corner(Transform::Normal, (0.5, 0.5)), (100.0, 150.0).into());
    assert_eq!(corner(Transform::_270, (-0.1, 0.5)), (100.0, 300.0).into());
    assert_eq!(corner(Transform::_270, (1.2, 1.2)), (200.0, 0.0).into());
}
