use std::{net::UdpSocket, sync::Arc};

use rustix::event::{EventfdFlags, eventfd};

use super::*;

fn test_listening() -> (Listening, Receiver<FromNetwork>, UdpSocket) {
    let client_sock = Arc::new(UdpSocket::bind("127.0.0.1:0").expect("client loopback socket"));
    let peer_sock = UdpSocket::bind("127.0.0.1:0").expect("peer loopback socket");
    let peer_addr = peer_sock.local_addr().expect("peer addr");
    let (_server_chan, client_chan) = crate::net::secure::test_channels();
    let way = Way {
        pc: peer_addr,
        channel: Arc::new(client_chan),
    };
    let link = Link::new(client_sock, way.clone()).expect("link");
    let (told, _from_pc) = PeerEvents::for_test();
    let (_pads_tx, pads) = mpsc::channel();
    let (_said_tx, said) = mpsc::channel();
    let (pictures, from_network) = mpsc::sync_channel(MAX_FROM_NETWORK);
    let wake = eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK).expect("wake eventfd");
    let listening = Listening {
        link,
        way,
        kept: Kept {
            told,
            pads,
            rumbles: None,
            levels: None,
            said,
        },
        speakers: None,
        gathering: Gathering::default(),
        control: Control::default(),
        assembler: Assembler::default(),
        whole: BTreeMap::new(),
        refers: HashMap::new(),
        expected: 0,
        good: BTreeSet::new(),
        good_order: VecDeque::new(),
        lost: None,
        newest_seen: None,
        last_sent_us: 0,
        last_came_us: 0,
        last_arrival: None,
        repair_asked: None,
        offset_us: 0,
        quickest_ping_us: u64::MAX,
        signal: Signal::new(Instant::now()),
        pictures,
        wake,
        need_keyframe: Arc::new(AtomicBool::new(false)),
        plain_scratch: Vec::with_capacity(64),
        sealed_scratch: Vec::with_capacity(net::DATAGRAM + 64),
    };
    (listening, from_network, peer_sock)
}

fn single_shard(number: u32, refers_to: Option<u32>) -> Vec<u8> {
    let payload = [0xAB_u8; 16];
    let header = ShardHeader {
        number,
        refers_to,
        refines: false,
        again: false,
        bytes: payload.len() as u32,
        index: 0,
        originals: 1,
        recovery: 0,
        told_us: 1_000,
        sent_us: 1_000,
        after_input: 0,
    };
    let mut plain = Vec::with_capacity(ShardHeader::SIZE + payload.len());
    header.write(&mut plain);
    plain.extend_from_slice(&payload);
    plain
}

#[test]
fn whole_and_refers_are_capped_at_max_whole() {
    let (mut listening, _rx, _peer) = test_listening();
    let now = Instant::now();
    // Feed MAX_WHOLE + 20 future completed frames while expected remains 0.
    let total = MAX_WHOLE as u32 + 20;
    for number in 1_u32..=total {
        let shard = single_shard(number, Some(number - 1));
        listening
            .take_shard(&shard, now)
            .expect("take_shard succeeds");
    }
    assert_eq!(
        listening.whole.len(),
        MAX_WHOLE,
        "whole must be capped at MAX_WHOLE"
    );
    assert_eq!(
        listening.refers.len(),
        MAX_WHOLE,
        "refers must stay bounded alongside whole"
    );
    assert!(
        !listening.whole.contains_key(&1),
        "oldest buffered frame must be evicted when cap is exceeded"
    );
    assert!(
        !listening.refers.contains_key(&1),
        "evicted frame must also be removed from refers"
    );
    assert!(
        listening.whole.contains_key(&total),
        "newest buffered frame must be retained"
    );
}

#[test]
fn stale_pictures_before_expected_are_pruned_and_ignored() {
    let (mut listening, _rx, _peer) = test_listening();
    let now = Instant::now();
    listening.expected = 10;

    let stale = single_shard(5, Some(4));
    listening
        .take_shard(&stale, now)
        .expect("take_shard succeeds");
    assert!(
        !listening.whole.contains_key(&5),
        "stale picture < expected must not be retained in whole"
    );
    assert!(
        !listening.refers.contains_key(&5),
        "stale picture < expected must not be retained in refers"
    );

    // Pre-existing entries older than expected are pruned when advance runs.
    listening.whole.insert(
        7,
        Arrived {
            number: 7,
            bytes: vec![1, 2],
            refines: false,
            told_us: 0,
            after_input: 0,
            first_sent_us: 0,
            first_us: 0,
            last_us: 0,
            shards: 1,
        },
    );
    listening.refers.insert(7, Some(6));
    listening.refers.insert(8, Some(7));
    listening.advance(now).expect("advance succeeds");
    assert!(listening.whole.is_empty());
    assert!(listening.refers.is_empty());
}

#[test]
fn report_and_send_reuse_scratch_buffers_across_frames() {
    let (mut listening, _rx, _peer) = test_listening();
    listening.report().expect("first report succeeds");
    let plain_ptr = listening.plain_scratch.as_ptr();
    let plain_cap = listening.plain_scratch.capacity();
    let sealed_ptr = listening.sealed_scratch.as_ptr();
    let sealed_cap = listening.sealed_scratch.capacity();
    assert!(plain_cap >= 64);
    assert!(sealed_cap >= net::DATAGRAM + 64);

    for _ in 0..8 {
        listening.report().expect("repeated report succeeds");
        listening
            .send(&[wire::PING, 1, 2, 3])
            .expect("send succeeds");
    }
    assert_eq!(listening.plain_scratch.as_ptr(), plain_ptr);
    assert_eq!(listening.plain_scratch.capacity(), plain_cap);
    assert_eq!(listening.sealed_scratch.as_ptr(), sealed_ptr);
    assert_eq!(listening.sealed_scratch.capacity(), sealed_cap);
}

