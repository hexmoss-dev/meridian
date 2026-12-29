use std::os::fd::OwnedFd;

use super::*;

fn peer_id(byte: u8) -> String {
    hex::encode([byte; 32])
}

#[test]
fn secret_hint_offers_are_dropped_across_variants() {
    let mut engine = ClipboardEngine::new(peer_id(0xaa), ClipboardConfig::default());
    let now = Instant::now();
    let err = engine.prepare_outbound(
        &[MIME_TEXT_UTF8.to_owned(), SECRET_HINT_MIME.to_owned()],
        Some(b"secret"),
        MIME_TEXT_UTF8,
        b"hunter2".to_vec(),
        now,
    );
    assert_eq!(err, Err(ClipboardReject::Secret));

    // Non-secret hint earlier in list must not hide a secret marker later in list.
    assert!(is_secret_offer(
        &[
            "x-kde-passwordManagerHint; charset=utf-8".to_owned(),
            " x-kde-passwordManagerHint=secret ".to_owned(),
        ],
        Some(b"none"),
    ));
    assert!(is_secret_offer(
        &["x-kde-passwordManagerHint = secret; charset=utf-8".to_owned()],
        None,
    ));
    assert!(has_inline_secret_mime(&[
        "x-kde-passwordManagerHint = secret".to_owned()
    ]));
}

#[test]
fn echo_loop_suppresses_back_to_back_remote_updates_while_allowing_local_recopy() {
    let now = Instant::now();
    let id_a = peer_id(0xaa);
    let id_b = peer_id(0xbb);
    let mut peer_a = ClipboardEngine::new(id_a.clone(), ClipboardConfig::default());
    let mut peer_b = ClipboardEngine::new(id_b.clone(), ClipboardConfig::default());

    let out1 = peer_a
        .prepare_outbound(
            &[MIME_TEXT_UTF8.to_owned()],
            None,
            MIME_TEXT_UTF8,
            b"first".to_vec(),
            now,
        )
        .unwrap()
        .expect("fresh copy");
    let out2 = peer_a
        .prepare_outbound(
            &[MIME_TEXT_UTF8.to_owned()],
            None,
            MIME_TEXT_UTF8,
            b"second".to_vec(),
            now,
        )
        .unwrap()
        .expect("second fresh copy");
    // Legitimate intentional local re-copy is NOT suppressed.
    assert!(
        peer_a
            .prepare_outbound(
                &[MIME_TEXT_UTF8.to_owned()],
                None,
                MIME_TEXT_UTF8,
                b"first".to_vec(),
                now,
            )
            .unwrap()
            .is_some()
    );

    // Peer B applies both rapid remote updates before echoing either locally.
    for out in [&out1, &out2] {
        let accepted = peer_b
            .accept_inbound(
                InboundClipboard {
                    peer_id: &id_a,
                    policy: ClipboardPolicy::Both,
                    origin_id: &out.origin_id,
                    mime_type: &out.mime_type,
                    expected_sha256: out.sha256,
                    bytes: out.bytes.clone(),
                },
                now,
                100,
            )
            .unwrap();
        assert!(accepted.is_some());
    }

    // Both echoed local notifications are suppressed on Peer B.
    assert_eq!(
        peer_b
            .prepare_outbound(
                &[MIME_TEXT_UTF8.to_owned()],
                None,
                MIME_TEXT_UTF8,
                b"first".to_vec(),
                now + Duration::from_secs(1),
            )
            .unwrap(),
        None
    );
    assert_eq!(
        peer_b
            .prepare_outbound(
                &[MIME_TEXT_UTF8.to_owned()],
                None,
                MIME_TEXT_UTF8,
                b"second".to_vec(),
                now + Duration::from_secs(1),
            )
            .unwrap(),
        None
    );

    // Invalid origin_id is rejected before inserting into seen cache.
    assert_eq!(
        peer_b.check_incoming_offer(
            ClipboardPolicy::Both,
            "not-a-valid-hex-id",
            MIME_TEXT_UTF8,
            &out1.sha256,
            5,
            now,
        ),
        Err(ClipboardReject::InvalidOrigin)
    );
}

#[test]
fn lock_state_policy_image_toggle_and_size_limit_are_enforced() {
    let now = Instant::now();
    let id_a = peer_id(0xaa);
    let id_b = peer_id(0xbb);
    let mut engine = ClipboardEngine::new(
        id_a,
        ClipboardConfig {
            images_enabled: false,
            max_mib: 1,
        },
    );

    assert_eq!(
        engine.prepare_outbound(&[MIME_PNG.to_owned()], None, MIME_PNG, vec![1, 2, 3], now),
        Err(ClipboardReject::ImagesDisabled)
    );

    let huge = vec![b'a'; 1024 * 1024 + 1];
    assert_eq!(
        engine.prepare_outbound(
            &[MIME_TEXT_UTF8.to_owned()],
            None,
            MIME_TEXT_UTF8,
            huge,
            now
        ),
        Err(ClipboardReject::TooLarge)
    );

    let hash = sha256_bytes(b"hi");
    assert_eq!(
        engine.accept_inbound(
            InboundClipboard {
                peer_id: &id_b,
                policy: ClipboardPolicy::Send,
                origin_id: &id_b,
                mime_type: MIME_TEXT_UTF8,
                expected_sha256: hash,
                bytes: b"hi".to_vec(),
            },
            now,
            10,
        ),
        Err(ClipboardReject::PolicyDenied)
    );

    assert!(engine.set_locked(true));
    assert_eq!(
        engine.prepare_outbound(
            &[MIME_TEXT_UTF8.to_owned()],
            None,
            MIME_TEXT_UTF8,
            b"hi".to_vec(),
            now,
        ),
        Err(ClipboardReject::Locked)
    );
    assert_eq!(
        engine.accept_inbound(
            InboundClipboard {
                peer_id: &id_b,
                policy: ClipboardPolicy::Both,
                origin_id: &id_b,
                mime_type: MIME_TEXT_UTF8,
                expected_sha256: hash,
                bytes: b"hi".to_vec(),
            },
            now,
            11,
        ),
        Err(ClipboardReject::Locked)
    );
}

#[test]
fn pipe_reader_times_out_on_hung_owner_instead_of_deadlocking() {
    let (read_end, _write_end_held_open) = std::io::pipe().unwrap();
    let res =
        wayland::read_fd_bounded_timeout(OwnedFd::from(read_end), 1024, Duration::from_millis(40));
    assert_eq!(res, None);

    let (read_end, write_end) = std::io::pipe().unwrap();
    assert!(wayland::write_fd_timeout(
        OwnedFd::from(write_end),
        b"fast-copy",
        Duration::from_millis(200)
    ));
    let got =
        wayland::read_fd_bounded_timeout(OwnedFd::from(read_end), 1024, Duration::from_millis(200));
    assert_eq!(got.as_deref(), Some(b"fast-copy".as_slice()));
}
