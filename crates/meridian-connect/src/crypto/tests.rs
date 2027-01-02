use std::net::{TcpListener, TcpStream};

use async_io::{Async, block_on};
use futures_util::future::join;
use meridian_paired::PairedStore;

use super::*;

fn loopback_pair() -> (Async<TcpStream>, Async<TcpStream>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let client = TcpStream::connect(addr).unwrap();
    let (server, _) = listener.accept().unwrap();
    (Async::new(client).unwrap(), Async::new(server).unwrap())
}

#[test]
fn pairing_code_generation_and_normalization() {
    let code = generate_pairing_code().unwrap();
    assert_eq!(code.len(), 6);
    assert!(code.bytes().all(|b| b.is_ascii_digit()));

    assert_eq!(
        normalize_pairing_code("123 456")
            .as_deref()
            .map(String::as_str),
        Some("123456")
    );
    assert_eq!(
        normalize_pairing_code("123-456")
            .as_deref()
            .map(String::as_str),
        Some("123456")
    );
    assert!(normalize_pairing_code("12345").is_none());
    assert!(normalize_pairing_code("12345a").is_none());
}

#[test]
fn spake2_pairing_succeeds_rejects_wrong_code_self_and_commit_failure() {
    block_on(async {
        let dir_a = tempfile::tempdir().unwrap();
        let dir_b = tempfile::tempdir().unwrap();
        let id_a = Identity::load_in(dir_a.path()).unwrap();
        let id_b = Identity::load_in(dir_b.path()).unwrap();
        let hello_a = PairHello {
            name: "Alpha".to_owned(),
            kind: DeviceKind::Laptop,
            listen_port: 47_992,
        };
        let hello_b = PairHello {
            name: "Beta".to_owned(),
            kind: DeviceKind::Desktop,
            listen_port: 47_993,
        };

        let (client, mut server) = loopback_pair();
        let (res_a, res_b) = join(pair_initiate(client, &id_a, &hello_a, "654321"), async {
            let mut mode = [0_u8; 1];
            server.read_exact(&mut mode).await.unwrap();
            assert_eq!(mode[0], MODE_PAIR);
            pair_respond(server, &id_b, &hello_b, "654321", |_| async { Ok(()) }).await
        })
        .await;

        let out_a = res_a.unwrap();
        let out_b = res_b.unwrap();
        assert_eq!(out_a.public_key, id_b.public_key());
        assert_eq!(out_a.name, "Beta");
        assert_eq!(out_b.public_key, id_a.public_key());
        assert_eq!(out_b.name, "Alpha");

        // Wrong code fails on both sides.
        let (client, mut server) = loopback_pair();
        let (err_a, err_b) = join(pair_initiate(client, &id_a, &hello_a, "111111"), async {
            let mut mode = [0_u8; 1];
            server.read_exact(&mut mode).await.unwrap();
            pair_respond(server, &id_b, &hello_b, "222222", |_| async { Ok(()) }).await
        })
        .await;
        assert!(matches!(err_a, Err(CryptoError::WrongCode)));
        assert!(matches!(err_b, Err(CryptoError::WrongCode)));

        // Self-pairing with identical static key fails closed.
        let (client, mut server) = loopback_pair();
        let (self_a, self_b) = join(pair_initiate(client, &id_a, &hello_a, "123456"), async {
            let mut mode = [0_u8; 1];
            server.read_exact(&mut mode).await.unwrap();
            pair_respond(server, &id_a, &hello_a, "123456", |_| async { Ok(()) }).await
        })
        .await;
        assert!(matches!(self_a, Err(CryptoError::SelfPeer)));
        assert!(self_b.is_err());

        // Commit failure aborts BEFORE sending confirmation so initiator never trusts peer.
        let (client, mut server) = loopback_pair();
        let (init_res, resp_res) = join(pair_initiate(client, &id_a, &hello_a, "999999"), async {
            let mut mode = [0_u8; 1];
            server.read_exact(&mut mode).await.unwrap();
            pair_respond(server, &id_b, &hello_b, "999999", |_| async {
                Err(CryptoError::CommitFailed)
            })
            .await
        })
        .await;
        assert!(matches!(init_res, Err(CryptoError::CommitFailed)));
        assert!(matches!(resp_res, Err(CryptoError::CommitFailed)));
    });
}