#[test]
fn full_player_channel_drops_new_pictures_and_marks_lost() {
    let (mut listening, _rx, _peer) = test_listening();
    let now = Instant::now();
    // Fill the bounded channel without draining on the player side.
    for number in 0..(MAX_FROM_NETWORK as u32 + 5) {
        let shard = single_shard(number, None);
        listening
            .take_shard(&shard, now)
            .expect("take_shard succeeds");
        listening.advance(now).expect("advance succeeds");
    }
    assert!(
        listening.lost.is_some(),
        "overflowing from_network must mark picture lost instead of blocking"
    );
}

#[test]
fn max_sequence_shard_and_extreme_pong_timestamps_do_not_panic_or_stall() {
    let (mut listening, rx, _peer) = test_listening();
    let now = Instant::now();

    // Extreme remote pong timestamp must not overflow offset calculation.
    let mut pong = vec![wire::PONG];
    pong.extend_from_slice(&100u64.to_le_bytes());
    pong.extend_from_slice(&(i64::MIN as u64).to_le_bytes());
    listening.heard_pong(&pong);

    // Malicious u32::MAX shard while expecting 0 must neither panic nor stall frame 0.
    let max_shard = single_shard(u32::MAX, None);
    listening
        .take_shard(&max_shard, now)
        .expect("u32::MAX shard handled");
    listening.advance(now).expect("advance after u32::MAX");
    let frame_zero = single_shard(0, None);
    listening
        .take_shard(&frame_zero, now)
        .expect("frame 0 handled");
    listening.advance(now).expect("advance frame 0");
    assert!(
        matches!(rx.try_recv(), Ok(FromNetwork::Picture(pic)) if pic.number == 0),
        "frame 0 must still be delivered cleanly"
    );

    // Wraparound from u32::MAX to 0 must advance seamlessly without panic.
    let (mut wrap, wrap_rx, _wrap_peer) = test_listening();
    wrap.expected = u32::MAX;
    wrap.take_shard(&single_shard(u32::MAX, None), now)
        .expect("wrap u32::MAX");
    wrap.advance(now).expect("advance u32::MAX");
    wrap.take_shard(&single_shard(0, None), now)
        .expect("wrap 0");
    wrap.advance(now).expect("advance 0");
    assert_eq!(wrap.expected, 1);
    assert!(matches!(
        wrap_rx.try_recv(),
        Ok(FromNetwork::Picture(pic)) if pic.number == u32::MAX
    ));
    assert!(matches!(
        wrap_rx.try_recv(),
        Ok(FromNetwork::Picture(pic)) if pic.number == 0
    ));
}

#[test]
fn unreferenced_whole_frame_sets_lost_for_server_recovery() {
    let (mut listening, rx, peer) = test_listening();
    let now = Instant::now();
    // Frame 0 arrives standalone and becomes good.
    let frame0 = single_shard(0, None);
    listening.take_shard(&frame0, now).expect("frame 0 shard");
    listening.advance(now).expect("advance frame 0");
    assert!(listening.good.contains(&0));
    assert!(rx.try_recv().is_ok());

    // Frame 1 arrives whole but refers to missing frame 99 (not in good).
    let frame1 = single_shard(1, Some(99));
    listening.take_shard(&frame1, now).expect("frame 1 shard");
    listening.advance(now).expect("advance frame 1");
    assert_eq!(listening.expected, 2);
    assert_eq!(listening.lost, Some(1));
    assert!(
        rx.try_recv().is_err(),
        "unreferenced frame must not be passed to decoder"
    );

    // Verify the sealed UDP packets went out to peer (frame 0 + frame 1 reports).
    let mut buf = [0_u8; 2048];
    peer.set_nonblocking(true).expect("nonblocking");
    let mut packets = 0usize;
    while peer.recv(&mut buf).is_ok() {
        packets += 1;
    }
    assert!(
        packets >= 2,
        "expected reports for frames 0 and 1, got {packets}"
    );
}

#[test]
fn need_keyframe_flag_clears_good_and_requests_idr_report() {
    let (mut listening, _rx, peer) = test_listening();
    let now = Instant::now();
    let frame0 = single_shard(0, None);
    listening.take_shard(&frame0, now).expect("frame 0 shard");
    listening.advance(now).expect("advance frame 0");
    assert!(listening.good.contains(&0));
    assert_eq!(listening.lost, None);

    peer.set_nonblocking(true).expect("nonblocking");
    let mut buf = [0_u8; 2048];
    while peer.recv(&mut buf).is_ok() {}

    listening.need_keyframe.store(true, Ordering::Release);
    let mut timers = LoopTimers::new(now);
    listening.tick(now, &mut timers).expect("tick");
    assert!(!listening.need_keyframe.load(Ordering::Acquire));
    assert_eq!(listening.good.len(), 0);
    assert_eq!(listening.lost, Some(0));
    assert!(peer.recv(&mut buf).is_ok(), "resync report must be sent");
}
