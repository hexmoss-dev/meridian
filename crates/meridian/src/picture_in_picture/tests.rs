use super::*;

#[test]
fn a_window_goes_to_the_corner_of_the_quarter_it_is_in() {
    let area = Rectangle::new((0, 32).into(), (1000, 768).into());
    let size = Size::from((200, 120));
    assert_eq!(
        nearest_corner(size, (100.0, 100.0).into(), area),
        (24, 56).into()
    );
    assert_eq!(
        nearest_corner(size, (900.0, 700.0).into(), area),
        (776, 656).into()
    );
    assert!(is_picture_in_picture("Picture-in-Picture"));
    assert!(!is_picture_in_picture("Pictures"));
}
