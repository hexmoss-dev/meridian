//! End-to-end localhost loopback integration tests driving real
//! `meridian-connect` service instances over TCP with Noise XX, SPAKE2
//! pairing, file/folder/link transfers, clipboard sync, and security invariants.

use std::{
    fs,
    net::{Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4, SocketAddrV6, TcpListener, TcpStream},
    os::unix::fs::symlink,
    path::Path,
    time::Duration,
};

use async_channel::Receiver;
use async_io::{Async, Timer, block_on};
use futures_util::{
    future::{Either, join_all, select},
    pin_mut,
};
use meridian_config::groups::Connectivity;
use meridian_connect::{
    clipboard::{ClipboardReject, MIME_PNG, MIME_TEXT_UTF8, SECRET_HINT_MIME},
    crypto::{self, CryptoError, MAX_PAIR_ATTEMPTS},
    identity::Identity,
    protocol::{
        DecisionKind, FileChunk, FileComplete, Frame, MAX_WIRE_FRAME_BYTES, OfferEntry,
        TransferComplete, TransferDecision, TransferOffer, WireTransferKind,
    },
    service::{ServiceError, ServiceEvent, ServiceOptions, ThreadedService},
    transfer::{TransferError, TransferKind, TransferState},
};
use meridian_paired::{
    ClipboardPolicy, DeviceKind, FileSharePolicy, PairedStore, device_id_for_key,
};
use sha2::{Digest as _, Sha256};

struct TestNode {
    _root: tempfile::TempDir,
    paired_dir: std::path::PathBuf,
    receive_dir: std::path::PathBuf,
    service: ThreadedService,
}

impl TestNode {
    fn new(name: &str, kind: DeviceKind, enabled: bool) -> Self {
        Self::with_bind(
            name,
            kind,
            enabled,
            SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)),
        )
    }

    fn with_bind(name: &str, kind: DeviceKind, enabled: bool, bind_addr: SocketAddr) -> Self {
        let root = tempfile::tempdir().expect("tempdir");
        let paired_dir = root.path().join("paired");
        let store = PairedStore::in_directory(paired_dir.clone());
        let receive_dir = root.path().join("receive");
        let config = Connectivity {
            enabled,
            device_name: name.to_owned(),
            receive_dir: receive_dir.to_string_lossy().into_owned(),
            clipboard_images: true,
            clipboard_max_mib: 1,
            ..Connectivity::default()
        };
        let options = ServiceOptions {
            store,
            config,
            device_kind: kind,
            bind_addr,
            enable_mdns: false,
            enable_tailscale_probe: false,
        };
        let service = ThreadedService::spawn(options).expect("spawn test service");
        Self {
            _root: root,
            paired_dir,
            receive_dir,
            service,
        }
    }
}

async fn next_event_matching<T>(
    rx: &Receiver<ServiceEvent>,
    timeout: Duration,
    mut predicate: impl FnMut(&ServiceEvent) -> Option<T>,
) -> Option<T> {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            return None;
        }
        let recv_fut = rx.recv();
        let timer = Timer::after(remaining);
        pin_mut!(recv_fut, timer);
        match select(recv_fut, timer).await {
            Either::Left((Ok(event), _)) => {
                if let Some(found) = predicate(&event) {
                    return Some(found);
                }
            }
            _ => return None,
        }
    }
}

async fn connect_raw_as(
    node: &TestNode,
    target_port: u16,
) -> Result<(crypto::EncryptedStream, meridian_paired::PairedDevice), CryptoError> {
    let store = PairedStore::in_directory(node.paired_dir.clone());
    let identity = Identity::load(&store).expect("load node identity");
    let tcp = Async::<TcpStream>::connect(SocketAddr::V4(SocketAddrV4::new(
        Ipv4Addr::LOCALHOST,
        target_port,
    )))
    .await
    .expect("connect localhost");
    crypto::connect_authenticated(tcp, &identity, None, |key| {
        store.get(&device_id_for_key(key))
    })
    .await
}

async fn pair_nodes(alpha: &TestNode, beta: &TestNode) {
    pair_nodes_at(alpha, beta, "127.0.0.1").await;
}

async fn pair_nodes_at(alpha: &TestNode, beta: &TestNode, host: &str) {
    let pairing = beta
        .service
        .handle()
        .start_pairing()
        .await
        .expect("start pairing");
    let beta_port = beta.service.handle().listen_port();
    let paired = alpha
        .service
        .handle()
        .pair_with_address(host.to_owned(), beta_port, pairing.code)
        .await
        .expect("pair with beta");
    assert_eq!(paired.id, beta.service.handle().device_id());
    assert_eq!(paired.file_sharing, FileSharePolicy::Ask);
    assert_eq!(paired.clipboard, ClipboardPolicy::Off);
    assert!(!paired.allow_streaming);

    // Responder commits durably BEFORE transmitting confirmation, so the device
    // must already be persisted once `pair_with_address` returns.
    assert!(
        beta.service
            .handle()
            .list_paired_devices()
            .iter()
            .any(|dev| dev.id == alpha.service.handle().device_id()),
        "responder must persist symmetric paired device before confirmation"
    );
}

#[test]
fn disabled_service_opens_no_listener_and_rolls_back_failed_enable() {
    block_on(async {
        let blocker =
            TcpListener::bind(SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))).unwrap();
        let busy_addr = blocker.local_addr().unwrap();

        let node = TestNode::with_bind("Quiet", DeviceKind::Desktop, false, busy_addr);
        assert!(!node.service.handle().enabled());
        assert_eq!(node.service.handle().listen_port(), 0);
        assert!(matches!(
            node.service.handle().start_pairing().await,
            Err(ServiceError::Disabled)
        ));

        let mut cfg = Connectivity {
            enabled: true,
            device_name: "Quiet".to_owned(),
            receive_dir: node.receive_dir.to_string_lossy().into_owned(),
            ..Connectivity::default()
        };
        // Failed bind MUST keep `enabled == false` so retries succeed later.
        assert!(matches!(
            node.service.handle().apply_config(cfg.clone()).await,
            Err(ServiceError::Io(_))
        ));
        assert!(!node.service.handle().enabled());
        assert_eq!(node.service.handle().listen_port(), 0);

        drop(blocker);
        node.service
            .handle()
            .apply_config(cfg.clone())
            .await
            .unwrap();
        assert!(node.service.handle().enabled());
        assert_eq!(node.service.handle().listen_port(), busy_addr.port());

        cfg.enabled = false;
        node.service.handle().apply_config(cfg).await.unwrap();
        assert!(!node.service.handle().enabled());
        assert_eq!(node.service.handle().listen_port(), 0);
    });
}