#[test]
fn authenticated_session_rejects_unpaired_and_transfers_multi_chunk_frames() {
    block_on(async {
        let dir_a = tempfile::tempdir().unwrap();
        let dir_b = tempfile::tempdir().unwrap();
        let store_a = PairedStore::in_directory(dir_a.path().to_path_buf());
        let store_b = PairedStore::in_directory(dir_b.path().to_path_buf());
        let id_a = Identity::load(&store_a).unwrap();
        let id_b = Identity::load(&store_b).unwrap();

        let (client, mut server) = loopback_pair();
        let (res_a, res_b) = join(
            connect_authenticated(client, &id_a, None, |key| store_a.get_by_public_key(key)),
            async {
                let mut mode = [0_u8; 1];
                server.read_exact(&mut mode).await.unwrap();
                assert_eq!(mode[0], MODE_SESSION);
                accept_authenticated(server, &id_b, |key| store_b.get_by_public_key(key)).await
            },
        )
        .await;
        assert!(matches!(res_a, Err(CryptoError::UnpairedPeer)));
        assert!(res_b.is_err());

        store_a
            .upsert_paired(id_b.public_key(), "Beta", DeviceKind::Desktop, None, 1)
            .unwrap();
        store_b
            .upsert_paired(id_a.public_key(), "Alpha", DeviceKind::Laptop, None, 1)
            .unwrap();

        let (client, mut server) = loopback_pair();
        let (res_a, res_b) = join(
            connect_authenticated(client, &id_a, Some(id_b.device_id()), |key| {
                store_a.get_by_public_key(key)
            }),
            async {
                let mut mode = [0_u8; 1];
                server.read_exact(&mut mode).await.unwrap();
                accept_authenticated(server, &id_b, |key| store_b.get_by_public_key(key)).await
            },
        )
        .await;
        let (mut stream_a, dev_b) = res_a.unwrap();
        let (mut stream_b, dev_a) = res_b.unwrap();
        assert_eq!(dev_b.id, id_b.device_id());
        assert_eq!(dev_a.id, id_a.device_id());

        let big_payload = vec![0x5a_u8; 200_000];
        let payload_copy = big_payload.clone();
        let (sent, recv) = join(
            stream_a.write_frame(0x42, &payload_copy),
            stream_b.read_frame(256 * 1024),
        )
        .await;
        sent.unwrap();
        let (kind, got) = recv.unwrap();
        assert_eq!(kind, 0x42);
        assert_eq!(got, big_payload);

        let (sent, recv) = join(
            stream_a.write_frame(0x42, &[1_u8; 128]),
            stream_b.read_frame(64),
        )
        .await;
        sent.unwrap();
        assert!(matches!(recv, Err(CryptoError::FrameTooLarge { .. })));
    });
}

#[test]
fn prepare_spake_responder_rejects_wrong_prefix_and_non_point() {
    let wrong_prefix = [b'B'; SPAKE_MESSAGE_BYTES];
    assert!(matches!(
        prepare_spake_responder("123456", &wrong_prefix),
        Err(CryptoError::WrongCode)
    ));

    let mut non_point = [0_u8; SPAKE_MESSAGE_BYTES];
    non_point[0] = b'A';
    non_point[1] = 0x02;
    assert!(matches!(
        prepare_spake_responder("123456", &non_point),
        Err(CryptoError::WrongCode)
    ));
}

#[test]
fn pair_hello_enforces_exact_size_limit() {
    let base_hello = PairHello {
        name: String::new(),
        kind: DeviceKind::Laptop,
        listen_port: 47_992,
    };
    let overhead = serde_json::to_vec(&base_hello).unwrap().len();
    let exact_hello = PairHello {
        name: "a".repeat(MAX_PAIR_HELLO_BYTES - overhead),
        ..base_hello.clone()
    };
    let encoded_exact = encode_pair_hello(&exact_hello).expect("exact MAX_PAIR_HELLO_BYTES");
    assert_eq!(encoded_exact.len(), MAX_PAIR_HELLO_BYTES);
    assert_eq!(
        decode_pair_hello(&encoded_exact).unwrap().name,
        exact_hello.name
    );

    let over_hello = PairHello {
        name: "a".repeat(MAX_PAIR_HELLO_BYTES - overhead + 1),
        ..base_hello
    };
    assert!(matches!(
        encode_pair_hello(&over_hello),
        Err(CryptoError::FrameTooLarge { .. })
    ));
    let mut over_bytes = encoded_exact;
    over_bytes.push(b' ');
    assert!(matches!(
        decode_pair_hello(&over_bytes),
        Err(CryptoError::FrameTooLarge { .. })
    ));
}

