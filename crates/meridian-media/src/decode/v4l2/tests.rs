use super::*;

fn test_decoder(buffer_len: usize) -> V4l2 {
    let fd =
        rustix::fs::memfd_create("v4l2-feed-test", rustix::fs::MemfdFlags::CLOEXEC).expect("memfd");
    let mut output = Vec::with_capacity(OUTPUT_BUFFERS as usize);
    let mut output_free = Vec::with_capacity(OUTPUT_BUFFERS as usize);
    for index in 0..OUTPUT_BUFFERS {
        // SAFETY: anonymous private mapping unmapped by `Mapped::drop`.
        let at = unsafe {
            libc::mmap(
                ptr::null_mut(),
                buffer_len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                -1,
                0,
            )
        };
        assert_ne!(at, libc::MAP_FAILED, "anonymous mmap");
        output.push(Mapped {
            at: at.cast(),
            length: buffer_len,
        });
        output_free.push(index);
    }
    V4l2 {
        file: File::from(fd),
        path: PathBuf::from("/dev/video-test"),
        output,
        output_free,
        capture: Vec::new(),
        capture_on: false,
        fed: 0,
    }
}

#[test]
fn oversized_pictures_do_not_exhaust_output_buffers() {
    let mut decoder = test_decoder(64);
    for index in 0..=u64::from(OUTPUT_BUFFERS) {
        let err = decoder.feed_picture(index, &[0u8; 128]);
        assert!(
            matches!(err, Err(DecodeError::TooLarge(128, 64))),
            "attempt {index} returned {err:?}"
        );
    }
    assert_eq!(decoder.output_free.len(), OUTPUT_BUFFERS as usize);
}

#[test]
fn failed_qbuf_does_not_exhaust_output_buffers() {
    let mut decoder = test_decoder(64);
    for index in 0..=u64::from(OUTPUT_BUFFERS) {
        let err = decoder.feed_picture(index, &[1u8; 16]);
        assert!(
            matches!(
                err,
                Err(DecodeError::Device {
                    what: "feeding a picture",
                    ..
                })
            ),
            "attempt {index} returned {err:?}"
        );
    }
    assert_eq!(decoder.output_free.len(), OUTPUT_BUFFERS as usize);
    assert_eq!(decoder.fed, 0);
}

#[test]
fn v4l2_timestamp_clamps_negative_and_saturates_overflow() {
    assert_eq!(v4l2_timestamp_us(2, 500_000), 2_500_000);
    assert_eq!(v4l2_timestamp_us(-1, 500), 500);
    assert_eq!(v4l2_timestamp_us(1, -500), 1_000_000);
    assert_eq!(v4l2_timestamp_us(i64::MAX, i64::MAX), u64::MAX);
}

#[test]
fn ready_for_includes_out_only_when_output_buffers_are_full() {
    let mut decoder = test_decoder(64);
    assert_eq!(decoder.ready_for(), PollFlags::IN | PollFlags::PRI);
    decoder.output_free.clear();
    assert_eq!(
        decoder.ready_for(),
        PollFlags::IN | PollFlags::PRI | PollFlags::OUT
    );
}

#[test]
fn teardown_stops_output_before_capture_and_unmaps_before_reqbufs_zero() {
    let mut steps = Vec::new();
    teardown_v4l2(|step| steps.push(step));
    assert_eq!(
        steps,
        vec![
            TeardownStep::StreamOff(OUTPUT),
            TeardownStep::StreamOff(CAPTURE),
            TeardownStep::ClearBuffers,
            TeardownStep::ReleaseQueue(OUTPUT),
            TeardownStep::ReleaseQueue(CAPTURE),
        ]
    );
}

#[test]
fn v4l2_size_guard_allows_alignment_and_rejects_clamped_sizes() {
    assert!(v4l2_size_accepted((1920, 1080), (1920, 1088)));
    assert!(v4l2_size_accepted((3840, 2160), (3840, 2176)));
    assert!(!v4l2_size_accepted((7680, 4320), (3840, 2160)));
    assert!(!v4l2_size_accepted((32, 32), (128, 128)));
}
#[test]
fn validate_capture_count_rejects_zero_and_oversized_counts() {
    assert!(validate_capture_count(0).is_err());
    assert!(validate_capture_count(MAX_CAPTURE_BUFFERS + 1).is_err());
    assert_eq!(validate_capture_count(1).expect("1 buffer"), 1);
    assert_eq!(
        validate_capture_count(MAX_CAPTURE_BUFFERS).expect("max buffers"),
        MAX_CAPTURE_BUFFERS
    );
}

