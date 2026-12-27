use super::{handshake::handle_first_message, *};

fn display(width: u32, height: u32) -> WantedDisplay {
    WantedDisplay {
        width,
        height,
        millihertz: 60_000,
        scale: 240,
    }
}

#[test]
fn a_display_the_gpu_encodes_one_way_up_or_the_other_is_kept() {
    for size in [(2880, 1800), (1800, 2880), (4096, 2176)] {
        let wanted = display(size.0, size.1);
        assert_eq!(encodable(wanted, Some((4096, 2176))), wanted);
    }
    assert_eq!(encodable(display(7680, 4320), None), display(7680, 4320));
}

#[test]
fn a_display_too_large_to_encode_shrinks_to_what_is_not_keeping_its_shape() {
    let fitted = encodable(display(3840, 2400), Some((4096, 2176)));
    assert_eq!((fitted.width, fitted.height), (3480, 2176));
    assert_eq!(fitted.scale, 217);
    assert_eq!(fitted.millihertz, 60_000);
    let fitted = encodable(display(8192, 2160), Some((4096, 2176)));
    assert_eq!((fitted.width, fitted.height), (4096, 1080));
}

fn server_channel() -> Channel {
    let client_key = secure::new_key().unwrap();
    let server_key = secure::new_key().unwrap();
    let mut client = secure::handshake(SESSION, &client_key, None, true).unwrap();
    let mut server = secure::handshake(SESSION, &server_key, None, false).unwrap();
    let mut buf = vec![0; secure::NOISE_MESSAGE];
    let mut out = vec![0; secure::NOISE_MESSAGE];
    let n = client.write_message(&[], &mut buf).unwrap();
    server.read_message(&buf[..n], &mut out).unwrap();
    let n = server.write_message(&[], &mut buf).unwrap();
    client.read_message(&buf[..n], &mut out).unwrap();
    let n = client.write_message(&[], &mut buf).unwrap();
    server.read_message(&buf[..n], &mut out).unwrap();
    Channel::new(server).unwrap()
}

fn talking_with_tries(tries_left: u8) -> Pending {
    Pending::Talking(Box::new(Talking {
        channel: server_channel(),
        control: Control::default(),
        tries_left,
        checking: None,
        key: Vec::new(),
        asking: None,
        device: String::new(),
        codecs: wire::CODEC_H265,
        turn: None,
        wanted: None,
        quality: Quality::Automatic,
        heard: Instant::now(),
    }))
}

#[test]
fn refused_talking_entries_can_be_evicted_when_pending_is_full() {
    let mut pending = HashMap::new();
    for port in 1..=3 {
        let addr: SocketAddr = format!("127.0.0.1:{port}").parse().unwrap();
        pending.insert(addr, talking_with_tries(PASSWORD_TRIES));
    }
    assert_eq!(evictable_pending(&pending), None);

    let refused: SocketAddr = "127.0.0.1:4".parse().unwrap();
    pending.insert(refused, talking_with_tries(0));
    assert_eq!(evictable_pending(&pending), Some(refused));

    pending.remove(&refused);
    let unpaired: SocketAddr = "127.0.0.1:5".parse().unwrap();
    pending.insert(
        unpaired,
        Pending::Refusing(Box::new(Refusing::new(
            Arc::new(server_channel()),
            "unpaired".to_owned(),
            Instant::now(),
        ))),
    );
    assert_eq!(evictable_pending(&pending), Some(unpaired));
}

#[test]
fn idle_server_sleeps_indefinitely_without_pending_knock_or_watchdog() {
    assert_eq!(idle_wait_timeout(false, None, None), None);
    assert_eq!(
        idle_wait_timeout(false, None, Some(Duration::from_secs(15))),
        Some(Duration::from_secs(15))
    );
    assert_eq!(
        idle_wait_timeout(
            false,
            Some(Duration::from_millis(200)),
            Some(Duration::from_secs(15))
        ),
        Some(Duration::from_millis(200))
    );
    assert_eq!(
        idle_wait_timeout(true, None, Some(Duration::from_secs(15))),
        Some(LOOK_EVERY)
    );
}

