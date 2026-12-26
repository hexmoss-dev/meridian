use super::*;

#[test]
fn decoded_burst_coalesces_to_newest_and_returns_superseded_buffers() {
    let mut ready = VecDeque::from([(0usize, 10u64), (1, 11), (2, 12)]);
    let mut seen = Vec::new();
    let mut returned = Vec::new();
    let latest = take_latest_decoded(
        &mut ready,
        |queue| Ok::<_, DecodeError>(queue.pop_front()),
        |_, number| seen.push(number),
        |_, index, number| {
            returned.push((index, number));
            Ok(())
        },
    )
    .expect("drained");
    assert_eq!(latest, Some((2, 12)));
    assert_eq!(seen, vec![10, 11, 12]);
    assert_eq!(returned, vec![(0, 10), (1, 11)]);
}

#[test]
fn frame_buffer_bytes_rejects_zero_and_oversized_dimensions() {
    assert_eq!(frame_buffer_bytes((0, 1080)), None);
    assert_eq!(frame_buffer_bytes((1920, 0)), None);
    assert_eq!(frame_buffer_bytes((u32::MAX, u32::MAX)), None);
    assert_eq!(frame_buffer_bytes((wire::MAX_DIMENSION + 1, 1080)), None);
    assert_eq!(frame_buffer_bytes((1920, 1080)), Some(1920 * 1080 * 3 / 2));
}

#[test]
fn enqueue_picture_caps_player_queue_length() {
    let mut queue = VecDeque::new();
    let mut dropped = 0;
    for number in 0..20_u32 {
        dropped += enqueue_picture(
            &mut queue,
            nal::Codec::H265,
            Arrived {
                number,
                bytes: vec![0; 16],
                refines: false,
                told_us: 0,
                after_input: 0,
                first_sent_us: 0,
                first_us: 0,
                last_us: 0,
                shards: 1,
            },
        );
    }
    assert_eq!(queue.len(), MAX_PLAYER_QUEUE);
    assert_eq!(dropped, 20 - MAX_PLAYER_QUEUE as u64);
    assert_eq!(
        queue.front().map(|p| p.number),
        Some(20 - MAX_PLAYER_QUEUE as u32)
    );
    assert_eq!(queue.back().map(|p| p.number), Some(19));
}
