use super::*;

#[test]
fn metadata_not_aligned_for_what_it_holds_is_left_alone() {
    let mut room = [0u64; 8];
    for (offset, aligned) in [(0, true), (8, true), (4, false), (1, false)] {
        let data = room.as_mut_ptr().cast::<u8>().wrapping_add(offset);
        let mut metas = [
            spa_sys::spa_meta {
                type_: spa_sys::SPA_META_SyncTimeline,
                size: 24,
                data: data.cast(),
            },
            spa_sys::spa_meta {
                type_: spa_sys::SPA_META_VideoTransform,
                size: 4,
                data: data.wrapping_add(1).cast(),
            },
        ];
        // SAFETY: zeroed is a buffer with no metadata and no planes.
        let mut spa: spa_sys::spa_buffer = unsafe { std::mem::zeroed() };
        spa.n_metas = 2;
        spa.metas = metas.as_mut_ptr();
        // SAFETY: as above.
        let mut held: pw_sys::pw_buffer = unsafe { std::mem::zeroed() };
        held.buffer = &raw mut spa;
        // SAFETY: the buffer and what it points at outlive this one.
        let mut buffer = unsafe { RawBuffer::new(&raw mut held) }.expect("a buffer");
        assert_eq!(buffer.timeline().is_some(), aligned, "at {offset}");
        buffer.set_transform(3);
    }
    assert_eq!(room, [0; 8], "a transform one byte in is not written");
}

#[test]
fn trigger_done_catches_panics_without_unwinding_across_ffi() {
    let callback: Box<Box<dyn FnMut()>> = Box::new(Box::new(|| {
        panic!("simulated callback panic");
    }));
    let raw = Box::into_raw(callback);
    // SAFETY: `raw` points to a valid `Box<dyn FnMut()>` for the duration of the call.
    unsafe {
        trigger_done(raw.cast());
        drop(Box::from_raw(raw));
    }
}

#[test]
fn cursor_has_room_rejects_overflowing_and_short_buffers() {
    let fixed = size_of::<spa_sys::spa_meta_cursor>() + size_of::<spa_sys::spa_meta_bitmap>();
    assert!(cursor_has_room(fixed, 0));
    assert!(cursor_has_room(fixed + 16, 16));
    assert!(!cursor_has_room(fixed + 15, 16));
    assert!(!cursor_has_room(fixed.saturating_sub(1), 0));
    assert!(!cursor_has_room(fixed + 64, usize::MAX));
    assert!(!cursor_has_room(fixed + 64, usize::MAX - fixed + 1));
}