#[test]
fn sustained_would_block_drops_within_bounded_retries() {
    const CAP: usize = 500;
    let peer: SocketAddr = "127.0.0.1:9000".parse().expect("valid test address");

    let mut picture_attempts = 0usize;
    let picture_res = send_with_retries(peer, Carries::Pictures, Duration::ZERO, || {
        picture_attempts += 1;
        if picture_attempts > CAP {
            return Err(io::Error::other("exceeded bounded retry cap"));
        }
        Err(io::Error::from(io::ErrorKind::WouldBlock))
    });
    assert!(
        picture_res.is_ok(),
        "saturated picture shard should drop cleanly, got {picture_res:?}"
    );
    assert!(
        picture_attempts <= 16,
        "picture shards should drop quickly under congestion, tried {picture_attempts} times"
    );

    let mut urgent_attempts = 0usize;
    let urgent_res = send_with_retries(peer, Carries::Urgent, Duration::ZERO, || {
        urgent_attempts += 1;
        if urgent_attempts > CAP {
            return Err(io::Error::other("exceeded bounded retry cap"));
        }
        Err(io::Error::from(io::ErrorKind::WouldBlock))
    });
    assert!(
        urgent_res.is_ok(),
        "saturated urgent datagram should stop retrying cleanly, got {urgent_res:?}"
    );
    assert!(
        urgent_attempts > picture_attempts && urgent_attempts < CAP,
        "urgent datagrams should pace longer than pictures while staying bounded (got {urgent_attempts})"
    );
    assert_eq!(picture_attempts, PICTURE_SEND_RETRIES + 1);
    assert_eq!(urgent_attempts, URGENT_SEND_RETRIES + 1);
}

#[test]
fn transient_would_block_recovers_and_fatal_errors_propagate() {
    let peer: SocketAddr = "127.0.0.1:9000".parse().expect("valid test address");
    let mut transient_attempts = 0usize;
    send_with_retries(peer, Carries::Pictures, Duration::ZERO, || {
        transient_attempts += 1;
        if transient_attempts < 3 {
            Err(io::Error::from(io::ErrorKind::WouldBlock))
        } else {
            Ok(64)
        }
    })
    .expect("transient WouldBlock succeeds on retry");
    assert_eq!(transient_attempts, 3);

    let mut fatal_attempts = 0usize;
    let fatal = send_with_retries(peer, Carries::Urgent, Duration::ZERO, || {
        fatal_attempts += 1;
        Err(io::Error::from(io::ErrorKind::PermissionDenied))
    });
    assert!(matches!(fatal, Err(ServeError::Socket(_))));
    assert_eq!(fatal_attempts, 1);
}

#[test]
fn stale_pending_greeting_expires_and_allows_indefinite_idle_sleep() {
    let key = secure::new_key().expect("noise key");
    let noise = secure::handshake(SESSION, &key, None, false).expect("responder handshake");
    let peer: SocketAddr = "127.0.0.1:9100".parse().expect("valid test address");
    let socket = UdpSocket::bind("127.0.0.1:0").expect("udp socket");
    let start = Instant::now();
    let mut pending = HashMap::new();
    pending.insert(
        peer,
        Pending::Greeting(Box::new(noise), vec![wire::HANDSHAKE, 1], start),
    );

    let mut out = Vec::new();
    prune_and_send_pending(&mut pending, &socket, start + SILENCE, &mut out)
        .expect("greeting within SILENCE stays");
    assert!(pending.contains_key(&peer));

    prune_and_send_pending(
        &mut pending,
        &socket,
        start + SILENCE + Duration::from_millis(1),
        &mut out,
    )
    .expect("pruning stale pending greetings succeeds");

    assert!(
        pending.is_empty(),
        "unanswered Pending::Greeting must expire after SILENCE"
    );
    assert_eq!(idle_wait_timeout(!pending.is_empty(), None, None), None);
}

