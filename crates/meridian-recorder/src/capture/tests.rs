use super::*;

#[test]
fn shared_buffer_layout_rejects_zero_and_overflow() {
    assert_eq!(shared_buffer_layout(0, 100), None);
    assert_eq!(shared_buffer_layout(100, 0), None);
    assert_eq!(shared_buffer_layout(u32::MAX / 4 + 1, 1), None);
    assert_eq!(shared_buffer_layout(i32::MAX as u32 / 4 + 1, 1), None);
    assert_eq!(shared_buffer_layout(32_768, 32_768), None);
    assert_eq!(
        shared_buffer_layout(1920, 1080),
        Some((1920, 1080, 7_680, 8_294_400))
    );
}

#[test]
fn stale_ready_and_failed_after_constraints_are_ignored() {
    let mut state = State::default();
    let mut active = Some(1);
    state
        .heard
        .push_back(QueuedEvent::Constraints(Constraints::default()));
    state.push_frame_ready(1, Transform::Normal, Some(Duration::from_millis(16)));

    assert!(matches!(
        state.pop_heard(&mut active),
        Some(CaptureEvent::Constraints(_))
    ));
    assert_eq!(active, None);
    active = Some(2);
    assert!(
        state.pop_heard(&mut active).is_none(),
        "stale Ready from frame 1 must be dropped after Constraints"
    );
    assert_eq!(
        active,
        Some(2),
        "stale Ready must not destroy newly requested frame 2"
    );

    state
        .heard
        .push_back(QueuedEvent::Constraints(Constraints::default()));
    state.push_frame_failed(2, false);
    assert!(matches!(
        state.pop_heard(&mut active),
        Some(CaptureEvent::Constraints(_))
    ));
    active = Some(3);
    assert!(
        state.pop_heard(&mut active).is_none(),
        "stale Failed from frame 2 must be dropped after Constraints"
    );
    assert_eq!(
        active,
        Some(3),
        "stale Failed must not destroy newly requested frame 3"
    );

    state.push_frame_ready(3, Transform::_90, Some(Duration::from_millis(32)));
    assert!(matches!(
        state.pop_heard(&mut active),
        Some(CaptureEvent::Ready(Transform::_90, Some(at)))
            if at == Duration::from_millis(32)
    ));
    assert_eq!(active, None);
}

#[test]
fn poll_timeout_shrinks_against_deadline_and_expires() {
    let start = Instant::now();
    let deadline = Some(start + Duration::from_millis(250));

    let PollWait::Until(mid) = poll_wait_for(deadline, start + Duration::from_millis(200)) else {
        panic!("50 ms should remain before deadline");
    };
    assert_eq!(mid.tv_sec, 0);
    assert!(
        mid.tv_nsec <= 50_000_000,
        "remaining timeout must shrink to <= 50 ms, got {} ns",
        mid.tv_nsec
    );

    assert!(
        matches!(
            poll_wait_for(deadline, start + Duration::from_millis(250)),
            PollWait::Expired
        ),
        "elapsed deadline must expire so wait returns CaptureEvent::Nothing"
    );
    assert!(matches!(poll_wait_for(None, start), PollWait::Forever));
}