#[test]
fn pair_request_and_packet_framing_enforce_exact_size_limits() {
    block_on(async {
        let base_req = PairRequest {
            name: String::new(),
            kind: DeviceKind::Desktop,
            listen_port: 47_992,
        };
        let req_overhead = serde_json::to_vec(&base_req).unwrap().len();
        let exact_req = PairRequest {
            name: "n".repeat(MAX_PAIR_REQUEST_BYTES - req_overhead),
            ..base_req.clone()
        };
        let (client, mut server) = loopback_pair();
        let (sent, recv) = join(send_pair_request(client, &exact_req), async {
            let mut mode = [0_u8; 1];
            server.read_exact(&mut mode).await.unwrap();
            assert_eq!(mode[0], MODE_PAIR_REQUEST);
            read_pair_request(server).await
        })
        .await;
        sent.unwrap();
        assert_eq!(recv.unwrap().name, clean_name(&exact_req.name));

        let over_req = PairRequest {
            name: "n".repeat(MAX_PAIR_REQUEST_BYTES - req_overhead + 1),
            ..base_req
        };
        let (client, _server) = loopback_pair();
        assert!(matches!(
            send_pair_request(client, &over_req).await,
            Err(CryptoError::FrameTooLarge { .. })
        ));

        for raw_len in [0_u16, (MAX_PAIR_REQUEST_BYTES + 1) as u16] {
            let (mut client, server) = loopback_pair();
            let ((), recv) = join(
                async move {
                    client.write_all(&raw_len.to_be_bytes()).await.unwrap();
                    client.flush().await.unwrap();
                },
                read_pair_request(server),
            )
            .await;
            assert!(matches!(recv, Err(CryptoError::FrameTooLarge { .. })));
        }
    });
}

#[test]
fn pair_rejections_map_status_bytes_to_not_pairing_and_too_many_attempts() {
    block_on(async {
        let dir = tempfile::tempdir().unwrap();
        let id = Identity::load_in(dir.path()).unwrap();
        let hello = PairHello {
            name: "Alpha".to_owned(),
            kind: DeviceKind::Laptop,
            listen_port: 47_992,
        };

        for (too_many, use_write_rejection) in
            [(false, false), (true, false), (false, true), (true, true)]
        {
            let (client, mut server) = loopback_pair();
            let (init_res, ()) = join(pair_initiate(client, &id, &hello, "123456"), async {
                let mut mode = [0_u8; 1];
                server.read_exact(&mut mode).await.unwrap();
                if use_write_rejection {
                    let _ = read_pair_spake_msg(&mut server).await.unwrap();
                    write_pair_rejection(server, too_many).await;
                } else {
                    reject_pairing(server, too_many).await;
                }
            })
            .await;
            if too_many {
                assert!(matches!(init_res, Err(CryptoError::TooManyAttempts)));
            } else {
                assert!(matches!(init_res, Err(CryptoError::NotPairing)));
            }
        }
    });
}

async fn send_custom_session_confirm(
    mut server: Async<TcpStream>,
    id_b: &Identity,
    kind: u8,
    payload: &[u8],
) {
    let mut mode = [0_u8; 1];
    server.read_exact(&mut mode).await.unwrap();
    let msg1 = read_packet(&mut server, MAX_SESSION_HANDSHAKE_BYTES)
        .await
        .unwrap();
    let mut noise =
        build_handshake(NOISE_SESSION_PATTERN, id_b.private_key(), None, false).unwrap();
    let mut buf = vec![0_u8; MAX_SESSION_HANDSHAKE_BYTES];
    noise.read_message(&msg1, &mut buf).unwrap();
    let n = noise.write_message(&[], &mut buf).unwrap();
    write_packet(&mut server, &buf[..n]).await.unwrap();
    let msg3 = read_packet(&mut server, MAX_SESSION_HANDSHAKE_BYTES)
        .await
        .unwrap();
    noise.read_message(&msg3, &mut buf).unwrap();
    let mut enc = EncryptedStream::new(server, noise.into_stateless_transport_mode().unwrap());
    let _ = enc.write_frame(kind, payload).await;
}

