use rustix::event::{PollFd, PollFlags, poll};
use rustix::time::Timespec;

use super::*;

#[test]
fn burst_is_bounded_to_four_shards() {
    const { assert!(BURST <= 4) };
}

#[test]
fn room_wake_signals_when_queued_picture_is_taken() {
    let socket = Arc::new(UdpSocket::bind("127.0.0.1:0").expect("loopback socket"));
    let sending = PictureSending::start(Arc::clone(&socket), 0, None).expect("sender starts");
    assert!(sending.has_room());
    let (server, _client) = crate::net::secure::test_channels();
    let picture = Picture {
        address: socket.local_addr().expect("local addr"),
        channel: Arc::new(server),
        number: 1,
        refers_to: None,
        refines: false,
        quantizer: None,
        key: true,
        stream: vec![0_u8; 64],
        told_us: 0,
        after_input: 0,
        overhead: shards::Recovery {
            share: 0.0,
            least: 0,
        },
        pace: 100_000_000,
        shard_bytes: 1200,
        bits: 10_000_000,
        told: 10_000_000,
    };
    sending.send(picture);
    let wake = sending.room_wake();
    let mut fds = [PollFd::new(&wake, PollFlags::IN)];
    let timeout = Timespec {
        tv_sec: 1,
        tv_nsec: 0,
    };
    let ready = poll(&mut fds, Some(&timeout)).expect("poll succeeds");
    assert!(ready > 0, "room_wake should become readable once popped");
    sending.drain_room_wake();
    assert!(sending.has_room());
}
