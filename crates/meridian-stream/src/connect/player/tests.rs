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
