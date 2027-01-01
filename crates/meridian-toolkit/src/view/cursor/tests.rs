use std::cell::Cell;

use super::*;

#[test]
fn cursor_bitmap_validates_bounds_and_converts_rgba_to_premultiplied_argb8888() {
    assert!(CursorBitmap::new(0, 16, (0, 0), &[]).is_none());
    assert!(CursorBitmap::new(16, 0, (0, 0), &[]).is_none());
    assert!(
        CursorBitmap::new(
            MAX_CURSOR_BITMAP_SIZE + 1,
            1,
            (0, 0),
            &vec![0; (MAX_CURSOR_BITMAP_SIZE as usize + 1) * 4]
        )
        .is_none()
    );
    assert!(CursorBitmap::new(2, 2, (0, 0), &[0; 12]).is_none());

    let max = vec![0_u8; (MAX_CURSOR_BITMAP_SIZE as usize) * (MAX_CURSOR_BITMAP_SIZE as usize) * 4];
    assert!(
        CursorBitmap::new(MAX_CURSOR_BITMAP_SIZE, MAX_CURSOR_BITMAP_SIZE, (0, 0), &max).is_some()
    );

    // Straight RGBA8:
    // pixel 0: half-transparent pure red (255, 0, 0, 128) -> premul red = 128
    // pixel 1: opaque blue (0, 0, 255, 255)
    // pixel 2: transparent white (255, 255, 255, 0) -> premul (0, 0, 0, 0)
    // pixel 3: quarter-alpha green (0, 200, 100, 64) -> g=(200*64+127)/255=50, b=(100*64+127)/255=25
    let rgba = [
        255, 0, 0, 128, 0, 0, 255, 255, 255, 255, 255, 0, 0, 200, 100, 64,
    ];
    let bitmap = CursorBitmap::new(2, 2, (-4, 99), &rgba).expect("valid 2x2 cursor");
    assert_eq!(bitmap.width(), 2);
    assert_eq!(bitmap.height(), 2);
    assert_eq!(bitmap.hotspot(), (0, 2));
    assert_eq!(bitmap.scale(), 1);
    assert_eq!(bitmap.logical_hotspot(), (0, 2));

    let expected: Vec<u8> = [
        u32::from_be_bytes([128, 128, 0, 0]).to_ne_bytes(),
        u32::from_be_bytes([255, 0, 0, 255]).to_ne_bytes(),
        u32::from_be_bytes([0, 0, 0, 0]).to_ne_bytes(),
        u32::from_be_bytes([64, 0, 50, 25]).to_ne_bytes(),
    ]
    .concat();
    assert_eq!(bitmap.argb8888(), expected.as_slice());
}

#[test]
fn cursor_bitmap_scale_validation_and_equality_semantics() {
    let rgba = [255_u8; 4 * 4 * 4];
    let base = CursorBitmap::new(4, 4, (2, 4), &rgba).expect("4x4 cursor");
    assert!(base.clone().with_scale(0).is_none());
    assert!(base.clone().with_scale(3).is_none());

    let hidpi = base.clone().with_scale(2).expect("2x scale");
    assert_eq!(hidpi.scale(), 2);
    assert_eq!(hidpi.logical_hotspot(), (1, 2));
    assert_ne!(base, hidpi);

    let cloned = base.clone();
    assert_eq!(base, cloned);
    assert!(Arc::ptr_eq(&base.0, &cloned.0));

    let rebuilt_same = CursorBitmap::new(4, 4, (2, 4), &rgba).expect("same content");
    assert_eq!(base, rebuilt_same);

    let moved_hotspot = CursorBitmap::new(4, 4, (1, 4), &rgba).expect("different hotspot");
    assert_ne!(base, moved_hotspot);

    let mut changed_rgba = rgba;
    changed_rgba[0] = 10;
    let changed_pixels = CursorBitmap::new(4, 4, (2, 4), &changed_rgba).expect("different pixels");
    assert_ne!(base, changed_pixels);
}

#[test]
fn cursor_handle_notifies_only_when_cursor_or_bitmap_changes() {
    let rgba_a = [255_u8; 2 * 2 * 4];
    let rgba_b = [128_u8; 2 * 2 * 4];
    let bmp_a = Cursor::bitmap(2, 2, (1, 1), &rgba_a).expect("bmp a");
    let bmp_a_copy = Cursor::bitmap(2, 2, (1, 1), &rgba_a).expect("bmp a copy");
    let bmp_b = Cursor::bitmap(2, 2, (1, 1), &rgba_b).expect("bmp b");

    let handle = CursorHandle::new(Cursor::Default);
    let calls = Rc::new(Cell::new(0_u32));
    let calls_ref = Rc::clone(&calls);
    handle.bind(Rc::new(move || calls_ref.set(calls_ref.get() + 1)));

    handle.set(Cursor::Default);
    assert_eq!(calls.get(), 0);

    handle.set(bmp_a.clone());
    assert_eq!(calls.get(), 1);
    assert_eq!(handle.get(), bmp_a);

    handle.set(bmp_a_copy);
    assert_eq!(
        calls.get(),
        1,
        "identical bitmap content must not re-notify"
    );

    handle.set(bmp_b.clone());
    assert_eq!(calls.get(), 2);
    assert_eq!(handle.get(), bmp_b);

    handle.set(Cursor::Hidden);
    assert_eq!(calls.get(), 3);
    assert_eq!(handle.get(), Cursor::Hidden);
}
