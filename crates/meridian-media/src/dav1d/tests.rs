use std::mem::offset_of;

use super::*;

#[test]
fn a_full_range_sequence_reads_as_full_range_from_either_library() {
    // BT.709 colors, chroma on the first luma sample across, 8 bits.
    let start: [c_int; 8] = [0, 64, 64, 1, 1, 1, 1, 1];
    let mut old = [0; 10];
    old[..8].copy_from_slice(&start);
    old[9] = 1;
    let mut new = [0; 9];
    new[..8].copy_from_slice(&start);
    new[8] = c_int::from_ne_bytes([0, 1, 0, 0]);
    for (header, abi) in [(&old[..], Abi::Six), (&new[..], Abi::Seven)] {
        // SAFETY: a header laid out as `abi` says.
        let (colour, chroma_position) =
            unsafe { signalled(header.as_ptr().cast(), abi) }.expect("a header");
        assert!(colour.full_range, "{abi:?}");
        assert_eq!(
            (colour.primaries, colour.transfer, colour.matrix),
            (1, 1, 1)
        );
        assert_eq!(chroma_position, VERTICAL);
    }
    // SAFETY: null is no header.
    assert!(unsafe { signalled(std::ptr::null(), Abi::Seven) }.is_none());
}

#[test]
fn a_picture_laid_out_bottom_up_is_refused() {
    // SAFETY: zeroed is an empty Dav1dPicture.
    let mut picture: Picture = unsafe { std::mem::zeroed() };
    picture.stride = [64, 32];
    assert_eq!(strides(&picture).expect("rows top down"), [64, 32]);
    picture.stride = [-64, 32];
    assert!(matches!(
        strides(&picture),
        Err(Dav1dError::NegativeStride(-64))
    ));
}

#[test]
fn structures_are_read_where_dav1d_puts_them() {
    assert_eq!(offset_of!(OldSequence, primaries), 16);
    assert_eq!(offset_of!(OldSequence, chroma_position), 28);
    assert_eq!(offset_of!(OldSequence, full_range), 36);
    assert_eq!(offset_of!(Sequence, primaries), 16);
    assert_eq!(offset_of!(Sequence, chroma_position), 28);
    assert_eq!(offset_of!(Sequence, full_range), 33);
    // Six ints, then the allocator's three pointers and the logger's
    // cookie, whatever wide a pointer is.
    assert_eq!(
        offset_of!(Settings, logger_callback),
        6 * size_of::<c_int>() + 4 * size_of::<*mut c_void>()
    );
    if cfg!(target_pointer_width = "64") {
        assert_eq!(offset_of!(Settings, logger_callback), 56);
        assert_eq!(offset_of!(Data, size), 8);
        assert_eq!(offset_of!(Picture, stride), 40);
        assert_eq!(offset_of!(Picture, width), 56);
        assert_eq!(offset_of!(Picture, height), 60);
        assert_eq!(offset_of!(Picture, layout), 64);
        assert_eq!(offset_of!(Picture, bits), 68);
    }
}

#[test]
fn decode_progress_breaks_double_again_livelock_within_bound() {
    let mut progress = DecodeProgress::new();
    let mut iterations = 0;
    while iterations < MAX_DECODE_STALLS + 8 {
        iterations += 1;
        if progress.on_again(128, 128) == StallAction::Stop {
            break;
        }
    }
    assert_eq!(iterations, MAX_DECODE_STALLS);

    let mut recovering = DecodeProgress::new();
    for _ in 0..(MAX_DECODE_STALLS - 1) {
        assert_eq!(recovering.on_again(128, 128), StallAction::Continue);
    }
    assert_eq!(recovering.on_again(128, 64), StallAction::Continue);
    assert_eq!(recovering.on_again(64, 64), StallAction::Continue);
}