#[test]
fn pairing_rejects_wrong_code_concurrent_flood_and_unpaired_peers() {
    block_on(async {
        let alpha = TestNode::new("Alpha", DeviceKind::Laptop, true);
        let beta = TestNode::new("Beta", DeviceKind::Desktop, true);
        let beta_port = beta.service.handle().listen_port();

        // Direct session attempt from unpaired peer must fail closed.
        let stranger = TestNode::new("Stranger", DeviceKind::Phone, false);
        assert!(matches!(
            connect_raw_as(&stranger, beta_port).await,
            Err(CryptoError::UnpairedPeer)
        ));

        // Concurrent flood of wrong-code attempts cannot bypass MAX_PAIR_ATTEMPTS.
        let pairing = beta.service.handle().start_pairing().await.unwrap();
        let wrong_code = if pairing.code == "000000" {
            "111111"
        } else {
            "000000"
        };
        let mut flood = Vec::new();
        for _ in 0..8 {
            let handle = alpha.service.handle().clone();
            let wrong = wrong_code.to_owned();
            flood.push(async move {
                handle
                    .pair_with_address("127.0.0.1".to_owned(), beta_port, wrong)
                    .await
            });
        }
        let results = join_all(flood).await;
        let wrong_count = results
            .iter()
            .filter(|res| matches!(res, Err(ServiceError::Crypto(CryptoError::WrongCode))))
            .count();
        assert!(wrong_count <= MAX_PAIR_ATTEMPTS as usize);
        assert!(results.iter().all(Result::is_err));

        // Finish any remaining attempts up to lockout and verify the real code fails.
        for _ in wrong_count..(MAX_PAIR_ATTEMPTS as usize) {
            let _ = alpha
                .service
                .handle()
                .pair_with_address("127.0.0.1".to_owned(), beta_port, wrong_code.to_owned())
                .await;
        }
        let locked_out = alpha
            .service
            .handle()
            .pair_with_address("127.0.0.1".to_owned(), beta_port, pairing.code)
            .await;
        assert!(matches!(
            locked_out,
            Err(ServiceError::Crypto(
                CryptoError::NotPairing | CryptoError::TooManyAttempts
            ))
        ));
        assert_eq!(alpha.service.handle().list_paired_devices().len(), 0);
        assert_eq!(beta.service.handle().list_paired_devices().len(), 0);
    });
}

#[test]
fn unattended_pair_request_requires_local_approval_and_is_blocked_while_locked() {
    block_on(async {
        let alpha = TestNode::new("Alpha", DeviceKind::Laptop, true);
        let beta = TestNode::new("Beta", DeviceKind::Desktop, true);
        let beta_port = beta.service.handle().listen_port();
        let beta_events = beta.service.handle().subscribe();

        // While locked, incoming pair request is silently dropped.
        beta.service.handle().set_locked(true);
        let _ = alpha
            .service
            .handle()
            .request_pairing("127.0.0.1".to_owned(), beta_port)
            .await
            .unwrap();
        let while_locked =
            next_event_matching(
                &beta_events,
                Duration::from_millis(200),
                |event| match event {
                    ServiceEvent::PairingStateChanged { state, .. } if state == "requested" => {
                        Some(())
                    }
                    _ => None,
                },
            )
            .await;
        assert_eq!(while_locked, None);

        // Unlock and request pairing again: prompt arrives WITHOUT arming active pairing.
        beta.service.handle().set_locked(false);
        let outbound_id = alpha
            .service
            .handle()
            .request_pairing("127.0.0.1".to_owned(), beta_port)
            .await
            .unwrap();
        let pending_session_id =
            next_event_matching(&beta_events, Duration::from_secs(3), |event| match event {
                ServiceEvent::PairingStateChanged {
                    session_id,
                    state,
                    peer_name,
                } if state == "requested" => {
                    assert_eq!(peer_name, "Alpha");
                    Some(session_id.clone())
                }
                _ => None,
            })
            .await
            .expect("Beta should emit requested pairing prompt");

        // Attempting to pair before local user accepts MUST fail with NotPairing.
        let premature = alpha
            .service
            .handle()
            .confirm_pairing(outbound_id.clone(), "123456".to_owned())
            .await;
        assert!(matches!(
            premature,
            Err(ServiceError::Crypto(CryptoError::NotPairing))
        ));

        // Approval must also fail while locked.
        beta.service.handle().set_locked(true);
        assert!(matches!(
            beta.service
                .handle()
                .accept_pairing_request(pending_session_id.clone())
                .await,
            Err(ServiceError::Clipboard(ClipboardReject::Locked))
        ));
        beta.service.handle().set_locked(false);

        // Explicit local approval generates and arms the code, then confirmation succeeds.
        let armed = beta
            .service
            .handle()
            .accept_pairing_request(pending_session_id)
            .await
            .unwrap();
        let paired = alpha
            .service
            .handle()
            .confirm_pairing(outbound_id, armed.code)
            .await
            .unwrap();
        assert_eq!(paired.id, beta.service.handle().device_id());
    });
}

#[test]
fn disable_and_forget_immediately_teardown_live_sessions_and_abort_transfers() {
    block_on(async {
        let alpha = TestNode::new("Alpha", DeviceKind::Laptop, true);
        let beta = TestNode::new("Beta", DeviceKind::Desktop, true);
        pair_nodes(&alpha, &beta).await;

        let alpha_id = alpha.service.handle().device_id();
        let beta_id = beta.service.handle().device_id();
        alpha
            .service
            .handle()
            .connect_peer(beta_id.clone())
            .await
            .unwrap();
        let alpha_events = alpha.service.handle().subscribe();

        // Start a pending transfer on the live session, then disable Beta.
        let tx_id = alpha
            .service
            .handle()
            .send_link(
                beta_id.clone(),
                Some("https://example.org/live".to_owned()),
                None,
            )
            .await
            .unwrap();
        Timer::after(Duration::from_millis(100)).await;
        assert_eq!(alpha.service.handle().list_online_devices().len(), 1);

        beta.service
            .handle()
            .apply_config(Connectivity {
                enabled: false,
                device_name: "Beta".to_owned(),
                receive_dir: beta.receive_dir.to_string_lossy().into_owned(),
                ..Connectivity::default()
            })
            .await
            .unwrap();

        // Alpha must observe the socket close and the active transfer fail immediately.
        let failed =
            next_event_matching(&alpha_events, Duration::from_secs(3), |event| match event {
                ServiceEvent::TransferUpdated(rec)
                    if rec.id == tx_id && rec.state == TransferState::Failed =>
                {
                    Some(())
                }
                _ => None,
            })
            .await;
        assert_eq!(failed, Some(()));
        assert_eq!(alpha.service.handle().list_online_devices().len(), 0);
        assert_eq!(beta.service.handle().list_online_devices().len(), 0);

        // Re-enable Beta, reconnect, then forget Alpha on Beta -> live session tears down immediately.
        beta.service
            .handle()
            .apply_config(Connectivity {
                enabled: true,
                device_name: "Beta".to_owned(),
                receive_dir: beta.receive_dir.to_string_lossy().into_owned(),
                ..Connectivity::default()
            })
            .await
            .unwrap();
        let new_port = beta.service.handle().listen_port();
        assert_ne!(new_port, 0);
        // Re-pair after port change so Alpha knows Beta's fresh ephemeral port.
        pair_nodes(&alpha, &beta).await;
        alpha
            .service
            .handle()
            .connect_peer(beta_id.clone())
            .await
            .unwrap();
        assert_eq!(alpha.service.handle().list_online_devices().len(), 1);

        assert!(
            beta.service
                .handle()
                .forget_device(&alpha_id)
                .await
                .unwrap()
        );
        let dropped =
            next_event_matching(&alpha_events, Duration::from_secs(3), |event| match event {
                ServiceEvent::DevicesChanged
                    if alpha.service.handle().list_online_devices().is_empty() =>
                {
                    Some(())
                }
                _ => None,
            })
            .await;
        assert_eq!(dropped, Some(()));
        assert!(alpha.service.handle().connect_peer(beta_id).await.is_err());
    });
}