#[test]
fn stage_capture_buffers_rolls_back_and_releases_queue_on_failure() {
    use std::cell::Cell;

    struct Tracked<'a>(&'a Cell<usize>);
    impl Drop for Tracked<'_> {
        fn drop(&mut self) {
            self.0.set(self.0.get() + 1);
        }
    }

    let dropped = Cell::new(0);
    let mut released_after_drops = Vec::new();
    let err = stage_capture_buffers(
        4,
        |index| {
            if index == 2 {
                Err("export failed")
            } else {
                Ok(Tracked(&dropped))
            }
        },
        || Ok(()),
        || released_after_drops.push(dropped.get()),
    );
    assert!(matches!(err, Err("export failed")));
    assert_eq!(released_after_drops, vec![2]);

    dropped.set(0);
    released_after_drops.clear();
    let err = stage_capture_buffers(
        2,
        |_| Ok(Tracked(&dropped)),
        || Err("stream_on failed"),
        || released_after_drops.push(dropped.get()),
    );
    assert!(matches!(err, Err("stream_on failed")));
    assert_eq!(released_after_drops, vec![2]);

    let built = stage_capture_buffers(2, Ok::<u32, &str>, || Ok(()), || panic!("should not run"))
        .expect("staged buffers");
    assert_eq!(built, vec![0, 1]);
}

#[test]
fn push_free_output_rejects_duplicates_and_out_of_range_indices() {
    let mut free = vec![1, 2];
    assert!(!push_free_output(&mut free, 4, 1));
    assert!(!push_free_output(&mut free, 4, 4));
    assert!(push_free_output(&mut free, 4, 3));
    assert_eq!(free, vec![1, 2, 3]);
}

#[test]
fn take_capture_stops_on_eos_last_flag_and_bounds_zero_byte_requeues() {
    const V4L2_BUF_FLAG_LAST: u32 = 0x0010_0000;
    let path = Path::new("/dev/video-test");

    // Zero-byte EOS buffer with V4L2_BUF_FLAG_LAST must return Ok(None) without requeuing.
    let mut dqbuf_calls = 0usize;
    let mut requeued = Vec::new();
    let result = take_capture_with(
        4,
        path,
        || {
            dqbuf_calls += 1;
            if dqbuf_calls > 1 {
                return Err(io::Error::other("infinite loop on EOS LAST buffer"));
            }
            Ok((
                Buffer {
                    index: 0,
                    flags: V4L2_BUF_FLAG_LAST,
                    ..zeroed()
                },
                0,
            ))
        },
        |idx| {
            requeued.push(idx);
            Ok(())
        },
    );
    assert!(
        matches!(result, Ok(None)),
        "zero-byte LAST buffer must return Ok(None), got {result:?}"
    );
    assert!(
        requeued.is_empty(),
        "zero-byte LAST buffer must not be requeued"
    );

    // Repeated zero-byte buffers without LAST must stop instead of looping forever.
    let mut zero_calls = 0usize;
    let bounded = take_capture_with(
        4,
        path,
        || {
            zero_calls += 1;
            if zero_calls > 100 {
                return Err(io::Error::other("unbounded zero-byte requeue loop"));
            }
            Ok((
                Buffer {
                    index: 0,
                    ..zeroed()
                },
                0,
            ))
        },
        |_| Ok(()),
    );
    assert!(
        matches!(bounded, Ok(None)),
        "repeated zero-byte buffers must terminate cleanly, got {bounded:?}"
    );
}

#[test]
fn take_capture_and_give_back_reject_out_of_range_buffer_index() {
    let path = Path::new("/dev/video-test");
    let oob_take = take_capture_with(
        4,
        path,
        || {
            Ok((
                Buffer {
                    index: 4,
                    ..zeroed()
                },
                1024,
            ))
        },
        |_| Ok(()),
    );
    assert!(
        matches!(
            oob_take,
            Err(DecodeError::Device {
                what: "taking a decoded picture",
                ..
            })
        ),
        "DQBUF index >= capture.len() must return Err, got {oob_take:?}"
    );

    let oob_zero = take_capture_with(
        4,
        path,
        || {
            Ok((
                Buffer {
                    index: 99,
                    ..zeroed()
                },
                0,
            ))
        },
        |_| Ok(()),
    );
    assert!(
        matches!(
            oob_zero,
            Err(DecodeError::Device {
                what: "taking a decoded picture",
                ..
            })
        ),
        "zero-byte DQBUF with index >= capture.len() must return Err, got {oob_zero:?}"
    );

    let mut decoder = test_decoder(64);
    let err = decoder.give_back(0);
    assert!(
        matches!(
            err,
            Err(DecodeError::Device {
                what: "giving a buffer to decode into",
                ref error,
                ..
            }) if error.kind() == io::ErrorKind::InvalidInput
        ),
        "give_back with index >= capture.len() must fail with InvalidInput, got {err:?}"
    );
}

#[test]
fn output_buffer_validation_rejects_zero_and_excessive_counts() {
    assert!(validated_output_count(0).is_err());
    assert!(validated_output_count(MAX_OUTPUT_BUFFERS + 1).is_err());
    assert_eq!(validated_output_count(1).unwrap(), 1);
    assert_eq!(
        validated_output_count(OUTPUT_BUFFERS).unwrap(),
        OUTPUT_BUFFERS
    );
    assert_eq!(
        validated_output_count(MAX_OUTPUT_BUFFERS).unwrap(),
        MAX_OUTPUT_BUFFERS
    );

    assert!(validated_output_plane_length(0).is_err());
    assert_eq!(validated_output_plane_length(4096).unwrap(), 4096);
}