#[test]
fn active_wait_snapshots_room_once_without_toctou_lost_wakeup() {
    let pending = PendingEncode {
        can_encode: true,
        dirty: true,
        ..PendingEncode::default()
    };
    let mut calls = 0usize;
    let action = decide_active_wait(pending, || {
        calls += 1;
        calls > 1
    });
    assert_eq!(
        calls, 1,
        "wait must snapshot picture queue room once after draining room_wake"
    );
    assert_eq!(
        action,
        WaitAction::Poll { watch_room: true },
        "room becoming free mid-wait must not drop room_wake and sleep without waking"
    );
}

#[test]
fn active_wait_wakes_or_watches_room_for_recovery_trials_and_refinement() {
    for pending in [
        PendingEncode {
            can_encode: true,
            recovery: true,
            ..PendingEncode::default()
        },
        PendingEncode {
            can_encode: true,
            trial: true,
            ..PendingEncode::default()
        },
        PendingEncode {
            can_encode: true,
            refinement: true,
            ..PendingEncode::default()
        },
    ] {
        assert_eq!(decide_active_wait(pending, || true), WaitAction::Immediate);
        assert_eq!(
            decide_active_wait(pending, || false),
            WaitAction::Poll { watch_room: true }
        );
    }

    let blocked = PendingEncode {
        can_encode: false,
        dirty: true,
        recovery: true,
        trial: true,
        refinement: true,
    };
    assert_eq!(
        decide_active_wait(blocked, || true),
        WaitAction::Poll { watch_room: false }
    );
    assert_eq!(
        decide_active_wait(blocked, || false),
        WaitAction::Poll { watch_room: false }
    );
}

#[test]
fn frames_without_an_encoder_are_released_even_when_queue_is_full_or_hidden() {
    assert_eq!(
        frame_disposition(false, false, false),
        FrameDisposition::Release
    );
    assert_eq!(
        frame_disposition(false, true, false),
        FrameDisposition::Release
    );
    assert_eq!(
        frame_disposition(false, true, true),
        FrameDisposition::Release
    );
    assert_eq!(
        frame_disposition(false, false, true),
        FrameDisposition::Release
    );
    assert_eq!(
        frame_disposition(true, false, false),
        FrameDisposition::Stash
    );
    assert_eq!(frame_disposition(true, true, true), FrameDisposition::Stash);
    assert_eq!(
        frame_disposition(true, false, true),
        FrameDisposition::Encode
    );
}

#[test]
fn active_wait_skips_room_watch_when_no_encode_is_due() {
    let idle = PendingEncode {
        can_encode: true,
        ..PendingEncode::default()
    };
    let mut room_checks = 0usize;
    let action = decide_active_wait(idle, || {
        room_checks += 1;
        false
    });
    assert_eq!(room_checks, 0);
    assert_eq!(action, WaitAction::Poll { watch_room: false });
}

#[test]
fn send_sealed_and_pending_prune_reuse_scratch_buffer() {
    let socket = UdpSocket::bind("127.0.0.1:0").expect("udp socket");
    let peer = socket.local_addr().expect("local addr");
    let channel = server_channel();
    let mut out = Vec::with_capacity(net::DATAGRAM + 64);
    let ptr = out.as_ptr();
    let cap = out.capacity();
    let mut pending = HashMap::new();
    let now = Instant::now();

    for _ in 0..8 {
        prune_and_send_pending(&mut pending, &socket, now, &mut out)
            .expect("empty pending prune succeeds");
        send_sealed(
            &socket,
            peer,
            &channel,
            &[wire::PING, 1, 2, 3, 4],
            &mut out,
            Carries::Urgent,
        )
        .expect("send_sealed succeeds");
    }
    assert_eq!(out.as_ptr(), ptr);
    assert_eq!(out.capacity(), cap);
}