#[test]
fn loopback_single_file_with_ask_policy_and_collision_suffix() {
    block_on(async {
        let alpha = TestNode::new("Alpha", DeviceKind::Laptop, true);
        let beta = TestNode::new("Beta", DeviceKind::Desktop, true);
        pair_nodes(&alpha, &beta).await;

        let alpha_events = alpha.service.handle().subscribe();
        let beta_events = beta.service.handle().subscribe();
        let beta_id = beta.service.handle().device_id();

        let src_dir = tempfile::tempdir().unwrap();
        let report_path = src_dir.path().join("report.txt");
        let report_bytes = b"Quarterly report payload with real bytes".repeat(4000);
        fs::write(&report_path, &report_bytes).unwrap();

        fs::create_dir_all(&beta.receive_dir).unwrap();
        fs::write(beta.receive_dir.join("report.txt"), b"existing").unwrap();

        let tx_id = alpha
            .service
            .handle()
            .send_files(beta_id, vec![report_path])
            .await
            .unwrap();

        let pending =
            next_event_matching(&beta_events, Duration::from_secs(5), |event| match event {
                ServiceEvent::TransferUpdated(rec)
                    if rec.id == tx_id && rec.state == TransferState::PendingApproval =>
                {
                    Some(rec.clone())
                }
                _ => None,
            })
            .await
            .expect("Beta should receive pending approval offer");
        assert_eq!(pending.bytes_total, report_bytes.len() as u64);

        beta.service
            .handle()
            .accept_transfer(tx_id.clone())
            .await
            .unwrap();

        let done_beta =
            next_event_matching(&beta_events, Duration::from_secs(5), |event| match event {
                ServiceEvent::TransferUpdated(rec)
                    if rec.id == tx_id && rec.state == TransferState::Done =>
                {
                    Some(rec.clone())
                }
                _ => None,
            })
            .await
            .expect("Beta should finish file transfer");
        assert_eq!(
            done_beta.saved_paths[0],
            beta.receive_dir.join("report (2).txt")
        );
        assert_eq!(fs::read(&done_beta.saved_paths[0]).unwrap(), report_bytes);
        assert_eq!(
            fs::read(beta.receive_dir.join("report.txt")).unwrap(),
            b"existing"
        );

        let done_alpha =
            next_event_matching(&alpha_events, Duration::from_secs(5), |event| match event {
                ServiceEvent::TransferUpdated(rec)
                    if rec.id == tx_id && rec.state == TransferState::Done =>
                {
                    Some(rec.clone())
                }
                _ => None,
            })
            .await
            .expect("Alpha should receive completion");
        assert_eq!(done_alpha.files_done, 1);
    });
}

#[test]
fn loopback_recursive_folder_auto_accept_and_symlink_blocking() {
    block_on(async {
        let alpha = TestNode::new("Alpha", DeviceKind::Laptop, true);
        let beta = TestNode::new("Beta", DeviceKind::Desktop, true);
        pair_nodes(&alpha, &beta).await;

        let beta_events = beta.service.handle().subscribe();
        let beta_id = beta.service.handle().device_id();
        beta.service
            .handle()
            .set_device_policy(
                &alpha.service.handle().device_id(),
                FileSharePolicy::AutoAccept,
                ClipboardPolicy::Off,
                false,
            )
            .await
            .unwrap();

        let src_dir = tempfile::tempdir().unwrap();
        let folder = src_dir.path().join("Trip");
        fs::create_dir_all(folder.join("nested")).unwrap();
        fs::write(folder.join("a.txt"), b"file-a").unwrap();
        fs::write(folder.join("nested/b.txt"), b"file-b").unwrap();

        let folder_tx = alpha
            .service
            .handle()
            .send_files(beta_id.clone(), vec![folder])
            .await
            .unwrap();

        let folder_done =
            next_event_matching(&beta_events, Duration::from_secs(5), |event| match event {
                ServiceEvent::TransferUpdated(rec)
                    if rec.id == folder_tx && rec.state == TransferState::Done =>
                {
                    Some(rec.clone())
                }
                _ => None,
            })
            .await
            .expect("Beta should auto-accept folder transfer");
        assert_eq!(folder_done.kind, TransferKind::Folder);
        assert_eq!(folder_done.files_done, 2);
        assert_eq!(
            fs::read(beta.receive_dir.join("Trip/a.txt")).unwrap(),
            b"file-a"
        );
        assert_eq!(
            fs::read(beta.receive_dir.join("Trip/nested/b.txt")).unwrap(),
            b"file-b"
        );

        let evil_folder = src_dir.path().join("Evil");
        fs::create_dir(&evil_folder).unwrap();
        symlink(Path::new("/etc/hosts"), evil_folder.join("link")).unwrap();
        let symlink_err = alpha
            .service
            .handle()
            .send_files(beta_id, vec![evil_folder])
            .await;
        assert!(matches!(
            symlink_err,
            Err(ServiceError::Transfer(TransferError::UnsafeSymlink(_)))
        ));
    });
}

async fn send_frame(stream: &mut crypto::EncryptedStream, frame: Frame) {
    let (kind, payload) = frame.encode().expect("encode frame");
    stream
        .write_frame(kind, &payload)
        .await
        .expect("write frame");
}

async fn read_decision_for(stream: &mut crypto::EncryptedStream, tx_id: &str) -> DecisionKind {
    loop {
        let (kind, payload) = stream
            .read_frame(MAX_WIRE_FRAME_BYTES)
            .await
            .expect("read frame");
        if let Frame::TransferDecision(decision) =
            Frame::decode(kind, &payload).expect("decode frame")
            && decision.transfer_id == tx_id
        {
            return decision.decision;
        }
    }
}

async fn read_complete_for(stream: &mut crypto::EncryptedStream, tx_id: &str) -> bool {
    loop {
        let (kind, payload) = stream
            .read_frame(MAX_WIRE_FRAME_BYTES)
            .await
            .expect("read frame");
        if let Frame::TransferComplete(done) = Frame::decode(kind, &payload).expect("decode frame")
            && done.transfer_id == tx_id
        {
            return done.ok;
        }
    }
}

#[test]
fn loopback_wire_path_traversal_and_dir_complete_refused() {
    block_on(async {
        let alpha = TestNode::new("Alpha", DeviceKind::Laptop, true);
        let beta = TestNode::new("Beta", DeviceKind::Desktop, true);
        pair_nodes(&alpha, &beta).await;

        let alpha_id = alpha.service.handle().device_id();
        let beta_port = beta.service.handle().listen_port();
        beta.service
            .handle()
            .set_device_policy(
                &alpha_id,
                FileSharePolicy::AutoAccept,
                ClipboardPolicy::Off,
                false,
            )
            .await
            .unwrap();
        let (mut enc, _) = connect_raw_as(&alpha, beta_port).await.unwrap();

        // 1. Path traversal offer is declined.
        send_frame(
            &mut enc,
            Frame::TransferOffer(TransferOffer {
                transfer_id: "evil-traversal".to_owned(),
                kind: WireTransferKind::Files,
                title: "evil".to_owned(),
                total_bytes: 4,
                entries: vec![OfferEntry {
                    relative_path: "../escaped.txt".to_owned(),
                    size: 4,
                    is_dir: false,
                }],
                link_url: None,
                link_text: None,
            }),
        )
        .await;
        assert_eq!(
            read_decision_for(&mut enc, "evil-traversal").await,
            DecisionKind::Decline
        );
        assert!(
            !beta
                .receive_dir
                .parent()
                .unwrap()
                .join("escaped.txt")
                .exists()
        );

        // 2. Directory entry FileComplete with size == 0 is refused.
        send_frame(
            &mut enc,
            Frame::TransferOffer(TransferOffer {
                transfer_id: "dir-complete".to_owned(),
                kind: WireTransferKind::Folder,
                title: "Dir".to_owned(),
                total_bytes: 4,
                entries: vec![
                    OfferEntry {
                        relative_path: "Dir".to_owned(),
                        size: 0,
                        is_dir: true,
                    },
                    OfferEntry {
                        relative_path: "Dir/a.txt".to_owned(),
                        size: 4,
                        is_dir: false,
                    },
                ],
                link_url: None,
                link_text: None,
            }),
        )
        .await;
        assert_eq!(
            read_decision_for(&mut enc, "dir-complete").await,
            DecisionKind::Accept
        );
        send_frame(
            &mut enc,
            Frame::FileComplete(FileComplete {
                transfer_id: "dir-complete".to_owned(),
                entry_index: 0,
                sha256_hex: hex::encode(Sha256::digest(b"")),
            }),
        )
        .await;
        assert!(!read_complete_for(&mut enc, "dir-complete").await);
    });
}

