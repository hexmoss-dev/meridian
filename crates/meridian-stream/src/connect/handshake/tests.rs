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