#[test]
fn concurrent_auth_for_same_key_is_refused_while_checking_and_inherits_tries_when_idle() {
    let mut pending = HashMap::new();
    let now = Instant::now();
    let key = vec![0x42; 32];
    let first: SocketAddr = "127.0.0.1:4100".parse().unwrap();
    let second: SocketAddr = "127.0.0.1:4101".parse().unwrap();
    let third: SocketAddr = "127.0.0.1:4102".parse().unwrap();

    admit_talking(
        &mut pending,
        first,
        server_channel(),
        key.clone(),
        "tablet".to_owned(),
        now,
    );
    let (_tx, rx) = std::sync::mpsc::channel::<bool>();
    if let Some(Pending::Talking(talking)) = pending.get_mut(&first) {
        talking.tries_left = 1;
        talking.checking = Some(rx);
    }

    // While first is actively checking PAM, a second handshake for the same key is refused.
    admit_talking(
        &mut pending,
        second,
        server_channel(),
        key.clone(),
        "tablet".to_owned(),
        now,
    );
    assert!(
        matches!(pending.get(&second), Some(Pending::Refusing(_))),
        "second handshake for same key during active PAM check must be refused"
    );
    assert!(matches!(pending.get(&first), Some(Pending::Talking(_))));

    // Once first is idle, a newer connection for the same key replaces it and inherits tries_left.
    if let Some(Pending::Talking(talking)) = pending.get_mut(&first) {
        talking.checking = None;
    }
    admit_talking(
        &mut pending,
        third,
        server_channel(),
        key,
        "tablet".to_owned(),
        now,
    );
    assert!(!pending.contains_key(&first));
    match pending.get(&third) {
        Some(Pending::Talking(talking)) => assert_eq!(talking.tries_left, 1),
        _ => panic!("expected replacement Talking entry inheriting tries_left"),
    }
}

#[test]
fn to_talking_rejects_invalid_turn_and_ignores_duplicate_hello_mid_auth() {
    let mut talking = Talking {
        channel: server_channel(),
        control: Control::default(),
        tries_left: PASSWORD_TRIES,
        checking: None,
        key: vec![1; 32],
        asking: None,
        device: "tablet".to_owned(),
        codecs: wire::CODEC_H265,
        turn: None,
        wanted: None,
        quality: Quality::Automatic,
        heard: Instant::now(),
    };
    let wanted = display(1920, 1080);

    // Invalid rotation angle must fail closed instead of sending AskPassword.
    Server::to_talking(
        &mut talking,
        Message::Hello {
            version: wire::VERSION,
            codecs: wire::CODEC_H265,
            turn: 45,
            wanted,
            quality: Quality::Automatic,
        },
        None,
    );
    assert_eq!(
        talking.tries_left, 0,
        "invalid turn must close talking session"
    );
    assert!(talking.wanted.is_none());

    // Valid Hello followed by duplicate Hello must ignore the duplicate mutation.
    talking.tries_left = PASSWORD_TRIES;
    talking.control = Control::default();
    Server::to_talking(
        &mut talking,
        Message::Hello {
            version: wire::VERSION,
            codecs: wire::CODEC_H265,
            turn: 90,
            wanted,
            quality: Quality::Sharper,
        },
        None,
    );
    Server::to_talking(
        &mut talking,
        Message::Hello {
            version: wire::VERSION,
            codecs: wire::CODEC_H264,
            turn: 180,
            wanted: display(800, 600),
            quality: Quality::Faster,
        },
        None,
    );
    assert_eq!(talking.codecs, wire::CODEC_H265);
    assert_eq!(talking.wanted, Some(wanted));
    assert_eq!(talking.quality, Quality::Sharper);
}

#[test]
fn check_passwords_treats_disconnected_auth_channel_as_failed_and_evictable() {
    let (tx, rx) = std::sync::mpsc::channel::<bool>();
    drop(tx);
    let mut slot = Some(rx);
    assert_eq!(
        poll_auth_channel(&mut slot),
        Some(false),
        "disconnected auth worker channel must resolve as false"
    );
    assert!(slot.is_none());
}