#[test]
fn loopback_duplicate_entry_replay_refused() {
    block_on(async {
        let alpha = TestNode::new("Alpha", DeviceKind::Laptop, true);
        let beta = TestNode::new("Beta", DeviceKind::Desktop, true);
        pair_nodes(&alpha, &beta).await;

        let alpha_id = alpha.service.handle().device_id();
        let beta_port = beta.service.handle().listen_port();
        beta.service
            .handle()
            .set_device_policy(
                &alpha_id,
                FileSharePolicy::AutoAccept,
                ClipboardPolicy::Off,
                false,
            )
            .await
            .unwrap();

        let (mut enc_alpha, _) = connect_raw_as(&alpha, beta_port).await.unwrap();
        send_frame(
            &mut enc_alpha,
            Frame::TransferOffer(TransferOffer {
                transfer_id: "dup-entry".to_owned(),
                kind: WireTransferKind::Files,
                title: "dup".to_owned(),
                total_bytes: 8,
                entries: vec![
                    OfferEntry {
                        relative_path: "one.txt".to_owned(),
                        size: 4,
                        is_dir: false,
                    },
                    OfferEntry {
                        relative_path: "two.txt".to_owned(),
                        size: 4,
                        is_dir: false,
                    },
                ],
                link_url: None,
                link_text: None,
            }),
        )
        .await;
        assert_eq!(
            read_decision_for(&mut enc_alpha, "dup-entry").await,
            DecisionKind::Accept
        );
        let digest_abcd = hex::encode(Sha256::digest(b"abcd"));
        for frame in [
            Frame::FileChunk(FileChunk {
                transfer_id: "dup-entry".to_owned(),
                entry_index: 0,
                offset: 0,
                data: b"abcd".to_vec(),
            }),
            Frame::FileComplete(FileComplete {
                transfer_id: "dup-entry".to_owned(),
                entry_index: 0,
                sha256_hex: digest_abcd,
            }),
            Frame::FileChunk(FileChunk {
                transfer_id: "dup-entry".to_owned(),
                entry_index: 0,
                offset: 0,
                data: b"abcd".to_vec(),
            }),
        ] {
            send_frame(&mut enc_alpha, frame).await;
        }
        assert!(!read_complete_for(&mut enc_alpha, "dup-entry").await);
    });
}

#[test]
fn loopback_cross_peer_transfer_hijack_refused() {
    block_on(async {
        let alpha = TestNode::new("Alpha", DeviceKind::Laptop, true);
        let gamma = TestNode::new("Gamma", DeviceKind::Phone, true);
        let beta = TestNode::new("Beta", DeviceKind::Desktop, true);
        pair_nodes(&alpha, &beta).await;
        pair_nodes(&gamma, &beta).await;

        let beta_port = beta.service.handle().listen_port();
        let beta_events = beta.service.handle().subscribe();
        let beta_id = beta.service.handle().device_id();
        let alpha_tx = alpha
            .service
            .handle()
            .send_link(beta_id, Some("https://example.org/safe".to_owned()), None)
            .await
            .unwrap();
        next_event_matching(&beta_events, Duration::from_secs(3), |event| match event {
            ServiceEvent::TransferUpdated(rec)
                if rec.id == alpha_tx && rec.state == TransferState::PendingApproval =>
            {
                Some(())
            }
            _ => None,
        })
        .await
        .expect("Beta sees Alpha's pending link");

        let (mut enc_gamma, _) = connect_raw_as(&gamma, beta_port).await.unwrap();
        for spoof in [
            Frame::TransferDecision(TransferDecision {
                transfer_id: alpha_tx.clone(),
                decision: DecisionKind::Cancel,
                reason: Some("spoof".to_owned()),
            }),
            Frame::TransferComplete(TransferComplete {
                transfer_id: alpha_tx.clone(),
                ok: false,
                error: Some("spoof".to_owned()),
            }),
        ] {
            send_frame(&mut enc_gamma, spoof).await;
        }
        Timer::after(Duration::from_millis(150)).await;
        assert_eq!(
            beta.service.handle().transfer(&alpha_tx).unwrap().state,
            TransferState::PendingApproval
        );
        beta.service
            .handle()
            .accept_transfer(alpha_tx.clone())
            .await
            .unwrap();
        assert_eq!(
            beta.service.handle().transfer(&alpha_tx).unwrap().state,
            TransferState::Done
        );
    });
}

#[test]
fn loopback_dual_stack_ipv6_listener_accepts_ipv6_and_ipv4_peers() {
    block_on(async {
        let dual_addr = SocketAddr::V6(SocketAddrV6::new(Ipv6Addr::UNSPECIFIED, 0, 0, 0));
        let beta = TestNode::with_bind("DualBeta", DeviceKind::Desktop, true, dual_addr);
        let alpha_v6 = TestNode::new("AlphaV6", DeviceKind::Laptop, true);
        let alpha_v4 = TestNode::new("AlphaV4", DeviceKind::Phone, true);

        // Pair over IPv6 loopback `[::1]` (mirrors Tailscale IPv6 peering).
        pair_nodes_at(&alpha_v6, &beta, "::1").await;
        // Also pair an IPv4 peer over `127.0.0.1` against the same dual-stack socket.
        pair_nodes_at(&alpha_v4, &beta, "127.0.0.1").await;

        let beta_events = beta.service.handle().subscribe();
        let beta_id = beta.service.handle().device_id();
        alpha_v6
            .service
            .handle()
            .connect_peer(beta_id.clone())
            .await
            .unwrap();
        alpha_v4
            .service
            .handle()
            .connect_peer(beta_id)
            .await
            .unwrap();
        if beta.service.handle().list_online_devices().len() < 2 {
            let ready =
                next_event_matching(&beta_events, Duration::from_secs(3), |event| match event {
                    ServiceEvent::DevicesChanged
                        if beta.service.handle().list_online_devices().len() == 2 =>
                    {
                        Some(())
                    }
                    _ => None,
                })
                .await;
            assert_eq!(ready, Some(()));
        }
        assert_eq!(beta.service.handle().list_online_devices().len(), 2);
    });
}

#[test]
fn loopback_link_transfer_and_deny() {
    block_on(async {
        let alpha = TestNode::new("Alpha", DeviceKind::Laptop, true);
        let beta = TestNode::new("Beta", DeviceKind::Desktop, true);
        pair_nodes(&alpha, &beta).await;

        let alpha_events = alpha.service.handle().subscribe();
        let beta_events = beta.service.handle().subscribe();
        let beta_id = beta.service.handle().device_id();

        let denied_tx = alpha
            .service
            .handle()
            .send_link(
                beta_id.clone(),
                Some("https://example.org/skip".to_owned()),
                None,
            )
            .await
            .unwrap();
        next_event_matching(&beta_events, Duration::from_secs(5), |event| match event {
            ServiceEvent::TransferUpdated(rec)
                if rec.id == denied_tx && rec.state == TransferState::PendingApproval =>
            {
                Some(())
            }
            _ => None,
        })
        .await
        .expect("Beta sees pending link");
        beta.service
            .handle()
            .deny_transfer(denied_tx.clone())
            .await
            .unwrap();
        next_event_matching(&alpha_events, Duration::from_secs(5), |event| match event {
            ServiceEvent::TransferUpdated(rec)
                if rec.id == denied_tx && rec.state == TransferState::Declined =>
            {
                Some(())
            }
            _ => None,
        })
        .await
        .expect("Alpha observes decline");

        let link_tx = alpha
            .service
            .handle()
            .send_link(
                beta_id,
                Some("https://example.org/meridian".to_owned()),
                Some("Release notes".to_owned()),
            )
            .await
            .unwrap();
        next_event_matching(&beta_events, Duration::from_secs(5), |event| match event {
            ServiceEvent::TransferUpdated(rec)
                if rec.id == link_tx && rec.state == TransferState::PendingApproval =>
            {
                Some(())
            }
            _ => None,
        })
        .await
        .expect("Beta sees second pending link");
        beta.service
            .handle()
            .accept_transfer(link_tx.clone())
            .await
            .unwrap();
        let done = beta.service.handle().transfer(&link_tx).unwrap();
        assert_eq!(done.state, TransferState::Done);
        assert_eq!(done.kind, TransferKind::Link);
        assert_eq!(
            done.link_url.as_deref(),
            Some("https://example.org/meridian")
        );
    });
}

