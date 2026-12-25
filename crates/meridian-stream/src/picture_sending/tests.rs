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

#[test]
fn sending_reuses_scratch_buffers_across_pictures_and_repairs() {
    let socket = Arc::new(UdpSocket::bind("127.0.0.1:0").expect("loopback socket"));
    let address = socket.local_addr().expect("local addr");
    let (server, _client) = crate::net::secure::test_channels();
    let channel = Arc::new(server);
    let room_wake =
        Arc::new(eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK).expect("eventfd"));
    let mut sending = Sending {
        socket,
        lost_hundredths: 0,
        log: None,
        random: 1,
        queue: Arc::new(Queue::default()),
        room_wake,
        kept: VecDeque::new(),
        plain_buf: Vec::with_capacity(net::DATAGRAM),
        out_buf: Vec::with_capacity(net::DATAGRAM + 64),
    };
    let plain_ptr = sending.plain_buf.as_ptr();
    let plain_cap = sending.plain_buf.capacity();
    let out_ptr = sending.out_buf.as_ptr();
    let out_cap = sending.out_buf.capacity();

    let make_picture = |number: u32| Picture {
        address,
        channel: Arc::clone(&channel),
        number,
        refers_to: None,
        refines: false,
        quantizer: None,
        key: true,
        stream: vec![0x55_u8; 256],
        told_us: 0,
        after_input: 0,
        overhead: shards::Recovery {
            share: 0.0,
            least: 2,
        },
        pace: 800_000_000,
        shard_bytes: 1200,
        bits: 10_000_000,
        told: 10_000_000,
    };

    sending.send(make_picture(1)).expect("first send succeeds");
    sending.send(make_picture(2)).expect("second send succeeds");
    sending.repair(&Repair {
        number: 1,
        indices: vec![0],
    });

    assert_eq!(sending.plain_buf.as_ptr(), plain_ptr);
    assert_eq!(sending.plain_buf.capacity(), plain_cap);
    assert_eq!(sending.out_buf.as_ptr(), out_ptr);
    assert_eq!(sending.out_buf.capacity(), out_cap);
}
