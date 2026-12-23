use super::*;

#[test]
fn set_title_always_produces_even_height_for_circular_pill_radius() {
    let typesetter = Typesetter::default();
    for size in 9..=22 {
        let font = Font::from_description(&format!("Sans {size}"));
        let title = set_title(&typesetter, "Settings", &font, WHITE_INK);
        assert_eq!(
            title.size.h % 2,
            0,
            "font size {size}: pill height {} must be even",
            title.size.h
        );
    }
}

#[test]
fn title_pill_rect_clamps_inside_output_usable_bounds() {
    let usable = Rectangle::new((0, 32).into(), (1280, 720).into());
    let size = Size::from((200.0, 32.0));
    let bottom_window = Rectangle::new((540.0, 500.0).into(), (200.0, 240.0).into());
    let clamped = title_pill_rect(bottom_window, size, usable);
    assert!(
        clamped.loc.y + clamped.size.h
            <= f64::from(usable.loc.y + usable.size.h) - TITLE_BELOW + 1e-6,
        "pill pushed past usable bottom: {clamped:?}"
    );
    let left_window = Rectangle::new((-40.0, 200.0).into(), (100.0, 100.0).into());
    let clamped_left = title_pill_rect(left_window, size, usable);
    assert!(
        clamped_left.loc.x >= f64::from(usable.loc.x) + TITLE_BELOW - 1e-6,
        "pill pushed past usable left: {clamped_left:?}"
    );
}