#[test]
fn loopback_clipboard_secret_suppression_and_echo_loop_guard() {
    block_on(async {
        let alpha = TestNode::new("Alpha", DeviceKind::Laptop, true);
        let beta = TestNode::new("Beta", DeviceKind::Desktop, true);
        pair_nodes(&alpha, &beta).await;

        let alpha_id = alpha.service.handle().device_id();
        let beta_id = beta.service.handle().device_id();
        alpha
            .service
            .handle()
            .set_device_policy(&beta_id, FileSharePolicy::Ask, ClipboardPolicy::Both, false)
            .await
            .unwrap();
        beta.service
            .handle()
            .set_device_policy(
                &alpha_id,
                FileSharePolicy::Ask,
                ClipboardPolicy::Both,
                false,
            )
            .await
            .unwrap();
        alpha.service.handle().connect_peer(beta_id).await.unwrap();

        let alpha_events = alpha.service.handle().subscribe();
        let beta_events = beta.service.handle().subscribe();

        // Secret-marked offer is dropped before hitting the wire.
        let secret_err = alpha
            .service
            .handle()
            .push_clipboard(
                vec![MIME_TEXT_UTF8.to_owned(), SECRET_HINT_MIME.to_owned()],
                Some(b"secret".to_vec()),
                MIME_TEXT_UTF8.to_owned(),
                b"super-secret-password".to_vec(),
            )
            .await;
        assert!(matches!(
            secret_err,
            Err(ServiceError::Clipboard(ClipboardReject::Secret))
        ));

        // Normal text syncs A -> B and echoing on B produces zero loop traffic to A.
        let sent = alpha
            .service
            .handle()
            .push_clipboard(
                vec![MIME_TEXT_UTF8.to_owned()],
                None,
                MIME_TEXT_UTF8.to_owned(),
                b"hello clipboard".to_vec(),
            )
            .await
            .unwrap();
        assert_eq!(sent, 1);

        let received =
            next_event_matching(&beta_events, Duration::from_secs(5), |event| match event {
                ServiceEvent::ClipboardReceived {
                    peer_id,
                    mime_type,
                    bytes,
                    ..
                } => Some((peer_id.clone(), mime_type.clone(), bytes.clone())),
                _ => None,
            })
            .await
            .expect("Beta should receive clipboard text");
        assert_eq!(
            received,
            (
                alpha_id,
                MIME_TEXT_UTF8.to_owned(),
                b"hello clipboard".to_vec()
            )
        );

        let echoed = beta
            .service
            .handle()
            .push_clipboard(
                vec![MIME_TEXT_UTF8.to_owned()],
                None,
                MIME_TEXT_UTF8.to_owned(),
                b"hello clipboard".to_vec(),
            )
            .await
            .unwrap();
        assert_eq!(echoed, 0);
        let loop_event = next_event_matching(&alpha_events, Duration::from_millis(250), |event| {
            matches!(event, ServiceEvent::ClipboardReceived { .. }).then_some(())
        })
        .await;
        assert_eq!(loop_event, None);
    });
}

#[test]
fn loopback_clipboard_png_sync_and_lock_pause() {
    block_on(async {
        let alpha = TestNode::new("Alpha", DeviceKind::Laptop, true);
        let beta = TestNode::new("Beta", DeviceKind::Desktop, true);
        pair_nodes(&alpha, &beta).await;

        let alpha_id = alpha.service.handle().device_id();
        let beta_id = beta.service.handle().device_id();
        alpha
            .service
            .handle()
            .set_device_policy(&beta_id, FileSharePolicy::Ask, ClipboardPolicy::Both, false)
            .await
            .unwrap();
        beta.service
            .handle()
            .set_device_policy(
                &alpha_id,
                FileSharePolicy::Ask,
                ClipboardPolicy::Both,
                false,
            )
            .await
            .unwrap();
        alpha.service.handle().connect_peer(beta_id).await.unwrap();
        let beta_events = beta.service.handle().subscribe();

        let png_bytes = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 1, 2, 3, 4];
        let sent_png = alpha
            .service
            .handle()
            .push_clipboard(
                vec![MIME_PNG.to_owned()],
                None,
                MIME_PNG.to_owned(),
                png_bytes.clone(),
            )
            .await
            .unwrap();
        assert_eq!(sent_png, 1);

        let recv_png =
            next_event_matching(&beta_events, Duration::from_secs(5), |event| match event {
                ServiceEvent::ClipboardReceived {
                    mime_type, bytes, ..
                } if mime_type == MIME_PNG => Some(bytes.clone()),
                _ => None,
            })
            .await
            .expect("Beta should receive PNG clipboard update");
        assert_eq!(recv_png, png_bytes);

        // Locking Beta drops incoming clipboard sync; locking Alpha blocks outbound.
        beta.service.handle().set_locked(true);
        let _ = alpha
            .service
            .handle()
            .push_clipboard(
                vec![MIME_TEXT_UTF8.to_owned()],
                None,
                MIME_TEXT_UTF8.to_owned(),
                b"while beta locked".to_vec(),
            )
            .await
            .unwrap();
        let blocked = next_event_matching(&beta_events, Duration::from_millis(250), |event| {
            matches!(event, ServiceEvent::ClipboardReceived { .. }).then_some(())
        })
        .await;
        assert_eq!(blocked, None);

        alpha.service.handle().set_locked(true);
        let locked_err = alpha
            .service
            .handle()
            .push_clipboard(
                vec![MIME_TEXT_UTF8.to_owned()],
                None,
                MIME_TEXT_UTF8.to_owned(),
                b"while alpha locked".to_vec(),
            )
            .await;
        assert!(matches!(
            locked_err,
            Err(ServiceError::Clipboard(ClipboardReject::Locked))
        ));
    });
}

#[test]
fn loopback_pairing_connects_session_immediately_for_both_sides() {
    block_on(async {
        let alpha = TestNode::new("Alpha", DeviceKind::Laptop, true);
        let beta = TestNode::new("Beta", DeviceKind::Desktop, true);
        let alpha_events = alpha.service.handle().subscribe();
        let beta_events = beta.service.handle().subscribe();

        pair_nodes(&alpha, &beta).await;

        if alpha.service.handle().list_online_devices().is_empty() {
            let ready =
                next_event_matching(&alpha_events, Duration::from_secs(2), |event| match event {
                    ServiceEvent::DevicesChanged
                        if !alpha.service.handle().list_online_devices().is_empty() =>
                    {
                        Some(())
                    }
                    _ => None,
                })
                .await;
            assert_eq!(ready, Some(()), "Alpha should become online after pairing");
        }
        if beta.service.handle().list_online_devices().is_empty() {
            let ready =
                next_event_matching(&beta_events, Duration::from_secs(2), |event| match event {
                    ServiceEvent::DevicesChanged
                        if !beta.service.handle().list_online_devices().is_empty() =>
                    {
                        Some(())
                    }
                    _ => None,
                })
                .await;
            assert_eq!(ready, Some(()), "Beta should become online after pairing");
        }
        assert_eq!(alpha.service.handle().list_online_devices().len(), 1);
        assert_eq!(beta.service.handle().list_online_devices().len(), 1);
    });
}

