use super::*;

#[test]
fn all_control_and_binary_frames_round_trip() {
    let frames = vec![
        Frame::Hello(SessionHello {
            protocol_version: PROTOCOL_VERSION,
            device_name: "Studio".to_owned(),
            device_kind: DeviceKind::Laptop,
            listen_port: 47_992,
            clipboard_images: true,
        }),
        Frame::Ping(99),
        Frame::Pong(99),
        Frame::TransferOffer(TransferOffer {
            transfer_id: "tx-1".to_owned(),
            kind: WireTransferKind::Folder,
            title: "Photos".to_owned(),
            total_bytes: 1024,
            entries: vec![OfferEntry {
                relative_path: "Photos/a.png".to_owned(),
                size: 1024,
                is_dir: false,
            }],
            link_url: None,
            link_text: None,
        }),
        Frame::TransferDecision(TransferDecision {
            transfer_id: "tx-1".to_owned(),
            decision: DecisionKind::Accept,
            reason: None,
        }),
        Frame::FileChunk(FileChunk {
            transfer_id: "tx-1".to_owned(),
            entry_index: 0,
            offset: 512,
            data: vec![7_u8; 64],
        }),
        Frame::FileComplete(FileComplete {
            transfer_id: "tx-1".to_owned(),
            entry_index: 0,
            sha256_hex: "aa".repeat(32),
        }),
        Frame::TransferComplete(TransferComplete {
            transfer_id: "tx-1".to_owned(),
            ok: true,
            error: None,
        }),
        Frame::ClipboardOffer(ClipboardOffer {
            origin_id: "bb".repeat(32),
            sha256_hex: "cc".repeat(32),
            mime_type: "text/plain;charset=utf-8".to_owned(),
            total_bytes: 12,
        }),
        Frame::ClipboardChunk(ClipboardChunk {
            sha256: [0xcc; 32],
            offset: 0,
            data: b"hello world!".to_vec(),
        }),
        Frame::ClipboardComplete(ClipboardComplete {
            origin_id: "bb".repeat(32),
            sha256_hex: "cc".repeat(32),
        }),
        Frame::ClipboardReject(ClipboardReject {
            sha256_hex: "cc".repeat(32),
            reason: "locked".to_owned(),
        }),
    ];

    for frame in frames {
        let (kind, payload) = frame.encode().unwrap();
        let decoded = Frame::decode(kind, &payload).unwrap();
        assert_eq!(decoded, frame);
    }
}

#[test]
fn protocol_rejects_unknown_frames_and_malformed_binary_chunks() {
    assert!(matches!(
        Frame::decode(0xfe, &[]),
        Err(ProtocolError::UnknownFrame(0xfe))
    ));
    assert!(matches!(
        Frame::decode(FRAME_FILE_CHUNK, &[]),
        Err(ProtocolError::Malformed(_))
    ));
    assert!(matches!(
        Frame::decode(FRAME_CLIPBOARD_CHUNK, &[0_u8; 10]),
        Err(ProtocolError::Malformed(_))
    ));
    assert!(matches!(
        Frame::decode(FRAME_PING, &[1, 2, 3]),
        Err(ProtocolError::Malformed(_))
    ));
}
