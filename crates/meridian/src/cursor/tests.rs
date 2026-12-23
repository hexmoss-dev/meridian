use super::*;

#[test]
fn the_arrow_drawn_without_a_theme_is_white_edged_in_black() {
    let arrow = drawn_arrow(48);
    let pixel = |x: u32, y: u32| arrow.pixel(x, y).expect("in the arrow's square");
    let inside = pixel(8, 16);
    assert_eq!(
        [inside.red(), inside.green(), inside.blue(), inside.alpha()],
        [255; 4]
    );
    let edge = pixel(2, 20);
    assert_eq!((edge.red(), edge.alpha()), (0, 255));
    assert_eq!(pixel(40, 8).alpha(), 0, "nothing beside it");
}

#[test]
fn xcursor_frames_preserve_fractional_hotspot_and_scale_to_target_size() {
    let image = xcursor::parser::Image {
        size: 48,
        width: 48,
        height: 48,
        xhot: 15,
        yhot: 9,
        delay: 0,
        pixels_rgba: vec![0; 48 * 48 * 4],
        pixels_argb: Vec::new(),
    };
    let exact = frames(std::slice::from_ref(&image), 24, 48, 2);
    assert_eq!(exact[0].size, Size::from((24.0, 24.0)));
    assert_eq!(exact[0].hotspot, Point::from((7.5, 4.5)));

    let scaled = frames(std::slice::from_ref(&image), 32, 64, 2);
    assert_eq!(scaled[0].size, Size::from((32.0, 32.0)));
    assert_eq!(scaled[0].hotspot, Point::from((10.0, 6.0)));
}