fn clone_restarted_store(
    from_dir: &std::path::Path,
    to_dir: &std::path::Path,
    device: &meridian_paired::PairedDevice,
) {
    PairedStore::in_directory(to_dir.to_path_buf())
        .save(device)
        .expect("save paired peer for restarted node");
    std::fs::copy(from_dir.join("identity"), to_dir.join("identity"))
        .expect("copy node identity for restarted store");
}

#[test]
fn loopback_paired_lan_peer_connects_automatically_on_startup() {
    block_on(async {
        let alpha_root = tempfile::tempdir().expect("tempdir");
        let alpha_paired_dir = alpha_root.path().join("paired");
        let alpha_restarted_dir = alpha_root.path().join("paired-restarted");
        let alpha_receive_dir = alpha_root.path().join("receive");
        let beta = TestNode::new("Beta", DeviceKind::Desktop, true);
        let beta_port = beta.service.handle().listen_port();
        let beta_id = beta.service.handle().device_id();

        let spawn_alpha = |paired_dir: std::path::PathBuf| {
            let store = PairedStore::in_directory(paired_dir);
            let config = Connectivity {
                enabled: true,
                device_name: "Alpha".to_owned(),
                receive_dir: alpha_receive_dir.to_string_lossy().into_owned(),
                ..Connectivity::default()
            };
            ThreadedService::spawn(ServiceOptions {
                store,
                config,
                device_kind: DeviceKind::Laptop,
                bind_addr: SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)),
                enable_mdns: false,
                enable_tailscale_probe: false,
            })
            .expect("spawn Alpha")
        };

        // Pair Alpha and Beta, then shut down Alpha while preserving its trust store
        // with Beta's exact loopback port in a fresh directory so an in-flight
        // touch_seen from alpha_initial cannot overwrite the saved loopback port.
        let alpha_initial = spawn_alpha(alpha_paired_dir.clone());
        let pairing = beta.service.handle().start_pairing().await.unwrap();
        let mut device = alpha_initial
            .handle()
            .pair_with_address("127.0.0.1".to_owned(), beta_port, pairing.code)
            .await
            .unwrap();
        drop(alpha_initial);

        device.lan_addresses = vec![format!("127.0.0.1:{beta_port}")];
        clone_restarted_store(&alpha_paired_dir, &alpha_restarted_dir, &device);

        // Starting a fresh Alpha instance must auto-connect to Beta without manual connect_peer.
        let alpha_restarted = spawn_alpha(alpha_restarted_dir);
        let alpha_events = alpha_restarted.handle().subscribe();
        if alpha_restarted.handle().list_online_devices().is_empty() {
            let ready =
                next_event_matching(&alpha_events, Duration::from_secs(3), |event| match event {
                    ServiceEvent::DevicesChanged
                        if !alpha_restarted.handle().list_online_devices().is_empty() =>
                    {
                        Some(())
                    }
                    _ => None,
                })
                .await;
            assert_eq!(ready, Some(()), "Alpha should auto-connect on startup");
        }
        let online = alpha_restarted.handle().list_online_devices();
        assert_eq!(online.len(), 1);
        assert_eq!(online[0].device.id, beta_id);
    });
}

#[test]
fn loopback_ensure_session_skips_unreachable_addresses_and_falls_back() {
    block_on(async {
        let alpha_root = tempfile::tempdir().expect("tempdir");
        let alpha_paired_dir = alpha_root.path().join("paired");
        let alpha_restarted_dir = alpha_root.path().join("paired-restarted");
        let alpha_receive_dir = alpha_root.path().join("receive");
        let beta = TestNode::new("Beta", DeviceKind::Desktop, true);
        let beta_port = beta.service.handle().listen_port();
        let beta_id = beta.service.handle().device_id();

        // Reserve a closed localhost port to simulate a dead virtual bridge address ahead
        // of the reachable LAN address.
        let dead_listener =
            TcpListener::bind(SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))).unwrap();
        let dead_addr = dead_listener.local_addr().unwrap();
        drop(dead_listener);

        let spawn_alpha = |paired_dir: std::path::PathBuf, enabled: bool| {
            let store = PairedStore::in_directory(paired_dir);
            let config = Connectivity {
                enabled,
                device_name: "Alpha".to_owned(),
                receive_dir: alpha_receive_dir.to_string_lossy().into_owned(),
                ..Connectivity::default()
            };
            ThreadedService::spawn(ServiceOptions {
                store,
                config,
                device_kind: DeviceKind::Laptop,
                bind_addr: SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)),
                enable_mdns: false,
                enable_tailscale_probe: false,
            })
            .expect("spawn Alpha")
        };

        let alpha_initial = spawn_alpha(alpha_paired_dir.clone(), true);
        let pairing = beta.service.handle().start_pairing().await.unwrap();
        let mut device = alpha_initial
            .handle()
            .pair_with_address("127.0.0.1".to_owned(), beta_port, pairing.code)
            .await
            .unwrap();
        drop(alpha_initial);

        device.lan_addresses = vec![dead_addr.to_string(), format!("127.0.0.1:{beta_port}")];
        clone_restarted_store(&alpha_paired_dir, &alpha_restarted_dir, &device);

        let alpha_restarted = spawn_alpha(alpha_restarted_dir, true);
        alpha_restarted
            .handle()
            .connect_peer(beta_id.clone())
            .await
            .expect("connect_peer should skip the dead address and connect to the live one");
        let online = alpha_restarted.handle().list_online_devices();
        assert_eq!(online.len(), 1);
        assert_eq!(online[0].device.id, beta_id);
        assert_eq!(online[0].port, beta_port);
    });
}

#[test]
fn loopback_concurrent_connect_peer_deduplicates_in_flight_dials() {
    block_on(async {
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };

        let root = tempfile::tempdir().expect("tempdir");
        let paired_dir = root.path().join("paired");
        let peer_root = tempfile::tempdir().expect("peer tempdir");
        let peer_identity =
            Identity::load(&PairedStore::in_directory(peer_root.path().join("paired")))
                .expect("peer identity");

        // Custom counting listener that holds the TCP socket briefly before closing so
        // concurrent connect_peer calls overlap while the first dial is in flight.
        let listener =
            TcpListener::bind(SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))).unwrap();
        let listener_addr = listener.local_addr().unwrap();
        let accepts = Arc::new(AtomicUsize::new(0));
        let accepts_bg = Arc::clone(&accepts);
        let server_thread = std::thread::spawn(move || {
            listener.set_nonblocking(true).unwrap();
            let deadline = std::time::Instant::now() + Duration::from_millis(600);
            let mut held = Vec::new();
            while std::time::Instant::now() < deadline {
                match listener.accept() {
                    Ok((stream, _)) => {
                        accepts_bg.fetch_add(1, Ordering::AcqRel);
                        held.push(stream);
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
            drop(held);
        });

        let mut peer_device = meridian_paired::PairedDevice::new(
            peer_identity.public_key(),
            "SlowPeer",
            DeviceKind::Desktop,
        );
        peer_device.lan_addresses = vec![listener_addr.to_string()];
        let store = PairedStore::in_directory(paired_dir);
        store.save(&peer_device).expect("save peer");

        let alpha = ThreadedService::spawn(ServiceOptions {
            store,
            config: Connectivity {
                enabled: true,
                device_name: "Alpha".to_owned(),
                ..Connectivity::default()
            },
            device_kind: DeviceKind::Laptop,
            bind_addr: SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)),
            enable_mdns: false,
            enable_tailscale_probe: false,
        })
        .expect("spawn Alpha");

        let calls: Vec<_> = (0..6)
            .map(|_| alpha.handle().connect_peer(peer_device.id.clone()))
            .collect();
        let results = join_all(calls).await;
        assert!(results.iter().all(Result::is_err));
        server_thread.join().unwrap();
        assert_eq!(
            accepts.load(Ordering::Acquire),
            1,
            "6 concurrent connect_peer calls must produce only 1 TCP dial"
        );
    });
}

