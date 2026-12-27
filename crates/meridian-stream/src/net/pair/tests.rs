use std::thread;

use super::*;

#[test]
fn a_code_is_as_long_as_it_says_and_all_digits() {
    for _ in 0..100 {
        let code = new_code().unwrap();
        assert_eq!(code.len(), DIGITS as usize);
        assert!(code.bytes().all(|byte| byte.is_ascii_digit()));
    }
}

#[test]
fn short_spake_a_gets_no_reply_and_leaves_slot_free() {
    let dir = tempfile::tempdir().expect("tempdir");
    let host_id = Identity::for_test(dir.path().join("host")).expect("host identity");
    let client_id = Identity::for_test(dir.path().join("client")).expect("client identity");
    let host_sock = UdpSocket::bind("127.0.0.1:0").expect("host socket");
    let host_addr = host_sock.local_addr().expect("host addr");

    let host = thread::spawn(move || {
        with_client(&host_sock, &host_id, "123456", Duration::from_secs(3), None)
    });

    let attacker = UdpSocket::bind("127.0.0.1:0").expect("attacker socket");
    attacker
        .set_read_timeout(Some(Duration::from_millis(150)))
        .expect("read timeout");
    attacker
        .send_to(&datagram(STEP_SPAKE_A, &[]), host_addr)
        .expect("send empty SPAKE_A");
    attacker
        .send_to(&datagram(STEP_SPAKE_A, &[1, 2, 3, 4]), host_addr)
        .expect("send short SPAKE_A");

    let mut reply = [0u8; 128];
    assert!(
        attacker.recv_from(&mut reply).is_err(),
        "malformed SPAKE_A must not receive a STEP_SPAKE_B amplification reply"
    );

    let client_sock = UdpSocket::bind("127.0.0.1:0").expect("client socket");
    let paired_pc = with_pc(&client_sock, host_addr, "127.0.0.1", &client_id, "123456")
        .expect("valid client pairs");
    assert_ne!(paired_pc, "");
    host.join().expect("host thread").expect("host paired");
}

#[test]
fn differing_spake_a_while_spake_active_is_ignored() {
    let dir = tempfile::tempdir().expect("tempdir");
    let host_id = Identity::for_test(dir.path().join("host")).expect("host identity");
    let host_sock = UdpSocket::bind("127.0.0.1:0").expect("host socket");
    let host_addr = host_sock.local_addr().expect("host addr");

    let host = thread::spawn(move || {
        with_client(
            &host_sock,
            &host_id,
            "123456",
            Duration::from_millis(700),
            None,
        )
    });

    let peer = UdpSocket::bind("127.0.0.1:0").expect("peer socket");
    peer.set_read_timeout(Some(Duration::from_millis(200)))
        .expect("read timeout");

    let (_, first_msg) = Spake2::<Ed25519Group>::start_a(
        &Password::new(b"123456"),
        &SpakeName::new(CLIENT_NAME),
        &SpakeName::new(HOST_NAME),
    );
    let (_, second_msg) = Spake2::<Ed25519Group>::start_a(
        &Password::new(b"654321"),
        &SpakeName::new(CLIENT_NAME),
        &SpakeName::new(HOST_NAME),
    );
    assert_ne!(first_msg, second_msg);

    peer.send_to(&datagram(STEP_SPAKE_A, &first_msg), host_addr)
        .expect("send first SPAKE_A");
    let mut buf = [0u8; 128];
    let (len1, _) = peer.recv_from(&mut buf).expect("receive first SPAKE_B");
    let first_reply = buf[..len1].to_vec();

    peer.send_to(&datagram(STEP_SPAKE_A, &second_msg), host_addr)
        .expect("send differing SPAKE_A");
    assert!(
        peer.recv_from(&mut buf).is_err(),
        "differing SPAKE_A while Spake is active must be ignored"
    );

    peer.send_to(&datagram(STEP_SPAKE_A, &first_msg), host_addr)
        .expect("retransmit original SPAKE_A");
    let (len2, _) = peer.recv_from(&mut buf).expect("retransmit SPAKE_B");
    assert_eq!(&buf[..len2], first_reply.as_slice());

    let _ = host.join();
}
