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

#[test]
fn protocol_size_constants_and_json_limits_enforce_exact_boundaries() {
    assert_eq!(MAX_CONTROL_JSON_BYTES, 2 * 1024 * 1024);
    assert_eq!(MAX_WIRE_FRAME_BYTES, MAX_CONTROL_JSON_BYTES + 512);
    assert_eq!(MAX_DATA_CHUNK_BYTES, 256 * 1024);

    let base = TransferComplete {
        transfer_id: "tx".to_owned(),
        ok: true,
        error: Some(String::new()),
    };
    let overhead = serde_json::to_vec(&base).unwrap().len();
    let exact_frame = Frame::TransferComplete(TransferComplete {
        error: Some("a".repeat(MAX_CONTROL_JSON_BYTES - overhead)),
        ..base.clone()
    });
    let (kind, payload) = exact_frame.encode().expect("exact MAX_CONTROL_JSON_BYTES");
    assert_eq!(payload.len(), MAX_CONTROL_JSON_BYTES);
    assert_eq!(Frame::decode(kind, &payload).unwrap(), exact_frame);

    let over_frame = Frame::TransferComplete(TransferComplete {
        error: Some("a".repeat(MAX_CONTROL_JSON_BYTES - overhead + 1)),
        ..base
    });
    assert!(matches!(
        over_frame.encode(),
        Err(ProtocolError::TooLarge { .. })
    ));
    let mut over_payload = payload;
    over_payload.push(b' ');
    assert!(matches!(
        Frame::decode(FRAME_TRANSFER_COMPLETE, &over_payload),
        Err(ProtocolError::TooLarge { .. })
    ));
}

#[test]
fn file_chunk_encode_enforces_id_and_payload_limits() {
    let chunk = |transfer_id: String, data: Vec<u8>| {
        Frame::FileChunk(FileChunk {
            transfer_id,
            entry_index: 1,
            offset: 2,
            data,
        })
    };
    assert!(matches!(
        chunk(String::new(), Vec::new()).encode(),
        Err(ProtocolError::Malformed(_))
    ));
    assert!(matches!(
        chunk("t".repeat(MAX_TRANSFER_ID_BYTES + 1), Vec::new()).encode(),
        Err(ProtocolError::Malformed(_))
    ));

    let max_id_empty = chunk("t".repeat(MAX_TRANSFER_ID_BYTES), Vec::new());
    let (kind, payload) = max_id_empty.encode().expect("exact max id + empty data");
    assert_eq!(Frame::decode(kind, &payload).unwrap(), max_id_empty);

    let max_data = chunk("id".to_owned(), vec![0x55; MAX_DATA_CHUNK_BYTES]);
    let (kind, mut payload) = max_data.encode().expect("exact MAX_DATA_CHUNK_BYTES");
    assert_eq!(Frame::decode(kind, &payload).unwrap(), max_data);
    payload.push(0);
    assert!(matches!(
        Frame::decode(FRAME_FILE_CHUNK, &payload),
        Err(ProtocolError::TooLarge { .. })
    ));
    assert!(matches!(
        chunk("id".to_owned(), vec![0; MAX_DATA_CHUNK_BYTES + 1]).encode(),
        Err(ProtocolError::TooLarge { .. })
    ));
}

#[test]
fn file_and_clipboard_chunk_decode_enforce_header_and_payload_limits() {
    let zero_id = vec![0_u8; 20];
    assert!(matches!(
        Frame::decode(FRAME_FILE_CHUNK, &zero_id),
        Err(ProtocolError::Malformed(_))
    ));
    let mut big_id = vec![b'a'; 200];
    big_id[0] = (MAX_TRANSFER_ID_BYTES + 1) as u8;
    assert!(matches!(
        Frame::decode(FRAME_FILE_CHUNK, &big_id),
        Err(ProtocolError::Malformed(_))
    ));
    let short_hdr = [2_u8, b'a', b'b', 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    assert!(matches!(
        Frame::decode(FRAME_FILE_CHUNK, &short_hdr),
        Err(ProtocolError::Malformed(_))
    ));

    let empty_clip = Frame::ClipboardChunk(ClipboardChunk {
        sha256: [0x11; 32],
        offset: 0,
        data: Vec::new(),
    });
    let (kind, payload) = empty_clip.encode().unwrap();
    assert_eq!(payload.len(), 36);
    assert_eq!(Frame::decode(kind, &payload).unwrap(), empty_clip);

    let max_clip = Frame::ClipboardChunk(ClipboardChunk {
        sha256: [0x22; 32],
        offset: 4,
        data: vec![0x77; MAX_DATA_CHUNK_BYTES],
    });
    let (kind, mut payload) = max_clip.encode().unwrap();
    assert_eq!(Frame::decode(kind, &payload).unwrap(), max_clip);
    payload.push(0);
    assert!(matches!(
        Frame::decode(FRAME_CLIPBOARD_CHUNK, &payload),
        Err(ProtocolError::TooLarge { .. })
    ));
    assert!(matches!(
        Frame::ClipboardChunk(ClipboardChunk {
            sha256: [0x22; 32],
            offset: 0,
            data: vec![0; MAX_DATA_CHUNK_BYTES + 1],
        })
        .encode(),
        Err(ProtocolError::TooLarge { .. })
    ));
}