#[test]
fn single_wrong_code_invalidates_session_and_retry_uses_fresh_code() {
    block_on(async {
        let alpha = TestNode::new("Alpha", DeviceKind::Laptop, true);
        let beta = TestNode::new("Beta", DeviceKind::Desktop, true);
        let beta_port = beta.service.handle().listen_port();
        let beta_events = beta.service.handle().subscribe();

        let outbound_1 = alpha
            .service
            .handle()
            .request_pairing("127.0.0.1".to_owned(), beta_port)
            .await
            .expect("first pair request");
        let pending_1 =
            next_event_matching(&beta_events, Duration::from_secs(3), |event| match event {
                ServiceEvent::PairingStateChanged {
                    session_id, state, ..
                } if state == "requested" => Some(session_id.clone()),
                _ => None,
            })
            .await
            .expect("Beta receives first request");
        let armed_1 = beta
            .service
            .handle()
            .accept_pairing_request(pending_1)
            .await
            .expect("accept first request");
        let wrong_code = if armed_1.code == "000000" {
            "111111"
        } else {
            "000000"
        };

        // One wrong attempt must immediately invalidate the pairing session.
        let first_err = alpha
            .service
            .handle()
            .confirm_pairing(outbound_1, wrong_code.to_owned())
            .await;
        assert!(matches!(
            first_err,
            Err(ServiceError::Crypto(CryptoError::WrongCode))
        ));
        let failed_event =
            next_event_matching(&beta_events, Duration::from_secs(2), |event| match event {
                ServiceEvent::PairingStateChanged {
                    session_id, state, ..
                } if session_id == &armed_1.session_id && state == "failed" => Some(()),
                _ => None,
            })
            .await;
        assert_eq!(
            failed_event,
            Some(()),
            "single wrong code must immediately close the active pairing session"
        );

        // Reusing the old code after one wrong attempt must be rejected.
        let reuse = alpha
            .service
            .handle()
            .pair_with_address("127.0.0.1".to_owned(), beta_port, armed_1.code)
            .await;
        assert!(matches!(
            reuse,
            Err(ServiceError::Crypto(
                CryptoError::NotPairing | CryptoError::TooManyAttempts
            ))
        ));

        // Requesting a fresh code right away succeeds (cooldown reset after failed accepted session).
        let outbound_2 = alpha
            .service
            .handle()
            .request_pairing("127.0.0.1".to_owned(), beta_port)
            .await
            .expect("second pair request");
        let pending_2 =
            next_event_matching(&beta_events, Duration::from_secs(3), |event| match event {
                ServiceEvent::PairingStateChanged {
                    session_id, state, ..
                } if state == "requested" => Some(session_id.clone()),
                _ => None,
            })
            .await
            .expect("Beta receives retry request immediately");
        let armed_2 = beta
            .service
            .handle()
            .accept_pairing_request(pending_2)
            .await
            .expect("accept second request");
        let paired = alpha
            .service
            .handle()
            .confirm_pairing(outbound_2, armed_2.code)
            .await
            .expect("confirm with fresh code succeeds");
        assert_eq!(paired.id, beta.service.handle().device_id());
    });
}

#[test]
fn junk_pair_connections_do_not_burn_active_pairing_attempt() {
    use futures_util::{AsyncReadExt as _, AsyncWriteExt as _};

    block_on(async {
        let alpha = TestNode::new("Alpha", DeviceKind::Laptop, true);
        let beta = TestNode::new("Beta", DeviceKind::Desktop, true);
        let beta_port = beta.service.handle().listen_port();
        let beta_addr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, beta_port));

        let pairing = beta
            .service
            .handle()
            .start_pairing()
            .await
            .expect("start pairing");

        // 1. 1-byte MODE_PAIR followed by immediate EOF.
        {
            let mut s = Async::<TcpStream>::connect(beta_addr).await.unwrap();
            s.write_all(&[crypto::MODE_PAIR]).await.unwrap();
            s.flush().await.unwrap();
        }
        // 2. MODE_PAIR followed by truncated msg_a packet.
        {
            let mut s = Async::<TcpStream>::connect(beta_addr).await.unwrap();
            s.write_all(&[crypto::MODE_PAIR, 0x00, 33, b'A', 0x01, 0x02])
                .await
                .unwrap();
            s.flush().await.unwrap();
        }
        // 3. MODE_PAIR followed by wrong-side-prefix 33-byte msg_a.
        {
            let mut s = Async::<TcpStream>::connect(beta_addr).await.unwrap();
            let mut payload = vec![crypto::MODE_PAIR, 0x00, 33];
            payload.extend_from_slice(&[b'B'; 33]);
            s.write_all(&payload).await.unwrap();
            s.flush().await.unwrap();
            let mut buf = [0_u8; 1];
            let _ = s.read(&mut buf).await;
        }
        // 4. MODE_PAIR followed by non-point 33-byte msg_a (y = 2 is not on Ed25519).
        {
            let mut s = Async::<TcpStream>::connect(beta_addr).await.unwrap();
            let mut payload = vec![crypto::MODE_PAIR, 0x00, 33, b'A', 0x02];
            payload.extend_from_slice(&[0x00_u8; 31]);
            s.write_all(&payload).await.unwrap();
            s.flush().await.unwrap();
            let mut buf = [0_u8; 1];
            let _ = s.read(&mut buf).await;
        }

        Timer::after(Duration::from_millis(100)).await;

        let paired = alpha
            .service
            .handle()
            .pair_with_address("127.0.0.1".to_owned(), beta_port, pairing.code)
            .await;
        assert!(
            paired.is_ok(),
            "junk MODE_PAIR probes must not cancel the active pairing session: {paired:?}"
        );

        // A real peer with a wrong code must still consume the single attempt and lock out retries.
        let second = beta
            .service
            .handle()
            .start_pairing()
            .await
            .expect("start second pairing");
        let wrong_code = if second.code == "000000" {
            "111111"
        } else {
            "000000"
        };
        let stranger = TestNode::new("Stranger", DeviceKind::Phone, true);
        let wrong_err = stranger
            .service
            .handle()
            .pair_with_address("127.0.0.1".to_owned(), beta_port, wrong_code.to_owned())
            .await;
        assert!(matches!(
            wrong_err,
            Err(ServiceError::Crypto(CryptoError::WrongCode))
        ));
        let locked_err = stranger
            .service
            .handle()
            .pair_with_address("127.0.0.1".to_owned(), beta_port, second.code)
            .await;
        assert!(matches!(
            locked_err,
            Err(ServiceError::Crypto(
                CryptoError::NotPairing | CryptoError::TooManyAttempts
            ))
        ));
    });
}