#[test]
fn undersized_and_invalid_greetings_do_not_evict_pending_or_spend_quota() {
    let server_key = secure::new_key().expect("server key");
    let socket = UdpSocket::bind("127.0.0.1:0").expect("server socket");
    let client_sock = UdpSocket::bind("127.0.0.1:0").expect("client socket");
    client_sock
        .set_read_timeout(Some(Duration::from_millis(200)))
        .expect("timeout");
    let client_addr = client_sock.local_addr().expect("client addr");
    let now = Instant::now();
    let mut pending = HashMap::new();
    let mut greetings = GreetingsLately::new(now);

    for port in 1..=4 {
        let addr: SocketAddr = format!("127.0.0.1:{port}").parse().unwrap();
        let noise = secure::handshake(SESSION, &server_key, None, false).expect("noise");
        pending.insert(
            addr,
            Pending::Greeting(Box::new(noise), vec![wire::HANDSHAKE, 1], now),
        );
    }

    // 40 undersized greetings must neither evict pending entries nor spend rate-limit quota.
    for i in 0..40u16 {
        let attacker: SocketAddr = format!("127.0.0.1:{}", 10_000 + i).parse().unwrap();
        handle_first_message(
            &mut pending,
            &mut greetings,
            &server_key,
            &socket,
            &[],
            attacker,
            now,
        )
        .expect("undersized greeting returns Ok");
    }
    assert_eq!(
        pending.len(),
        4,
        "undersized greetings must not evict pending entries"
    );

    // Full-length corrupt greeting also must not evict pending entries before read_message succeeds.
    let corrupt = vec![0xFF; secure::MIN_GREETING + 32];
    let attacker: SocketAddr = "127.0.0.1:20000".parse().unwrap();
    handle_first_message(
        &mut pending,
        &mut greetings,
        &server_key,
        &socket,
        &corrupt,
        attacker,
        now,
    )
    .expect("corrupt greeting returns Ok");
    assert_eq!(
        pending.len(),
        4,
        "corrupt Noise greeting must not evict existing pending entries"
    );

    // Genuine greeting right after the undersized flood must still be answered.
    let client_key = secure::new_key().expect("client key");
    let mut client_noise = secure::handshake(SESSION, &client_key, None, true).expect("client");
    let mut first = vec![0; secure::NOISE_MESSAGE];
    let padding = [0u8; secure::MIN_GREETING];
    let written = client_noise
        .write_message(&padding, &mut first)
        .expect("write greeting");
    handle_first_message(
        &mut pending,
        &mut greetings,
        &server_key,
        &socket,
        &first[..written],
        client_addr,
        now,
    )
    .expect("genuine greeting succeeds");
    assert!(
        pending.contains_key(&client_addr),
        "genuine greeting must be accepted after undersized flood"
    );
    let mut reply = [0u8; 256];
    let (len, _) = client_sock.recv_from(&mut reply).expect("server reply");
    assert!(len >= 2 && reply[0] == wire::HANDSHAKE && reply[1] == 1);
}

#[test]
fn noop_fit_keeps_size_for_clamped_and_named_outputs() {
    let clamped = encodable(display(3840, 2160), Some((1920, 1080)));
    assert_eq!((clamped.width, clamped.height), (1920, 1080));
    assert!(fit_keeps_size(false, Some((1920, 1080)), &clamped));
    assert!(!fit_keeps_size(false, Some((2560, 1440)), &clamped));
    assert!(fit_keeps_size(true, Some((2560, 1440)), &clamped));
}

#[test]
fn hidden_and_steer_bounds_clamp_extreme_client_values() {
    assert_eq!(active::hidden_period_ns(120_000, 0), 1_000_000_000);
    let fast_hidden = active::hidden_period_ns(120_000, u32::MAX);
    assert!(
        fast_hidden >= 8_000_000,
        "hidden preview must not exceed display rate, got {fast_hidden} ns"
    );
    assert_eq!(active::hidden_period_ns(1_000_000, u32::MAX), 2_000_000);

    let (period, shift) = active::clamp_steer(120_000, 0, i32::MAX);
    assert!(
        (2_000_000..=1_000_000_000).contains(&period),
        "clamped period out of bounds: {period}"
    );
    assert_eq!(shift, period.cast_signed());

    let (slow_period, neg_shift) = active::clamp_steer(60_000, u32::MAX, i32::MIN);
    assert_eq!(slow_period, 1_000_000_000);
    assert_eq!(neg_shift, -1_000_000_000);
}
