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

#[test]
fn extreme_cursor_size_and_scale_clamp_without_overflow() {
    let mut cursor = Cursor::default();
    cursor.set_theme("meridian-nonexistent-theme-test", u32::MAX);
    assert!(cursor.theme().1 <= 256);
    cursor.set_scale(2.0);
    assert!(cursor.frame(CursorIcon::Default, Instant::now()).is_some());
}

#[test]
fn missing_cursor_icon_is_negatively_cached() {
    let mut cursor = Cursor::default();
    cursor.set_theme("meridian-nonexistent-theme-test", 24);
    cursor.set(CursorImage::Named(CursorIcon::Wait));
    assert!(
        cursor.shapes.contains_key(&CursorIcon::Wait),
        "missing cursor icons must be cached so repeated set_shape calls skip disk lookups"
    );
    assert!(cursor.frame(CursorIcon::Wait, Instant::now()).is_some());
}

#[test]
fn read_cursor_file_bounds_regular_files_and_rejects_fifos() {
    let dir = tempfile::tempdir().expect("tempdir");

    let small = dir.path().join("small");
    std::fs::write(&small, b"Xcur").expect("write small");
    assert_eq!(read_cursor_file(&small), Some(b"Xcur".to_vec()));

    let oversized = dir.path().join("oversized");
    let file = File::create(&oversized).expect("create oversized");
    file.set_len(MAX_CURSOR_FILE_BYTES + 1)
        .expect("set sparse length");
    assert!(
        read_cursor_file(&oversized).is_none(),
        "oversized cursor file must be rejected without reading"
    );

    let fifo = dir.path().join("fifo");
    rustix::fs::mknodat(
        rustix::fs::CWD,
        &fifo,
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
        0,
    )
    .expect("create fifo");
    assert!(
        read_cursor_file(&fifo).is_none(),
        "FIFO cursor entry must fail fast without blocking"
    );
}