#[test]
fn connect_authenticated_maps_eof_to_unpaired_and_rejects_bad_confirm() {
    block_on(async {
        let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let store_a = PairedStore::in_directory(dir_a.path().to_path_buf());
        let store_b = PairedStore::in_directory(dir_b.path().to_path_buf());
        let (id_a, id_b) = (
            Identity::load(&store_a).unwrap(),
            Identity::load(&store_b).unwrap(),
        );
        store_a
            .upsert_paired(id_b.public_key(), "Beta", DeviceKind::Desktop, None, 1)
            .unwrap();

        let (client, mut server) = loopback_pair();
        let (res_a, res_b) = join(
            connect_authenticated(client, &id_a, None, |k| store_a.get_by_public_key(k)),
            async {
                let mut mode = [0_u8; 1];
                server.read_exact(&mut mode).await.unwrap();
                accept_authenticated(server, &id_b, |k| store_b.get_by_public_key(k)).await
            },
        )
        .await;
        assert!(matches!(res_a, Err(CryptoError::UnpairedPeer)));
        assert!(matches!(res_b, Err(CryptoError::UnpairedPeer)));

        let wrong_confirm = vec![b'x'; SESSION_CONFIRM_BYTES.len()];
        for (bad_kind, bad_payload) in [
            (SESSION_CONFIRM_KIND ^ 0xff, SESSION_CONFIRM_BYTES),
            (SESSION_CONFIRM_KIND, wrong_confirm.as_slice()),
        ] {
            let (client, server) = loopback_pair();
            let (res_a, ()) = join(
                connect_authenticated(client, &id_a, None, |k| store_a.get_by_public_key(k)),
                send_custom_session_confirm(server, &id_b, bad_kind, bad_payload),
            )
            .await;
            assert!(matches!(res_a, Err(CryptoError::Protocol(_))));
        }
    });
}

#[test]
fn encrypted_stream_enforces_empty_frame_first_chunk_trailing_and_zero_ct_len() {
    block_on(async {
        let (dir_a, dir_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let store_a = PairedStore::in_directory(dir_a.path().to_path_buf());
        let store_b = PairedStore::in_directory(dir_b.path().to_path_buf());
        let (id_a, id_b) = (
            Identity::load(&store_a).unwrap(),
            Identity::load(&store_b).unwrap(),
        );
        store_a
            .upsert_paired(id_b.public_key(), "Beta", DeviceKind::Desktop, None, 1)
            .unwrap();
        store_b
            .upsert_paired(id_a.public_key(), "Alpha", DeviceKind::Laptop, None, 1)
            .unwrap();

        let (client, mut server) = loopback_pair();
        let (res_a, res_b) = join(
            connect_authenticated(client, &id_a, None, |k| store_a.get_by_public_key(k)),
            async {
                let mut mode = [0_u8; 1];
                server.read_exact(&mut mode).await.unwrap();
                accept_authenticated(server, &id_b, |k| store_b.get_by_public_key(k)).await
            },
        )
        .await;
        let ((mut stream_a, _), (mut stream_b, _)) = (res_a.unwrap(), res_b.unwrap());

        let (sent, recv) = join(stream_a.write_frame(0x11, &[]), stream_b.read_frame(64)).await;
        sent.unwrap();
        assert_eq!(recv.unwrap(), (0x11, Vec::new()));

        let full_first = vec![0xab_u8; MAX_NOISE_PLAINTEXT - FRAME_HEADER_BYTES];
        let (sent, chunk_len) = join(
            stream_a.write_frame(0x12, &full_first),
            stream_b.reader.read_chunk(),
        )
        .await;
        sent.unwrap();
        assert_eq!(chunk_len.unwrap(), MAX_NOISE_PLAINTEXT);

        let mut hdr = Vec::from([0x13_u8, 0, 0, 0, 10]);
        hdr.extend_from_slice(&[1_u8; 5]);
        let ((), recv) = join(
            async {
                stream_a.writer.write_chunk(&hdr).await.unwrap();
                stream_a.writer.write_chunk(&[2_u8; 6]).await.unwrap();
                stream_a.writer.stream.flush().await.unwrap();
            },
            stream_b.read_frame(64),
        )
        .await;
        assert!(matches!(recv, Err(CryptoError::Protocol(_))));

        let ((), recv) = join(
            async {
                stream_a
                    .writer
                    .stream
                    .write_all(&0_u16.to_be_bytes())
                    .await
                    .unwrap();
                stream_a.writer.stream.flush().await.unwrap();
            },
            stream_b.read_frame(64),
        )
        .await;
        assert!(matches!(recv, Err(CryptoError::Protocol(_))));
    });
}
