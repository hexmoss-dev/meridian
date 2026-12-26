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

#[test]
fn forged_noise_3_does_not_drop_active_pairing_session() {
    let dir = tempfile::tempdir().expect("tempdir");
    let host_identity = Identity::for_test(dir.path().to_path_buf()).expect("identity");
    let host_sock = UdpSocket::bind("127.0.0.1:0").expect("host socket");
    let host_addr = host_sock.local_addr().expect("host addr");
    let code = "123456";

    let host_thread = thread::spawn(move || {
        with_client(
            &host_sock,
            &host_identity,
            code,
            Duration::from_secs(3),
            None,
        )
    });

    let client_sock = UdpSocket::bind("127.0.0.1:0").expect("client socket");
    client_sock
        .set_read_timeout(Some(Duration::from_secs(2)))
        .expect("timeout");
    let client_key = secure::new_key().expect("client key");
    let (spake, first) = Spake2::<Ed25519Group>::start_a(
        &Password::new(code.as_bytes()),
        &SpakeName::new(CLIENT_NAME),
        &SpakeName::new(HOST_NAME),
    );
    client_sock
        .send_to(&datagram(STEP_SPAKE_A, &first), host_addr)
        .expect("send spake a");
    let mut buf = vec![0u8; secure::NOISE_MESSAGE];
    let (len, _) = client_sock.recv_from(&mut buf).expect("recv spake b");
    let (step, theirs) = read(&buf[..len]).expect("spake b");
    assert_eq!(step, STEP_SPAKE_B);
    let key: [u8; 32] = spake
        .finish(theirs)
        .expect("spake key")
        .try_into()
        .expect("32-byte key");

    let mut noise = secure::handshake(PAIRING, &client_key, Some(&key), true).expect("noise");
    let mut msg = vec![0u8; secure::NOISE_MESSAGE];
    let n1 = noise.write_message(&[], &mut msg).expect("noise 1");
    client_sock
        .send_to(&datagram(STEP_NOISE_1, &msg[..n1]), host_addr)
        .expect("send noise 1");
    let (len, _) = client_sock.recv_from(&mut buf).expect("recv noise 2");
    let (step, noise_2) = read(&buf[..len]).expect("noise 2");
    assert_eq!(step, STEP_NOISE_2);
    let mut read_out = vec![0u8; secure::NOISE_MESSAGE];
    noise.read_message(noise_2, &mut read_out).expect("read 2");

    // Send a forged/corrupt STEP_NOISE_3 before the genuine one.
    client_sock
        .send_to(&datagram(STEP_NOISE_3, &[0xFF; 64]), host_addr)
        .expect("send forged noise 3");
    thread::sleep(Duration::from_millis(20));

    let n3 = noise
        .write_message(b"tablet-test", &mut msg)
        .expect("noise 3");
    client_sock
        .send_to(&datagram(STEP_NOISE_3, &msg[..n3]), host_addr)
        .expect("send genuine noise 3");

    let (len, _) = client_sock.recv_from(&mut buf).expect("recv step done");
    let (step, _) = read(&buf[..len]).expect("done datagram");
    assert_eq!(step, STEP_DONE);

    let paired = host_thread.join().expect("host thread joined");
    assert_eq!(
        paired.expect("host must keep Noise state after forged STEP_NOISE_3"),
        "tablet-test"
    );
}

#[test]
fn exchange_does_not_retransmit_immediately_on_stray_datagrams() {
    let client_sock = UdpSocket::bind("127.0.0.1:0").expect("client socket");
    let peer_sock = UdpSocket::bind("127.0.0.1:0").expect("peer socket");
    let peer_addr = peer_sock.local_addr().expect("peer addr");
    let client_addr = client_sock.local_addr().expect("client addr");

    let sender = thread::spawn(move || {
        exchange(
            &client_sock,
            peer_addr,
            &datagram(STEP_SPAKE_A, b"hi"),
            &[STEP_DONE],
        )
    });

    peer_sock
        .set_read_timeout(Some(Duration::from_millis(10)))
        .expect("timeout");
    let mut buf = [0u8; 256];
    // Wait for initial packet.
    loop {
        if peer_sock.recv_from(&mut buf).is_ok() {
            break;
        }
    }
    let mut extra_sends = 0usize;
    for _ in 0..10 {
        // Send stray non-matching datagrams well within AGAIN_AFTER (250 ms).
        peer_sock.send_to(&[0x99], client_addr).expect("stray send");
        thread::sleep(Duration::from_millis(10));
        while peer_sock.recv_from(&mut buf).is_ok() {
            extra_sends += 1;
        }
    }
    peer_sock
        .send_to(&datagram(STEP_DONE, b"ok"), client_addr)
        .expect("done send");
    let (step, payload) = sender.join().expect("join").expect("exchange ok");
    assert_eq!(step, STEP_DONE);
    assert_eq!(payload, b"ok");
    assert_eq!(
        extra_sends, 0,
        "stray datagrams within AGAIN_AFTER must not trigger immediate retransmits"
    );
}