#[test]
fn silent_connection_drops_after_mode_timeout_and_per_ip_cap_isolates_peers() {
    use futures_util::AsyncReadExt as _;

    block_on(async {
        let beta = TestNode::with_bind(
            "Beta",
            DeviceKind::Desktop,
            true,
            SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0)),
        );
        let beta_port = beta.service.handle().listen_port();
        let target = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, beta_port));

        let connect_from = |local_ip: Ipv4Addr| -> Async<TcpStream> {
            let sock = rustix::net::socket_with(
                rustix::net::AddressFamily::INET,
                rustix::net::SocketType::STREAM,
                rustix::net::SocketFlags::CLOEXEC,
                None,
            )
            .expect("socket");
            rustix::net::bind(
                &sock,
                &rustix::net::SocketAddrAny::from(SocketAddr::V4(SocketAddrV4::new(local_ip, 0))),
            )
            .expect("bind local loopback IP");
            rustix::net::connect(&sock, &rustix::net::SocketAddrAny::from(target))
                .expect("connect");
            let std_stream = TcpStream::from(sock);
            std_stream.set_nonblocking(true).expect("nonblocking");
            Async::new(std_stream).expect("async tcp")
        };

        // Hold all 4 per-IP pending handshake slots from 127.0.0.1 without sending any bytes.
        let started = std::time::Instant::now();
        let mut held: Vec<Async<TcpStream>> =
            (0..4).map(|_| connect_from(Ipv4Addr::LOCALHOST)).collect();
        Timer::after(Duration::from_millis(50)).await;

        // A 5th connection from 127.0.0.1 must be dropped immediately by the per-IP cap.
        let mut fifth = connect_from(Ipv4Addr::LOCALHOST);
        let mut byte = [0_u8; 1];
        let fifth_read = fifth.read(&mut byte);
        let fast_limit = Timer::after(Duration::from_millis(500));
        pin_mut!(fifth_read, fast_limit);
        match select(fifth_read, fast_limit).await {
            Either::Left((Ok(0) | Err(_), _)) => {}
            other => panic!("5th pending connection from same IP must drop immediately: {other:?}"),
        }

        // A second IP (127.0.0.2) must still complete pairing while 127.0.0.1 is saturated.
        let pairing = beta
            .service
            .handle()
            .start_pairing()
            .await
            .expect("start pairing");
        let other_dir = tempfile::tempdir().expect("tempdir");
        let other_id = Identity::load_in(other_dir.path()).expect("identity");
        let other_hello = crypto::PairHello {
            name: "OtherIP".to_owned(),
            kind: DeviceKind::Laptop,
            listen_port: 0,
        };
        let other_stream = connect_from(Ipv4Addr::new(127, 0, 0, 2));
        let paired =
            crypto::pair_initiate(other_stream, &other_id, &other_hello, &pairing.code).await;
        assert!(
            paired.is_ok(),
            "distinct peer IP must not be starved by 127.0.0.1's pending cap: {paired:?}"
        );

        // Silent sockets must be dropped by MODE_BYTE_TIMEOUT (3 s), well before HANDSHAKE_TIMEOUT (15 s).
        let read_eof = held[0].read(&mut byte);
        let timeout_budget = Timer::after(Duration::from_secs(6));
        pin_mut!(read_eof, timeout_budget);
        match select(read_eof, timeout_budget).await {
            Either::Left((Ok(0) | Err(_), _)) => {}
            other => panic!("silent socket was not closed after MODE_BYTE_TIMEOUT: {other:?}"),
        }
        assert!(
            started.elapsed() < Duration::from_secs(6),
            "silent socket should close around 3s MODE_BYTE_TIMEOUT, elapsed {:?}",
            started.elapsed()
        );
    });
}

fn connect_from_local(local_ip: Ipv4Addr, target: SocketAddr) -> Async<TcpStream> {
    let sock = rustix::net::socket_with(
        rustix::net::AddressFamily::INET,
        rustix::net::SocketType::STREAM,
        rustix::net::SocketFlags::CLOEXEC,
        None,
    )
    .expect("socket");
    rustix::net::bind(
        &sock,
        &rustix::net::SocketAddrAny::from(SocketAddr::V4(SocketAddrV4::new(local_ip, 0))),
    )
    .expect("bind local loopback IP");
    rustix::net::connect(&sock, &rustix::net::SocketAddrAny::from(target)).expect("connect");
    let std_stream = TcpStream::from(sock);
    std_stream.set_nonblocking(true).expect("nonblocking");
    Async::new(std_stream).expect("async tcp")
}

#[test]
fn malformed_pair_request_does_not_poison_cooldown_and_buckets_isolate_peers() {
    use futures_util::AsyncWriteExt as _;

    block_on(async {
        let alpha = TestNode::new("Alpha", DeviceKind::Laptop, true);
        let beta = TestNode::with_bind(
            "Beta",
            DeviceKind::Desktop,
            true,
            SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0)),
        );
        let beta_port = beta.service.handle().listen_port();
        let beta_addr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, beta_port));
        let beta_events = beta.service.handle().subscribe();

        // Aborted and malformed MODE_PAIR_REQUEST probes must not poison cooldown.
        for payload in [
            vec![crypto::MODE_PAIR_REQUEST],
            vec![
                crypto::MODE_PAIR_REQUEST,
                0x00,
                0x04,
                b'n',
                b'o',
                b'p',
                b'e',
            ],
        ] {
            let mut probe = connect_from_local(Ipv4Addr::LOCALHOST, beta_addr);
            probe.write_all(&payload).await.unwrap();
            probe.flush().await.unwrap();
        }
        Timer::after(Duration::from_millis(80)).await;

        let _ = alpha
            .service
            .handle()
            .request_pairing("127.0.0.1".to_owned(), beta_port)
            .await
            .expect("valid pair request sends");
        let first_session =
            next_event_matching(&beta_events, Duration::from_secs(3), |event| match event {
                ServiceEvent::PairingStateChanged {
                    session_id, state, ..
                } if state == "requested" => Some(session_id.clone()),
                _ => None,
            })
            .await
            .expect("valid pair request must not be suppressed by prior malformed probes");

        // After canceling first_session, 127.0.0.1 is in cooldown, while 127.0.0.2 is not.
        beta.service
            .handle()
            .cancel_pairing(first_session)
            .await
            .expect("cancel pending request");
        let other_stream = connect_from_local(Ipv4Addr::new(127, 0, 0, 2), beta_addr);
        crypto::send_pair_request(
            other_stream,
            &crypto::PairRequest {
                name: "SecondPeer".to_owned(),
                kind: DeviceKind::Tablet,
                listen_port: 0,
            },
        )
        .await
        .expect("send second peer pair request");
        let second_peer =
            next_event_matching(&beta_events, Duration::from_secs(3), |event| match event {
                ServiceEvent::PairingStateChanged {
                    state, peer_name, ..
                } if state == "requested" => Some(peer_name.clone()),
                _ => None,
            })
            .await;
        assert_eq!(
            second_peer.as_deref(),
            Some("SecondPeer"),
            "distinct peer bucket must not be blocked by another peer's pair request cooldown"
        );
    });
}

#[test]
fn stalled_session_handshake_drops_under_first_message_timeout() {
    use futures_util::{AsyncReadExt as _, AsyncWriteExt as _};

    block_on(async {
        let beta = TestNode::with_bind(
            "Beta",
            DeviceKind::Desktop,
            true,
            SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0)),
        );
        let beta_port = beta.service.handle().listen_port();
        let beta_addr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, beta_port));

        let started = std::time::Instant::now();
        let mut stalled = connect_from_local(Ipv4Addr::new(127, 0, 0, 3), beta_addr);
        stalled.write_all(&[crypto::MODE_SESSION]).await.unwrap();
        stalled.flush().await.unwrap();
        let mut byte = [0_u8; 1];
        let read_eof = stalled.read(&mut byte);
        let budget = Timer::after(Duration::from_secs(6));
        pin_mut!(read_eof, budget);
        match select(read_eof, budget).await {
            Either::Left((Ok(0) | Err(_), _)) => {}
            other => {
                panic!("stalled MODE_SESSION must drop under FIRST_MESSAGE_TIMEOUT: {other:?}")
            }
        }
        assert!(
            started.elapsed() < Duration::from_secs(6),
            "stalled MODE_SESSION took {:?}",
            started.elapsed()
        );
    });
}
