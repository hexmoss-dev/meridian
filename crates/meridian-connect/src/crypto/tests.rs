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
