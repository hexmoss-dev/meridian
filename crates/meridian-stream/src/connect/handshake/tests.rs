use std::{
    net::UdpSocket,
    thread,
    time::{Duration, Instant},
};

use super::*;

#[test]
fn wait_for_knock_enforces_total_deadline_under_stray_datagrams() {
    let receiver = UdpSocket::bind("127.0.0.1:0").expect("bind receiver");
    let target = receiver.local_addr().expect("receiver addr");
    let sender = UdpSocket::bind("127.0.0.1:0").expect("bind sender");

    let patience = Duration::from_millis(160);
    let stray = thread::spawn(move || {
        thread::sleep(Duration::from_millis(120));
        let _ = sender.send_to(&[0x99, 0x01], target);
    });

    let started = Instant::now();
    let result = wait_for_knock(&receiver, patience);
    let elapsed = started.elapsed();
    stray.join().expect("join stray sender");

    assert!(
        matches!(result, Err(ConnectError::NoAnswer)),
        "expected NoAnswer, got {result:?}"
    );
    assert!(
        elapsed < Duration::from_millis(230),
        "stray datagram must not reset read timeout past total deadline (elapsed {elapsed:?})"
    );
}

#[test]
fn wait_for_knock_zero_patience_returns_no_answer() {
    let receiver = UdpSocket::bind("127.0.0.1:0").expect("bind receiver");
    let result = wait_for_knock(&receiver, Duration::ZERO);
    assert!(
        matches!(result, Err(ConnectError::NoAnswer)),
        "zero patience must return NoAnswer without EINVAL, got {result:?}"
    );
}

#[test]
fn wait_for_knock_accepts_knock_after_stray_packet() {
    let receiver = UdpSocket::bind("127.0.0.1:0").expect("bind receiver");
    let target = receiver.local_addr().expect("receiver addr");
    let sender = UdpSocket::bind("127.0.0.1:0").expect("bind sender");
    let sender_addr = sender.local_addr().expect("sender addr");

    sender.send_to(&[0x99, 0x01], target).expect("send stray");
    sender.send_to(&[wire::KNOCK], target).expect("send knock");

    let from = wait_for_knock(&receiver, Duration::from_millis(200)).expect("knock received");
    assert_eq!(from, sender_addr);
}

#[test]
fn shake_hands_does_not_retransmit_immediately_on_stray_datagrams() {
    let dir = tempfile::tempdir().expect("tempdir");
    let identity = Identity::for_test(dir.path().to_path_buf()).expect("identity");
    let client_sock = UdpSocket::bind("127.0.0.1:0").expect("client socket");
    let peer_sock = UdpSocket::bind("127.0.0.1:0").expect("peer socket");
    let peer_addr = peer_sock.local_addr().expect("peer addr");
    let client_addr = client_sock.local_addr().expect("client addr");
    let (lines_tx, lines_rx) = mpsc::channel();

    let client = thread::spawn(move || {
        let mut early = None;
        let mut noop = || Ok(());
        shake_hands(
            &client_sock,
            peer_addr,
            &identity,
            Some(&lines_rx),
            &mut early,
            &mut noop,
        )
    });

    peer_sock
        .set_read_timeout(Some(Duration::from_millis(10)))
        .expect("timeout");
    let mut buf = [0u8; 512];
    loop {
        if peer_sock.recv_from(&mut buf).is_ok() {
            break;
        }
    }
    let mut extra_sends = 0usize;
    for _ in 0..10 {
        peer_sock.send_to(&[0x99], client_addr).expect("stray send");
        thread::sleep(Duration::from_millis(10));
        while peer_sock.recv_from(&mut buf).is_ok() {
            extra_sends += 1;
        }
    }
    let _ = lines_tx.send(Command::Bye);
    // Wake recv_from so Bye is observed immediately.
    let _ = peer_sock.send_to(&[0x99], client_addr);
    let result = client.join().expect("join");
    assert!(matches!(result, Err(ConnectError::Left)));
    assert_eq!(
        extra_sends, 0,
        "stray datagrams within AGAIN_AFTER must not trigger immediate handshake retransmits"
    );
}
